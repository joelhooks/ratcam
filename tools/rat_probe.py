"""Probe the animal rig on a character: which implicit keypoint moves what.

For each of the 21 keypoints and each axis, add +delta to the source
expression, render, and measure where the image changed. Writes a contact
sheet and probe.json (per keypoint/axis: change magnitude and centroid in
crop pixel space) so rig controls can be calibrated on this face rather than
copied from human sliders.
"""
import argparse, json, time
from pathlib import Path
import numpy as np, torch, cv2
import lp_common as C

ap = argparse.ArgumentParser()
ap.add_argument("--lp"); ap.add_argument("--character", default=str(C.ROOT / "characters/shitrat/character.json"))
ap.add_argument("--out", required=True); ap.add_argument("--delta", type=float, default=0.03)
ap.add_argument("--device", default="cpu")
a = ap.parse_args()
lp = C.lp_dir(a.lp); out = Path(a.out); out.mkdir(parents=True, exist_ok=True)
torch.set_grad_enabled(False)
m = C.load_models(lp, a.device)
C.patch_grid_sample_3d(a.device != "cpu")
ch = C.load_character(a.character); src = C.crop_source(ch, Path(a.character).parent)
x = C.to_input(src)
fs = m["F"](x.to(a.device))
info = C.source_info(m["M"].cpu(), x)
print("source pose pitch/yaw/roll", info["pitch"], info["yaw"], info["roll"], "scale", info["scale"], "t", info["t"])
st = C.mlp_numpy(m["stitching"])
kp_s = C.transform_kp(info, info["pitch"], info["yaw"], info["roll"], info["exp"])

def render(exp, pitch=0, yaw=0, roll=0, do_stitch=True):
    kd = C.transform_kp(info, info["pitch"] + pitch, info["yaw"] + yaw, info["roll"] + roll, exp)
    if do_stitch: kd = C.stitch(st, kp_s, kd)
    t0 = time.time()
    w = m["W"](fs, kp_driving=torch.tensor(kd, dtype=torch.float32)[None].to(a.device), kp_source=torch.tensor(kp_s, dtype=torch.float32)[None].to(a.device))
    img = m["G"](feature=w["out"])
    return C.to_uint8(img.cpu()), time.time() - t0

base, dt = render(info["exp"])
print(f"identity render {dt*1000:.0f} ms on {a.device}")
cv2.imwrite(str(out / "src_crop.png"), cv2.cvtColor(cv2.resize(src, (512, 512)), cv2.COLOR_RGB2BGR))
cv2.imwrite(str(out / "identity.png"), cv2.cvtColor(base, cv2.COLOR_RGB2BGR))
res, tiles = [], []
for i in range(21):
    for ax in range(3):
        e = info["exp"].copy(); e[i, ax] += a.delta
        img, _ = render(e)
        d = np.abs(img.astype(np.float32) - base.astype(np.float32)).sum(-1)
        tot = float(d.sum()); ys, xs = np.mgrid[0:512, 0:512]
        cy, cx = (float((d * ys).sum() / tot), float((d * xs).sum() / tot)) if tot > 0 else (0, 0)
        res.append({"kp": i, "axis": "xyz"[ax], "mag": tot / (512 * 512), "cx": cx, "cy": cy})
        heat = cv2.applyColorMap(np.clip(d * 2, 0, 255).astype(np.uint8), cv2.COLORMAP_INFERNO)
        tile = cv2.addWeighted(cv2.cvtColor(img, cv2.COLOR_RGB2BGR), 0.5, heat, 0.8, 0)
        tile = cv2.resize(tile, (160, 160)); cv2.putText(tile, f"{i}{'xyz'[ax]}", (4, 18), 0, 0.55, (255, 255, 255), 1)
        tiles.append(tile)
    print("kp", i, [f"{r['axis']}:{r['mag']:.2f}@({r['cx']:.0f},{r['cy']:.0f})" for r in res[-3:]], flush=True)
rows = [np.hstack(tiles[r * 9:(r + 1) * 9]) for r in range(7)]
cv2.imwrite(str(out / "probe_sheet.jpg"), np.vstack(rows))
json.dump({"delta": a.delta, "source": {k: (v.tolist() if isinstance(v, np.ndarray) else v) for k, v in info.items()}, "probe": res}, open(out / "probe.json", "w"), indent=1)
