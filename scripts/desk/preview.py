"""Look at cards before anyone renders the clip: a sheet of candidates, and cards on the shot at their cues.

A cue names a word, never a frame. The frame comes from the voice's own timings in timing.json:
{"frames": 404, "lines": [{"text": "...", "starts": [seconds, one per character], "ends": [...]}]}
"""
import io
import json
import math
import re
import subprocess

import numpy as np
from PIL import Image, ImageDraw, ImageFont

import approved
from common import Refused, locked, read, sha256, write

FPS = 30
TILE, LABEL, GAP = (640, 360), 44, 12
BACK, INK = (120, 116, 112), (255, 255, 255)


def jpeg(image):
    out = io.BytesIO()
    image.save(out, 'JPEG', quality=90)
    return out.getvalue()


def grid(font, tiles, across):
    """Labelled pictures, all the size of the first."""
    w, h = tiles[0][1].size
    down = math.ceil(len(tiles) / across)
    sheet = Image.new('RGB', (across * (w + GAP) + GAP, down * (h + LABEL + GAP) + GAP), BACK)
    draw = ImageDraw.Draw(sheet)
    type_ = ImageFont.truetype(str(font), 26)
    for i, (label, tile) in enumerate(tiles):
        x, y = GAP + i % across * (w + GAP), GAP + i // across * (h + LABEL + GAP)
        draw.text((x, y + 6), label, font=type_, fill=INK)
        sheet.paste(tile, (x, y + LABEL))
    return sheet


# ---------- timings ----------

def timing(folder, script):
    """The voice timings, refused unless the voice says exactly the approved lines."""
    if not (folder / 'timing.json').is_file():
        raise Refused(f'{folder.name} has no timing.json; the voice step writes it')
    return checked(read(folder / 'timing.json'), script)


def checked(t, script):
    try:
        frames, lines = t['frames'], t['lines']
        good = type(frames) is int and frames > 0
        last = 0.
        for line in lines:
            n = len(line['text'])
            good &= n > 0 and len(line['starts']) == len(line['ends']) == n
            for a, b in zip(line['starts'], line['ends']):
                good &= last <= a + 1e-6 and a <= b
                last = a
            good &= last * FPS < frames
            # A voice's last character includes silence that the cut trims off.
            line['ends'] = [min(b, frames / FPS) for b in line['ends']]
    except (KeyError, TypeError, IndexError):
        good = False
    if not good:
        raise Refused('timing.json is not usable: every character needs a start and an end, in order, and must start inside the clip')
    said, meant = [line['text'] for line in lines], [line['text'] for line in script]
    if said != meant:
        i = next((i for i, (a, b) in enumerate(zip(said, meant)) if a != b), min(len(said), len(meant)))
        raise Refused(f'the voice does not match the approved script at line {i + 1}. '
                      f'Said: {said[i] if i < len(said) else "nothing"!r}. Approved: {meant[i] if i < len(meant) else "nothing"!r}')
    return frames, lines


def find(lines, number, word):
    """The seconds a word or phrase starts and ends. No word means the whole line."""
    if type(number) is not int or not 1 <= number <= len(lines):
        raise Refused(f'line must be 1 to {len(lines)}')
    line = lines[number - 1]

    def end(stop):
        """The end of the last letter before `stop`. A closing full stop carries silence with it."""
        return line['ends'][next((i for i in range(stop - 1, -1, -1) if line['text'][i].isalnum()), stop - 1)]
    if word is None:
        return line['starts'][0], end(len(line['text']))
    hits = [m.start() for m in re.finditer(r'(?<!\w)' + re.escape(word) + r'(?!\w)', line['text'], re.I)] if word else []
    if len(hits) != 1:
        raise Refused(f'"{word}" is in line {number} {len(hits)} times; use words that appear once')
    return line['starts'][hits[0]], end(hits[0] + len(word))


def schedule(cues, frames, lines):
    """Rows of [card, first_frame, last_frame, how], both ends included, one card at a time."""
    firsts = [0 if c['line'] == 0 else round(find(lines, c['line'], c.get('word'))[0] * FPS) for c in cues]
    rows = []
    for i, c in enumerate(cues):
        after = frames if i + 1 == len(cues) else firsts[i + 1]
        if c.get('until_line') is None:
            if c.get('until_word') is not None or c.get('extra_seconds'):
                raise Refused('until_word and extra_seconds need until_line')
            last = after - 1
        else:
            last = round((find(lines, c['until_line'], c.get('until_word'))[1] + c.get('extra_seconds', 0)) * FPS) - 1
        if not firsts[i] <= last < after:
            raise Refused(f'cue {i + 1} ({c["card"]}) would run from frame {firsts[i]} to {last}, but it must end after it starts '
                          f'and before frame {after}, where the next card or the end of the clip is')
        how = c.get('how', 'cut')
        if how not in ('cut', 'slide') or how == 'slide' and i:
            raise Refused('how must be cut or slide, and only the first card may slide')
        rows.append([c['card'], firsts[i], last, how])
    return rows


