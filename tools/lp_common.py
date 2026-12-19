"""Shared helpers for the ratcam conversion and rat-test tooling.

Python here is offline tooling only: loading LivePortrait's PyTorch weights,
converting them to Core ML, calibrating the rig on a character, and rendering
reference clips. The realtime engine is C++ (see ../src).

Requires a LivePortrait checkout (MIT) with the Animals v1.1 weights. Pass its
path with --lp or set LIVEPORTRAIT_DIR.
"""
from __future__ import annotations

import json
import math
import os
import sys
from pathlib import Path

import numpy as np
import torch
import torch.nn.functional as F
import yaml

ROOT = Path(__file__).resolve().parents[1]


def lp_dir(arg: str | None = None) -> Path:
    p = Path(arg or os.environ.get("LIVEPORTRAIT_DIR", str(ROOT / "third_party/LivePortrait"))).expanduser()
    if not (p / "src" / "modules").is_dir():
        sys.exit(f"LivePortrait checkout not found at {p}")
    if str(p) not in sys.path:
        sys.path.insert(0, str(p))
    return p


def load_models(lp: Path, device: str = "cpu", variant: str = "animals_v1.1"):
    """Load F, M, W, G and the stitching/retargeting MLPs."""
    from src.utils.helper import load_model  # type: ignore

    cfg = yaml.safe_load(open(lp / "src/config/models.yaml"))
    if variant == "animals_v1.1":
        base = lp / "pretrained_weights/liveportrait_animals/base_models_v1.1"
        stitch = lp / "pretrained_weights/liveportrait_animals/retargeting_models/stitching_retargeting_module.pth"
    else:
        base = lp / "pretrained_weights/liveportrait/base_models"
        stitch = lp / "pretrained_weights/liveportrait/retargeting_models/stitching_retargeting_module.pth"
    m = {
        "F": load_model(str(base / "appearance_feature_extractor.pth"), cfg, device, "appearance_feature_extractor"),
        "M": load_model(str(base / "motion_extractor.pth"), cfg, device, "motion_extractor"),
        "W": load_model(str(base / "warping_module.pth"), cfg, device, "warping_module"),
        "G": load_model(str(base / "spade_generator.pth"), cfg, device, "spade_generator"),
    }
    m.update(load_model(str(stitch), cfg, device, "stitching_retargeting_module"))
    return m


# ---------------------------------------------------------------- character

def load_character(path: Path) -> dict:
    return json.loads(Path(path).read_text())


def crop_source(character: dict, char_dir: Path) -> np.ndarray:
    """Hand-placed square crop (no face detector). Returns HxWx3 uint8 RGB."""
    import cv2

    img = cv2.imread(str(char_dir / character["reference"]), cv2.IMREAD_COLOR)
    img = cv2.cvtColor(img, cv2.COLOR_BGR2RGB)
    x, y, s = character["crop"]["x"], character["crop"]["y"], character["crop"]["size"]
    return np.ascontiguousarray(img[y : y + s, x : x + s])


def to_input(rgb: np.ndarray) -> torch.Tensor:
    import cv2

    x = cv2.resize(rgb, (256, 256), interpolation=cv2.INTER_AREA).astype(np.float32) / 255.0
    return torch.from_numpy(x).permute(2, 0, 1)[None].contiguous()


# ---------------------------------------------------------------- keypoints

def headpose_to_degree(pred: torch.Tensor) -> torch.Tensor:
    idx = torch.arange(66, dtype=pred.dtype)
    return (F.softmax(pred, dim=1) * idx).sum(1) * 3 - 97.5


def rotation_matrix(pitch_deg: float, yaw_deg: float, roll_deg: float) -> np.ndarray:
    """Same convention as LivePortrait get_rotation_matrix (returns R^T)."""
    x, y, z = (math.radians(v) for v in (pitch_deg, yaw_deg, roll_deg))
    rx = np.array([[1, 0, 0], [0, math.cos(x), -math.sin(x)], [0, math.sin(x), math.cos(x)]])
    ry = np.array([[math.cos(y), 0, math.sin(y)], [0, 1, 0], [-math.sin(y), 0, math.cos(y)]])
    rz = np.array([[math.cos(z), -math.sin(z), 0], [math.sin(z), math.cos(z), 0], [0, 0, 1]])
    return (rz @ ry @ rx).T


def source_info(M, x: torch.Tensor) -> dict:
    with torch.no_grad():
        o = M(x)
    return {
        "pitch": float(headpose_to_degree(o["pitch"])[0]),
        "yaw": float(headpose_to_degree(o["yaw"])[0]),
        "roll": float(headpose_to_degree(o["roll"])[0]),
        "t": o["t"][0].numpy().astype(np.float64),
        "exp": o["exp"][0].reshape(21, 3).numpy().astype(np.float64),
        "scale": float(o["scale"][0, 0]),
        "kp": o["kp"][0].reshape(21, 3).numpy().astype(np.float64),
    }


