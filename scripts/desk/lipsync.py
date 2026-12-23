# /// script
# requires-python = ">=3.11"
# dependencies = ["numpy>=1.24", "pillow>=10.1"]
# ///
"""Does the mouth keep time with the voice? Measured from the finished film, with no network unless --judge is given. See README.md.

uv run scripts/desk/lipsync.py FILM [--timing timing.json] [--driver driver.jsonl] [--out FOLDER]
                               [--judge --judge-url URL --judge-key-command COMMAND]

Every offset is in milliseconds, and positive means the sound is early (audio leads), as in ITU-R BT.1359.
"""
import argparse
import json
import os
import re
import subprocess
from pathlib import Path

os.environ.setdefault('OPENBLAS_NUM_THREADS', '4')       # before numpy loads: it would take every core, and barely be faster
import numpy as np  # noqa: E402

import hear  # noqa: E402
from common import Refused, read, sha256, write  # noqa: E402

RATE, HOP = 16000, 5            # samples a second for listening, and milliseconds between steps of every track
WIDE, BLOCK = 640, 8            # the picture is measured this wide, in blocks this big
PATCHES = 3, 5, 9                # sizes of mouth to look for, in blocks
DARKS = 35, 50, 70              # brightness, of 255, under which a pixel could be the inside of a mouth
SEARCH, NEAR = 1000, 300        # how far out, in ms, the film may be, and how far from that one section may be
ENOUGH = 3600                   # frames of one shot to look for the mouth in
SPEECH, OPEN = .3, .3           # how loud counts as speech, and how open counts as open, each from 0 to 1
LEAST_SPEECH, LEAST_FIT = .5, .4        # a section needs this many seconds of speech, and this good a match, to be measured
FAR_FIT, BETTER = .6, .15       # a section found further out than NEAR needs this good a match, and one this much better than any near it
HUSH, PAUSE = .1, .125          # this quiet for this many seconds is a gap between two phrases
PIECE, PIECE_SEARCH = 1.3, 500  # seconds in a piece of a longer run of speech, and how far to look for it: further out, rhythm alone can match
LONG_OPEN = .3                  # seconds a mouth may hang open in silence
STIR, STIR_EDGE = .2, .1        # seconds a mouth may open in any second of silence, leaving out this much next to speech
LIPS_SHUT = .5                  # viseme_m + viseme_b in the driver when the lips meet
SHAPES = {'viseme_aa': 1., 'viseme_oh': .8, 'viseme_ee': .6}
LIMITS = dict(offset_ms=45., section_lead_ms=45., section_lag_ms=125., phrase_slip_ms=100.)      # people notice early sound far sooner than late, as BT.1359 found


def run(*command, timeout=900):
    try:
        done = subprocess.run(command, capture_output=True, timeout=timeout, stdin=subprocess.DEVNULL)
    except FileNotFoundError:
        raise RuntimeError(f'{command[0]} is not installed') from None
    except subprocess.TimeoutExpired:
        raise RuntimeError(f'{command[0]} took over {timeout} s and was stopped') from None
    if done.returncode:
        raise Refused(f'{command[0]} could not read the film: {done.stderr.decode(errors="replace").strip()[-300:]}')
    return done.stdout


# ---------- what is in the film ----------

def probe(film):
    info = json.loads(run('ffprobe', '-v', 'error', '-show_streams', '-of', 'json', str(film)))['streams']
    video = next((s for s in info if s['codec_type'] == 'video'), None)
    if video is None or not any(s['codec_type'] == 'audio' for s in info):
        raise Refused(f'{film.name} needs both a picture and sound')
    a, b = map(int, video['avg_frame_rate'].split('/'))
    if not a or not b or a / b > 120:
        raise Refused(f'{film.name} has no usable frame rate')
    # ffmpeg turns a film shot on its side the right way up as it reads it, so the size has to turn too.
    turned = any(round(float(d.get('rotation', 0))) % 180 for d in video.get('side_data_list', []))
    return a / b, *(video[k] for k in (('height', 'width') if turned else ('width', 'height')))


def heard(delay_ms):
    """The ffmpeg filter that puts the sound on the film's clock. A stream that starts late is padded, so a shift made when
    muxing is seen. `delay_ms` is added on top, for a sound that reaches people later than the file says."""
    late = f',adelay={delay_ms:g}:all=1' if delay_ms > 0 else f',atrim=start={-delay_ms / 1000},asetpts=PTS-STARTPTS' if delay_ms < 0 else ''
    return 'aresample=async=1:first_pts=0' + late


def listen(film, delay_ms=0):
    raw = run('ffmpeg', '-nostdin', '-v', 'error', '-i', str(film), '-map', '0:a:0', '-af', heard(delay_ms),
              '-ac', '1', '-ar', str(RATE), '-f', 's16le', '-')
    x = np.frombuffer(raw, '<i2') / 32768
    if len(x) < RATE or not np.abs(x).max() > .003:
        raise Refused(f'{film.name} has under a second of sound, or only silence')
    return x


