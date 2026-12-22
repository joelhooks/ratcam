"""Desk cards: plan, render and composite an over-the-shoulder card. See README.md.

Callers pass slugs and words, never paths, URLs or prompts for the image service. Each card id
gets one paid call, ever: it is marked as sent before the request leaves, so a timeout, a crash
or a second caller can't pay twice.
"""
import base64
import fcntl
import io
import json
import os
import re
import subprocess
import tempfile
import time
import urllib.parse
import urllib.request
from datetime import datetime, timezone
from pathlib import Path

import numpy as np
from PIL import Image, ImageDraw, ImageFilter, ImageFont

import approved
import preview
from common import Refused, locked, one_line, read, sha256, write

SLUG = re.compile(r'[a-z0-9][a-z0-9-]{0,40}')
MAX_IMAGES = 4
TEXT_TO_IMAGE, EDIT = 'google/nano-banana-3', 'google/nano-banana-3/edit'
USD_2K = {TEXT_TO_IMAGE: .08, EDIT: .11}      # Executor's estimate for one 2K image
MAX_BYTES = 40 << 20

# House box, in a 1920x1080 picture.
BOX, AT, FRAME = (640, 480), (1180, 104), (1920, 1080)
LINE, ROUND, SIDE, BAND, K = 7, 26, 36, .25, 4
CREAM, TEAL, PINK, INK = (243, 233, 210), (30, 77, 92), (232, 138, 154), (24, 52, 62)
# Three tooth marks out of the top right corner: centre and radius in box pixels.
BITES = [(607, -7, 21), (633, 8, 23), (647, 37, 20)]
SHADOW = dict(right=6, down=14, blur=16, strength=.42)
TITLE, MIN_CAPS, TRACK, ROW_GAP = 106, 44, 2, 12
# A data card is a title over one big figure on a pink panel: left, top, right, bottom in box pixels.
PANEL, PANEL_ROUND, PANEL_PAD, FIGURE, MIN_FIGURE = (44, 160, 596, 440), 16, 24, 320, 90
ARROW = '→'


# ---------- drawing ----------

def shape(inset=0):
    """What is left of the box after the bite, inset by `inset` pixels, at K times size."""
    w, h = BOX
    mask = Image.new('L', (w * K, h * K), 0)
    draw = ImageDraw.Draw(mask)
    draw.rounded_rectangle((inset * K, inset * K, (w - inset) * K - 1, (h - inset) * K - 1), (ROUND - inset) * K, 255)
    for x, y, r in BITES:
        r += inset
        draw.ellipse(((x - r) * K, (y - r) * K, (x + r) * K, (y + r) * K), 0)
    return mask


class Type:
    """One row of capitals at K times size. The arrow is drawn, because the house font has none."""

    def __init__(self, font, size):
        self.font = ImageFont.truetype(str(font), int(size * K))
        self.top, self.low = self.font.getbbox('H')[1], self.font.getbbox('H')[3]
        self.caps = self.low - self.top

    def advance(self, c):
        return (self.caps * 1.25 if c == ARROW else self.font.getlength(c)) + TRACK * K

    def width(self, row):
        return sum(map(self.advance, row)) - TRACK * K

    def has(self, c):
        missing = self.font.getmask('\U0010fffe')
        mask = self.font.getmask(c)
        return c in (' ', ARROW) or (mask.size, bytes(mask)) != (missing.size, bytes(missing))

    def draw(self, draw, row, cx, cy, fill=CREAM, arrow=PINK):
        x = cx - self.width(row) / 2
        for c in row:
            if c == ARROW:
                s = self.caps
                draw.rectangle((x, cy - s * .11, x + s * .75, cy + s * .11), arrow)
                draw.polygon([(x + s * .62, cy - s * .38), (x + s * 1.2, cy), (x + s * .62, cy + s * .38)], arrow)
            else:
                draw.text((x, cy - (self.top + self.low) / 2), c, font=self.font, fill=fill)
            x += self.advance(c)


def drawn(text):
    """The words as they appear on a card."""
    return ' '.join(text.upper().split())


def few(*texts):
    if len([w for t in texts for w in t.split() if w != ARROW]) > 6:
        raise Refused('a card has six words at most')


