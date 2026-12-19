"""Rat test on Ampixa talkinghead's distilled Core ML renderer (Apache-2.0).

Same performance, same rig controls and the same hand-placed crop as
tools/rat_test.py, but with Ampixa's human-trained appearance/motion
extractors, stitching net and its channel-pruned warp + decoder. Also asks
MediaPipe (Ampixa's face detector) whether it sees a face in the rat.

Needs an Ampixa checkout (--ampixa) and its weights (AMPIXA_TH_CACHE or HF).
"""
import argparse, json, sys, time, subprocess, platform
from pathlib import Path
import numpy as np, cv2, torch, coremltools as ct
import imageio_ffmpeg
import lp_common as C
from perf import Performance, CHANNELS

ap = argparse.ArgumentParser()
ap.add_argument("--ampixa", required=True); ap.add_argument("--out", required=True)
ap.add_argument("--character", default=str(C.ROOT / "characters/shitrat/character.json"))
ap.add_argument("--perf", default=str(C.ROOT / "performances/rat_test.perf"))
ap.add_argument("--decoder-units", default="auto")
ap.add_argument("--mediapipe", action="store_true", help="also test MediaPipe face detection on the rat")
a = ap.parse_args()
sys.path.insert(0, a.ampixa)
from ampixa_talkinghead import weights  # noqa: E402
from ampixa_talkinghead.nets.appearance_feature_extractor import AppearanceFeatureExtractor  # noqa: E402
from ampixa_talkinghead.nets.motion_extractor import MotionExtractor  # noqa: E402
from ampixa_talkinghead import renderers  # noqa: E402

out = Path(a.out); out.mkdir(parents=True, exist_ok=True)
ch = C.load_character(a.character); chdir = Path(a.character).parent
rig, limits = ch["rig"]["controls"], ch["rig"]["limits"]
perf = Performance.parse(Path(a.perf).read_text())
res = {"chip": subprocess.run(["sysctl", "-n", "machdep.cpu.brand_string"], capture_output=True, text=True).stdout.strip(), "macos": platform.mac_ver()[0]}

if a.mediapipe:
    from ampixa_talkinghead.detector import FaceLandmarks
    fl = FaceLandmarks()
    full = cv2.cvtColor(cv2.imread(str(chdir / ch["reference"])), cv2.COLOR_BGR2RGB) if (chdir / ch["reference"]).exists() else None
    crop = C.crop_source(ch, chdir) if full is not None else None
    s256 = cv2.cvtColor(cv2.imread(str(chdir / "source_256.png")), cv2.COLOR_BGR2RGB)
    det = {}
    for name, im in [("reference_full", full), ("hand_crop", crop), ("source_256", s256)]:
        if im is None: continue
        lm = fl.crop_landmarks(im); det[name] = None if lm is None else "face found"
    fl.close(); res["mediapipe"] = det; print("MediaPipe:", det)

T = {}
def tick(k, t0): T.setdefault(k, []).append((time.perf_counter() - t0) * 1000)
img = cv2.cvtColor(cv2.imread(str(chdir / "source_256.png")), cv2.COLOR_BGR2RGB).astype(np.float32) / 255.0
x = torch.from_numpy(img.transpose(2, 0, 1)[None].copy())
me = MotionExtractor(); renderers.load_state_into(me, weights.path("common/motion_extractor.pth")); me.eval()
ae = AppearanceFeatureExtractor(); renderers.load_state_into(ae, weights.path("common/appearance_extractor.pth")); ae.eval()
with torch.no_grad():
    with torch.autocast("cpu", dtype=torch.float16):
        pred = me(x)
    f_s = ae(x).float().numpy()
kp = {k: v.float().numpy() for k, v in zip(("pitch", "yaw", "roll", "t", "exp", "scale", "kp"), pred)}
sm = lambda v: np.exp(v - v.max()) / np.exp(v - v.max()).sum()
deg = lambda b: float((sm(b.reshape(-1)) * np.arange(66)).sum() * 3 - 97.5) if b.size == 66 else float(b.reshape(-1)[0])
info = {"pitch": deg(kp["pitch"]), "yaw": deg(kp["yaw"]), "roll": deg(kp["roll"]), "t": kp["t"].reshape(-1).astype(np.float64),
        "exp": kp["exp"].reshape(21, 3).astype(np.float64), "scale": float(kp["scale"].reshape(-1)[0]), "kp": kp["kp"].reshape(21, 3).astype(np.float64)}
res["source_pose_deg"] = [info["pitch"], info["yaw"], info["roll"]]
sd = torch.load(weights.path("common/stitch_network.pth"), map_location="cpu", weights_only=True)["retarget_shoulder"]
sd = {k.replace("module.", ""): v.float().numpy().astype(np.float64) for k, v in sd.items()}
idx = sorted({int(k.split(".")[1]) for k in sd if k.startswith("mlp.")})
st = [(sd[f"mlp.{i}.weight"], sd[f"mlp.{i}.bias"]) for i in idx]
kp_s = C.transform_kp(info, info["pitch"], info["yaw"], info["roll"], info["exp"])