def transform_kp(info: dict, pitch: float, yaw: float, roll: float, exp: np.ndarray) -> np.ndarray:
    """Eqn. 2 of the paper: s * (x_c R + exp) + t, with tz dropped."""
    k = info["kp"] @ rotation_matrix(pitch, yaw, roll) + exp
    k = k * info["scale"]
    k[:, 0:2] += info["t"][0:2]
    return k


def mlp_numpy(net) -> list[tuple[np.ndarray, np.ndarray]]:
    layers = [m for m in net.mlp if isinstance(m, torch.nn.Linear)]
    return [(l.weight.detach().cpu().numpy().astype(np.float64), l.bias.detach().cpu().numpy().astype(np.float64)) for l in layers]


def run_mlp(layers, x: np.ndarray) -> np.ndarray:
    for i, (w, b) in enumerate(layers):
        x = x @ w.T + b
        if i < len(layers) - 1:
            x = np.maximum(x, 0)
    return x


def stitch(stitch_layers, kp_s: np.ndarray, kp_d: np.ndarray) -> np.ndarray:
    d = run_mlp(stitch_layers, np.concatenate([kp_s.ravel(), kp_d.ravel()]))
    out = kp_d + d[:63].reshape(21, 3)
    out[:, :2] += d[63:65]
    return out


# ---------------------------------------------------------------- 3D grid sample

def grid_sample_3d(inp: torch.Tensor, grid: torch.Tensor) -> torch.Tensor:
    """Exact replacement for F.grid_sample on 5D tensors (trilinear, zeros
    padding, align_corners=False) built only from 2D grid_sample.

    Core ML has a 2D `resample` op but no 3D one. Trilinear sampling is
    separable: bilinear-sample every depth slice at the voxel's (x, y), then
    blend slices with a tent weight on z. Depth is 16, so this is 16 bilinear
    samples per voxel instead of 2; on the GPU that is cheaper than leaving
    Core ML for a custom op.
    """
    B, C, D, H, W = inp.shape
    _, Do, Ho, Wo, _ = grid.shape
    slices = inp.permute(0, 2, 1, 3, 4).reshape(B * D, C, H, W)
    xy = grid[..., :2].reshape(B, 1, Do * Ho, Wo, 2).expand(B, D, Do * Ho, Wo, 2).reshape(B * D, Do * Ho, Wo, 2)
    s = F.grid_sample(slices, xy, mode="bilinear", padding_mode="zeros", align_corners=False)
    s = s.reshape(B, D, C, Do * Ho, Wo)
    zp = ((grid[..., 2] + 1.0) * D - 1.0) * 0.5  # pixel-space z
    k = torch.arange(D, dtype=inp.dtype, device=inp.device).reshape(1, D, 1, 1, 1)
    w = torch.relu(1.0 - torch.abs(zp.reshape(B, 1, 1, Do * Ho, Wo) - k))
    return (s * w).sum(1).reshape(B, C, Do, Ho, Wo)


def patch_grid_sample_3d(enable: bool = True):
    """Monkeypatch LivePortrait's two 5D grid_sample call sites."""
    from src.modules import dense_motion, warping_network  # type: ignore

    if not enable:
        return
    orig = F.grid_sample

    def gs(inp, grid, *a, **kw):
        if inp.dim() == 5:
            return grid_sample_3d(inp, grid)
        return orig(inp, grid, *a, **kw)

    class _F:  # module-like shim so `F.grid_sample` resolves to ours
        def __getattr__(self, name):
            return gs if name == "grid_sample" else getattr(F, name)

    dense_motion.F = _F()
    warping_network.F = _F()


def upsample_patch():
    """Replace F.interpolate(scale_factor=(1,2,2)) on 5D tensors in UpBlock3d
    with a reshape-based nearest upsample that converts cleanly."""
    from src.modules import util  # type: ignore

    def fwd(self, x):
        b, c, d, h, w = x.shape
        y = x.reshape(b, c * d, h, w)
        y = F.interpolate(y, scale_factor=2.0, mode="nearest")
        out = y.reshape(b, c, d, h * 2, w * 2)
        out = self.conv(out)
        out = self.norm(out)
        return F.relu(out)

    util.UpBlock3d.forward = fwd


def to_uint8(img: torch.Tensor | np.ndarray) -> np.ndarray:
    a = img.detach().numpy() if isinstance(img, torch.Tensor) else img
    a = np.transpose(a[0], (1, 2, 0))
    return (np.clip(a, 0, 1) * 255 + 0.5).astype(np.uint8)


