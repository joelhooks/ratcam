"""The rat's voice: takes of each approved line, then one pick per line laid on the clip's clock.

A voice take is never stretched or cut inside. It is trimmed to its sound, levelled and given silence.
"""
import base64
import io
import json
import math
import re
import subprocess
import wave

import numpy as np

from common import Refused, one_line

RATE, FPS = 48000, 30
STEP = RATE // FPS
SOUND, LEAD, TRAIL = .01, RATE // 50, RATE * 3 // 40      # what counts as sound, and what is kept around it
RMS, PEAK = .125, .85


class Voice:
    """A private command that owns the voice, the model and the credentials.

    It reads {"text": "..."} on stdin and prints {"audio": base64, "characters": [...], "starts": [...], "ends": [...]},
    with seconds from the start of the audio, in any format ffmpeg reads."""

    def __init__(self, command):
        self.command = command

    def speak(self, text):
        done = subprocess.run([self.command], input=json.dumps({'text': text}), capture_output=True, text=True, timeout=120)
        if done.returncode:
            raise RuntimeError(f'the voice command exited {done.returncode}: {done.stderr.strip()[-300:]}')
        return json.loads(done.stdout)


def respell(text, swaps):
    """What the voice is given, and which stretch of it stands for which stretch of the approved line."""
    spots = []
    for swap in swaps:
        word, spoken = one_line('word', swap.get('word'), 100), one_line('as', swap.get('as'), 200)
        hits = [m.start() for m in re.finditer(r'(?<!\w)' + re.escape(word) + r'(?!\w)', text)]
        if len(hits) != 1:
            raise Refused(f'"{word}" is in "{text}" {len(hits)} times; respell a word or phrase that appears once, exactly as written')
        spots.append((hits[0], hits[0] + len(word), spoken))
    said, spans, at = '', [], 0
    for a, b, spoken in sorted(spots):
        if a < at:
            raise Refused(f'two respellings overlap in "{text}"')
        said += text[at:a]
        spans.append((a, b, len(said), len(said) + len(spoken)))
        said, at = said + spoken, b
    return said + text[at:], spans


def timed(text, said, spans, reply):
    """Seconds for every character of the approved line, from the times of what was said."""
    try:
        audio = base64.b64decode(reply['audio'], validate=True)
        starts, ends = [[float(x) for x in reply[k]] for k in ('starts', 'ends')]
        heard = ''.join(reply['characters'])
        good = audio and len(starts) == len(ends) == len(reply['characters']) and all(map(math.isfinite, starts + ends))
    except (KeyError, TypeError, ValueError):
        good = False
    if not good:
        raise RuntimeError('the voice command gave no usable audio and character times')
    if heard != said:
        i = next((i for i, (a, b) in enumerate(zip(heard, said)) if a != b), min(len(heard), len(said)))
        word = re.search(r'\S*$', said[:i])[0] + re.match(r'\S*', said[i:])[0]
        raise RuntimeError(f'the voice timed other text than it was given, from "{word}" on')
    a_out, b_out, seen = [], [], 0
    for a, b, s, e in [*spans, (len(text), len(text), len(said), len(said))]:
        a_out += starts[seen:s]
        b_out += ends[seen:s]
        if b > a:           # a respelled word: its time, shared evenly by the letters it stands for
            edge = np.linspace(starts[s], max(starts[s], ends[e - 1]), b - a + 1).tolist()
            a_out += edge[:-1]
            b_out += edge[1:]
        seen = e
    return audio, [round(x, 4) for x in a_out], [round(x, 4) for x in b_out]


def pcm(path):
    done = subprocess.run(['ffmpeg', '-nostdin', '-v', 'error', '-i', str(path), '-ar', str(RATE), '-ac', '1', '-f', 's16le', '-'],
                          capture_output=True, timeout=120)
    x = np.frombuffer(done.stdout, '<i2').astype(float) / 32768
    if done.returncode or not (np.abs(x) > SOUND).any():
        raise Refused(f'{path.name} has no sound in it that ffmpeg can read; take that line again')
    return x


def edges(x):
    loud = np.flatnonzero(np.abs(x) > SOUND)
    return loud[0], loud[-1]


def lay(picks, tail):
    """One track from [(samples, approved text, starts, ends, gap before)], and the timings on its clock."""
    placed, lines, at = [], [], 0.
    for x, text, starts, ends, gap in picks:
        first, last = edges(x)
        a, b = max(0, first - LEAD), min(len(x), last + TRAIL)
        y = x[a:b] * (RMS / np.sqrt(np.mean(x[a:b] ** 2)))
        y *= min(1., PEAK / np.abs(y).max())
        fade = min(len(y), RATE // 100), min(len(y), RATE * 3 // 100)
        y[:fade[0]] *= np.linspace(0, 1, fade[0])
        y[-fade[1]:] *= np.linspace(1, 0, fade[1])
        start = round((at + gap) * 1000) / 1000
        # The voice times silence as part of the first and last letters. Hold every time inside the sound.
        low, high = start + (first - a) / RATE, start + (last - a) / RATE
        on = [[round(min(high, max(low, start + t - a / RATE)), 3) for t in times] for times in (starts, ends)]
        lines.append(dict(text=text, starts=on[0], ends=on[1]))
        placed.append((round(start * RATE), y))
        at = high
    frames = math.ceil(round((at + tail) * RATE, 3) / STEP)
    track = np.zeros(frames * STEP)
    for start, y in placed:
        y = y[:len(track) - start]
        track[start:start + len(y)] += y
    return track, dict(frames=frames, lines=lines)


def wav(track):
    out = io.BytesIO()
    with wave.open(out, 'wb') as f:
        f.setparams((1, 2, RATE, 0, 'NONE', 'none'))
        f.writeframes(np.rint(np.clip(track, -1, 1) * 32767).astype('<i2').tobytes())
    return out.getvalue()


def samples(path):
    with wave.open(str(path), 'rb') as f:
        if (f.getnchannels(), f.getsampwidth(), f.getframerate()) != (1, 2, RATE):
            raise Refused(f'{path.name} must be 16-bit mono at {RATE} Hz; call voice_cut again')
        return np.frombuffer(f.readframes(f.getnframes()), '<i2').astype(float) / 32768
