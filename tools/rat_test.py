"""The Apple rat test: drive the throne rat through a scripted performance with
explicit rig controls, render with the converted Core ML models, and time each
stage. Appearance features are computed once and reused for every frame.

Outputs: rat_test.mp4, frame_strip.jpg, rig.csv, timings.json.
"""
import argparse, json, time, platform, subprocess, csv
from pathlib import Path
import numpy as np, cv2, coremltools as ct
import imageio_ffmpeg
import lp_common as C
from perf import Performance, CHANNELS

ap = argparse.ArgumentParser()
ap.add_argument("--models", required=True); ap.add_argument("--out", required=True)
ap.add_argument("--character", default=str(C.ROOT / "characters/shitrat/character.json"))
ap.add_argument("--perf", default=str(C.ROOT / "performances/rat_test.perf"))
ap.add_argument("--units", default="CPU_AND_GPU")
ap.add_argument("--frames-dir", default="")
ap.add_argument("--strip", default="0.5,3.5,5.2,6.55,7.3,9.6,11.38,12.31")
a = ap.parse_args()
out = Path(a.out); out.mkdir(parents=True, exist_ok=True); md = Path(a.models)
cu = getattr(ct.ComputeUnit, a.units)
ch = C.load_character(a.character); chdir = Path(a.character).parent
rig, limits = ch["rig"]["controls"], ch["rig"]["limits"]
perf = Performance.parse(Path(a.perf).read_text())

T = {}
def tick(name, t0): T.setdefault(name, []).append((time.perf_counter() - t0) * 1000)

# ---- once per character: appearance features + source motion (cached)
img = cv2.cvtColor(cv2.imread(str(chdir / "source_256.png")), cv2.COLOR_BGR2RGB).astype(np.float32) / 255.0
x = np.transpose(img, (2, 0, 1))[None]
mF = ct.models.MLModel(str(md / "F_appearance.mlpackage"), compute_units=cu)
mM = ct.models.MLModel(str(md / "M_motion.mlpackage"), compute_units=cu)
mW = ct.models.MLModel(str(md / "W_warp.mlpackage"), compute_units=cu)
mG = ct.models.MLModel(str(md / "G_decode.mlpackage"), compute_units=cu)
mWG = ct.models.MLModel(str(md / "WG_fused.mlpackage"), compute_units=cu)
for _ in range(2): mF.predict({"image": x}); mM.predict({"image": x})
t0 = time.perf_counter(); feat = mF.predict({"image": x})["feature_3d"]; tick("F_appearance_once", t0)
t0 = time.perf_counter(); mo = mM.predict({"image": x}); tick("M_motion_once", t0)
sm = lambda v: np.exp(v - v.max()) / np.exp(v - v.max()).sum()
deg = lambda b: float((sm(b[0]) * np.arange(66)).sum() * 3 - 97.5)
info = {"pitch": deg(mo["pitch"]), "yaw": deg(mo["yaw"]), "roll": deg(mo["roll"]), "t": mo["t"][0].astype(np.float64),
        "exp": mo["exp"][0].reshape(21, 3).astype(np.float64), "scale": float(mo["scale"].reshape(-1)[0]), "kp": mo["kp"][0].reshape(21, 3).astype(np.float64)}
st = C.read_stitching(md / "stitching.bin")
kp_s = C.transform_kp(info, info["pitch"], info["yaw"], info["roll"], info["exp"])
f32 = lambda z: np.asarray(z, dtype=np.float32)[None]

def rig_to_kp(r):
    e = info["exp"].copy()
    for name, deltas in rig.items():
        v = r.get(name, 0.0)
        if v:
            for k, axn, c in deltas: e[k, axn] += v * c
    kd = C.transform_kp(info, info["pitch"] + r["head_pitch"], info["yaw"] + r["head_yaw"], info["roll"] + r["head_roll"], e)
    return C.stitch(st, kp_s, kd)

def clamp(r):
    return {c: float(np.clip(v, *limits[c])) if c in limits else v for c, v in r.items()}

n = perf.frame_count()
for _ in range(3):  # warm up per-frame models
    w = mW.predict({"feature_3d": feat, "kp_source": f32(kp_s), "kp_driving": f32(kp_s)})["warped"]; mG.predict({"warped": w})
    mWG.predict({"feature_3d": feat, "kp_source": f32(kp_s), "kp_driving": f32(kp_s)})