# ---------- pictures ----------

def shots(folder, style, wanted, frame):
    """The clip's own frames if it has a shot, else the house still. Says which."""
    video = next((folder / n for n in ('shot.mjpg', 'shot.mp4') if (folder / n).is_file()), None)
    if video is None:
        if not (style / 'shot.png').is_file():
            raise Refused(f'nothing to preview on: put shot.mjpg or shot.mp4 in the {folder.name} folder, or shot.png in the style folder')
        still = np.asarray(Image.open(style / 'shot.png').convert('RGB').resize(frame, Image.LANCZOS))
        return 'house still', {n: still for n in wanted}
    pick = '+'.join(f'eq(n,{n})' for n in wanted)
    done = subprocess.run(['ffmpeg', '-nostdin', '-v', 'error', '-i', str(video), '-vf', f"select='{pick}',scale={frame[0]}:{frame[1]}:flags=lanczos",
                           '-fps_mode', 'passthrough', '-f', 'rawvideo', '-pix_fmt', 'rgb24', '-'], capture_output=True, timeout=300)
    got = np.frombuffer(done.stdout, np.uint8)
    if done.returncode or got.size != len(wanted) * frame[0] * frame[1] * 3:
        raise Refused(f'{video.name} could not be read at every cue; is it shorter than timing.json says?')
    return video.name, dict(zip(wanted, got.reshape(-1, frame[1], frame[0], 3)))


def finished(folder, card):
    """A card's record and its overlay, checked the way the renderer must check it."""
    if not (folder / card / 'card.json').is_file():
        raise Refused(f'{folder.name}/{card} is not finished; call card_composite or card_data first')
    made = read(folder / card / 'card.json')
    data = (folder / card / made['overlay']).read_bytes()
    if made['contract'] != 1 or sha256(data) != made['overlay_sha256']:
        raise Refused(f'{folder.name}/{card} does not match its card.json; make the card again')
    approved.require(folder, made['text'])
    return made, np.asarray(Image.open(io.BytesIO(data)))


def clashes(rows, moves):
    """[card, frame, where the camera is] each time a card is up and the camera is not holding the desk shot."""
    return [(card, max(first, a), f'{shot}, drifting to {creep}' if creep else shot)
            for card, first, last, _ in rows for shot, a, b, creep in moves if (shot != 'desk' or creep) and first <= b and a <= last]


def warnings(folder, source, rows):
    """What the pictures can't show: a still has no camera moves, and a card may outstay the desk shot."""
    if source == 'house still':
        return ['This is a still, so it does not show camera moves. Preview again after desk_render']
    moves = read(folder / 'shot.json')['moves'] if (folder / 'shot.json').is_file() else []
    return [f'{card} is up on frame {n}, when the camera is on {where}, so producer_cut will refuse. '
            'End the card sooner with until_line, or move the camera later' for card, n, where in clashes(rows, moves)]


def preview(folder, style, font, frame, cues):
    approved.require(folder)
    frames, lines = timing(folder, approved.load(folder)['lines'])
    rows = schedule(cues, frames, lines)
    cards = {name: finished(folder, name) for name in dict.fromkeys(r[0] for r in rows)}
    source, pictures = shots(folder, style, sorted({n for r in rows for n in r[1:3]}), frame)
    tiles = []
    for name, first, last, _ in rows:
        card = cards[name][1].astype(np.float32)
        alpha, colour = card[..., 3:] / 255, card[..., :3]
        for word, n in (('in', first), ('out', last)):
            laid = np.clip(pictures[n] * (1 - alpha) + colour * alpha + .5, 0, 255).astype(np.uint8)
            tiles.append((f'{name} {word}: frame {n}, {n / FPS:.2f} s', Image.fromarray(laid).resize(TILE, Image.LANCZOS)))
    result = dict(contract=1, clip=folder.name, fps=FPS, frames=frames, show=rows,
                  overlays={name: made['overlay_sha256'] for name, (made, _) in cards.items()})
    with locked(folder):
        write(folder / 'preview.jpg', jpeg(grid(font, tiles, 2)))
        write(folder / 'cues.json', result)
    return dict(result, shot=source, preview=str(folder / 'preview.jpg'), cues=str(folder / 'cues.json'), notes=warnings(folder, source, rows),
                held_seconds=[round((last - first + 1) / FPS, 2) for _, first, last, _ in rows])
