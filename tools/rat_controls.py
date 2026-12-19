"""Render a control sheet: each rig control at several amplitudes, zoomed on the face."""
import argparse
from pathlib import Path
import numpy as np, torch, cv2
import lp_common as C

ap = argparse.ArgumentParser()
ap.add_argument("--lp"); ap.add_argument("--character", default=str(C.ROOT / "characters/shitrat/character.json"))
ap.add_argument("--out", required=True); ap.add_argument("--device", default="mps")
ap.add_argument("--extra", nargs="*", default=[], help="ad-hoc rows: name=kp:axis:coeff,kp:axis:coeff")
ap.add_argument("--zoom", default="100,90,420")
ap.add_argument("--only", default="")
ap.add_argument("--vals", default="-1,-0.5,0,0.5,1")
ap.add_argument("--tile", type=int, default=240)
a = ap.parse_args()
lp = C.lp_dir(a.lp); torch.set_grad_enabled(False)
m = C.load_models(lp, a.device); C.patch_grid_sample_3d(a.device != "cpu")
ch = C.load_character(a.character); src = C.crop_source(ch, Path(a.character).parent)
x = C.to_input(src); fs = m["F"](x.to(a.device)); info = C.source_info(m["M"].cpu(), x)
st = C.mlp_numpy(m["stitching"])
kp_s = C.transform_kp(info, info["pitch"], info["yaw"], info["roll"], info["exp"])
zx, zy, zs = map(int, a.zoom.split(","))

def render(ctrl=None, pose=(0, 0, 0)):
    e = info["exp"].copy()
    for name, v in (ctrl or {}).items():
        for k, ax, c in rig[name]: e[k, ax] += v * c
    kd = C.transform_kp(info, info["pitch"] + pose[0], info["yaw"] + pose[1], info["roll"] + pose[2], e)
    kd = C.stitch(st, kp_s, kd)
    t = lambda z: torch.tensor(z, dtype=torch.float32)[None].to(a.device)
    img = C.to_uint8(m["G"](feature=m["W"](fs, kp_driving=t(kd), kp_source=t(kp_s))["out"]).cpu())
    return img

rig = {k: v for k, v in ch["rig"]["controls"].items()}
for spec in a.extra:
    n, d = spec.split("="); rig[n] = [[int(p.split(":")[0]), int(p.split(":")[1]), float(p.split(":")[2])] for p in d.split(",")]
vals = [float(v) for v in a.vals.split(",")]
rows = [(n, [({n: v}, (0, 0, 0)) for v in vals]) for n in rig]
rows += [("yaw", [({}, (0, v * 20, 0)) for v in vals]), ("pitch", [({}, (v * 15, 0, 0)) for v in vals]), ("roll", [({}, (0, 0, v * 12)) for v in vals])]
if a.only: rows = [r for r in rows if r[0] in a.only.split(",")]
sheet = []
for name, cells in rows:
    tiles = []
    for (ctrl, pose), v in zip(cells, vals):
        img = render(ctrl, pose)[zy:zy + zs, zx:zx + zs]
        t = cv2.resize(cv2.cvtColor(img, cv2.COLOR_RGB2BGR), (a.tile, a.tile))
        cv2.putText(t, f"{name} {v:+.1f}", (4, 18), 0, 0.55, (255, 255, 255), 1); tiles.append(t)
    sheet.append(np.hstack(tiles)); print(name, flush=True)
Path(a.out).parent.mkdir(parents=True, exist_ok=True)
cv2.imwrite(a.out, np.vstack(sheet), [cv2.IMWRITE_JPEG_QUALITY, 88])
