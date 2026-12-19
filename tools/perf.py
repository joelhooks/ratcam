"""Reference evaluator for ratcam performance files (explicit mode).

Mirrors crates/ratcam-core/src/perf.rs exactly; the Rust test suite and
tools/rat_test.py both evaluate performances/rat_test.perf, and the rig CSVs
are compared to guard against drift.
"""
import math
from dataclasses import dataclass, field

CHANNELS = ["head_pitch", "head_yaw", "head_roll", "gaze_x", "gaze_y", "blink", "jaw", "ears", "smile", "nose"]


def smoothstep(x):
    x = min(max(x, 0.0), 1.0)
    return x * x * (3 - 2 * x)


def blink_shape(p):
    """0 -> 1 -> 0 over p in [0,1): fast close (40%), slower open (60%)."""
    if p < 0 or p >= 1:
        return 0.0
    return smoothstep(p / 0.4) if p < 0.4 else 1.0 - smoothstep((p - 0.4) / 0.6)


@dataclass
class Performance:
    fps: float = 30.0
    duration: float = 10.0
    keys: dict = field(default_factory=dict)  # ch -> [(t, v, interp)]
    chatters: list = field(default_factory=list)  # (t0, t1, ch, hz, amp)
    blinks: list = field(default_factory=list)  # (t, dur)
    cues: list = field(default_factory=list)  # (t, verb, args)

    @staticmethod
    def parse(text):
        p = Performance()
        for ln, raw in enumerate(text.splitlines(), 1):
            line = raw.split("#", 1)[0].strip()
            if not line:
                continue
            w = line.split()
            if w[0] == "fps": p.fps = float(w[1])
            elif w[0] == "duration": p.duration = float(w[1])
            elif w[0] == "key":
                if w[2] not in CHANNELS: raise ValueError(f"line {ln}: unknown channel {w[2]}")
                p.keys.setdefault(w[2], []).append((float(w[1]), float(w[3]), w[4] if len(w) > 4 else "smooth"))
            elif w[0] == "chatter":
                if w[3] not in CHANNELS: raise ValueError(f"line {ln}: unknown channel {w[3]}")
                p.chatters.append((float(w[1]), float(w[2]), w[3], float(w[4]), float(w[5])))
            elif w[0] == "blink": p.blinks.append((float(w[1]), float(w[2]) if len(w) > 2 else 0.16))
            elif w[0] == "cue": p.cues.append((float(w[1]), w[2], w[3:]))
            else: raise ValueError(f"line {ln}: unknown directive {w[0]}")
        for ks in p.keys.values():
            ks.sort(key=lambda k: k[0])  # stable: equal times keep file order
        return p

    def frame_count(self):
        return int(round(self.duration * self.fps))

    def eval(self, t):
        out = {c: 0.0 for c in CHANNELS}
        for ch, ks in self.keys.items():
            if t <= ks[0][0]: v = ks[0][1]
            elif t >= ks[-1][0]: v = ks[-1][1]
            else:
                i = max(j for j in range(len(ks)) if ks[j][0] <= t)
                (t0, v0, _), (t1, v1, mode) = ks[i], ks[i + 1]
                x = 0.0 if t1 <= t0 else (t - t0) / (t1 - t0)
                x = 0.0 if mode == "step" else (x if mode == "linear" else smoothstep(x))
                v = v0 + (v1 - v0) * x
            out[ch] = v
        for t0, t1, ch, hz, amp in self.chatters:
            if t0 <= t < t1:
                out[ch] += amp * (0.5 - 0.5 * math.cos(2 * math.pi * hz * (t - t0)))
        for tb, dur in self.blinks:
            out["blink"] += blink_shape((t - tb) / dur)
        return out
