"""Per-stage Core ML timing on this Mac, plus fp16 accuracy against PyTorch fp32.

Times each .mlpackage under each compute-unit setting with real rat inputs
(appearance features computed once and reused). Prints a table and writes JSON.
"""
import argparse, json, time, platform, subprocess
from pathlib import Path
import numpy as np, torch, coremltools as ct
import lp_common as C

ap = argparse.ArgumentParser()
ap.add_argument("--lp"); ap.add_argument("--models", required=True); ap.add_argument("--out", required=True)
ap.add_argument("--character", default=str(C.ROOT / "characters/shitrat/character.json"))
ap.add_argument("--iters", type=int, default=40); ap.add_argument("--units", default="CPU_AND_GPU,CPU_AND_NE,ALL")
a = ap.parse_args()
lp = C.lp_dir(a.lp); md = Path(a.models); torch.set_grad_enabled(False)
m = C.load_models(lp, "cpu")
ch = C.load_character(a.character); src = C.crop_source(ch, Path(a.character).parent)
x = C.to_input(src); info = C.source_info(m["M"], x)
st = C.mlp_numpy(m["stitching"])
kp_s = C.transform_kp(info, info["pitch"], info["yaw"], info["roll"], info["exp"])
e = info["exp"].copy()
for k, ax, c in ch["rig"]["controls"]["jaw"]: e[k, ax] += 1.0 * c
kp_d = C.stitch(st, kp_s, C.transform_kp(info, info["pitch"] + 6, info["yaw"] - 10, info["roll"], e))
f32 = lambda z: np.asarray(z, dtype=np.float32)[None]
# PyTorch fp32 reference with the original 3-D grid_sample
feat_t = m["F"](x)
warped_ref = m["W"](feat_t, kp_driving=torch.tensor(f32(kp_d)), kp_source=torch.tensor(f32(kp_s)))["out"]
ref = m["G"](feature=warped_ref).numpy()
warped_ref = warped_ref.numpy()
feat = feat_t.numpy()
img = x.numpy()

def psnr(a_, b_):
    mse = float(np.mean((np.clip(a_, 0, 1) - np.clip(b_, 0, 1)) ** 2)); return 10 * np.log10(1.0 / max(mse, 1e-12))

stages = {
    "F_appearance": {"image": img},
    "M_motion": {"image": img},
    "W_warp": {"feature_3d": feat, "kp_source": f32(kp_s), "kp_driving": f32(kp_d)},
    "G_decode": None,
    "WG_fused": {"feature_3d": feat, "kp_source": f32(kp_s), "kp_driving": f32(kp_d)},
}
res = {"chip": subprocess.run(["sysctl", "-n", "machdep.cpu.brand_string"], capture_output=True, text=True).stdout.strip(),
       "macos": platform.mac_ver()[0], "iters": a.iters, "stages": {}}
for unit in a.units.split(","):
    cu = getattr(ct.ComputeUnit, unit)
    warped = None
    for name, inputs in stages.items():
        t0 = time.time(); mdl = ct.models.MLModel(str(md / f"{name}.mlpackage"), compute_units=cu); load_s = time.time() - t0
        if name == "G_decode": inputs = {"warped": warped_ref}  # fp32 reference warp, so G is judged alone
        for _ in range(3): o = mdl.predict(inputs)
        ts = []
        for _ in range(a.iters):
            t0 = time.perf_counter(); o = mdl.predict(inputs); ts.append((time.perf_counter() - t0) * 1000)
        r = {"median_ms": float(np.median(ts)), "p90_ms": float(np.percentile(ts, 90)), "load_s": load_s}
        if name == "W_warp": r["max_abs_vs_torch"] = float(np.abs(o["warped"] - warped_ref).max())
        if name in ("WG_fused", "G_decode"): r["psnr_vs_torch_fp32_db"] = psnr(o["image"], ref)
        res["stages"].setdefault(name, {})[unit] = r
        print(f"{unit:12s} {name:14s} {r['median_ms']:7.2f} ms (p90 {r['p90_ms']:.2f})  load {load_s:.1f}s" + (f"  W maxabs {r['max_abs_vs_torch']:.3f}" if 'max_abs_vs_torch' in r else "") + (f"  PSNR {r['psnr_vs_torch_fp32_db']:.1f} dB" if 'psnr_vs_torch_fp32_db' in r else ""), flush=True)
Path(a.out).write_text(json.dumps(res, indent=1))