ff = imageio_ffmpeg.get_ffmpeg_exe()
enc = subprocess.Popen([ff, "-y", "-loglevel", "error", "-f", "rawvideo", "-pix_fmt", "rgb24", "-s", "512x512", "-r", str(perf.fps), "-i", "-",
                        "-c:v", "libx264", "-pix_fmt", "yuv420p", "-crf", "16", "-preset", "slow", "-movflags", "+faststart", str(out / "rat_test.mp4")], stdin=subprocess.PIPE)
rows, frames = [], {}
strip_t = [float(s) for s in a.strip.split(",")]
strip_f = {int(round(t * perf.fps)): t for t in strip_t}
for i in range(n):
    t = i / perf.fps
    t0 = time.perf_counter(); r = clamp(perf.eval(t)); kd = rig_to_kp(r); tick("rig_to_kp", t0)
    t0 = time.perf_counter(); w = mW.predict({"feature_3d": feat, "kp_source": f32(kp_s), "kp_driving": f32(kd)})["warped"]; tick("W_warp", t0)
    t0 = time.perf_counter(); im = mG.predict({"warped": w})["image"]; tick("G_decode", t0)
    t0 = time.perf_counter(); u8 = C.to_uint8(im); enc.stdin.write(u8.tobytes()); tick("readback+encode", t0)
    if a.frames_dir: Path(a.frames_dir).mkdir(parents=True, exist_ok=True); cv2.imwrite(str(Path(a.frames_dir) / f"{i:05d}.png"), cv2.cvtColor(u8, cv2.COLOR_RGB2BGR))
    rows.append([i, f"{t:.4f}"] + [f"{r[c]:.6f}" for c in CHANNELS])
    if i in strip_f: frames[i] = u8
enc.stdin.close(); enc.wait()
# fused path timing over the same performance (no encode)
for i in range(n):
    kd = rig_to_kp(clamp(perf.eval(i / perf.fps)))
    t0 = time.perf_counter(); mWG.predict({"feature_3d": feat, "kp_source": f32(kp_s), "kp_driving": f32(kd)}); tick("WG_fused", t0)

with open(out / "rig.csv", "w", newline="") as fh:
    wr = csv.writer(fh); wr.writerow(["frame", "t"] + CHANNELS); wr.writerows(rows)
labels = {0.5: "eye contact", 3.5: "thinking (look away)", 5.2: "back to lens", 6.55: "bruxing + boggle", 7.3: "bruxing + ears fwd",
          9.6: "ears back, squint", 11.38: "talking (jaw open)", 12.31: "blink at phrase"}
tiles = []
src = cv2.resize(cv2.cvtColor((img * 255).astype(np.uint8), cv2.COLOR_RGB2BGR), (320, 320))
cv2.putText(src, "reference crop", (8, 24), 0, 0.7, (255, 255, 255), 2); tiles.append(src)
for i in sorted(frames):
    tt = cv2.resize(cv2.cvtColor(frames[i], cv2.COLOR_RGB2BGR), (320, 320))
    cv2.putText(tt, f"{strip_f[i]:.2f}s {labels.get(strip_f[i], '')}", (8, 24), 0, 0.6, (255, 255, 255), 2); tiles.append(tt)
cv2.imwrite(str(out / "frame_strip.jpg"), np.vstack([np.hstack(tiles[0:3]), np.hstack(tiles[3:6]), np.hstack(tiles[6:9])]), [cv2.IMWRITE_JPEG_QUALITY, 90])
summ = {k: {"median_ms": float(np.median(v)), "p90_ms": float(np.percentile(v, 90)), "n": len(v)} for k, v in T.items()}
res = {"chip": subprocess.run(["sysctl", "-n", "machdep.cpu.brand_string"], capture_output=True, text=True).stdout.strip(),
       "macos": platform.mac_ver()[0], "compute_units": a.units, "frames": n, "fps": perf.fps, "stages": summ,
       "source_pose_deg": [info["pitch"], info["yaw"], info["roll"]]}
(out / "timings.json").write_text(json.dumps(res, indent=1))
for k, v in summ.items(): print(f"{k:18s} {v['median_ms']:8.2f} ms  p90 {v['p90_ms']:.2f}")