def loudness(x):
    """0 to 1 every HOP ms, over the band speech is in. 35 dB under the loud parts is 0."""
    power, f = np.fft.rfft(x), np.fft.rfftfreq(len(x), 1 / RATE)
    power[(f < 200) | (f > 4000)] = 0
    win = np.hanning(RATE // 50)
    smooth = np.convolve(np.fft.irfft(power, len(x)) ** 2, win / win.sum(), 'same')[::RATE * HOP // 1000]
    level = 10 * np.log10(smooth + 1e-9)
    return np.clip((level - np.percentile(level, 95) + 35) / 35, 0, 1)


def look(film, fps, width, height):
    """For every frame and block: how many pixels are darker than each of DARKS. Also how much each frame changed."""
    w, h = WIDE, max(BLOCK, round(WIDE * height / width / BLOCK) * BLOCK)
    p = subprocess.Popen(['ffmpeg', '-nostdin', '-v', 'error', '-i', str(film), '-map', '0:v:0', '-vf',
                          f'fps={fps}:start_time=0,scale={w}:{h}:flags=area,format=gray', '-f', 'rawvideo', '-'], stdout=subprocess.PIPE, stderr=subprocess.DEVNULL)
    rows, jumps, last = [], [], None
    try:
        while len(data := p.stdout.read(w * h)) == w * h:
            g = np.frombuffer(data, np.uint8).reshape(h // BLOCK, BLOCK, w // BLOCK, BLOCK)
            rows.append(np.stack([(g < d).sum((1, 3)) for d in DARKS]).astype(np.uint8))
            small = g.mean((1, 3))
            jumps.append(0. if last is None else float(np.abs(small - last).mean()))
            last = small
    finally:
        p.stdout.close()
        p.kill()
        p.wait()
    if len(rows) < fps:
        raise Refused(f'{film.name} has under a second of picture')
    return np.array(rows), np.array(jumps)


def shots(jumps, fps):
    """[first, last + 1] frames between hard cuts. A mouth has to be found again after each."""
    usual = np.median(jumps[1:]) if len(jumps) > 1 else 0
    # A cut is one frame that stands out. A quick move is a run of them.
    cuts = [i for i in range(1, len(jumps)) if jumps[i] > max(4., 6 * usual, 3 * np.median([*jumps[max(1, i - 3):i], *jumps[i + 1:i + 4], 0]))]
    edges = [0, *cuts, len(jumps)]
    return [[a, b] for a, b in zip(edges, edges[1:]) if b > a]


# ---------- how two tracks line up ----------

def on_clock(values, fps, steps):
    """A track of one value per frame, on the sound's steps."""
    return np.interp(np.arange(steps) * HOP / 1000, np.arange(len(values)) / fps, values)


def match(sound, mouth, first, last, reach, middle=0):
    """How well steps first to last of the sound fit the mouth, for the mouth being up to `reach` ms either side of
    `middle` ms later. A later mouth means the sound is early, so the place of the best fit is the offset."""
    a, r, m = sound[first:last], reach // HOP, round(middle / HOP)
    fits = np.full(2 * r + 1, -1.)
    for i, k in enumerate(range(m - r, m + r + 1)):
        lo, hi = max(0, first + k), min(len(mouth), last + k)
        x, y = a[lo - first - k:len(a) - (last + k - hi)], mouth[lo:hi]
        if len(x) > .7 * len(a) and x.std() > .02 and y.std() > .02:
            fits[i] = np.corrcoef(x, y)[0, 1]
    return fits


def offset(fits, reach, middle=0):
    """[ms, fit] at the best fit, or None if it is weak or still climbing at the edge, which is no peak at all."""
    i = int(fits.argmax())
    if fits[i] < LEAST_FIT or i in (0, len(fits) - 1):
        return None
    a, b, c = fits[i - 1:i + 2]
    lean = 0. if a + c >= 2 * b or min(a, c) < -.99 else .5 * (a - c) / (a - 2 * b + c)
    return [round(float((i + lean) * HOP - reach + round(middle / HOP) * HOP), 1), round(float(fits[i]), 3)]


def level(track):
    """Shut is 0 and wide open is 1, whatever the units were."""
    low, high = np.percentile(track, [5, 97])
    return np.clip((track - low) / max(high - low, 1e-6), 0, 1)


def patches(dark, size):
    """Each block with its neighbours: the count over the size x size square round it. Fur flickers; a mouth doesn't."""
    r, (n, kinds, high, wide) = size // 2, dark.shape
    total = np.zeros((n, kinds, high + 1, wide + 1), np.int32)
    total[..., 1:, 1:] = dark.cumsum(2, dtype=np.int32).cumsum(3, dtype=np.int32)
    y0, y1, x0, x1 = [np.clip(np.arange(m) + k, 0, m) for m in (high, wide) for k in (-r, r + 1)]
    return (total[:, :, y1][..., x1] - total[:, :, y0][..., x1] - total[:, :, y1][..., x0] + total[:, :, y0][..., x0]).reshape(n, -1).astype(np.float32)


def find_mouth(dark, guide, fps, box=None):
    """One openness value per frame, from the patch that darkens in time with `guide`, and where it is.

    It is picked at whatever shift fits best, so a film that is out of sync still gets a mouth. The same search against
    the guide moved to the wrong place shows how good a fit luck gives; anything that isn't clearly better is refused."""
    whole, dark, guide = dark, dark[:ENOUGH], guide[:ENOUGH]
    n, kinds, high, wide = dark.shape
    reach = min(round(SEARCH / 1000 * fps), n // 4)
    if n < fps or guide.std() < .02:
        return None
    allowed = np.ones((high, wide), bool)
    if box:
        yy, xx = np.mgrid[:high, :wide]
        allowed = (xx + 1 > box[0] * wide) & (xx < box[2] * wide) & (yy + 1 > box[1] * high) & (yy < box[3] * high)
    # Far enough round that no real shift is among them. A short shot leaves no room for that, so there it is played backwards.
    wrong = [np.roll(guide, int(k)) for k in np.linspace(3 * reach, n - 3 * reach, 9)] if n > 8 * reach else \
        [np.roll(guide[::-1], int(k)) for k in np.linspace(0, n, 9, endpoint=False)]
    best, luck = (0.,), 0.
    for size in PATCHES:
        flat = patches(dark, size)
        spread = flat.std(0)
        keep = np.flatnonzero((spread > size) & np.tile(allowed.ravel(), kinds))
        if not len(keep):
            continue
        z = (flat[:, keep] - flat[:, keep].mean(0)) / spread[keep]

        def fits(g):
            """The best fit of every patch to g, over all shifts."""
            g = ((g - g.mean()) / g.std()).astype(np.float32)
            return np.max([np.roll(g, k) @ z / n for k in range(-reach, reach + 1)], 0)
        real = fits(guide)
        luck = max([luck, *(float(fits(g).max()) for g in wrong)])
        if real.max() > best[0]:
            at = keep[real.argmax()]
            best = float(real.max()), size, *np.unravel_index(at, (kinds, high, wide))
    if best[0] < max(LEAST_FIT, luck * 1.15):
        return None
    _, size, kind, y, x = best
    r = size // 2
    track = whole[:, kind, max(0, y - r):y + r + 1, max(0, x - r):x + r + 1].sum((1, 2), dtype=float)
    return track, [round(float(np.clip(v, 0, 1)), 3) for v in ((x - r) / wide, (y - r) / high, (x + r + 1) / wide, (y + r + 1) / high)]


def picture(dark, jumps, guide, fps, box=None):
    """The mouth in the film itself, shot by shot. Frames where none can be found are None in `seen`."""
    track, seen, found = np.zeros(len(dark)), np.zeros(len(dark), bool), []
    for a, b in shots(jumps, fps):
        got = find_mouth(dark[a:b], guide[a:b], fps, box)
        found.append(dict(first=a, last=b - 1, mouth=got and got[1]))
        if got:
            # Openness is judged against the shot's own narrowest and widest, so say how narrow the narrowest really was.
            found[-1]['narrowest'] = round(float(got[0].min() / max(np.percentile(got[0], 97), 1e-6)), 2)
            wide = int(got[0].argmax())
            near = max(0, wide - round(fps))
            found[-1]['shown'] = [a + near + int(got[0][near:wide + round(fps)].argmin()), a + wide]       # narrowest within a second, and widest
            track[a:b], seen[a:b] = level(got[0]), True
    return track, seen, found


# ---------- what the driver and the voice step say ----------

def driven(path, frames, fps):
    """The driver's own mouth: how open it is told to be, and how shut its lips are told to be."""
    try:
        rows = [json.loads(line) for line in Path(path).read_text().splitlines() if line.strip()]
        channels = [r['channels'] for r in rows]
        times = [float(r.get('time', i / fps)) for i, r in enumerate(rows)]

        def get(k):
            return np.array([float(c.get(k, 0)) for c in channels])
        jaw = np.array([float(c['jaw_open']) for c in channels])
    except (OSError, KeyError, TypeError, ValueError, AttributeError):
        raise Refused('the driver must be JSON lines with "channels" that have jaw_open and visemes') from None
    if len(rows) < 2 or np.any(np.diff(times) <= 0):
        raise Refused('the driver needs at least two rows, in time order')
    shut = get('viseme_m') + get('viseme_b')
    clock = np.arange(frames) / fps
    opened = (jaw + sum(k * get(v) for v, k in SHAPES.items())) * (1 - np.clip(shut, 0, 1))
    return level(np.interp(clock, times, opened)), np.interp(clock, times, shut), len(rows)


def letters(path):
    """[(letter, start, end, word)] for a timing.json with one time per character."""
    try:
        t, out = read(Path(path)), []
        for line in t['lines']:
            words = [m.span() for m in re.finditer(r'\S+', line['text'])]
            if not len(line['text']) == len(line['starts']) == len(line['ends']):
                raise ValueError
            for i, j in words:
                out += [(line['text'][k].lower(), float(line['starts'][k]), float(line['ends'][k]), line['text'][i:j].strip('.,?!:;"')) for k in range(i, j)]
    except (OSError, KeyError, TypeError, ValueError):
        raise Refused('timing.json needs lines with text, starts and ends, one time per character') from None
    if not out:
        raise Refused('timing.json has no words in it')
    return out


def closures(said):
    """The M, B and P sounds in the script. Spelling is a guide, not phonetics: a few silent ones are known and left out."""
    out = []
    for i, (c, start, end, word) in enumerate(said):
        before = said[i - 1][0] if i and said[i - 1][3] == word and said[i - 1][2] <= start + .02 else ''
        after = said[i + 1][0] if i + 1 < len(said) and said[i + 1][3] == word else ''
        if c not in 'mbp' or c == before or c == 'p' and (after == 'h' or not before and after in 'nst') or c == 'b' and before == 'm' and not after:
            continue
        out.append(dict(sound=c.upper(), word=word, at=start, until=said[i + 1][2] if after == c else end))
    return out


# ---------- the review ----------

def stretches(on, least):
    """[first, last + 1] for each run of True at least this long."""
    edges = np.flatnonzero(np.diff(np.concatenate([[0], np.asarray(on, int), [0]])))
    return [(int(a), int(b)) for a, b in zip(edges[::2], edges[1::2]) if b - a >= least]


def line_up(sound, mouth, a, b, middle, search=SEARCH):
    """The offset of one section. It should be near the offset of the whole film, but a line that slipped is further out."""
    near, far = [offset(match(sound, mouth, a, b, reach, middle), reach, middle) for reach in (NEAR, search)]
    return far if far and far[1] >= FAR_FIT and (near is None or far[1] > near[1] + BETTER) else near


def timed(sound, mouth, usable, a, b, middle, search=SEARCH):
    """One row of the report: how early or late the sound is from step a to step b."""
    speech = round(float((sound[a:b] > SPEECH).sum() * HOP / 1000), 2)
    row = dict(start=round(a * HOP / 1000, 2), end=round(b * HOP / 1000, 2), speech=speech, offset_ms=None, fit=None)
    if speech < LEAST_SPEECH:
        row['why'] = 'too little speech'
    elif usable[a:b].mean() < .8:
        row['why'] = 'no mouth found'
    elif got := line_up(sound, mouth, a, b, middle, search):
        row['offset_ms'], row['fit'] = got
    else:
        row['why'] = 'no clear match'
    return row


def sections(seconds, steps):
    """[first, last + 1] steps of each stretch of the film. A last scrap joins the one before it."""
    step = round(seconds * 1000 / HOP)
    starts = [s for s in range(0, steps, step) if steps - s >= step / 2] or [0]
    return list(zip(starts, [*starts[1:], steps]))


def phrases(sound):
    """[first, last + 1] steps of each run of speech between pauses, with a little quiet at each end to line up on.
    One that slipped can sit across two sections and be outvoted in both, so each is measured by itself as well."""
    pauses = stretches(sound <= HUSH, PAUSE * 1000 / HOP)
    edges = [0, *[b for _, b in pauses]], [*[a for a, _ in pauses], len(sound)]
    pad = round(150 / HOP)
    return [(max(0, a - pad), min(len(sound), b + pad)) for a, b in zip(*edges) if b > a and (sound[a:b] > SPEECH).any()]


def pieces(runs):
    """Overlapping pieces of each long run. A phrase that slipped right up against another leaves no pause to find it by."""
    size = round(PIECE * 1000 / HOP)
    return [(s, s + size) for a, b in runs if b - a > 1.5 * size for s in (*range(a, b - size, size // 4), b - size)]


def stirs(sound, mouth, usable, offset_ms):
    """Where the mouth talks and nothing is heard, in the picture's own time, and how many seconds of silence were watched.
    A line whose sound was lost looks like this. A mouth still open from the last word is a hold, which is only a flag."""
    at = np.arange(len(sound)) + round(offset_ms / HOP)
    there = (at >= 0) & (at < len(mouth))
    at = np.clip(at, 0, len(mouth) - 1)
    mouth, usable = mouth[at], usable[at] & there
    second, edge, found, watched = 1000 // HOP, round(STIR_EDGE * 1000 / HOP), [], 0
    for a, b in stretches(sound < SPEECH / 2, 2 * edge + 10):
        a, b = a + (edge if a else 0), b - (edge if b < len(sound) else 0)
        on = (mouth[a:b] > OPEN) & usable[a:b]
        on[:len(on) if on.all() else on.argmin()] = False
        watched += int(usable[a:b].sum())
        if on.any() and np.convolve(on, np.ones(min(second, len(on))), 'valid').max() >= STIR * second:
            i, j = np.flatnonzero(on)[[0, -1]]
            found.append(dict(start=round((a + int(i)) * HOP / 1000 + offset_ms / 1000, 2), end=round((a + int(j) + 1) * HOP / 1000 + offset_ms / 1000, 2),
                              open_seconds=round(float(on.sum()) * HOP / 1000, 2)))
    return found, round(watched * HOP / 1000, 1)


def measure(film, timing=None, driver=None, section_seconds=2., mouth=None, limits=LIMITS, audio_delay_ms=0):
    """Everything that can be known without anyone listening."""
    fps, width, height = probe(film)
    x = listen(film, audio_delay_ms)
    sound = loudness(x)
    dark, jumps = look(film, fps, width, height)
    frames, steps, notes = len(dark), len(sound), []
    said = letters(timing) if timing else None
    told = shut = None
    if driver:
        told, shut, rows = driven(driver, frames, fps)
        if rows != frames:
            notes.append(f'the driver has {rows} rows and the film has {frames} frames')
    guide = told if driver else np.interp(np.arange(frames) / fps, np.arange(steps) * HOP / 1000, sound)
    drawn, seen, found = picture(dark, jumps, guide, fps, mouth)
    seen_at = on_clock(seen.astype(float), fps, steps) > .99
    ways = {}
    if seen.any():
        ways['picture'] = on_clock(drawn, fps, steps), seen_at
    if driver:
        ways['driver'] = on_clock(told, fps, steps), np.ones(steps, bool)
    whole = {k: offset(match(np.where(ok, sound, 0), np.where(ok, m, 0), 0, steps, SEARCH), SEARCH) for k, (m, ok) in ways.items()}
    use = next((k for k in ('picture', 'driver') if whole.get(k)), None)
    follows = offset(match(ways['driver'][0], ways['picture'][0], 0, steps, SEARCH), SEARCH) if len(ways) == 2 and seen.all() else None
    if driver and use == 'picture' and follows and abs(follows[0]) > 1500 / fps:
        notes.append(f'the mouth in the film is {abs(follows[0]):.0f} ms {"behind" if follows[0] > 0 else "ahead of"} the driver, so the film was not put together from it as is')
    if driver and use == 'driver':
        notes.append('no mouth could be followed in the picture, so this rests on the driver alone and can\'t pass. The mouth in the film may never have moved')
    if found and use == 'picture' and not seen.all():
        notes.append(f'no mouth could be followed in {(~seen).sum() / fps:.1f} s of the film')

    parts = [timed(sound, *ways[use], a, b, whole[use][0]) for a, b in sections(section_seconds, steps)] if use else []
    runs = [timed(sound, *ways[use], a, b, whole[use][0]) for a, b in phrases(sound)] if use else []
    # A piece starts and stops mid-word, so only a strong match counts, and one that can't be measured means nothing.
    strong = [r for r in (timed(sound, *ways[use], a, b, whole[use][0], PIECE_SEARCH) for a, b in pieces(phrases(sound))) if (r['fit'] or 0) >= FAR_FIT] if use else []
    moved, quiet = stirs(sound, *ways[use], whole[use][0]) if use else ([], 0)
    known = [r for r in parts if r['offset_ms'] is not None]
    drift = round(float(np.polyfit([(r['start'] + r['end']) / 2 for r in known], [r['offset_ms'] for r in known], 1)[0]) * (known[-1]['start'] - known[0]['start']), 1) \
        if len(known) > 2 else None
    out = dict(offset_ms=whole[use][0] if use else None, fit=whole[use][1] if use else None, measured_from=use,
               driver_offset_ms=whole['driver'][0] if whole.get('driver') else None, picture_behind_driver_ms=follows and follows[0],
               sections=parts, drift_ms=drift, phrases=runs, pieces=strong, moved_in_silence=moved, silence_seconds=quiet, shots=found)
    out['checks'], out['verdict'] = judge(out, limits)

    # Flags: worth a look, but they never decide the verdict.
    lips, skipped = None, 0
    if said:
        speaking = np.zeros(steps)
        for _, a, b, _ in said:
            speaking[round(a * 1000 / HOP):round(b * 1000 / HOP)] = 1
        moved = offset(match(speaking, sound, 0, steps, SEARCH), SEARCH)
        late = moved[0] if moved else 0.
        out['timing_moved_ms'] = moved and late
        if moved is None:
            notes.append('timing.json does not fit the sound in this film, so closures were not checked')
        elif abs(late - audio_delay_ms) > 60:
            notes.append(f'timing.json was {abs(late - audio_delay_ms):.0f} ms {"early" if late > audio_delay_ms else "late"} for this sound, and was moved to fit')
        if use and moved:
            lips = []
            for c in closures(said):
                # The lips may meet a frame early, after taking out the offset already reported. Rounded outwards, so 1 ms can't make a miss.
                shift = (late + out['offset_ms']) / 1000
                a, b = [int(np.clip(k, 0, frames - 1)) for k in (np.floor((c['at'] + shift) * fps) - 1, np.ceil((c['until'] + shift) * fps))]
                row = dict(sound=c['sound'], word=c['word'], at=round(c['at'] + late / 1000, 2), first=a, last=b)
                if shut is not None:
                    row['driver_shut'] = bool(shut[a:b + 1].max() >= LIPS_SHUT)
                if seen[a:b + 1].all():
                    row['picture_open'] = round(float(drawn[a:b + 1].min()), 2)
                if len(row) > 5:
                    lips.append(row)
                else:
                    skipped += 1
            narrow = max((s['narrowest'] for s in found if s['mouth']), default=0)
            if narrow > OPEN:
                notes.append(f'in one shot the mouth never got narrower than {narrow:.0%} of its widest, so M, B and P there may look more shut than they are')
    # What can be seen counts. The driver only decides where the picture can't.
    out['closures'] = None if lips is None else dict(checked=len(lips), skipped=skipped, missed=[r for r in lips if (r['picture_open'] >= OPEN if 'picture_open' in r else not r['driver_shut'])],
                                    conflicts=[r for r in lips if 'driver_shut' in r and 'picture_open' in r and r['driver_shut'] != (r['picture_open'] < OPEN)])
    if lips is None and not said:
        notes.append('no timing.json was given, so M, B and P closures were not checked')
    hangs = []
    if use:
        m, ok = ways[use]
        quiet = np.convolve(sound > SPEECH / 2, np.ones(3), 'same') == 0
        hangs = [dict(start=round(a * HOP / 1000, 2), end=round(b * HOP / 1000, 2)) for a, b in stretches(quiet & (m > OPEN) & ok, LONG_OPEN * 1000 / HOP)]
    out['open_in_silence'], out['notes'] = hangs, notes
    return dict(seconds=round(frames / fps, 2), fps=round(fps, 3), frames=frames, width=width, height=height, **out)


def judge(got, limits):
    """Each check with what it rested on. Not being able to tell is never a pass."""
    at, known = got['offset_ms'], [r for r in got['sections'] if r['offset_ms'] is not None]
    spoken = [r for r in got['sections'] if r.get('why') != 'too little speech']
    lead_max, lag_max = limits['section_lead_ms'], limits['section_lag_ms']
    checks = [dict(check='picture', result='pass' if got['measured_from'] == 'picture' else 'unclear', limit='a mouth is seen to move with the voice',
                   rested_on={'picture': 'the finished film', 'driver': 'nothing seen; only the driver could be measured'}.get(got['measured_from'], 'nothing seen')),
              dict(check='offset', result='unclear' if at is None else 'pass' if abs(at) <= limits['offset_ms'] else 'fail', value_ms=at,
                   limit=f'within {limits["offset_ms"]:g} ms either way', rested_on=got['measured_from'] or 'no mouth could be followed')]
    lead, lag = max((r['offset_ms'] for r in known), default=None), min((r['offset_ms'] for r in known), default=None)
    bad = [r for r in known if r['offset_ms'] > lead_max or -r['offset_ms'] > lag_max]
    checks.append(dict(check='sections', result='fail' if bad else 'pass' if known and len(known) == len(spoken) else 'unclear', most_early_ms=lead, most_late_ms=lag,
                       limit=f'sound at most {lead_max:g} ms early and {lag_max:g} ms late',
                       rested_on=f'{len(known)} of {len(spoken)} sections with enough speech could be measured'))
    whole = [r for r in got['phrases'] if r.get('why') != 'too little speech']
    done = [r for r in whole if r['offset_ms'] is not None]
    slipped = []
    for r in [*done, *sorted(got['pieces'], key=lambda r: -r['fit'])]:      # the best piece stands for those that overlap it
        if abs(r['offset_ms'] - at) > limits['phrase_slip_ms'] and not any(r['start'] < s['end'] and s['start'] < r['end'] for s in slipped):
            slipped.append(r)
    scraps = sum(r['speech'] for r in got['phrases'] if r not in whole)
    checks.append(dict(check='phrases', result='fail' if slipped else 'pass' if whole and len(done) == len(whole) else 'unclear', slipped=slipped,
                       limit=f'no phrase more than {limits["phrase_slip_ms"]:g} ms from the rest of the film',
                       rested_on=f'{len(done)} of {len(whole)} phrases long enough to measure' + (f'; {scraps:.1f} s of speech was in shorter ones, which are not checked' if scraps >= .1 else '')))
    checks.append(dict(check='silence', result='unclear' if got['moved_in_silence'] or at is None else 'pass', moved=got['moved_in_silence'],
                       limit=f'the mouth opens for less than {STIR:g} s in any second when nothing is heard', rested_on=f'{got["silence_seconds"]:g} s of silence with a mouth in it'))
    ways = {'sound_early' if at > 0 else 'sound_late'} if at is not None and abs(at) > limits['offset_ms'] else set()
    got['wrong_way'] = sorted(ways | {'sound_early' if r['offset_ms'] > 0 else 'sound_late' for r in bad} | {'sound_early' if r['offset_ms'] > at else 'sound_late' for r in slipped})
    results = [c['result'] for c in checks]
    return checks, 'fail' if 'fail' in results else 'unclear' if 'unclear' in results else 'pass'


# ---------- the report ----------

def way(ms):
    return 'not measured' if ms is None else 'level' if abs(ms) < .5 else f'{abs(ms):.0f} ms {"early" if ms > 0 else "late"}'


def words(r):
    m, j = r['measured'], r['judge']
    out = [f'# Lip sync: {m["verdict"]}', '', f'`{r["film"]}`, {m["seconds"]} s, {m["fps"]:g} fps. Early means the sound comes before the mouth.'
           + (f' The sound was taken to arrive {r["audio_delay_ms"]:g} ms later than in the file.' if r['audio_delay_ms'] else ''), '',
           f'- **Whole film:** the sound is {way(m["offset_ms"])}' + (f', measured from the {m["measured_from"]} (fit {m["fit"]}).' if m['measured_from'] else '.')]
    if m['driver_offset_ms'] is not None and m['measured_from'] == 'picture':
        out.append(f'- **Driver:** the sound is {way(m["driver_offset_ms"])} against the driver.')
    out += [f'- **{c["check"].capitalize()} check:** {c["result"]}. Limit: {c["limit"]}. Rested on: {c["rested_on"]}.' for c in m['checks']]
    if m['drift_ms'] is not None:
        out.append(f'- **Drift:** {m["drift_ms"]:+.0f} ms from the first section to the last.')
    out += ['', '| Section | Sound | Fit |', '|---|---|---|']
    out += [f'| {s["start"]:g} to {s["end"]:g} s | {way(s["offset_ms"]) if s["offset_ms"] is not None else s["why"]} | {s["fit"] or ""} |' for s in m['sections']]
    odd = [p for p in m['phrases'] if p['offset_ms'] is None and p['why'] != 'too little speech'] + [p for c in m['checks'] for p in c.get('slipped', [])]
    odd.sort(key=lambda p: p['start'])
    if odd:
        out += ['', 'Phrases that slipped or could not be measured:', '']
        out += [f'- {p["start"]:g} to {p["end"]:g} s: {way(p["offset_ms"]) if p["offset_ms"] is not None else p["why"]}.' for p in odd]
    still = m['moved_in_silence']
    if still:
        out += ['', 'The mouth talks and nothing is heard. Was a line lost, or did one slip?', '']
        out += [f'- {s["start"]:g} to {s["end"]:g} s: open for {s["open_seconds"]:g} s.' for s in still]
    out += ['', '## Flags', '', 'These are for a person to look at. They do not change the verdict.', '']
    c = m['closures']
    if c:
        out.append(f'- **M, B and P:** {len(c["missed"])} of {c["checked"]} without shut lips.' + (f' {c["skipped"]} more were not checked, because no mouth was seen there.' if c['skipped'] else ''))
        for x in c['missed']:
            why = [f'the driver {"shuts" if x["driver_shut"] else "does not shut"} them'] if 'driver_shut' in x else []
            why += [f'the picture gets down to {x["picture_open"]:.0%} open'] if 'picture_open' in x else []
            out.append(f'  - {x["sound"]} in "{x["word"]}" at {x["at"]:g} s, frames {x["first"]} to {x["last"]}: {", ".join(why)}.')
        if c['conflicts']:
            out.append(f'- **Picture against driver:** they disagree on {len(c["conflicts"])}: '
                       + '; '.join(f'{x["sound"]} in "{x["word"]}" at {x["at"]:g} s, driver {"shut" if x["driver_shut"] else "open"}, picture {x["picture_open"]:.0%} open' for x in c['conflicts']) + '.')
    else:
        out.append('- **M, B and P:** not checked.')
    seen = [s for s in m['shots'] if s['mouth']]
    if seen:
        each = [f'{s["narrowest"]:.0%} in frames {s["first"]} to {s["last"]}' for s in seen]
        out.append(f'- **Narrowest the mouth got,** as a share of its widest: {", ".join(each)}.')
        each = [f'[{", ".join(format(v, "g") for v in s["mouth"])}] in frames {s["first"]} to {s["last"]}' for s in seen]
        out.append(f'- **What was followed,** as [left, top, right, bottom] from 0 to 1: {", ".join(each)}. It should be a mouth, so look at `{r["files"]["mouth"]}`.')
    out += [f'- **Open in silence:** {h["start"]:g} to {h["end"]:g} s.' for h in m['open_in_silence']] or ['- **Open in silence:** none.']
    out += [f'- **Note:** {n[0].upper()}{n[1:]}.' for n in m['notes']]
    if r['agree'] is False:
        out.append('- **The judge below disagrees with the measurement.** Someone should watch this one with the sound on.')
    return '\n'.join(out + ['', *hear.words(j), ''])


def review(film, timing=None, driver=None, out=None, section_seconds=2., mouth=None, listener=None, limits=None, audio_delay_ms=0):
    film = Path(film)
    out = Path(out) if out else film.parent
    if not film.is_file():
        raise Refused(f'there is no film at {film}')
    if not out.is_dir():
        raise Refused(f'there is no folder at {out}')
    if mouth is not None and not (len(mouth) == 4 and 0 <= mouth[0] < mouth[2] <= 1 and 0 <= mouth[1] < mouth[3] <= 1):
        raise Refused('mouth is [left, top, right, bottom], each from 0 to 1 of the picture')
    if not 1 <= section_seconds <= 60:
        raise Refused('section_seconds must be from 1 to 60')
    if not all(0 <= v <= SEARCH for v in (limits or {}).values()):
        raise Refused(f'limits must be from 0 to {SEARCH} ms')
    if not abs(audio_delay_ms) <= SEARCH:
        raise Refused(f'audio_delay_ms must be from -{SEARCH} to {SEARCH}')
    limits = {**LIMITS, **(limits or {})}
    got = measure(film, timing, driver, section_seconds, mouth, limits, audio_delay_ms)
    with open(film, 'rb') as f:
        digest = sha256(f.read())
    # Named for the film and what is in it, so two films in one folder can't write over each other.
    name, seen = f'lipsync-{film.stem[:50]}-{digest[:8]}', [s for s in got['shots'] if s['mouth']]
    files = dict(report=f'{name}.md', full=f'{name}.json', mouth=f'{name}.jpg' if seen else None)
    result = dict(contract=1, film=film.name, film_sha256=digest, files=files, sign='positive is sound early', audio_delay_ms=audio_delay_ms, limits=limits, measured=got,
                  judge=dict(status='unfinished', model=hear.MODEL, why='it was still being asked when this was written') if listener else dict(status='not asked'), agree=None)

    def save():
        write(out / files['full'], result)
        write(out / files['report'], words(result).encode())
    save()                  # what was measured is kept, whatever becomes of the judge
    if seen:
        write(out / files['mouth'], hear.close_up(film, seen, *(got[k] for k in ('fps', 'width', 'height'))))
    if listener:
        result['judge'] = listener.review(film, digest, got, out, heard(audio_delay_ms))
        result['agree'] = agree(got, result['judge'])
        save()
    return result


def agree(got, judge):
    """Whether the judge heard what was measured, and the same way round. None if either couldn't tell."""
    said = set(judge.get('overalls', [])) & {'in_sync', 'sound_early', 'sound_late'}
    if not said or got['verdict'] == 'unclear':
        return None
    return said == {'in_sync'} if got['verdict'] == 'pass' else bool(said & set(got['wrong_way']))


def main(argv=None):
    cli = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    cli.add_argument('film')
    cli.add_argument('--timing', help='timing.json for the voice in this film')
    cli.add_argument('--driver', help='JSON lines with jaw and viseme channels')
    cli.add_argument('--out', help='folder for the report; the film\'s own if left out')
    cli.add_argument('--section-seconds', type=float, default=2.)
    cli.add_argument('--mouth', type=float, nargs=4, metavar=('LEFT', 'TOP', 'RIGHT', 'BOTTOM'), help='where the mouth is, 0 to 1, if it can\'t be found')
    cli.add_argument('--audio-delay-ms', type=float, default=0., help='how much later the sound reaches people than the file has it, as on a call')
    for name, value in LIMITS.items():
        cli.add_argument('--' + name.replace('_', '-'), type=float, default=value)
    cli.add_argument('--judge', action='store_true', help=f'also send the sound and mouth pictures to {hear.MODEL}')
    cli.add_argument('--judge-url', help='Responses API address, ending in /responses')
    cli.add_argument('--judge-key-command', help='command that prints the key for it')
    a = cli.parse_args(argv)
    if a.judge and not a.judge_url:
        cli.error('--judge needs --judge-url')
    try:
        listener = hear.Listener(a.judge_url, a.judge_key_command) if a.judge else None
    except ValueError as e:
        cli.error(str(e))
    try:
        got = review(a.film, a.timing, a.driver, a.out, a.section_seconds, a.mouth, listener, {k: getattr(a, k) for k in LIMITS}, a.audio_delay_ms)
    except (Refused, RuntimeError, OSError) as e:
        raise SystemExit(f'refused: {e}') from None
    print(words(got))
    print('Saved as', Path(a.out or Path(a.film).parent) / got['files']['report'])


if __name__ == '__main__':
    main()
