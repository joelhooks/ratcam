"""The rat's own picture for a clip: camera moves and open eyes named by word, drawn by the replay renderer."""
import json
import sys
from pathlib import Path

import numpy as np

from common import Refused, private
from preview import FPS, find

sys.path.append(str(Path(__file__).resolve().parent.parent / 'live'))
import demo  # noqa: E402  the replay's own level and mouth-shape maths

# Zoom, then where his face sits in the picture. Only `desk` leaves room for a card.
SHOTS = dict(desk=(.80, .31, .42), wide=(.84, .5, .455), medium=(.70, .5, .44), near=(.63, .5, .435), close=(.52, .5, .41))
SHUT = .5       # a lid this far down reads as a blink


class Renderer:
    """A private command that runs the replay: COMMAND TAKE.json NEW_FOLDER WIDTHxHEIGHT.

    It leaves frames.mjpg and trace.jsonl in the folder, and prints the device it really drew on as `device: NAME`.
    A software fallback looks different, so anything but `device` is refused."""

    def __init__(self, command, device):
        self.command, self.device = command, device

    def draw(self, take, out, size, log, timeout):
        private('render', [self.command, str(take), str(out), 'x'.join(map(str, size))], log, timeout)
        drew = {line[7:].strip() for line in log.read_text(errors='replace').splitlines() if line.startswith('device:')}
        if drew != {self.device}:
            raise RuntimeError(f'the render command {"drew on another device" if drew else "did not say which device it drew on"}, '
                               f'so the shot was not kept. It must be {self.device}; see {log.name}')
        return self.device


def moment(row, lines):
    """The frame a move or a hold starts on."""
    if row['line'] == 0:
        if any(k in row for k in ('word', 'after', 'extra_seconds')):
            raise Refused('line 0 is the first frame, so it takes no word, after or extra_seconds')
        return 0
    span = find(lines, row['line'], row.get('word'))
    return round((span[bool(row.get('after'))] + row.get('extra_seconds', 0)) * FPS)


def camera(moves, frames, lines):
    """Rows of [shot, first_frame, last_frame, creeps_to], and one [zoom, x, y] per frame."""
    firsts = [moment(m, lines) for m in moves]
    if firsts[0] != 0:
        raise Refused('the first move must be at line 0, the first frame')
    rows, track = [], []
    for m, a, b in zip(moves, firsts, [*firsts[1:], frames]):
        if not a < b <= frames:
            raise Refused(f'the {m["shot"]} move would start on frame {a}, but it must start before frame {b}, '
                          'where the next move or the end of the clip is')
        here, to = SHOTS[m['shot']], SHOTS[m.get('creep_to', m['shot'])]
        for i in range(b - a):
            k = i / (b - a)
            k = k * k * (3 - 2 * k)
            track.append([round(p + (q - p) * k, 5) for p, q in zip(here, to)])
        rows.append([m['shot'], a, b - 1, m.get('creep_to')])
    return rows, track


def holds(rows, frames, lines):
    """[first_frame, last_frame] for each stretch where he must keep his eyes open."""
    out = []
    for row in rows:
        a = moment(row, lines)
        if 'until_line' in row:
            b = round(find(lines, row['until_line'], row.get('until_word'))[1] * FPS)
        elif 'until_word' in row:
            raise Refused('until_word needs until_line')
        else:
            b = frames - 1
        if not 0 <= a <= b < frames:
            raise Refused(f'he would keep his eyes open from frame {a} to {b}; it must run forward and end inside {frames} frames')
        out.append([a, b])
    return out


def take(sound, frames, track, open_eyes, seed, settings):
    if len(sound) != frames * demo.STEP:
        raise Refused('mix.wav and timing.json are different lengths; call voice_cut again')
    made = demo.take(sound, np.zeros_like(sound))
    made['settings'] = {**made['settings'], **settings}
    return dict(made, seed=seed, camera=track, no_blink=open_eyes)


def blinks(trace, frames, open_eyes):
    """Blinks as [first_frame, last_frame] from what was drawn, and any frames shut inside a hold."""
    rows = [json.loads(line) for line in trace.read_text().splitlines()]
    if [r.get('frame') for r in rows] != list(range(frames)) or not all(isinstance(r.get('lids'), (int, float)) for r in rows):
        raise RuntimeError(f'the renderer did not report his lids for all {frames} frames; it may be too old for this tool')
    shut = [i for i, r in enumerate(rows) if r['lids'] > SHUT]
    runs = []
    for i in shut:
        if runs and runs[-1][1] == i - 1:
            runs[-1][1] = i
        else:
            runs.append([i, i])
    return runs, [i for i in shut if any(a <= i <= b for a, b in open_eyes)]