def fit(font, name, text, width, height, biggest, floor, two_rows=False):
    """The biggest type that fits: one row if it can stay readable, else the best two rows if allowed."""
    probe = Type(font, biggest)
    unknown = sorted({c for c in text if not probe.has(c)})
    if unknown:
        raise Refused(f'the house font has no {" ".join(unknown)}; reword the {name}')
    parts = text.split(' ')
    room, height = width * K, height * K
    pairs = [[' '.join(parts[:i]), ' '.join(parts[i:])] for i in range(1, len(parts))]
    pairs.sort(key=lambda rows: max(map(probe.width, rows)))
    for rows in [[text], *(pairs[:1] if two_rows else [])]:
        for size in range(biggest, 0, -2):
            t = Type(font, size)
            if t.caps < floor * K:
                break
            tall = t.caps * len(rows) + ROW_GAP * K * (len(rows) - 1)
            if max(map(t.width, rows)) <= room and tall <= height:
                return t, rows
    raise Refused(f'the {name} is too long: capitals would be under {floor} px. Shorten it')


def layout(font, text, name='caption'):
    """One or two rows for the caption band, or the same-sized title space on a data card."""
    text = drawn(text)
    few(text)
    return fit(font, name, text, BOX[0] - 2 * SIDE, BOX[1] * BAND - LINE, TITLE, MIN_CAPS, two_rows=True)


def rows_at(draw, t, rows, middle):
    step = t.caps + ROW_GAP * K
    for i, row in enumerate(rows):
        t.draw(draw, row, BOX[0] * K / 2, middle * K + (i - (len(rows) - 1) / 2) * step)


def framed(face):
    """Cut the bite and the round corners, and add the cream line. `face` is K times box size."""
    out = Image.new('RGB', face.size, CREAM)
    out.paste(face, (0, 0), shape(LINE))
    out = out.convert('RGBA')
    out.putalpha(shape())
    return out.resize(BOX, Image.LANCZOS)


def data_layout(font, title, figure):
    few(title, figure)
    left, top, right, bottom = PANEL
    return (*layout(font, title, 'title'),
            *fit(font, 'figure', figure, right - left - 2 * PANEL_PAD, bottom - top - 2 * PANEL_PAD, FIGURE, MIN_FIGURE))


def data_box(font, title, figure):
    """A flat card: cream title on teal, one big ink figure on a pink panel."""
    left, top, right, bottom = PANEL
    t, rows, big, line = data_layout(font, title, figure)
    face = Image.new('RGB', (BOX[0] * K, BOX[1] * K), TEAL)
    draw = ImageDraw.Draw(face)
    rows_at(draw, t, rows, (SIDE + top - ROW_GAP) / 2)
    draw.rounded_rectangle([v * K for v in PANEL], PANEL_ROUND * K, PINK)
    big.draw(draw, line[0], (left + right) / 2 * K, (top + bottom) / 2 * K, INK, INK)
    return framed(face)


def box(art, font, caption=None):
    """Art in, framed 640x480 card out, transparent outside the bitten edge."""
    w, h = BOX
    if abs(art.width / art.height - w / h) > .01:
        raise Refused(f'art must be 4:3, got {art.width}x{art.height}')
    face = art.convert('RGB').resize((w * K, h * K), Image.LANCZOS)
    if caption:
        t, rows = layout(font, caption)
        draw = ImageDraw.Draw(face)
        y = h * (1 - BAND)
        draw.rectangle((0, y * K, w * K, h * K), TEAL)
        rows_at(draw, t, rows, (y + h - LINE) / 2)
    return framed(face)


def overlay(card):
    """The card and its shadow on a clear 1920x1080 frame, as straight alpha.
    Lay it with frame * (1 - a) + colour * a."""
    full = np.zeros((FRAME[1], FRAME[0], 4), np.float32)
    x, y = AT
    full[y:y + BOX[1], x:x + BOX[0]] = np.asarray(card, np.float32)
    m = full[..., 3] / 255
    moved = np.roll(m, (SHADOW['down'], SHADOW['right']), (0, 1))
    soft = Image.fromarray((moved * 255).astype(np.uint8)).filter(ImageFilter.GaussianBlur(SHADOW['blur']))
    shade = np.asarray(soft, np.float32) / 255 * SHADOW['strength']
    a = 1 - (1 - m) * (1 - shade * (1 - m))
    colour = full[..., :3] * (m / np.maximum(a, 1e-6))[..., None]
    out = np.dstack([colour, a * 255])
    return Image.fromarray(np.clip(out + .5, 0, 255).astype(np.uint8), 'RGBA')