def rig_to_kp(r):
    e = info["exp"].copy()
    for name, deltas in rig.items():
        v = r.get(name, 0.0)
        for k, axn, c in deltas: e[k, axn] += v * c
    return C.stitch(st, kp_s, C.transform_kp(info, info["pitch"] + r["head_pitch"], info["yaw"] + r["head_yaw"], info["roll"] + r["head_roll"], e))
clamp = lambda r: {c: float(np.clip(v, *limits[c])) if c in limits else v for c, v in r.items()}

warp = ct.models.MLModel(str(weights.path("coreml/warp.mlpackage")), compute_units=ct.ComputeUnit.ALL)
ref = np.load(weights.path("coreml/decoder_ref.npz")); xr = np.random.default_rng(int(ref["seed"])).standard_normal((1, 256, 64, 64)).astype(np.float32)
units_try = ["CPU_AND_NE", "ALL", "CPU_AND_GPU"] if a.decoder_units == "auto" else [a.decoder_units]
dec_checks = {}
for u in units_try:
    d = ct.models.MLModel(str(weights.path("coreml/decoder.mlpackage")), compute_units=getattr(ct.ComputeUnit, u))
    got = next(iter(d.predict({"feat": xr}).values()))
    p = 10 * np.log10(1.0 / max(float(np.mean((got - ref["img"]) ** 2)), 1e-12)); dec_checks[u] = p
    if p >= 40: dec, dec_units = d, u; break
res["decoder_check_db"] = dec_checks; res["decoder_units"] = dec_units; print("decoder", dec_units, dec_checks)
f32 = lambda z: np.asarray(z, dtype=np.float32)[None]
fs16 = f_s.astype(np.float16)
wout = list(warp.get_spec().description.output)[0].name; dout = list(dec.get_spec().description.output)[0].name
for _ in range(3): dec.predict({"feat": warp.predict({"f_s": fs16, "kp_s": f32(kp_s), "kp_d": f32(kp_s)})[wout]})
ff = imageio_ffmpeg.get_ffmpeg_exe()
enc = subprocess.Popen([ff, "-y", "-loglevel", "error", "-f", "rawvideo", "-pix_fmt", "rgb24", "-s", "512x512", "-r", str(perf.fps), "-i", "-",
                        "-c:v", "libx264", "-pix_fmt", "yuv420p", "-crf", "16", "-movflags", "+faststart", str(out / "rat_test_ampixa.mp4")], stdin=subprocess.PIPE)
strip = {int(round(t * perf.fps)): t for t in (0.5, 3.5, 6.55, 9.6, 11.38, 12.31)}; tiles = []
feats = []
for i in range(perf.frame_count()):
    kd = rig_to_kp(clamp(perf.eval(i / perf.fps)))
    t0 = time.perf_counter(); w = warp.predict({"f_s": fs16, "kp_s": f32(kp_s), "kp_d": f32(kd)})[wout]; tick("warp", t0)
    t0 = time.perf_counter(); im = dec.predict({"feat": w})[dout]; tick("decoder", t0)
    u8 = C.to_uint8(im); enc.stdin.write(u8.tobytes())
    if i % 4 == 0 and len(feats) < 64: feats.append({"feat": w})
    if i in strip:
        t = cv2.resize(cv2.cvtColor(u8, cv2.COLOR_RGB2BGR), (320, 320)); cv2.putText(t, f"ampixa {strip[i]:.2f}s", (8, 24), 0, 0.6, (255, 255, 255), 2); tiles.append(t)
enc.stdin.close(); enc.wait()
# Ampixa's own loop decodes in batches of 4: measure that throughput too
for _ in range(2): dec.predict(feats[:4])
bt = []
for j in range(0, 60, 4):
    t0 = time.perf_counter(); dec.predict(feats[j % 60:j % 60 + 4]); bt.append((time.perf_counter() - t0) * 1000 / 4)
T["decoder_batch4_per_frame"] = bt
cv2.imwrite(str(out / "frame_strip_ampixa.jpg"), np.vstack([np.hstack(tiles[0:3]), np.hstack(tiles[3:6])]), [cv2.IMWRITE_JPEG_QUALITY, 90])
res["stages"] = {k: {"median_ms": float(np.median(v)), "p90_ms": float(np.percentile(v, 90)), "n": len(v)} for k, v in T.items()}
(out / "timings_ampixa.json").write_text(json.dumps(res, indent=1))
for k, v in res["stages"].items(): print(f"{k:26s} {v['median_ms']:7.2f} ms  p90 {v['p90_ms']:.2f}")
