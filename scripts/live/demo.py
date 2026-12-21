"""Build a short two-speaker webcam demo offline, without a live socket or OBS."""
# /// script
# requires-python = ">=3.10"
# dependencies = ["numpy>=1.24"]
# ///
import argparse
import json
import os
from pathlib import Path
import subprocess
import wave

import numpy as np

RATE = 48000
STEP = RATE // 30
LIMIT = 899 * STEP
SETTINGS = dict(acting=True, quiet_holds=True, refocus=True, listening_blink=True,
                voice_src="play", articulate=True, weight_shift=True, gap_blink=True,
                ear_overlap=False, gaze_breaks=True, sound_shapes=True, close_frame=True,
                muzzle_follow=True, ease_nose=True, paw_weight=True, paw_cushion=True,
                fibre_light=True, soft_mouth=True, photo_camera=True, room_light=True)


def db(x):
    return round(float(10 * np.log10(max(1e-12, np.mean(x * x)))), 1)


def bands(x):
    power = np.abs(np.fft.rfft(x * np.hanning(len(x)))) ** 2
    edges = np.searchsorted(np.fft.rfftfreq(len(x), 1 / RATE), [80, 390, 950, 1450, 3200, 7600])
    energy = np.array([power[a:b].sum() for a, b in zip(edges, edges[1:])])
    n = len(x) // 3
    rise = 10 * np.log10((np.mean(x[-n:]**2) + 1e-10) / (np.mean(x[:n]**2) + 1e-10))
    return [*np.round(energy / max(1e-6, energy.sum()), 5).tolist(), round(float(rise), 1)]


def take(rat, caller):
    # Each row sees only PCM strictly before the frame. Hold the caller's
    # most recent 20 Hz meter value between updates, even during overlap.
    levels, spectrum = [], []
    for t in range(0, len(rat), STEP):
        tick = t // 2400 * 2400
        x = rat[t - 1440:t] if t else np.zeros(1440)
        levels.append([db(x), db(caller[tick - 2400:tick]) if tick else -120.])
        spectrum.append(bands(x))
    return dict(seed=19, warm_frames=300, settings=SETTINGS, levels=levels, bands=spectrum)


def mix(script):
    cues = json.loads(script.read_text())
    lines = cues["lines"]
    stems = {name: np.zeros(LIMIT) for name in ("rat", "caller")}
    end = 0
    for line in lines:
        speaker, ms = line["speaker"], line["start_ms"]
        if speaker not in stems or type(ms) is not int or not 0 <= ms < 30000:
            raise ValueError("expected rat or caller and a nonnegative integer start_ms under 30000")
        path = script.parent / line["wav"]
        if not path.is_file():
            raise FileNotFoundError(path)
        raw = subprocess.check_output([
            "ffmpeg", "-nostdin", "-v", "error", "-xerror", "-f", "wav", "-i", str(path.resolve()),
            "-t", "30", "-ac", "1", "-ar", str(RATE), "-f", "s16le", "-"])
        x = np.frombuffer(raw, "<i2").astype(float) / 32768.
        start = ms * 48
        if not x.size or start + len(x) > LIMIT:
            raise ValueError(f"empty audio or timeline over 899 frames: {path}")
        stems[speaker][start:start + len(x)] += x
        end = max(end, start + len(x))
    for speaker, gain_db in cues.get("gain_db", {}).items():
        if speaker not in stems or type(gain_db) not in (int, float) or not -60 <= gain_db <= 24:
            raise ValueError("gain_db must map rat or caller to a gain between -60 and +24 dB")
        stems[speaker] *= 10 ** (gain_db / 20)
    if not stems["rat"].any():
        raise ValueError("demo needs audible rat speech")
    # Leave a short settling beat where possible. Use one attenuation for
    # both stems and the mix so the mouth follows the actual speech level.
    if "end_ms" in cues:
        stop = cues["end_ms"]
        if type(stop) is not int or not end <= stop * 48 <= LIMIT:
            raise ValueError("end_ms must include all lines and fit in 899 frames")
        length = ((stop * 48 + STEP - 1) // STEP) * STEP
    else:
        length = min(LIMIT, ((end + STEP - 1) // STEP + 9) * STEP)
    peak = max(np.abs(x).max() for x in [*stems.values(), sum(stems.values())])
    gain = min(1., 0.88 / peak)
    return tuple(stems[k][:length] * gain for k in ("rat", "caller"))


def prepare(script, out):
    rat, caller = mix(script)
    data = take(rat, caller)
    out.mkdir(mode=0o700, parents=True, exist_ok=False)
    (out / "take.json").write_text(json.dumps(data, allow_nan=False))
    with wave.open(str(out / "mix.wav"), "wb") as audio:
        audio.setparams((1, 2, RATE, 0, "NONE", "none"))
        audio.writeframes(np.rint((rat + caller) * 32768.).astype("<i2").tobytes())
    return len(data["levels"])


def finish(out):
    frames = len(json.loads((out / "take.json").read_text())["levels"])
    video = out / "replay" / "frames.mjpg"
    result = out / "demo.mp4"
    subprocess.run([
        "ffmpeg", "-nostdin", "-v", "error", "-xerror", "-n", "-f", "mjpeg", "-framerate", "30",
        "-i", str(video), "-i", str(out / "mix.wav"), "-map", "0:v", "-map", "1:a",
        "-vf", "scale=in_range=full:out_range=tv,format=yuv420p", "-c:v", "libx264",
        "-threads", "4", "-crf", "16", "-g", "60", "-c:a", "aac", "-b:a", "160k",
        "-movflags", "+faststart", str(result)], check=True)
    info = json.loads(subprocess.check_output([
        "ffprobe", "-v", "error", "-show_streams", "-show_format", "-of", "json", str(result)]))
    v, a = info["streams"]
    if not ((v["codec_name"], v["width"], v["height"], v["avg_frame_rate"], int(v["nb_frames"]))
            == ("h264", 1280, 720, "30/1", frames) and a["codec_name"] == "aac"
            and abs(float(a["duration"]) - frames / 30) < .002 and float(info["format"]["duration"]) < 30):
        raise ValueError("unexpected mux duration, frame count or stream format")
    print(result)


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("out", type=Path, help="new work directory, or prepared directory for --finish")
    mode = cli.add_mutually_exclusive_group(required=True)
    mode.add_argument("--script", type=Path, help="JSON cue sheet")
    mode.add_argument("--finish", action="store_true", help="mux an existing replay/frames.mjpg")
    cli.add_argument("--bundle", type=Path, help="private replay bundle; omit to prepare only")
    args = cli.parse_args()
    if args.finish:
        finish(args.out)
        return
    count = prepare(args.script, args.out)
    print(f"prepared {count} frames at 30 fps")
    if args.bundle:
        subprocess.run([str(args.bundle.resolve() / "bin/ratcam"), "live", "--data-dir",
                        str(args.bundle.resolve() / "data"), "--replay", str(args.out / "take.json"),
                        "--out", str(args.out / "replay"), "--size", "1280x720", "--fps", "30"],
                       env=dict(os.environ, RATCAM_GLB="shitrat3d"), check=True)
        finish(args.out)


if __name__ == "__main__":
    main()