# ---------- the image service ----------

class Executor:
    """fal through an Executor client command. The command owns the credentials."""

    def __init__(self, command, name):
        self.command, self.name = command, name

    def run(self, args, timeout):
        done = subprocess.run([self.command, *args], capture_output=True, text=True, timeout=timeout, stdin=subprocess.DEVNULL)
        if done.returncode:
            raise RuntimeError(f'the image service client exited {done.returncode}: {clean(done.stderr or done.stdout)}')
        return done.stdout

    def account(self):
        """The id of the one fal account with the configured name. Free, and nothing is sent if it's unclear."""
        try:
            spaces = json.loads(self.run(['search', 'fal'], 60))['namespaces']
            listed = [s['accounts'] for s in spaces if s['app'] == 'fal' and 'accounts' in s]
            found = {pair for text in listed for pair in re.findall(r'([\w.-]+): (acc_[\w-]+)', text)}
        except (ValueError, KeyError, TypeError):
            raise Refused('could not read the fal account list, so nothing was sent') from None
        ids = {i for name, i in found if name == self.name}
        if len(ids) != 1:
            names = ', '.join(sorted(name for name, _ in found)) or 'none'
            raise Refused(f'expected one fal account named {self.name}, found {len(ids)}. Listed: {names}. '
                          'Nothing was sent. Fix --account or the image service setup')
        return ids.pop()

    def generate(self, account, endpoint, body):
        """Paid."""
        with tempfile.NamedTemporaryFile('w', suffix='.json') as f:
            json.dump({'accountId': account, 'input': {'endpoint': endpoint, 'input': body}}, f)
            f.flush()
            return self.run(['call', 'tools.fal.images.generate_image', '--input-file', f.name], 600)

    def fetch(self, url):
        def allowed(u):
            u = urllib.parse.urlsplit(u)
            return u.scheme == 'https' and (u.hostname or '').endswith('.fal.media')
        if not allowed(url):
            raise RuntimeError('the reply points outside the image host')
        with urllib.request.urlopen(url, timeout=60) as r:
            if not allowed(r.url):
                raise RuntimeError('the image host redirected elsewhere')
            data = r.read(MAX_BYTES + 1)
        if len(data) > MAX_BYTES:
            raise RuntimeError('image is too large')
        return data


def clean(text):
    return re.sub(r'acc_[0-9a-fA-F-]+', 'acc_…', text).strip()[-300:]


def find(value, key):
    """The first `key` anywhere in a nested reply."""
    if isinstance(value, dict):
        if key in value:
            return value[key]
        value = list(value.values())
    if isinstance(value, list):
        for child in value:
            hit = find(child, key)
            if hit is not None:
                return hit
    return None


# ---------- the tools ----------

