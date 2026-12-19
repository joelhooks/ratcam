"""Convert LivePortrait Animals v1.1 to Core ML .mlpackage files.

Outputs (into --out):
  F_appearance.mlpackage   image 1x3x256x256 (0..1)  -> feature_3d 1x32x16x64x64   (once per character)
  M_motion.mlpackage       image 1x3x256x256         -> kp, exp, pitch, yaw, roll, t, scale (once per character)
  W_warp.mlpackage         feature_3d, kp_source, kp_driving -> warped 1x256x64x64 (per frame)
  G_decode.mlpackage       warped 1x256x64x64        -> image 1x3x512x512 (per frame)
  WG_fused.mlpackage       W followed by G in one model (per frame, the hot path)
  stitching.bin            stitching MLP weights for the C++ engine (float32)

The two 5-D grid_sample calls are replaced with an exact 2-D formulation
(lp_common.grid_sample_3d) because Core ML has no 3-D resample op; the 5-D
nearest upsample in the hourglass is replaced with a reshape + 2-D upsample.
--check compares each traced replacement against the original on CPU.
"""
import argparse, struct
from pathlib import Path
import numpy as np, torch, torch.nn.functional as F
import coremltools as ct
import lp_common as C
from coremltools.converters.mil.frontend.torch import ops as _ctops
from coremltools.converters.mil import Builder as _mb

_orig_cast = _ctops._cast
def _cast_fixed(context, node, dtype, dtype_name):
    # coremltools 9 calls int() on a 1-element array, which numpy 2 rejects.
    x = _ctops._get_inputs(context, node, expected=1)[0]
    if x.can_be_folded_to_const() and not isinstance(x.val, dtype):
        context.add(_mb.const(val=dtype(np.asarray(x.val).reshape(-1)[0]), name=node.name), node.name)
        return
    _orig_cast(context, node, dtype, dtype_name)
_ctops._cast = _cast_fixed

ap = argparse.ArgumentParser()
ap.add_argument("--lp"); ap.add_argument("--out", required=True)
ap.add_argument("--only", default="F,M,W,G,WG,S"); ap.add_argument("--check", action="store_true")
ap.add_argument("--warp", default="dm", choices=["dm", "orig"])
ap.add_argument("--precision", default="fp16", choices=["fp16", "fp32"])
a = ap.parse_args()
lp = C.lp_dir(a.lp); out = Path(a.out); out.mkdir(parents=True, exist_ok=True)
torch.set_grad_enabled(False)
m = C.load_models(lp, "cpu")
for mod in m.values():
    for prm in mod.parameters(): prm.requires_grad_(False)
prec = ct.precision.FLOAT16 if a.precision == "fp16" else ct.precision.FLOAT32
only = a.only.split(",")

g = torch.Generator().manual_seed(0)
img = torch.rand(1, 3, 256, 256, generator=g)
feat = m["F"](img)
kp_s = torch.randn(1, 21, 3, generator=g) * 0.3
kp_d = kp_s + torch.randn(1, 21, 3, generator=g) * 0.02

if a.check:
    ref = m["W"](feat, kp_driving=kp_d, kp_source=kp_s)["out"]
C.patch_grid_sample_3d(True); C.upsample_patch(); C.patch_dense_motion()
if a.check:
    new = m["W"](feat, kp_driving=kp_d, kp_source=kp_s)["out"]
    print("W patched vs original: max abs", float((ref - new).abs().max()), "ref max", float(ref.abs().max()))
    new = C.warp_dm(m["W"], feat, kp_s, kp_d)
    print("W depth-major vs original: max abs", float((ref - new).abs().max()))
Wf = (lambda f, s, d: C.warp_dm(m["W"], f, s, d)) if a.warp == "dm" else (lambda f, s, d: m["W"](f, kp_driving=d, kp_source=s)["out"])

class Wrap(torch.nn.Module):
    def __init__(s, fn): super().__init__(); s.fn = fn
    def forward(s, *x): return s.fn(*x)

def convert(name, fn, example, inputs, outputs):
    traced = torch.jit.trace(Wrap(fn).eval(), example, check_trace=False)
    mlm = ct.convert(traced, inputs=inputs, outputs=outputs, convert_to="mlprogram",
                     minimum_deployment_target=ct.target.macOS15, compute_precision=prec)
    mlm.short_description = f"ratcam {name} (LivePortrait Animals v1.1, MIT)"
    mlm.save(str(out / f"{name}.mlpackage")); print("saved", name, flush=True)
    return mlm

T = ct.TensorType
if "F" in only:
    convert("F_appearance", lambda x: m["F"](x), (img,), [T("image", shape=img.shape)], [T("feature_3d")])
if "M" in only:
    def mot(x):
        o = m["M"](x)
        return o["kp"], o["exp"], o["pitch"], o["yaw"], o["roll"], o["t"], o["scale"]
    convert("M_motion", mot, (img,), [T("image", shape=img.shape)],
            [T(n) for n in ["kp", "exp", "pitch", "yaw", "roll", "t", "scale"]])
ins = [T("feature_3d", shape=feat.shape), T("kp_source", shape=kp_s.shape), T("kp_driving", shape=kp_d.shape)]
if "W" in only:
    convert("W_warp", Wf, (feat, kp_s, kp_d), ins, [T("warped")])
if "G" in only:
    w = m["W"](feat, kp_driving=kp_d, kp_source=kp_s)["out"]
    convert("G_decode", lambda x: m["G"](feature=x), (w,), [T("warped", shape=w.shape)], [T("image")])
if "WG" in only:
    convert("WG_fused", lambda f, s, d: m["G"](feature=Wf(f, s, d)), (feat, kp_s, kp_d), ins, [T("image")])
if "S" in only:
    layers = C.mlp_numpy(m["stitching"])
    with open(out / "stitching.bin", "wb") as fh:
        fh.write(b"RCMLP1\0\0"); fh.write(struct.pack("<I", len(layers)))
        for wt, b in layers:
            fh.write(struct.pack("<II", wt.shape[0], wt.shape[1]))
            fh.write(wt.astype("<f4").tobytes()); fh.write(b.astype("<f4").tobytes())
    print("saved stitching.bin", [w.shape for w, _ in layers])
