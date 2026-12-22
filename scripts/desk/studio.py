"""The rest of a desk clip: voice, camera, picture and final cut, on top of the card tools. See README.md.

voice_take -> voice_cut -> card_preview and desk_render, in either order -> producer_cut

Each step records the hashes of what it used, so a later step refuses a mix of old and new parts.
"""
import fcntl
import hashlib
import os
import tempfile
from contextlib import contextmanager
from pathlib import Path

import approved
import final
import preview
import render
import voice
from cards import AT, FRAME, Desk
from common import Refused, locked, read, sha256, write

MAX_TAKES, MAX_FRAMES = 8, 30 * 60 * 10


def digest(path):
    """A big file's hash, without holding it all in memory."""
    with open(path, 'rb') as f:
        return hashlib.file_digest(f, 'sha256').hexdigest()


@contextmanager
def making(folder):
    """One long job at a time on a clip. A second caller is told, not queued."""
    with open(folder / '.making', 'a') as f:
        try:
            fcntl.flock(f, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            raise Refused(f'{folder.name} is already being worked on; wait for that call to finish') from None
        yield


def aside(folder, *names):
    """Keep one older copy instead of deleting. Returns what moved."""
    moved = [n for n in names if (folder / n).exists()]
    for n in moved:
        os.replace(folder / n, folder / f'old-{n}')
    return moved


def numbers(rows, *fields):
    """MCP clients that skip the schema still get a plain refusal."""
    if not isinstance(rows, list) or not all(isinstance(r, dict) for r in rows):
        raise Refused('expected a list of entries')
    for r in rows:
        for name, kinds, low, high, needed in fields:
            if name not in r and not needed:
                continue
            v = r.get(name)
            if type(v) not in kinds or not low <= v <= high:
                raise Refused(f'{name} must be a number from {low} to {high}')
    return rows


class Studio(Desk):
    def __init__(self, *args, voice=None, renderer=None, **more):
        super().__init__(*args, **more)
        self.voice, self.renderer = voice, renderer

    def script(self, clip):
        """The clip's folder and its approved lines."""
        d = self.folder(clip)
        return d, approved.require(d), [line['text'] for line in approved.load(d)['lines']]

    # ---------- voice ----------

    def voice_take(self, clip, takes=4, lines=None, respell=None, send=False):
        d = self.folder(clip)
        script = [line['text'] for line in approved.load(d)['lines']]
        if type(takes) is not int or not 1 <= takes <= MAX_TAKES:
            raise Refused(f'takes must be 1 to {MAX_TAKES}')
        if type(send) is not bool:
            raise Refused('send must be true or false')
        wanted = list(range(1, len(script) + 1)) if lines is None else lines
        if not isinstance(wanted, list) or not wanted or len(set(wanted)) != len(wanted) or not all(type(n) is int and 1 <= n <= len(script) for n in wanted):
            raise Refused(f'lines must be different numbers from 1 to {len(script)}')
        swaps = numbers(respell or [], ('line', (int,), 1, len(script), True))
        stray = [s['line'] for s in swaps if s['line'] not in wanted]
        if stray:
            raise Refused(f'line {stray[0]} has a respelling but is not being taken')
        said = {n: voice.respell(script[n - 1], [s for s in swaps if s['line'] == n]) for n in wanted}
        plan = dict(clip=clip, takes=takes, lines=[dict(line=n, said=said[n][0]) for n in wanted],
                    characters=takes * sum(len(s) for s, _ in said.values()))
        if not send:
            return dict(plan, sent=False)
        agreed = approved.require(d)
        if self.voice is None:
            raise Refused('this server was started without --voice')
        (d / 'voice').mkdir(exist_ok=True)
        with making(d):
            last = {n: max([int(p.stem.split('-')[1]) for p in (d / 'voice').glob(f'{n}-*.json')], default=0) for n in wanted}
            made = []
            for k in range(1, takes + 1):
                for n in wanted:
                    text, spans = said[n]
                    try:
                        sound, starts, ends = voice.timed(script[n - 1], text, spans, self.voice.speak(text))
                    except Exception as e:
                        raise Refused(f'stopped at line {n}: {e}. {len(made)} takes are saved in voice/; that one may still have been charged. '
                                      'Fix the cause, then call again for the lines that are short') from e
                    name = f'{n}-{last[n] + k}'
                    write(d / 'voice' / f'{name}.audio', sound)
                    x = voice.pcm(d / 'voice' / f'{name}.audio')
                    a, b = voice.edges(x)
                    row = dict(line=n, take=last[n] + k, seconds=round((b - a) / voice.RATE, 2))
                    write(d / 'voice' / f'{name}.json', dict(row, text=script[n - 1], said=text, starts=starts, ends=ends, audio_sha256=sha256(sound), words_sha256=agreed))
                    made.append(row)
        return dict(plan, sent=True, made=made, folder=str(d / 'voice'))

    def voice_cut(self, clip, picks, tail_seconds=.47):
        d, agreed, script = self.script(clip)
        numbers(picks, ('take', (int,), 1, 10 ** 6, True), ('gap_seconds', (int, float), 0, 10, True))
        numbers([dict(tail_seconds=tail_seconds)], ('tail_seconds', (int, float), .1, 10, True))
        if len(picks) != len(script):
            raise Refused(f'give one pick for each of the {len(script)} approved lines, in order')
        laid, used = [], []
        for n, (text, pick) in enumerate(zip(script, picks), 1):
            path = d / 'voice' / f'{n}-{pick["take"]}.json'
            if not path.is_file():
                raise Refused(f'line {n} has no take {pick["take"]}; call voice_take')
            t = read(path)
            if t['text'] != text:
                raise Refused(f'line {n} take {pick["take"]} says {t["text"]!r}, not the approved {text!r}; take it again')
            sound = path.with_suffix('.audio')
            if sha256(sound.read_bytes()) != t['audio_sha256']:
                raise Refused(f'line {n} take {pick["take"]} changed after it was saved; pick another or take it again')
            laid.append((voice.pcm(sound), text, t['starts'], t['ends'], pick['gap_seconds']))
            used.append(dict(line=n, take=pick['take'], gap_seconds=pick['gap_seconds'], audio_sha256=t['audio_sha256'],
                             **({'said': t['said']} if t['said'] != text else {})))
        track, timing = voice.lay(laid, tail_seconds)
        if timing['frames'] > MAX_FRAMES:
            raise Refused(f'the clip would run {timing["frames"] / preview.FPS:.0f} s; ten minutes is the most')
        sound = voice.wav(track)
        with making(d), locked(d):
            same = (d / 'mix.wav').is_file() and (d / 'mix.wav').read_bytes() == sound and (d / 'timing.json').is_file() and read(d / 'timing.json') == timing
            moved = [] if same else aside(d, 'cues.json', 'preview.jpg', 'shot.mjpg', 'shot.json', 'clip.mp4', 'clip.json', 'check.jpg')
            write(d / 'mix.wav', sound)
            write(d / 'timing.json', timing)
            write(d / 'voice.json', dict(contract=1, words_sha256=agreed, picks=used, tail_seconds=tail_seconds, mix_sha256=sha256(sound)))
        preview.timing(d, approved.load(d)['lines'])        # what we wrote is what the next tools accept
        return dict(clip=clip, frames=timing['frames'], seconds=round(timing['frames'] / preview.FPS, 2),
                    lines=[dict(line=n, starts=line['starts'][0], ends=line['ends'][-1]) for n, line in enumerate(timing['lines'], 1)],
                    listen_for=[u['said'] for u in used if 'said' in u], set_aside=moved, mix=str(d / 'mix.wav'), timing=str(d / 'timing.json'))

    # ---------- picture ----------

    def desk_render(self, clip, moves, eyes_open=None, seed=19, hands=True):
        d, agreed, _ = self.script(clip)
        when = [('line', (int,), 0, 10 ** 6, True), ('extra_seconds', (int, float), -2, 10, False), ('until_line', (int,), 1, 10 ** 6, False)]
        numbers(moves, *when)
        numbers([dict(seed=seed)], ('seed', (int,), 0, 2 ** 31, True))
        if not moves or not all(m.get('shot') in render.SHOTS and m.get('creep_to', 'desk') in render.SHOTS for m in moves):
            raise Refused(f'every move needs a shot, and shots are {", ".join(render.SHOTS)}')
        with making(d):
            frames, lines = preview.timing(d, approved.load(d)['lines'])
            rows, track = render.camera(moves, frames, lines)
            open_eyes = render.holds(numbers(eyes_open or [], *when), frames, lines)
            settings = read(self.style / 'settings.json') if (self.style / 'settings.json').is_file() else {}
            settings = {**settings, 'setup_shot': False, **({} if hands else {'talking_gestures': False})}
            if not (d / 'mix.wav').is_file():
                raise Refused(f'{clip} has no mix.wav; call voice_cut')
            take = render.take(voice.samples(d / 'mix.wav'), frames, track, open_eyes, seed, settings)
            if self.renderer is None:
                raise Refused('this server was started without --renderer')
            with tempfile.TemporaryDirectory(dir=d, prefix='.render-') as tmp:
                tmp = Path(tmp)
                write(tmp / 'take.json', take)
                device = self.renderer.draw(tmp / 'take.json', tmp / 'out', FRAME, d / 'render.log', 300 + frames)
                if not (tmp / 'out/frames.mjpg').is_file() or not (tmp / 'out/trace.jsonl').is_file():
                    raise RuntimeError('the render command left no frames.mjpg and trace.jsonl')
                blinks, late = render.blinks(tmp / 'out/trace.jsonl', frames, open_eyes)
                made = dict(contract=1, clip=clip, frames=frames, moves=rows, eyes_open=open_eyes, blinks=blinks, shut_in_hold=late, seed=seed, hands=hands,
                            settings=take['settings'], device=device, words_sha256=agreed, mix_sha256=digest(d / 'mix.wav'),
                            timing_sha256=digest(d / 'timing.json'), shot_sha256=digest(tmp / 'out/frames.mjpg'))
                with locked(d):
                    aside(d, 'shot.mjpg', 'shot.json')
                    os.replace(tmp / 'out/frames.mjpg', d / 'shot.mjpg')
                    write(d / 'shot.json', made)
        note = {'note': f'he blinks on frames {late} inside a hold. Start the hold later, or try another seed'} if late else {}
        return dict({k: v for k, v in made.items() if k != 'settings'}, shot=str(d / 'shot.mjpg'), **note)

    # ---------- the finished clip ----------

    def producer_cut(self, clip, no_cards=False):
        d, agreed, _ = self.script(clip)
        with making(d):
            frames, _ = preview.timing(d, approved.load(d)['lines'])
            for name, maker in (('voice.json', 'voice_cut'), ('shot.json', 'desk_render'), ('shot.mjpg', 'desk_render')):
                if not (d / name).is_file():
                    raise Refused(f'{clip} has no {name}; call {maker}')
            shot, said = read(d / 'shot.json'), read(d / 'voice.json')
            for name, key in (('mix.wav', 'mix_sha256'), ('timing.json', 'timing_sha256'), ('shot.mjpg', 'shot_sha256')):
                if digest(d / name) != shot[key]:
                    raise Refused(f'the shot was not made from this {name}, or it changed since; call desk_render again')
            if said['mix_sha256'] != shot['mix_sha256']:
                raise Refused('mix.wav is not the one voice_cut wrote; call voice_cut again')
            show, digests, pictures = [], {}, {}
            if (d / 'cues.json').is_file():
                if no_cards:
                    raise Refused(f'{clip} has cues.json, so it has cards; leave no_cards out')
                cues = read(d / 'cues.json')
                if cues.get('contract') != 1 or (cues['clip'], cues['fps'], cues['frames']) != (clip, preview.FPS, frames):
                    raise Refused('cues.json is for another cut; call card_preview again')
                show = cues['show']
                for name in dict.fromkeys(row[0] for row in show):
                    self.folder(clip, name)
                    digests[name], rgba = preview.finished(d, name)
                    if digests[name] != cues['overlays'].get(name):
                        raise Refused(f'{clip}/{name} changed after its cue was set; call card_preview again')
                    pictures[name] = final.Card(rgba, FRAME[0] - AT[0])
                hit = final.clash(show, shot['moves'])
                if hit:
                    raise Refused(f'{hit[0]} is still up on frame {hit[1]}, when the camera is on {hit[2]}. Clear the card first, or move the camera later')
            elif not no_cards:
                raise Refused(f'{clip} has no cues.json; call card_preview, or pass no_cards if this clip has none')
            looks = {0: 'first', frames - 1: 'last'}
            looks |= {n: f'{shot_} from here' for shot_, n, _, _ in shot['moves'][1:]}
            looks |= {n: 'eyes open, middle' for n in ((a + b) // 2 for a, b in shot['eyes_open'])}
            looks |= {n: f'{name} {word}' for name, a, b, how in show
                      for word, n in (('in', a), *([('sliding', a + 2), ('landed', a + final.SLIDE)] if how == 'slide' else []), ('out', b)) if n <= b}
            fd, tmp = tempfile.mkstemp(dir=d, prefix='.tmp-')
            os.close(fd)
            try:
                tiles = final.assemble(d / 'shot.mjpg', d / 'mix.wav', tmp, d / 'cut.log', frames, FRAME, show, pictures, looks)
                drift = final.inspect(tmp, frames, FRAME)
                os.chmod(tmp, 0o644)
                texts = {name: read(d / name / 'card.json')['text'] for name in digests}
                made = dict(contract=1, clip=clip, sha256=digest(tmp), frames=frames, seconds=round(frames / preview.FPS, 2), sound_off_by=drift,
                            device=shot['device'], words_sha256=agreed, approval=approved.load(d)['approval']['reference'],
                            cards=[dict(card=name, text=texts[name], first=a, last=b, how=how, overlay_sha256=digests[name]) for name, a, b, how in show],
                            moves=shot['moves'], blinks=shot['blinks'], shut_in_hold=shot['shut_in_hold'],
                            listen_for=[p['said'] for p in said['picks'] if 'said' in p], shot_sha256=shot['shot_sha256'], mix_sha256=shot['mix_sha256'])
                with locked(d):
                    aside(d, 'clip.mp4', 'clip.json')
                    os.replace(tmp, d / 'clip.mp4')
                    write(d / 'clip.json', made)
                    write(d / 'check.jpg', preview.jpeg(preview.grid(self.font, [(f'{looks[n]}: frame {n}, {n / preview.FPS:.2f} s', tiles[n]) for n in sorted(tiles)], 3)))
            finally:
                Path(tmp).unlink(missing_ok=True)
        return dict(made, film=str(d / 'clip.mp4'), check=str(d / 'check.jpg'))