class Desk:
    """`work` holds one folder per clip. `style` is private: prompt.txt, callback.txt and font.ttf."""

    def __init__(self, work, style, service, alarm_usd=5., now=lambda: datetime.now(timezone.utc)):
        self.work, self.style, self.service = Path(work), Path(style), service
        self.alarm_usd, self.now = alarm_usd, now
        missing = [n for n in ('prompt.txt', 'callback.txt', 'font.ttf') if not (self.style / n).is_file()]
        if missing:
            raise ValueError(f'the style folder needs {", ".join(missing)}')
        self.font = self.style / 'font.ttf'
        self.work.mkdir(parents=True, exist_ok=True)

    def folder(self, clip, *card):
        for name, value in zip(('clip', 'card'), (clip, *card)):
            if not isinstance(value, str) or not SLUG.fullmatch(value):
                raise Refused(f'{name} must be lowercase letters, digits and dashes, 41 at most')
        return self.work.joinpath(clip, *card)

    def card_text(self, text):
        """A card's words as they will be drawn: [caption], or [title, figure]. Refuses what won't fit."""
        if not isinstance(text, list) or len(text) not in (1, 2):
            raise Refused('card text must be [caption] or [title, figure]')
        if len(text) == 1:
            caption = drawn(one_line('caption', text[0], 60))
            layout(self.font, caption)
            return [caption]
        title, figure = drawn(one_line('title', text[0], 60)), drawn(one_line('figure', text[1], 16))
        if re.fullmatch(r'\d+ ?- ?\d+', figure) and Type(self.font, TITLE).has('–'):
            figure = re.sub(' ?- ?', '–', figure)       # a score takes an en dash
        data_layout(self.font, title, figure)
        return [title, figure]

    def words_draft(self, clip, lines, cards=None):
        d = self.folder(clip)
        d.mkdir(parents=True, exist_ok=True)
        with locked(d):
            return approved.draft(d, lines, cards, self.card_text)

    def words_approve(self, clip, sha256, reference):
        d = self.folder(clip)
        approved.load(d)
        with locked(d):
            return approved.approve(d, sha256, reference, self.now())

    def planned(self, clip, card):
        d = self.folder(clip, card)
        if not (d / 'plan.json').is_file():
            raise Refused(f'no plan for {clip}/{card}; call card_plan first')
        return d, read(d / 'plan.json')

    def art(self, clip, card, pick):
        """A rendered image, checked against the hash saved when it was downloaded."""
        d, _ = self.planned(clip, card)
        if not (d / 'render.json').is_file():
            raise Refused(f'{clip}/{card} has no finished render; call card_render first')
        images = read(d / 'render.json')['images']
        if type(pick) is not int or not 1 <= pick <= len(images):
            raise Refused(f'pick must be 1 to {len(images)}')
        path = d / images[pick - 1]['file']
        if sha256(path.read_bytes()) != images[pick - 1]['sha256']:
            raise Refused(f'{path.name} changed after it was rendered; do not use it')
        return path, images[pick - 1]['sha256']

    def card_plan(self, clip, card, concept, scene=None, odd_detail=None, accent=None, clear_surface=None,
                  caption=None, callback_to=None, callback_pick=None, change=None):
        d = self.folder(clip, card)
        concept = one_line('concept', concept, 300)
        if caption is not None:
            [caption] = self.card_text([caption])
            approved.require(d.parent, [caption])
        if callback_to is None:
            if callback_pick is not None or change is not None:
                raise Refused('callback_pick and change need callback_to')
            fields = dict(scene=one_line('scene', scene, 900), odd_detail=one_line('odd_detail', odd_detail, 400),
                          accent=one_line('accent', accent, 120), clear_surface=one_line('clear_surface', clear_surface, 200))
            template, reference = 'prompt.txt', None
        else:
            if any(v is not None for v in (scene, odd_detail, accent, clear_surface)):
                raise Refused('a callback takes only change: everything else comes from the first card')
            _, digest = self.art(clip, callback_to, callback_pick)
            fields = dict(change=one_line('change', change, 900))
            template, reference = 'callback.txt', dict(card=callback_to, pick=callback_pick, sha256=digest)
        text = (self.style / template).read_text().strip()
        slots = set(re.findall(r'\{(\w+)\}', text))
        if slots != set(fields):
            raise ValueError(f'{template} must use exactly {sorted(fields)}')
        # One pass, so a brace inside a field is only ever text.
        prompt = re.sub(r'\{(\w+)\}', lambda m: fields[m[1]], text)
        plan = dict(clip=clip, card=card, concept=concept, caption=caption, **fields, reference=reference, prompt=prompt)
        d.mkdir(parents=True, exist_ok=True)
        with locked(d):
            if self.is_data(d):
                raise Refused(f'{clip}/{card} is a data card; use another card id')
            if (d / 'sent.json').exists():
                # The words are ours to fix for free. The picture is what was paid for.
                if sha256(prompt.encode()) != read(d / 'sent.json').get('prompt_sha256') or reference != read(d / 'plan.json')['reference']:
                    raise Refused(f'{clip}/{card} was already sent to render, so only its caption can change. '
                                  'Repeat the other fields exactly, or plan the new picture under a new card id')
                write(d / 'plan.json', plan)
                return dict(plan, note='caption saved; call card_composite again to redraw the card')
            write(d / 'plan.json', plan)
        return plan

    def reserve(self, key, usd, **more):
        """Log the estimate before sending. Returns the day, and a note if today's total passes the alarm line.
        It never stops a send. A half-made clip costs more than the overrun."""
        day = self.now().strftime('%Y-%m-%d')
        with open(self.work / 'spend.jsonl', 'a+') as f:
            fcntl.flock(f, fcntl.LOCK_EX)
            f.seek(0)
            rows = [json.loads(line) for line in f if line.strip()]
            total = usd + sum({r['key']: r['usd'] for r in rows if r['day'] == day}.values())
            over = total > self.alarm_usd + 1e-9
            self.log(f, day, key, usd, alarm_usd=self.alarm_usd, over=over, **more)
        return day, f'about ${total:.2f} spent today (UTC), past the ${self.alarm_usd:.2f} alarm line. Tell the owner' if over else None

    def settle(self, day, key, usd):
        with open(self.work / 'spend.jsonl', 'a') as f:
            fcntl.flock(f, fcntl.LOCK_EX)
            self.log(f, day, key, usd)

    @staticmethod
    def log(f, day, key, usd, **more):
        f.write(json.dumps(dict(day=day, key=key, usd=round(usd, 6), **more)) + '\n')
        f.flush()
        os.fsync(f.fileno())

    def card_render(self, clip, card, count=MAX_IMAGES, send=False):
        d, plan = self.planned(clip, card)
        if type(count) is not int or not 1 <= count <= MAX_IMAGES:
            raise Refused(f'count must be 1 to {MAX_IMAGES}')
        if type(send) is not bool:
            raise Refused('send must be true or false')
        if (d / 'render.json').is_file():
            return dict(read(d / 'render.json'), sent=False, note='already rendered; nothing was sent or charged')
        if (d / 'reply.json').is_file():
            return self.collect(d)          # paid for, but the download didn't finish
        if (d / 'sent.json').is_file():
            raise Refused(f'{clip}/{card} was sent and has no saved reply. It is still running, or it was lost and '
                          'may have been charged. Wait a few minutes, then check the image service before you plan a new card id')
        ref = plan['reference']
        endpoint = EDIT if ref else TEXT_TO_IMAGE
        usd = USD_2K[endpoint] * count
        request = dict(prompt=plan['prompt'], aspect_ratio='4:3', resolution='2K', output_format='png', num_images=count)
        if not send:
            return dict(sent=False, endpoint=endpoint, request=request, reference=ref, estimated_usd=round(usd, 2),
                        note='dry run; call again with send true to pay for it')
        approved.require(d.parent, [plan['caption']] if plan['caption'] else ())
        if ref:
            path, digest = self.art(clip, ref['card'], ref['pick'])
            if digest != ref['sha256']:
                raise Refused('the first card changed since this callback was planned; plan it again')
            jpeg = io.BytesIO()
            Image.open(path).convert('RGB').save(jpeg, 'JPEG', quality=95)
            request['image_urls'] = ['data:image/jpeg;base64,' + base64.b64encode(jpeg.getvalue()).decode()]
        account = self.service.account()
        key = f'{clip}/{card}'
        with locked(d):
            if (d / 'sent.json').exists():
                raise Refused(f'{clip}/{card} is already being rendered')
            if read(d / 'plan.json') != plan:
                raise Refused(f'the plan for {clip}/{card} changed while this render was starting. '
                              'Nothing was sent. Check the dry run again')
            day, note = self.reserve(key, usd)
            # From here a second caller is turned away and the prompt can't change, whatever happens to this one.
            write(d / 'sent.json', dict(at=self.now().isoformat(), day=day, key=key, endpoint=endpoint, count=count,
                                        estimated_usd=usd, spend_note=note, prompt_sha256=sha256(plan['prompt'].encode()),
                                        caption_sha256=sha256((plan['caption'] or '').encode())), durable=True)
        start = time.monotonic()
        try:
            reply = self.service.generate(account, endpoint, request)
        except Exception as e:
            raise Refused(f'the render call failed and may still have been charged: {clean(str(e))}. '
                          'It was not retried. Check the image service before planning a new card id') from e
        write(d / 'reply.json', dict(seconds=round(time.monotonic() - start, 1), reply=reply), durable=True)
        return self.collect(d)

    def collect(self, d):
        """Turn a saved, paid reply into checked files. Free, and safe to repeat."""
        sent, saved = read(d / 'sent.json'), read(d / 'reply.json')
        try:
            reply = json.loads(saved['reply'])
        except ValueError:
            reply = None
        images = [i['url'] for i in find(reply, 'images') or [] if isinstance(i, dict) and isinstance(i.get('url'), str)]
        if not images:
            raise Refused(f'the image service returned no image: {clean(saved["reply"])}. '
                          'It may still have been charged. Check the image service before you plan a new card id')
        cost = find(reply, 'cost')
        cost = float(cost) if type(cost) in (int, float) and cost >= 0 else None
        if cost is not None:
            self.settle(sent['day'], sent['key'], cost)
        files = []
        for i, url in enumerate(images[:MAX_IMAGES], 1):
            try:
                data = self.service.fetch(url)
                with Image.open(io.BytesIO(data)) as im:
                    im.load()
                    size = im.size
            except Exception as e:
                raise Refused(f'image {i} is paid for but did not download: {clean(str(e))}. '
                              'Call card_render again; it only repeats the download') from e
            name = f'art-{i}.png'
            write(d / name, data)
            files.append(dict(pick=i, file=name, sha256=sha256(data), width=size[0], height=size[1]))
        result = dict(folder=str(d), endpoint=sent['endpoint'], render_seconds=saved['seconds'],
                      estimated_usd=round(sent['estimated_usd'], 4), reported_usd=cost, spend_note=sent.get('spend_note'), images=files)
        write(d / 'render.json', result)
        return dict(result, sent=True)

    def card_sheet(self, clip, card):
        """Every candidate as a finished card, and small enough to test the silhouette."""
        d, plan = self.planned(clip, card)
        self.art(clip, card, 1)         # refuses if nothing is rendered yet
        tiles = []
        for n in range(1, len(read(d / 'render.json')['images']) + 1):
            path, _ = self.art(clip, card, n)
            with Image.open(path) as art:
                made = box(art, self.font, plan['caption'])
                small = art.convert('RGB').resize((160, 120), Image.LANCZOS)
            tile = Image.new('RGB', (BOX[0] + 172, BOX[1]), preview.BACK)
            tile.paste(made, (0, 0), made)
            tile.paste(small, (BOX[0] + 12, 0))
            tiles.append((f'pick {n}', tile))
        write(d / 'sheet.jpg', preview.jpeg(preview.grid(self.font, tiles, 2)))
        return dict(clip=clip, card=card, picks=len(tiles), sheet=str(d / 'sheet.jpg'))

    def card_preview(self, clip, cues):
        d = self.folder(clip)
        if not isinstance(cues, list) or not cues or not all(isinstance(c, dict) for c in cues):
            raise Refused('cues must be a list with at least one cue')
        for c in cues:
            self.folder(clip, c.get('card'))
        return preview.preview(d, self.style, self.font, FRAME, cues)

    def card_composite(self, clip, card, pick):
        path, digest = self.art(clip, card, pick)
        d, plan = self.planned(clip, card)
        sent = read(d / 'sent.json')
        if sha256(plan['prompt'].encode()) != sent.get('prompt_sha256'):
            raise Refused(f'the plan for {clip}/{card} is not the one that was rendered; do not use this card')
        text = [plan['caption']] if plan['caption'] else []
        agreed = approved.require(d.parent, text)
        with Image.open(path) as art:
            made = overlay(box(art, self.font, plan['caption']))
        changed = sha256((plan['caption'] or '').encode()) != sent.get('caption_sha256')
        with locked(d):
            return self.hand_over(d, made, 'photo', text, agreed, pick=pick, art_sha256=digest, caption_changed_after_render=changed)

    def card_data(self, clip, card, title, figure):
        d = self.folder(clip, card)
        text = self.card_text([title, figure])
        agreed = approved.require(d.parent, text)
        made = overlay(data_box(self.font, *text))
        d.mkdir(parents=True, exist_ok=True)
        with locked(d):
            if (d / 'plan.json').exists():
                raise Refused(f'{clip}/{card} is a photo card; use another card id')
            return self.hand_over(d, made, 'data', text, agreed)

    @staticmethod
    def is_data(d):
        return (d / 'card.json').is_file() and read(d / 'card.json').get('kind') == 'data'

    @staticmethod
    def hand_over(d, made, kind, text, agreed, **more):
        """Write what the renderer reads. README.md holds the contract; raise `contract` if it changes."""
        png = io.BytesIO()
        made.save(png, 'PNG')
        write(d / 'overlay.png', png.getvalue())
        result = dict(contract=1, clip=d.parent.name, card=d.name, kind=kind, text=text, words_sha256=agreed, overlay='overlay.png',
                      overlay_sha256=sha256(png.getvalue()), alpha='straight', frame=list(FRAME), box=[*AT, *BOX], **more)
        write(d / 'card.json', result)
        return dict(result, folder=str(d))
