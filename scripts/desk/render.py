"""The rat's own picture for a clip: camera moves, open eyes and ears named by word, drawn by the replay renderer."""
import json
import sys
from pathlib import Path

import numpy as np

from common import Refused, private
from preview import FPS, find

sys.path.append(str(Path(__file__).resolve().parent.parent / 'live'))
import demo  # noqa: E402  the replay's own level and mouth-shape maths

# Zoom, then where his face sits in the picture. Only `desk` leaves room for a card.
# Every shot but `tight` keeps a lifted ear inside the top edge. His ears to his chin fill most of the height, so those can't go tighter.
# `tight` is the punch-in for a reveal. It cuts through both ears on purpose, so his ears can't move while it is up.
SHOTS = dict(desk=(.95, .303, .44), wide=(.98, .5, .403), medium=(.85, .5, .46), near=(.80, .5, .486), close=(.75, .5, .514),
             tight=(.54, .5, .42))
CROPS_EARS = ('tight',)
SHUT = .5       # a lid this far down reads as a blink
# How far the ears go, and the frames they take to get there and to come back. Up and flick start 2 frames early, so they land on the word.
EARS = dict(up=(1., 4, 16), flick=(.8, 2, 7), back=(.55, 9, 11))
EARLY = 2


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


def stretch(row, frames, lines, what):
    """[first_frame, last_frame], both included. It lasts to the end of the clip unless `until_line` says otherwise."""
    a = moment(row, lines)
    if 'until_line' in row:
        b = round(find(lines, row['until_line'], row.get('until_word'))[1] * FPS)
    elif 'until_word' in row:
        raise Refused('until_word needs until_line')
    else:
        b = frames - 1
    if not 0 <= a <= b < frames:
        raise Refused(f'{what} from frame {a} to {b}; it must run forward and end inside {frames} frames')
    return [a, b]


def holds(rows, frames, lines):
    """[first_frame, last_frame] for each stretch where he must keep his eyes open."""
    return [stretch(row, frames, lines, 'he would keep his eyes open') for row in rows]


def ears(moves, frames, lines):
    """Rows of [move, ear, first_frame, last_frame, frame_to_look_at], and one [left_up, right_up, back] per frame, 0 to 1."""
    rows, up, back = [], np.zeros((frames, 2)), np.zeros(frames)
    at = np.arange(frames)

    def swing(a, b, rise, fall):
        """0 to 1 over `rise` frames from a, and back to 0 over `fall` frames from b."""
        x, y = np.clip((at - a) / rise, 0, 1), np.clip((at - b) / fall, 0, 1)
        return x * x * (3 - 2 * x) * (1 - y * y * (3 - 2 * y))
    for m in moves:
        far, rise, fall = EARS[m['move']]
        ear = m.get('ear', 'both')
        if m['move'] == 'back':
            if ear != 'both':
                raise Refused('back takes both ears')
            a, b = stretch(m, frames, lines, 'his ears would stay back')
            b = max(b, a + rise)
            back = np.maximum(back, far * swing(a, b, rise, fall))
        else:
            if 'until_line' in m or 'until_word' in m:
                raise Refused(f'{m["move"]} is one quick move, so it takes no until_line or until_word')
            word = moment(m, lines)
            if not 0 <= word < frames:
                raise Refused(f'the {m["move"]} move would land on frame {word}, outside the {frames} frames')
            a, b = word - EARLY, word - EARLY + rise
            for i, side in enumerate(('left', 'right')):
                if ear in (side, 'both'):
                    up[:, i] = np.maximum(up[:, i], far * swing(a, b, rise, fall))
        rows.append([m['move'], ear, max(a, 0), min(b + fall, frames - 1), min(a + rise, frames - 1)])
    up *= 1 - back[:, None] / EARS['back'][0]       # ears that lie flat don't lift
    return rows, np.column_stack([up, back]).round(4).tolist()


def ears_in_shot(rows, moves):
    """Refuse an ear move that runs, or is still settling, while the camera is on a shot that crops his ears."""
    for shot, first, last, creep in moves:
        crops = next((s for s in (shot, creep) if s in CROPS_EARS), None)
        for move, _, a, b, _ in rows if crops else ():
            if a <= last and first <= b:
                raise Refused(f'the {move} ear move runs over frames {a} to {b}, but the camera is on {crops} for frames {first} to {last}, '
                              f'which crops his ears. Move one of them, or use close instead of {crops}')


def take(sound, frames, track, open_eyes, seed, settings, ears=None):
    if len(sound) != frames * demo.STEP:
        raise Refused('mix.wav and timing.json are different lengths; call voice_cut again')
    made = demo.take(sound, np.zeros_like(sound))
    made['settings'] = {**made['settings'], **settings}
    return dict(made, seed=seed, camera=track, no_blink=open_eyes, **({'ears': ears} if ears else {}))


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
