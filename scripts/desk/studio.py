"""The rest of a desk clip: voice, camera, picture and final cut, on top of the card tools. See README.md.

voice_take -> voice_cut -> card_preview and desk_render, in either order -> producer_cut

Each step records the hashes of what it used, so a later step refuses a mix of old and new parts.
"""
import fcntl
import hashlib
import json
import os
import re
import tempfile
import time
from contextlib import contextmanager
from pathlib import Path

import approved
import final
import lipsync
import preview
import render
import voice
from cards import AT, FRAME, Desk
from common import Refused, caller_left, locked, read, sha256, write

MAX_FRAMES = 30 * 60 * 10
# For one voice_take. Many clients give up on a call after a minute and don't say so, so it answers before that.
MAX_TAKES, MAX_CALLS, MAX_SECONDS = 20, 40, 40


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
    def __init__(self, *args, voice=None, renderer=None, listener=None, **more):
        super().__init__(*args, **more)
        self.voice, self.renderer, self.listener = voice, renderer, listener

    def script(self, clip):
        """The clip's folder and its approved words, with their hash."""
        d = self.folder(clip)
        return d, *approved.agreed(d)

    # ---------- voice ----------

    @staticmethod
    def paid_for(d, n, text, said):
        """The takes of a line as it is approved now: the ones to pick from, and the ones that came back unusable."""
        good, bad = set(), set()
        for p in (d / 'voice').glob(f'{n}-*.json'):
            row = read(p)
            if (row['text'], row['said']) == (text, said):
                (bad if p.name.endswith('.reply.json') else good).add(row['take'])
        return sorted(good), sorted(bad - good)

    def next_take(self, d, n):
        """One past every take ever asked for, so a lost call's number and its line in the log are never reused."""
        head, log = f'{d.name}/voice/', self.work / 'spend.jsonl'
        asked = [json.loads(row)['key'] for row in log.read_text().splitlines() if row.strip()] if log.is_file() else []
        names = [p.name for p in (d / 'voice').glob(f'{n}-*')] + [key[len(head):] for key in asked if key.startswith(head)]
        return 1 + max((int(m[1]) for m in (re.match(rf'{n}-(\d+)', name) for name in names) if m), default=0)

    @staticmethod
    def keep(path):
        """Turn a saved, paid reply into a take. Free, and safe to repeat."""
        saved = read(path)
        sound, starts, ends = voice.timed(saved['text'], saved['said'], saved['spans'], saved['reply'])
        name = f'{saved["line"]}-{saved["take"]}'
        audio = path.with_name(f'{name}.audio')
        write(audio, sound)
        a, b = voice.edges(voice.pcm(audio))
        row = dict(line=saved['line'], take=saved['take'], seconds=round((b - a) / voice.RATE, 2))
        write(path.with_name(f'{name}.json'), dict(row, text=saved['text'], said=saved['said'], starts=starts, ends=ends,
                                                   audio_sha256=sha256(sound), words_sha256=saved['words_sha256']))
        path.unlink()
        return row

    def voice_take(self, clip, takes=4, lines=None, send=False):
        """`takes` is how many each line ends up with, so asking again fills the gaps and buys nothing twice."""
        d = self.folder(clip)
        if type(send) is not bool:
            raise Refused('send must be true or false')
        agreed, words = approved.agreed(d) if send else (None, approved.load(d))
        script = words['lines']
        if type(takes) is not int or not 1 <= takes <= MAX_TAKES:
            raise Refused(f'takes must be 1 to {MAX_TAKES}')
        wanted = list(range(1, len(script) + 1)) if lines is None else lines
        if not isinstance(wanted, list) or not wanted or len(set(wanted)) != len(wanted) or not all(type(n) is int and 1 <= n <= len(script) for n in wanted):
            raise Refused(f'lines must be different numbers from 1 to {len(script)}')
        given = {n: approved.given(script[n - 1]) for n in wanted}

        def short():
            """How many takes each line still needs. A reply that can't be used was paid for, so it counts."""
            return {n: max(0, takes - sum(map(len, self.paid_for(d, n, script[n - 1]['text'], given[n][0])))) for n in wanted}
        if not send:
            need = short()
            characters = sum(k * len(given[n][0]) for n, k in need.items())
            return dict(clip=clip, sent=False, takes=takes, lines=[dict(line=n, said=given[n][0], to_buy=need[n]) for n in wanted], calls=sum(need.values()),
                        characters=characters, estimated_usd=self.voice and round(characters * self.voice.usd / 1000, 4),
                        **({'note': f'one send makes at most {MAX_CALLS} calls; call again for the rest'} if sum(need.values()) > MAX_CALLS else {}))
        if self.voice is None:
            raise Refused('this server was started without --voice')
        (d / 'voice').mkdir(exist_ok=True)
        with making(d):
            made, unusable, calls, usd, spend_note, begun = [], [], 0, 0., None, time.monotonic()

            def take(path):
                try:
                    made.append(self.keep(path))
                except (Refused, RuntimeError) as e:
                    unusable.append(dict(line=read(path)['line'], why=str(e), saved=path.name))

            def stop(where, why):
                """What the owner paid for, and the alarm, survive a failure."""
                raise Refused(f'stopped {where}: {why}. {len(made)} new takes are saved in voice/. Calling again buys only what is still missing'
                              + (f'. {spend_note}' if spend_note else '')) from None
            for n in wanted:            # paid for earlier, but not usable then: look again, for free
                for k in self.paid_for(d, n, script[n - 1]['text'], given[n][0])[1]:
                    take(d / 'voice' / f'{n}-{k}.reply.json')
            failed = set()
            # Every line's first take before any line's second.
            for _, n in sorted((k, n) for n, need in short().items() for k in range(takes - need, takes)):
                if n in failed:
                    continue            # it would most likely fail the same way again
                if calls == MAX_CALLS or time.monotonic() - begun > MAX_SECONDS or caller_left():
                    break
                text, (said, spans) = script[n - 1]['text'], given[n]
                try:
                    approved.still(d, agreed)
                except Refused as e:
                    stop(f'before line {n}', e)
                k, cost = self.next_take(d, n), len(said) * self.voice.usd / 1000
                key = f'{clip}/voice/{n}-{k}'
                day, spend_note = self.reserve(key, cost, characters=len(said))
                calls, usd = calls + 1, usd + cost
                try:
                    reply = self.voice.speak(said, d / 'voice.log')
                except Refused as e:
                    self.settle(day, key, 0)
                    stop(f'at line {n}', e)
                except RuntimeError as e:
                    stop(f'at line {n}', f'{e}. That call may still have been charged')
                path = d / 'voice' / f'{n}-{k}.reply.json'
                write(path, dict(line=n, take=k, text=text, said=said, spans=spans, words_sha256=agreed, reply=reply), durable=True)
                bad = len(unusable)
                take(path)
                if len(unusable) > bad:
                    failed.add(n)
            left = [dict(line=n, takes=k) for n, k in short().items() if k]
        notes = ([f'{u["saved"]} is paid for but can\'t be used: {u["why"]}. It counts as one of that line\'s takes. Ask for one more to try again; if that fails too, reword or respell the line'
                  for u in unusable] + (['call again with the same arguments for the takes still missing'] if any(row['line'] not in failed for row in left) else [])
                 + ([] if calls else ['nothing new was sent or charged']))
        return dict(clip=clip, sent=calls > 0, made=made, still_missing=left, calls=calls, estimated_usd=round(usd, 4), spend_note=spend_note,
                    notes=notes, folder=str(d / 'voice'))

    def voice_cut(self, clip, picks, tail_seconds=.47):
        d, agreed, words = self.script(clip)
        script = words['lines']
        numbers(picks, ('take', (int,), 1, 10 ** 6, True), ('gap_seconds', (int, float), 0, 10, True))
        numbers([dict(tail_seconds=tail_seconds)], ('tail_seconds', (int, float), .1, 10, True))
        if len(picks) != len(script):
            raise Refused(f'give one pick for each of the {len(script)} approved lines, in order')
        laid, used = [], []
        for n, (line, pick) in enumerate(zip(script, picks), 1):
            text, given = line['text'], approved.given(line)[0]
            path = d / 'voice' / f'{n}-{pick["take"]}.json'
            if not path.is_file():
                raise Refused(f'line {n} has no take {pick["take"]}; call voice_take')
            t = read(path)
            if t['text'] != text:
                raise Refused(f'line {n} take {pick["take"]} says {t["text"]!r}, not the approved {text!r}; take it again')
            if t['said'] != given:
                raise Refused(f'line {n} take {pick["take"]} was made from {t["said"]!r}, but the approved words give the voice {given!r}; take it again')
            sound = path.with_suffix('.audio')
            if sha256(sound.read_bytes()) != t['audio_sha256']:
                raise Refused(f'line {n} take {pick["take"]} changed after it was saved; pick another or take it again')
            laid.append((voice.pcm(sound), text, t['starts'], t['ends'], pick['gap_seconds']))
            used.append(dict(line=n, take=pick['take'], gap_seconds=pick['gap_seconds'], audio_sha256=t['audio_sha256'],
                             **({'said': t['said']} if t['said'] != text else {})))
        track, timing = voice.lay(laid, tail_seconds)
        if timing['frames'] > MAX_FRAMES:
            raise Refused(f'the clip would run {timing["frames"] / preview.FPS:.0f} s; ten minutes is the most')
        preview.checked(json.loads(json.dumps(timing)), script)         # refuse before the last good cut is touched
        sound = voice.wav(track)
        with making(d), locked(d):
            same = (d / 'mix.wav').is_file() and (d / 'mix.wav').read_bytes() == sound and (d / 'timing.json').is_file() and read(d / 'timing.json') == timing
            moved = [] if same else aside(d, 'cues.json', 'preview.jpg', 'shot.mjpg', 'shot.json', 'clip.mp4', 'clip.json', 'check.jpg')
            write(d / 'mix.wav', sound)
            write(d / 'timing.json', timing)
            write(d / 'voice.json', dict(contract=1, words_sha256=agreed, picks=used, tail_seconds=tail_seconds, mix_sha256=sha256(sound)))
        return dict(clip=clip, frames=timing['frames'], seconds=round(timing['frames'] / preview.FPS, 2),
                    lines=[dict(line=n, starts=line['starts'][0], ends=line['ends'][-1]) for n, line in enumerate(timing['lines'], 1)],
                    listen_for=self.listen_for(script, used), set_aside=moved, mix=str(d / 'mix.wav'), timing=str(d / 'timing.json'))

    @staticmethod
    def listen_for(script, picks):
        """The lines nobody can check without listening, because the voice was given other letters."""
        return [dict(line=p['line'], approved=script[p['line'] - 1]['text'], voice_was_given=p['said']) for p in picks if 'said' in p]

    # ---------- picture ----------

    def desk_render(self, clip, moves, eyes_open=None, ears=None, seed=19, hands=True):
        d, agreed, words = self.script(clip)
        when = [('line', (int,), 0, 10 ** 6, True), ('extra_seconds', (int, float), -2, 10, False), ('until_line', (int,), 1, 10 ** 6, False)]
        numbers(moves, *when)
        numbers([dict(seed=seed)], ('seed', (int,), 0, 2 ** 31, True))
        if not moves or not all(m.get('shot') in render.SHOTS and m.get('creep_to', 'desk') in render.SHOTS for m in moves):
            raise Refused(f'every move needs a shot, and shots are {", ".join(render.SHOTS)}')
        if not all(m.get('move') in render.EARS and m.get('ear', 'both') in ('left', 'right', 'both') for m in numbers(ears or [], *when)):
            raise Refused(f'every ears entry needs a move, one of {", ".join(render.EARS)}; ear is left, right or both')
        with making(d):
            frames, lines = preview.timing(d, words['lines'])
            rows, track = render.camera(moves, frames, lines)
            open_eyes = render.holds(numbers(eyes_open or [], *when), frames, lines)
            settings = read(self.style / 'settings.json') if (self.style / 'settings.json').is_file() else {}
            settings = {**settings, 'setup_shot': False, **({} if hands else {'talking_gestures': False})}
            if ears and settings.get('new_ears') is not True:
                raise Refused('only the new ears can move on cue. The style folder\'s settings.json has to say "new_ears": true')
            ear_rows, ear_track = render.ears(ears, frames, lines) if ears else ([], None)
            render.ears_in_shot(ear_rows, rows)
            if not (d / 'mix.wav').is_file():
                raise Refused(f'{clip} has no mix.wav; call voice_cut')
            take = render.take(voice.samples(d / 'mix.wav'), frames, track, open_eyes, seed, settings, ear_track)
            if self.renderer is None:
                raise Refused('this server was started without --renderer')
            with tempfile.TemporaryDirectory(dir=d, prefix='.render-') as tmp:
                tmp = Path(tmp)
                write(tmp / 'take.json', take)
                device = self.renderer.draw(tmp / 'take.json', tmp / 'out', FRAME, d / 'render.log', 300 + frames)
                if not (tmp / 'out/frames.mjpg').is_file() or not (tmp / 'out/trace.jsonl').is_file():
                    raise RuntimeError('the render command left no frames.mjpg and trace.jsonl')
                blinks, late = render.blinks(tmp / 'out/trace.jsonl', frames, open_eyes)
                made = dict(contract=1, clip=clip, frames=frames, moves=rows, eyes_open=open_eyes, blinks=blinks, shut_in_hold=late,
                            ears=ear_rows, seed=seed, hands=hands,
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
        d, agreed, words = self.script(clip)       # everything the film is credited to comes from this one read
        if no_cards and words['cards']:
            raise Refused(f'the approved words for {clip} include card text, so this is not a clip without cards. '
                          'Call card_preview, or get an OK on words with no cards')
        with making(d):
            frames, _ = preview.timing(d, words['lines'])
            for name, maker in (('voice.json', 'voice_cut'), ('shot.json', 'desk_render'), ('shot.mjpg', 'desk_render')):
                if not (d / name).is_file():
                    raise Refused(f'{clip} has no {name}; call {maker}')
            shot, said = read(d / 'shot.json'), read(d / 'voice.json')
            for name, key in (('mix.wav', 'mix_sha256'), ('timing.json', 'timing_sha256'), ('shot.mjpg', 'shot_sha256')):
                if digest(d / name) != shot[key]:
                    raise Refused(f'the shot was not made from this {name}, or it changed since; call desk_render again')
            if said['mix_sha256'] != shot['mix_sha256']:
                raise Refused('mix.wav is not the one voice_cut wrote; call voice_cut again')
            for line, pick in zip(words['lines'], said['picks']):
                if pick.get('said', line['text']) != approved.given(line)[0]:
                    raise Refused(f'line {pick["line"]} was voiced from {pick.get("said", line["text"])!r}, which is not approved now; take it again')
            show, digests, texts, pictures = [], {}, {}, {}
            if (d / 'cues.json').is_file():
                if no_cards:
                    raise Refused(f'{clip} has cues.json, so it has cards; leave no_cards out')
                cues = read(d / 'cues.json')
                if cues.get('contract') != 1 or (cues['clip'], cues['fps'], cues['frames']) != (clip, preview.FPS, frames):
                    raise Refused('cues.json is for another cut; call card_preview again')
                show = cues['show']
                for name in dict.fromkeys(row[0] for row in show):
                    self.folder(clip, name)
                    card, rgba = preview.finished(d, name)
                    digests[name], texts[name] = card['overlay_sha256'], card['text']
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
            ear_moves = shot.get('ears', [])        # a shot from before he had ear moves has none
            looks |= {n: f'{ear} ear{"s" * (ear == "both")} {move}' for move, ear, _, _, n in ear_moves}
            looks |= {n: f'{name} {word}' for name, a, b, how in show
                      for word, n in (('in', a), *([('sliding', a + 2), ('landed', a + final.SLIDE)] if how == 'slide' else []), ('out', b)) if n <= b}
            fd, tmp = tempfile.mkstemp(dir=d, prefix='.tmp-')
            os.close(fd)
            try:
                tiles = final.assemble(d / 'shot.mjpg', d / 'mix.wav', tmp, d / 'cut.log', frames, FRAME, show, pictures, looks)
                drift = final.inspect(tmp, d / 'cut.log', frames, FRAME)
                os.chmod(tmp, 0o644)
                made = dict(contract=1, clip=clip, sha256=digest(tmp), frames=frames, seconds=round(frames / preview.FPS, 2), sound_off_by=drift,
                            device=shot['device'], words_sha256=agreed, approval=words['approval']['reference'],
                            cards=[dict(card=name, text=texts[name], first=a, last=b, how=how, overlay_sha256=digests[name]) for name, a, b, how in show],
                            approved_but_not_shown=[c['text'] for c in words['cards'] if c['text'] not in texts.values()],
                            moves=shot['moves'], ears=ear_moves, blinks=shot['blinks'], shut_in_hold=shot['shut_in_hold'],
                            listen_for=self.listen_for(words['lines'], said['picks']), shot_sha256=shot['shot_sha256'], mix_sha256=shot['mix_sha256'])
                with locked(d):         # words_draft and words_approve wait for this lock too
                    approved.still(d, agreed)
                    aside(d, 'clip.mp4', 'clip.json')
                    os.replace(tmp, d / 'clip.mp4')
                    write(d / 'clip.json', made)
                    write(d / 'check.jpg', preview.jpeg(preview.grid(self.font, [(f'{looks[n]}: frame {n}, {n / preview.FPS:.2f} s', tiles[n]) for n in sorted(tiles)], 3)))
            finally:
                Path(tmp).unlink(missing_ok=True)
        return dict(made, film=str(d / 'clip.mp4'), check=str(d / 'check.jpg'))

    # ---------- does the mouth keep time ----------

    def review_lipsync(self, clip=None, film=None, timing=None, driver=None, out=None, judge=False, audio_delay_ms=0, section_seconds=2, mouth=None, **limits):
        """A clip made here, or any film by its path."""
        if (clip is None) == (film is None):
            raise Refused('give a clip name or the path of a film, not both')
        if type(judge) is not bool:
            raise Refused('judge must be true or false')
        if not set(limits) <= set(lipsync.LIMITS):
            raise Refused(f'limits are {", ".join(lipsync.LIMITS)}')
        numbers([dict(limits, audio_delay_ms=audio_delay_ms, section_seconds=section_seconds)], ('audio_delay_ms', (int, float), -lipsync.SEARCH, lipsync.SEARCH, True),
                ('section_seconds', (int, float), 1, 60, True), *((k, (int, float), 0, lipsync.SEARCH, False) for k in lipsync.LIMITS))
        if judge and self.listener is None:
            raise Refused('this server was started without --judge-url')
        rest = dict(section_seconds=section_seconds, mouth=mouth, listener=self.listener if judge else None, limits=limits, audio_delay_ms=audio_delay_ms)
        if film is not None:
            folder = Path(out or Path(film).parent)
            got = lipsync.review(film, timing, driver, folder, **rest)
        else:
            d = self.folder(clip)
            folder, own = Path(out or d), d / 'timing.json'
            if not (d / 'clip.mp4').is_file():
                raise Refused(f'{clip} has no clip.mp4; call producer_cut')
            with making(d):
                got = lipsync.review(d / 'clip.mp4', timing or (own if own.is_file() else None), driver, folder, **rest)
        files = got.pop('files')
        return dict(got, **{k: name and str(folder / name) for k, name in files.items()})