def grid_sample_3d_shared(inp: torch.Tensor, grid: torch.Tensor) -> torch.Tensor:
    """Sample one volume (1,C,D,H,W) at N grids (N,Do,Ho,Wo,3) -> (N,C,Do,Ho,Wo).
    Folds N into output depth so the input is never repeated."""
    N, Do, Ho, Wo, _ = grid.shape
    C = inp.shape[1]
    out = grid_sample_3d(inp, grid.reshape(1, N * Do, Ho, Wo, 3))  # (1,C,N*Do,Ho,Wo)
    return out.reshape(C, N, Do, Ho, Wo).permute(1, 0, 2, 3, 4)


def patch_dense_motion():
    """Rank<=5 rewrite of DenseMotionNetwork.forward (batch 1). Same math as
    LivePortrait's version, which builds rank-6 tensors Core ML rejects."""
    from src.modules import dense_motion  # type: ignore
    from src.modules.util import make_coordinate_grid  # type: ignore

    def gauss(grid, kp):  # grid (d,h,w,3), kp (K,3) -> (K,d,h,w)
        diff = grid.unsqueeze(0) - kp.reshape(-1, 1, 1, 1, 3)
        return torch.exp(-0.5 * (diff * diff).sum(-1) / 0.01)

    def forward(self, feature, kp_driving, kp_source):
        _, _, d, h, w = feature.shape
        K = self.num_kp
        f = F.relu(self.norm(self.compress(feature)))  # (1,4,d,h,w)
        grid = make_coordinate_grid((d, h, w), ref=kp_source)  # (d,h,w,3)
        kd, ks = kp_driving[0], kp_source[0]
        drv = grid.unsqueeze(0) + (ks - kd).reshape(K, 1, 1, 1, 3)  # (K,d,h,w,3)
        sparse = torch.cat([grid.unsqueeze(0), drv], 0)  # (K+1,d,h,w,3)
        deformed = grid_sample_3d_shared(f, sparse)  # (K+1,4,d,h,w)
        heat = gauss(grid, kd) - gauss(grid, ks)  # (K,d,h,w)
        heat = torch.cat([torch.zeros_like(heat[:1]), heat], 0).unsqueeze(1)  # (K+1,1,d,h,w)
        inp = torch.cat([heat, deformed], 1).reshape(1, (K + 1) * 5, d, h, w)
        pred = self.hourglass(inp)
        mask = F.softmax(self.mask(pred), dim=1)[0]  # (K+1,d,h,w)
        deformation = (sparse * mask.unsqueeze(-1)).sum(0).unsqueeze(0)  # (1,d,h,w,3)
        out = {"mask": mask.unsqueeze(0), "deformation": deformation}
        if self.flag_estimate_occlusion_map:
            out["occlusion_map"] = torch.sigmoid(self.occlusion(pred.reshape(1, -1, h, w)))
        return out

    dense_motion.DenseMotionNetwork.forward = forward


# ---------------------------------------------------------------- depth-major warp
# Core ML's conv3d is slow on Apple GPUs. Keep the 16-deep feature volume in a
# depth-major layout (D, C, H, W) so each Conv3d becomes ONE batched conv2d
# (kernel depth folded into output channels) plus kd shifted adds. Same math,
# same FLOPs, but it runs on the fast 2-D convolution path.

def conv3d_dm(x: torch.Tensor, conv: torch.nn.Conv3d) -> torch.Tensor:
    w = conv.weight
    cout, cin, kd, kh, kw = w.shape
    pd, ph, pw = conv.padding
    if kd == 1:
        return F.conv2d(x, w[:, :, 0], conv.bias, padding=(ph, pw))
    D = x.shape[0]
    y = F.conv2d(x, w.permute(2, 0, 1, 3, 4).reshape(kd * cout, cin, kh, kw), None, padding=(ph, pw))
    H, W_ = y.shape[-2:]
    z = torch.zeros(pd, cout, H, W_, dtype=y.dtype, device=y.device)
    out = None
    for k in range(kd):
        yk = torch.cat([z, y[:, k * cout:(k + 1) * cout], z], 0)[k:k + D]
        out = yk if out is None else out + yk
    if conv.bias is not None:
        out = out + conv.bias.reshape(1, -1, 1, 1)
    return out


def bn_dm(x, bn):
    return F.batch_norm(x, bn.running_mean, bn.running_var, bn.weight, bn.bias, False, 0.0, bn.eps)


def hourglass_dm(hg, x):
    outs = [x]
    for blk in hg.encoder.down_blocks:
        outs.append(F.avg_pool2d(F.relu(bn_dm(conv3d_dm(outs[-1], blk.conv), blk.norm)), 2))
    dec = hg.decoder
    out = outs.pop()
    for up in dec.up_blocks:
        out = F.interpolate(out, scale_factor=2.0, mode="nearest")
        out = F.relu(bn_dm(conv3d_dm(out, up.conv), up.norm))
        out = torch.cat([out, outs.pop()], 1)
    return F.relu(bn_dm(conv3d_dm(out, dec.conv), dec.norm))


def grid_sample_dm(slices: torch.Tensor, grid: torch.Tensor) -> torch.Tensor:
    """slices (D,C,H,W); grid (N,Do,Ho,Wo,3) -> (Do, N*C, Ho, Wo). Exact
    trilinear/zeros/align_corners=False via per-slice bilinear + z tent."""
    D, Cc, H, W_ = slices.shape
    N, Do, Ho, Wo, _ = grid.shape
    xy = grid[..., :2].reshape(1, N * Do * Ho, Wo, 2).expand(D, N * Do * Ho, Wo, 2)
    s = F.grid_sample(slices, xy, mode="bilinear", padding_mode="zeros", align_corners=False)  # (D,C,NDoHo,Wo)
    zp = ((grid[..., 2] + 1.0) * D - 1.0) * 0.5
    k = torch.arange(D, dtype=slices.dtype, device=slices.device).reshape(D, 1, 1, 1)
    wgt = torch.relu(1.0 - torch.abs(zp.reshape(1, 1, N * Do * Ho, Wo) - k))
    out = (s * wgt).sum(0).reshape(Cc, N, Do, Ho, Wo).permute(2, 1, 0, 3, 4)
    return out.reshape(Do, N * Cc, Ho, Wo)


def warp_dm(Wnet, feature_3d, kp_source, kp_driving):
    """Depth-major rewrite of WarpingNetwork.forward (batch 1). Returns the
    occlusion-masked 1x256x64x64 tensor that the SPADE decoder consumes."""
    from src.modules.util import make_coordinate_grid  # type: ignore

    dm = Wnet.dense_motion_network
    _, C32, d, h, w = feature_3d.shape
    K = dm.num_kp
    fdm = feature_3d[0].permute(1, 0, 2, 3)  # (D,32,H,W)
    f = F.relu(bn_dm(conv3d_dm(fdm, dm.compress), dm.norm))  # (D,4,H,W)
    grid = make_coordinate_grid((d, h, w), ref=kp_source)  # (d,h,w,3)
    kd, ks = kp_driving[0], kp_source[0]
    sparse = torch.cat([grid.unsqueeze(0), grid.unsqueeze(0) + (ks - kd).reshape(K, 1, 1, 1, 3)], 0)  # (K+1,d,h,w,3)
    deformed = grid_sample_dm(f, sparse).reshape(d, K + 1, 4, h, w)

    def gauss(kp):
        diff = grid.unsqueeze(0) - kp.reshape(-1, 1, 1, 1, 3)
        return torch.exp(-0.5 * (diff * diff).sum(-1) / 0.01)  # (K,d,h,w)

    heat = (gauss(kd) - gauss(ks)).permute(1, 0, 2, 3)  # (d,K,h,w)
    heat = torch.cat([torch.zeros_like(heat[:, :1]), heat], 1).unsqueeze(2)  # (d,K+1,1,h,w)
    inp = torch.cat([heat, deformed], 2).reshape(d, (K + 1) * 5, h, w)
    pred = hourglass_dm(dm.hourglass, inp)  # (d,C',h,w)
    mask = F.softmax(conv3d_dm(pred, dm.mask), dim=1).permute(1, 0, 2, 3)  # (K+1,d,h,w)
    deformation = (sparse * mask.unsqueeze(-1)).sum(0, keepdim=True)  # (1,d,h,w,3)
    occ = torch.sigmoid(dm.occlusion(pred.permute(1, 0, 2, 3).reshape(1, -1, h, w)))
    warped = grid_sample_dm(fdm, deformation)  # (d,32,h,w)
    out = warped.permute(1, 0, 2, 3).reshape(1, C32 * d, h, w)
    out = Wnet.fourth(Wnet.third(out))
    return out * occ


def read_stitching(path) -> list[tuple[np.ndarray, np.ndarray]]:
    import struct
    b = Path(path).read_bytes()
    assert b[:8] == b"RCMLP1\0\0", "bad stitching.bin"
    (n,), o, layers = struct.unpack_from("<I", b, 8), 12, []
    for _ in range(n):
        r, c = struct.unpack_from("<II", b, o); o += 8
        w = np.frombuffer(b, "<f4", r * c, o).reshape(r, c).astype(np.float64); o += 4 * r * c
        bb = np.frombuffer(b, "<f4", r, o).astype(np.float64); o += 4 * r
        layers.append((w, bb))
    return layers
