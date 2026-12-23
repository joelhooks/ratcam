# /// script
# requires-python = ">=3.11"
# dependencies = ["mcp==1.30.0", "numpy>=1.24", "pillow>=10.1"]
# ///
"""Run `uv run scripts/desk/test_lipsync.py`. No network: the films are drawn here and the judge is a fake on this machine."""
import base64
import contextlib
import http.server
import io
import json
import subprocess
import tempfile
import threading
import unittest
from pathlib import Path
from unittest import mock

import numpy as np
from mcp.shared.memory import create_connected_server_and_client_session
from PIL import Image

import hear
import lipsync
from cards import Refused
from common import read, write
from server import application
from studio import Studio
from test_cards import Case

FPS, SECONDS, RATE = 30, 10, 48000
SIZE = 640, 360
FRAME = 1000 / FPS


def syllables(seed=3):
    """[(start, end)] in seconds: uneven bursts with a rest now and then, like speech."""
    rng, at, out = np.random.default_rng(seed), .5, []
    while at < SECONDS - 1:
        long = rng.uniform(.09, .24)
        out.append((at, at + long))
        at += long + rng.uniform(.05, .16) + (.5 if rng.random() < .12 else 0)
    return out


def openness(t, talk):
    """How open the mouth is at each time: a smooth hump for each syllable."""
    return np.max([np.where((t > a) & (t < b), np.sin(np.pi * np.clip((t - a) / (b - a), 0, 1)), 0) for a, b in talk], 0)


def film(path, early=0., mouth=None, stretch=1., still=False, seed=3, slip=None, cut=None, turned=False, mute=None):
    """A face with a mouth that opens for each syllable, and a buzz `early` ms before it. `stretch` makes the sound drift.

    `slip` is (from, to, ms): the sound in that stretch is that much earlier. `cut` is a second at which the picture jumps to
    another framing. `mute` is (from, to): no sound there. `turned` stores it on its side with a note to turn it back, as a phone does."""
    talk, n = syllables(seed), FPS * SECONDS
    t = np.arange(RATE * SECONDS) / RATE
    when = (t + early / 1000) * stretch
    if slip:
        when = np.where((t >= slip[0]) & (t < slip[1]), when + slip[2] / 1000, when)
    said = openness(when, talk)
    if mute:
        said = np.where((t >= mute[0]) & (t < mute[1]), 0, said)
    noise = np.random.default_rng(1)
    sound = said * (.25 * np.sign(np.sin(2 * np.pi * 140 * t)) + .1 * noise.standard_normal(len(t)))
    raw = path.with_suffix('.pcm')
    raw.write_bytes((np.clip(sound, -1, 1) * 32767).astype('<i2').tobytes())
    if mouth is None:
        mouth = openness(np.arange(n) / FPS, talk)
    w, h = SIZE
    yy, xx = np.mgrid[:h, :w]
    face = 150 + 25 * np.sin(xx / 9) * np.cos(yy / 7)
    p = subprocess.Popen(['ffmpeg', '-v', 'error', '-y', '-f', 'rawvideo', '-pix_fmt', 'gray', '-s', f'{w}x{h}', '-framerate', str(FPS), '-i', '-',
                          '-f', 's16le', '-ar', str(RATE), '-ac', '1', '-i', str(raw), '-map', '0:v', '-map', '1:a',
                          *(['-vf', 'transpose=clock'] if turned else []), '-c:v', 'libx264', '-preset', 'ultrafast', '-pix_fmt', 'yuv420p', '-c:a', 'aac', str(path)], stdin=subprocess.PIPE)
    for i in range(n):
        sway = 6 * np.sin(i / 40)
        g = face + noise.normal(0, 3, face.shape)
        g[(xx - 200) ** 2 + (yy - 120) ** 2 < 18 ** 2] = 20                      # an eye that never moves
        if still is False or still is not True and i < still * FPS:
            g[((xx - 330 - sway) / 42) ** 2 + ((yy - 250) / (1 + 24 * mouth[i])) ** 2 < 1] = 15
        if cut and i >= cut * FPS:
            g = np.roll(g, 160, 1) + 30 * (np.roll(g, 160, 1) > 60)
        p.stdin.write(np.clip(g, 0, 255).astype(np.uint8).tobytes())
    p.stdin.close()
    assert p.wait() == 0
    if turned:
        flat = path.with_name('flat-' + path.name)
        path.rename(flat)
        subprocess.run(['ffmpeg', '-v', 'error', '-y', '-display_rotation:v:0', '90', '-i', str(flat), '-c', 'copy', str(path)], check=True)
    return path


def reply(first, last, verdict='in_sync', **over):
    said = dict(heard=[dict(words='hello', starts=.5, ends=.9, mouth_opens=.55, mouth_rests=.9)], worst=[dict(at=1., what='a late B')], overall=verdict, summary='Fine.',
                seconds=[dict(second=s, verdict=verdict, why='it | fits') for s in range(first, last + 1)])
    return {**dict(status='completed', model=hear.MODEL, usage=dict(input_tokens=5), output=[
        dict(type='reasoning'), dict(type='message', content=[dict(type='output_text', text=json.dumps(said))])]), **over}


class Judge(http.server.BaseHTTPRequestHandler):
    def do_POST(self):
        self.server.asked.append((self.headers, json.loads(self.rfile.read(int(self.headers['Content-Length'])))))
        status, body = self.server.says
        self.send_response(status)
        if status == 302:
            self.send_header('Location', '/elsewhere')
        if self.server.cut_short:
            self.send_header('Content-Length', '999999')
        self.end_headers()
        self.wfile.write(json.dumps(body).encode())

    def log_message(self, *_):
        pass


class LipSync(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        tmp = tempfile.TemporaryDirectory()
        cls.addClassCleanup(tmp.cleanup)
        cls.films = Path(tmp.name)
        cls.good = film(cls.films / 'good.mp4')

    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.out = Path(tmp.name)

    def look(self, path, **kw):
        return lipsync.review(path, out=self.out, **kw)['measured']

    def text(self, kind='md'):
        """The report written last."""
        return max((p for p in self.out.glob(f'lipsync-*.{kind}') if 'judge' not in p.name), key=lambda p: p.stat().st_mtime_ns).read_text()

    # ---------- the number ----------

    def test_no_shift_passes(self):
        got = self.look(self.good)
        self.assertLess(abs(got['offset_ms']), FRAME)
        self.assertEqual((got['verdict'], got['measured_from']), ('pass', 'picture'))
        self.assertTrue(all(abs(s['offset_ms']) < FRAME for s in got['sections'] if s['offset_ms'] is not None))
        self.assertLess(abs(got['drift_ms']), FRAME)

    def test_a_known_shift_is_read_back_with_its_sign(self):
        for early in (80, -80, 300, -300):
            with self.subTest(early=early):
                got = self.look(film(self.films / 'shift.mp4', early))
                self.assertLess(abs(got['offset_ms'] - early), FRAME)
                self.assertEqual((got['verdict'], got['checks'][3]['result']), ('fail', 'pass'))       # it is all out, but nothing slipped

    def test_a_shift_made_when_muxing_is_seen(self):
        for late in (.12, -.12):
            with self.subTest(late=late):
                subprocess.run(['ffmpeg', '-v', 'error', '-y', '-i', str(self.good), '-itsoffset', str(late), '-i', str(self.good), '-map', '0:v', '-map', '1:a',
                                '-c', 'copy', str(self.films / 'mux.mp4')], check=True)
                self.assertLess(abs(self.look(self.films / 'mux.mp4')['offset_ms'] + late * 1000), FRAME)

    def test_a_delay_on_the_call_is_added_to_the_sound(self):
        got = self.look(self.good, audio_delay_ms=100)
        self.assertLess(abs(got['offset_ms'] + 100), FRAME)
        got = self.look(film(self.films / 'early.mp4', 100), audio_delay_ms=100)
        self.assertEqual((got['verdict'], abs(got['offset_ms']) < FRAME), ('pass', True))
        self.assertLess(abs(self.look(self.good, audio_delay_ms=-100)['offset_ms'] - 100), FRAME)

    def test_drift_shows_in_the_sections(self):
        got = self.look(film(self.films / 'drift.mp4', -100, stretch=1.02))        # 100 ms late at the start, 100 early at the end
        known = [s['offset_ms'] for s in got['sections'] if s['offset_ms'] is not None]
        self.assertLess(known[0], -50)
        self.assertGreater(known[-1], 20)
        self.assertGreater(got['drift_ms'], 80)

    def test_the_limits_are_arguments(self):
        early, late = film(self.films / 'early80.mp4', 80), film(self.films / 'late80.mp4', -80)
        for path, limits, want in ((early, dict(offset_ms=120), ['pass', 'fail']), (early, dict(offset_ms=120, section_lead_ms=125), ['pass', 'pass']),
                                   (late, dict(offset_ms=120), ['pass', 'pass']), (late, dict(offset_ms=120, section_lag_ms=45), ['pass', 'fail'])):
            with self.subTest(path=path.name, limits=limits):       # early sound is held to a tighter limit than late
                self.assertEqual([c['result'] for c in self.look(path, limits=limits)['checks'][1:3]], want)

    def test_a_face_that_never_moves_is_unclear_not_a_pass(self):
        got = self.look(film(self.films / 'still.mp4', still=True))
        self.assertEqual((got['verdict'], got['offset_ms'], got['measured_from']), ('unclear', None, None))

    def test_a_mouth_saying_something_else_does_not_pass(self):
        got = self.look(film(self.films / 'other.mp4', mouth=openness(np.arange(FPS * SECONDS) / FPS, syllables(8))))
        self.assertNotEqual(got['verdict'], 'pass')

    def test_one_slipped_line_in_a_good_film_never_passes(self):
        for ms in (400, -400, 250, -250):
            with self.subTest(ms=ms):
                got = self.look(film(self.films / 'slip.mp4', slip=(4, 6, ms)))
                self.assertLess(abs(got['offset_ms']), FRAME)               # the film as a whole looks fine
                self.assertEqual(got['verdict'], 'fail')
                self.assertAlmostEqual(next(s['offset_ms'] for s in got['sections'] if s['start'] == 4), ms, delta=FRAME)

    def test_a_slipped_phrase_across_two_sections_never_passes(self):
        good = self.look(self.good)
        long = [p for p in good['phrases'] if p['offset_ms'] is not None]
        self.assertGreater(len(long), 2)
        for p in long:
            for ms in (250, -250):
                with self.subTest(start=p['start'], ms=ms):
                    got = self.look(film(self.films / 'phrase.mp4', slip=(p['start'], p['end'], ms)), section_seconds=5)
                    self.assertNotEqual((got['verdict'], got['checks'][3]['result']), ('pass', 'pass'))
                    self.assertNotEqual(got['checks'][3]['result'], 'pass')
        self.assertIn('Phrases that slipped', self.text())

    def test_a_phrase_that_slipped_up_against_another_is_caught(self):
        longs = np.random.default_rng(5).uniform(.09, .34, 60)
        run = [(a, a + n) for a, n in zip(.5 + np.cumsum([0, *(longs[:-1] + .04)]), longs) if a < 9]
        with mock.patch(f'{__name__}.syllables', return_value=run):         # one long run with no pause in it
            good = self.look(film(self.films / 'run.mp4'))
            bad = self.look(film(self.films / 'run2.mp4', slip=(4.2, 5.8, 300)), section_seconds=5)
        self.assertEqual((len(good['phrases']), good['verdict']), (1, 'pass'))
        self.assertEqual((len(bad['phrases']), bad['checks'][3]['result']), (1, 'fail'))
        self.assertAlmostEqual(bad['checks'][3]['slipped'][0]['offset_ms'], 300, delta=2 * FRAME)

    def test_a_line_that_cannot_be_matched_is_unclear(self):
        t = np.arange(FPS * SECONDS) / FPS
        got = self.look(film(self.films / 'froze.mp4', mouth=np.where((t >= 4) & (t < 6), 0, openness(t, syllables()))))
        self.assertEqual(([s.get('why') for s in got['sections'] if s['start'] == 4], got['verdict']), (['no clear match'], 'unclear'))

    def test_a_line_whose_sound_was_lost_never_passes(self):
        good = self.look(self.good)
        self.assertEqual((good['checks'][4]['result'], good['moved_in_silence']), ('pass', []))
        self.assertGreater(good['silence_seconds'], .5)
        for p in good['phrases']:
            if p['speech'] < .3:
                continue
            with self.subTest(start=p['start']):
                got = self.look(film(self.films / 'lost.mp4', mute=(p['start'], p['end'])))
                self.assertEqual((got['verdict'], got['checks'][4]['result']), ('unclear', 'unclear'))
                self.assertTrue(any(s['start'] < p['end'] and p['start'] < s['end'] for s in got['moved_in_silence']))
                self.assertIn('nothing is heard', self.text())
        got = self.look(film(self.films / 'lost2.mp4', early=-40, mute=(4, 6)))              # a shift inside the limit is allowed for
        self.assertEqual(got['checks'][4]['result'], 'unclear')
        self.assertEqual(self.look(film(self.films / 'late40.mp4', early=-40))['verdict'], 'pass')

    def test_the_mouth_is_found_again_after_a_hard_cut(self):
        got = self.look(film(self.films / 'cut.mp4', cut=5))
        self.assertEqual([(s['first'], s['last']) for s in got['shots']], [(0, 149), (150, 299)])
        before, after = [s['mouth'][0] for s in got['shots']]
        self.assertAlmostEqual(after - before, 160 / 640, delta=.08)
        self.assertEqual((got['verdict'], abs(got['offset_ms']) < FRAME), ('pass', True))
        got = self.look(film(self.films / 'cutslip.mp4', cut=5, slip=(5, 10, 200)))
        self.assertEqual(got['verdict'], 'fail')

    def test_a_short_shot_with_somebody_elses_sound_finds_no_mouth(self):
        fps, w, h = lipsync.probe(self.good)
        dark, _ = lipsync.look(self.good, fps, w, h)
        t = np.arange(4 * FPS) / FPS
        self.assertIsNotNone(lipsync.find_mouth(dark[:4 * FPS], openness(t, syllables()), fps))
        for seed in range(20, 32):
            self.assertIsNone(lipsync.find_mouth(dark[:4 * FPS], openness(t, syllables(seed)), fps), seed)

    def test_a_film_shot_on_its_side(self):
        path = film(self.films / 'turned.mp4', 80, turned=True)
        got = self.look(path)
        self.assertEqual((got['width'], got['height']), SIZE)
        self.assertLess(abs(got['offset_ms'] - 80), FRAME)
        self.assertAlmostEqual(got['shots'][0]['mouth'][1], self.look(self.good)['shots'][0]['mouth'][1], delta=.1)
        # The judge sees it upright too: the same frames as the film stored the usual way.
        plain, box = film(self.films / 'plain.mp4', 80), got['shots']
        a, b = [np.asarray(Image.open(io.BytesIO(next(hear.sheets(p, 0, 1, box, FPS, *SIZE))[1])).convert('L')).astype(float) for p in (path, plain)]
        self.assertLess(np.abs(a - b).mean(), 6)

    def test_two_films_in_one_folder_keep_their_own_reports(self):
        bad, other = film(self.films / 'bad.mp4', 200), self.films / 'other-folder'
        other.mkdir()
        same = film(other / 'good.mp4', -200)                       # another film with the same name
        got = [lipsync.review(p, out=self.out)['files'] for p in (self.good, bad, same)]
        self.assertEqual([read(self.out / f['full'])['measured']['verdict'] for f in got], ['pass', 'fail', 'fail'])
        self.assertEqual([(self.out / f['report']).read_text().splitlines()[0] for f in got], ['# Lip sync: pass', '# Lip sync: fail', '# Lip sync: fail'])
        self.assertEqual(len({name for f in got for name in f.values()}), 9)
        lipsync.review(self.good, out=self.out)
        self.assertEqual(len(list(self.out.iterdir())), 9)          # the same film again takes its own place

    def test_what_was_taken_for_the_mouth_is_shown(self):
        got = lipsync.review(film(self.films / 'cut2.mp4', cut=5), out=self.out)
        self.assertIn(str(got['measured']['shots'][0]['mouth'])[:-1], self.text())
        self.assertIn(got['files']['mouth'], self.text())
        sheet = np.asarray(Image.open(self.out / got['files']['mouth']).convert('L')).astype(float)
        (w, h), rows = hear.TILE, len(got['measured']['shots'])
        self.assertEqual((sheet.shape, rows), ((2 * (h + 26), 2 * w), 2))
        for row in range(rows):
            shut, wide = [(sheet[row * (h + 26) + 26:(row + 1) * (h + 26), x:x + w] < 50).mean() for x in (0, w)]
            self.assertGreater(wide, shut + .02)
        got = lipsync.review(film(self.films / 'still4.mp4', still=True), out=self.out)
        self.assertEqual((got['files']['mouth'], 'What was followed' in self.text()), (None, False))

    def test_a_mouth_box_is_kept_to(self):
        self.assertEqual(self.look(self.good, mouth=[.4, .55, .65, .85])['verdict'], 'pass')
        self.assertEqual(self.look(self.good, mouth=[.25, .2, .38, .45])['verdict'], 'unclear')       # the eye

    # ---------- the driver ----------

    def driver(self, late=0, **change):
        t = np.arange(FPS * SECONDS) / FPS
        rows = [dict(frame=i, time=round(i / FPS, 4), channels=dict(jaw_open=.3 * v, viseme_aa=.6 * v)) for i, v in enumerate(openness(t - late / 1000, syllables()))]
        path = self.out / 'driver.jsonl'
        path.write_text('\n'.join(map(json.dumps, rows)))
        return path

    def test_the_driver_is_checked_against_the_picture(self):
        got = self.look(self.good, driver=self.driver())
        self.assertLess(abs(got['driver_offset_ms']), FRAME)
        self.assertEqual((got['measured_from'], got['notes']), ('picture', ['no timing.json was given, so M, B and P closures were not checked']))
        got = self.look(self.good, driver=self.driver(late=-150))
        self.assertEqual(got['verdict'], 'pass')                    # what is seen decides
        self.assertIn('behind the driver', ' '.join(got['notes']))

    def test_a_frozen_face_never_passes_on_its_driver(self):
        got = self.look(film(self.films / 'still2.mp4', still=True), driver=self.driver())
        self.assertEqual((got['verdict'], got['measured_from'], abs(got['offset_ms']) < FRAME), ('unclear', 'driver', True))
        self.assertIn('rests on the driver alone', got['notes'][0])
        got = self.look(self.films / 'still2.mp4', driver=self.driver(late=200))
        self.assertEqual(got['verdict'], 'fail')                    # it can still show a fault

    # ---------- closures and open holds ----------

    def timing(self, word='bat'):
        """One made-up word for each syllable. The first letter takes the gap before the mouth opens."""
        last, lines = 0., []
        for a, b in syllables():
            edge = [max(last, a - .05), a, (a + b) / 2, b]
            lines.append(dict(text=word, starts=edge[:3], ends=edge[1:]))
            last = b
        write(self.out / 'timing.json', dict(frames=FPS * SECONDS, lines=lines))
        return self.out / 'timing.json', lines

    def test_an_open_mouth_on_a_b_is_flagged(self):
        path, lines = self.timing()
        got = self.look(self.good, timing=path)
        self.assertEqual((got['closures']['checked'], got['closures']['missed']), (len(lines), []))
        t = np.arange(FPS * SECONDS) / FPS
        mouth, bad = openness(t, syllables()), lines[6]['starts'][0]
        mouth[(t > bad - .15) & (t < bad + .15)] = .8
        got = self.look(film(self.films / 'open.mp4', mouth=mouth), timing=path)
        self.assertIn(round(bad, 1), [round(m['at'], 1) for m in got['closures']['missed']])
        self.assertLessEqual(len(got['closures']['missed']), 2)
        self.assertEqual(got['closures']['skipped'], 0)
        self.assertEqual(got['verdict'], 'pass')                    # a flag, not a verdict

    def test_sounds_said_with_no_mouth_in_the_picture_are_counted(self):
        path, lines = self.timing()
        got = self.look(film(self.films / 'half2.mp4', cut=5, still=5), timing=path)['closures']
        self.assertEqual(got['checked'] + got['skipped'], len(lines))
        self.assertGreater(min(got['checked'], got['skipped']), 5)
        self.assertIn(f'{got["skipped"]} more were not checked', self.text())

    def test_a_driver_that_disagrees_with_the_picture_is_reported(self):
        path, lines = self.timing()
        rows = [json.loads(r) for r in self.driver().read_text().splitlines()]
        for r in rows:
            r['channels']['viseme_b'] = float(any(a - .04 <= r['time'] <= b + .04 for a, b in ((x['starts'][0], x['ends'][0]) for x in lines[1:])))
        (self.out / 'driver.jsonl').write_text('\n'.join(map(json.dumps, rows)))
        got = self.look(self.good, timing=path, driver=self.out / 'driver.jsonl')
        self.assertEqual((got['closures']['missed'], [c['at'] for c in got['closures']['conflicts']]), ([], [round(lines[0]['starts'][0] + got['timing_moved_ms'] / 1000, 2)]))
        self.assertIn('Picture against driver', self.text())

    def test_a_mouth_that_never_shuts_is_pointed_out(self):
        path, _ = self.timing()
        t = np.arange(FPS * SECONDS) / FPS
        got = self.look(film(self.films / 'agape.mp4', mouth=.5 + .5 * openness(t, syllables())), timing=path)
        self.assertGreater(got['shots'][0]['narrowest'], .4)
        self.assertIn('never got narrower', ' '.join(got['notes']))
        self.assertLess(self.look(self.good, timing=path)['shots'][0]['narrowest'], .3)

    def test_which_letters_shut_the_lips(self):
        said = [(c, i / 10, (i + 1) / 10, w) for i, (c, w) in enumerate((c, w) for w in ('happy', 'phone', 'climb', 'psalm', 'number') for c in w)]
        self.assertEqual([(c['sound'], c['word']) for c in lipsync.closures(said)],
                         [('P', 'happy'), ('M', 'climb'), ('M', 'psalm'), ('M', 'number'), ('B', 'number')])

    def test_a_mouth_left_open_in_silence_is_flagged(self):
        talk, t = syllables(), np.arange(FPS * SECONDS) / FPS
        mouth, end = openness(t, talk), talk[-1][1]
        mouth[(t > end) & (t < end + .7)] = .8
        got = self.look(film(self.films / 'hang.mp4', mouth=mouth))
        self.assertEqual((len(got['open_in_silence']), got['moved_in_silence'], got['verdict']), (1, [], 'pass'))        # a hold is a flag
        self.assertAlmostEqual(got['open_in_silence'][0]['end'], end + .7, delta=.1)
        self.assertEqual(self.look(self.good)['open_in_silence'], [])

    def test_bad_input_is_refused_plainly(self):
        silent = self.out / 'silent.mp4'
        subprocess.run(['ffmpeg', '-v', 'error', '-i', str(self.good), '-an', '-c', 'copy', str(silent)], check=True)
        (self.out / 'junk.jsonl').write_text('{"jaw": 1}')
        for why, path, kw in (('needs both', silent, {}), ('no film', self.out / 'none.mp4', {}), ('driver must be', self.good, dict(driver=self.out / 'junk.jsonl')),
                              ('timing.json needs', self.good, dict(timing=self.out / 'junk.jsonl')), ('mouth is', self.good, dict(mouth=[.5, 0, .2, 1])),
                              ('section_seconds', self.good, dict(section_seconds=0)), ('limits', self.good, dict(limits=dict(offset_ms=float('nan')))),
                              ('audio_delay_ms', self.good, dict(audio_delay_ms=float('nan')))):
            with self.subTest(why), self.assertRaisesRegex(Refused, why):
                self.look(path, **kw)

    # ---------- the judge ----------

    def test_the_command_line(self):
        def run(*args):
            out, err = io.StringIO(), io.StringIO()
            with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
                try:
                    lipsync.main([str(self.good), '--out', str(self.out), *args])
                except SystemExit as e:
                    return e.code, out.getvalue() + err.getvalue()
            return 0, out.getvalue()
        self.assertEqual((run()[0], run()[1][:16]), (0, '# Lip sync: pass'))
        for why, args in (('must be https', ['--judge', '--judge-url', 'http://example.com/v1']), ('needs --judge-url', ['--judge'])):
            code, said = run(*args)
            self.assertEqual((code, why in said), (2, True))
        for why, args in (('section_seconds must be', ['--section-seconds', '0']), ('refused: driver', ['--driver', 'nowhere']), ('no folder', ['--out', 'nowhere'])):
            self.assertIn(why.split(': ')[-1], str(run(*args)[0]))

    def judged(self, status, says, path=None, key='printf secret-key', cut_short=False):
        server = http.server.ThreadingHTTPServer(('127.0.0.1', 0), Judge)
        self.addCleanup(server.server_close)
        self.addCleanup(server.shutdown)
        threading.Thread(target=server.serve_forever, daemon=True).start()
        server.asked, server.says, server.cut_short = [], (status, says), cut_short
        listener = hear.Listener(f'http://127.0.0.1:{server.server_port}/v1/responses', key)
        return server, listener, lipsync.review(path or self.good, out=self.out, listener=listener)

    def test_nothing_is_sent_unless_asked(self):
        got = lipsync.review(self.good, out=self.out)
        self.assertEqual((got['judge'], (self.out / 'lipsync-calls.jsonl').exists()), (dict(status='not asked'), False))
        self.assertIn('Nothing was sent', self.text())

    def test_the_judge_gets_the_sound_and_every_second_and_its_reply_is_kept(self):
        server, listener, got = self.judged(200, reply(0, SECONDS - 1))
        headers, body = server.asked[0]
        parts = body['input'][0]['content']
        self.assertEqual((body['model'], body['store'], headers['Authorization']), ('gpt-6.3-astra', False, 'Bearer secret-key'))
        self.assertEqual([sum(p['type'] == k for p in parts) for k in ('input_audio', 'input_image')], [1, SECONDS])
        wav = base64.b64decode(parts[1]['audio_url'].split(',')[1])
        self.assertAlmostEqual((len(wav) - 44) / 48000, SECONDS, delta=.1)
        self.assertEqual(int.from_bytes(wav[4:8], 'little') + 8, len(wav))
        self.assertEqual((got['judge']['overall'], got['judge']['count']['in_sync'], got['judge']['sound_early_ms'], got['agree']), ('in_sync', SECONDS, 50, True))
        self.assertEqual(read(self.out / got['judge']['raw'][0])['reply'], reply(0, SECONDS - 1))
        self.assertNotIn(b'secret-key', b''.join(p.read_bytes() for p in self.out.iterdir()))
        lipsync.review(self.good, out=self.out, listener=listener)
        self.assertEqual((len(server.asked), len((self.out / 'lipsync-calls.jsonl').read_text().splitlines())), (1, 1))     # the same question is not bought twice

    def test_the_judge_hears_the_same_delay_that_was_measured(self):
        server, listener, _ = self.judged(200, reply(0, SECONDS - 1))
        lipsync.review(self.good, out=self.out, listener=listener, audio_delay_ms=250)
        before, after = [np.frombuffer(base64.b64decode(b['input'][0]['content'][1]['audio_url'].split(',')[1])[44:], '<i2').astype(float) for _, b in server.asked]
        lipsync.review(self.good, out=self.out, listener=listener)
        self.assertEqual((len(server.asked), len(list(self.out.glob('lipsync-judge-*')))), (2, 2))      # going back to the first question is free
        starts = [int(np.argmax(np.abs(x) > 1000)) / 24000 for x in (before, after)]
        self.assertAlmostEqual(starts[1] - starts[0], .25, delta=.01)

    def test_a_judge_that_cannot_help_leaves_the_number_standing(self):
        seconds = reply(0, SECONDS - 1)
        for why, status, says in (('answered 400: Audio input is not supported', 400, dict(error=dict(message='Audio input is not supported by this model.'))),
                                  ('came from another-model', 200, {**seconds, 'model': 'another-model'}), ('one verdict for each second', 200, reply(0, 3)),
                                  ('one verdict for each second', 200, ['nonsense']), ('answered 302', 302, {})):
            with self.subTest(why):
                server, _, got = self.judged(status, says)
                self.assertEqual((got['judge']['status'], got['measured']['verdict'], got['agree'], len(server.asked)), ('failed', 'pass', None, 1))
                self.assertIn(why, got['judge']['why'])
                self.assertIn(why, self.text())
                for p in self.out.glob('lipsync-judge-*'):
                    p.unlink()
        _, _, got = self.judged(200, seconds, key='exit 1')
        self.assertIn('key command', got['judge']['why'])

    def test_nothing_that_breaks_in_the_judge_loses_the_measurement(self):
        good = reply(0, SECONDS - 1)
        slow = subprocess.TimeoutExpired('a secret command', 60)
        for why, patch, kw in (('ffmpeg could not', mock.patch.object(hear, 'clip_sound', side_effect=RuntimeError('ffmpeg could not cut the sound')), {}),
                               ('TimeoutExpired', mock.patch.object(hear.Listener, 'key', side_effect=slow), {}), ('IncompleteRead', contextlib.nullcontext(), dict(cut_short=True))):
            with self.subTest(why), patch:
                _, _, got = self.judged(200, good, **kw)
                self.assertEqual((got['judge']['status'], got['measured']['verdict'], json.loads(self.text('json'))['judge']['status']), ('failed', 'pass', 'failed'))
                self.assertIn(why, got['judge']['why'])
                self.assertNotIn('secret', got['judge']['why'])

    def test_the_measurement_is_on_disk_before_the_judge_is_asked(self):
        then = {}

        class Dies:
            def review(_, *__):
                then.update(json.loads(self.text('json')), text=self.text())
                raise KeyboardInterrupt
        out = self.out
        with self.assertRaises(KeyboardInterrupt):
            lipsync.review(self.good, out=out, listener=Dies())
        self.assertEqual((then['measured']['verdict'], then['judge']['status'], then['text'][:16]), ('pass', 'unfinished', '# Lip sync: pass'))

    def test_a_bad_reply_is_asked_again_and_a_good_one_is_not(self):
        server, listener, got = self.judged(200, reply(0, 3))
        self.assertEqual((got['judge']['status'], len(server.asked)), ('failed', 1))
        server.says = 200, reply(0, 4)
        self.assertEqual((lipsync.review(self.good, out=self.out, listener=listener)['judge']['status'], len(server.asked)), ('failed', 2))
        server.says = 200, reply(0, SECONDS - 1)
        for _ in range(2):
            got = lipsync.review(self.good, out=self.out, listener=listener)
            self.assertEqual((got['judge']['status'], len(server.asked)), ('answered', 3))
        kept = sorted(self.out.glob('lipsync-judge-*'))
        self.assertEqual([read(p)['reply'] for p in kept], [reply(0, 3), reply(0, 4), reply(0, SECONDS - 1)])       # every one, the bad ones too
        self.assertEqual(got['judge']['raw'], [kept[2].name])
        self.assertEqual([json.loads(r)['saved'] for r in (self.out / 'lipsync-calls.jsonl').read_text().splitlines()], [p.name for p in kept])
        kept[2].write_text('{half a fi')
        self.assertEqual((lipsync.review(self.good, out=self.out, listener=listener)['judge']['status'], len(server.asked)), ('answered', 4))

    def test_only_the_mouth_is_ever_sent(self):
        server, _, got = self.judged(200, reply(0, SECONDS - 1), path=film(self.films / 'still3.mp4', still=True))
        self.assertEqual((got['judge']['status'], server.asked), ('not sent', []))
        self.assertIn('no mouth was found', self.text())
        half = film(self.films / 'half.mp4', cut=5, still=5)                # after the cut there is a face, but no mouth
        server, _, got = self.judged(200, reply(0, SECONDS - 1), path=half)
        self.assertEqual([bool(s['mouth']) for s in got['measured']['shots']], [True, False])
        parts = server.asked[0][1]['input'][0]['content']
        self.assertEqual([p['text'] for p in parts if p.get('text', '').startswith('Second')], [f'Second {n}:' for n in range(5)])
        self.assertIsNone(hear.around([], 0, *SIZE))

    def test_a_judge_that_disagrees_is_pointed_out(self):
        _, _, got = self.judged(200, reply(0, SECONDS - 1, 'sound_late'))
        self.assertEqual((got['measured']['verdict'], got['agree']), ('pass', False))
        self.assertIn('disagrees', self.text())
        early = film(self.films / 'early200.mp4', 200)
        for said, want in (('sound_early', True), ('sound_late', False), ('in_sync', False), ('cant_tell', None)):
            with self.subTest(said):                # it has to be wrong the same way round
                for p in self.out.glob('lipsync-judge-*'):
                    p.unlink()
                self.assertIs(self.judged(200, reply(0, SECONDS - 1, said), path=early)[2]['agree'], want)

    def test_the_key_never_goes_over_plain_http(self):
        for url in ('http://example.com/v1/responses', 'https://user:pw@example.com/v1/responses', 'file:///etc/passwd'):
            with self.subTest(url), self.assertRaises(ValueError):
                hear.Listener(url)


class Tool(Case, unittest.IsolatedAsyncioTestCase):
    async def test_the_tool_reviews_a_clip_by_name_or_a_film_by_path(self):
        root, clip = self.root, self.root / 'work/film/clip.mp4'
        studio = Studio(root / 'work', self.style, self.fake)
        clip.parent.mkdir()
        film(clip)
        async with create_connected_server_and_client_session(application(studio)) as s:
            async def call(**args):
                return await s.call_tool('review_lipsync', args)
            got = json.loads((await call(clip='film')).content[0].text)
            self.assertEqual((got['measured']['verdict'], Path(got['report']).is_file(), Path(got['report']).parent.name), ('pass', True, 'film'))
            self.assertTrue(all(Path(got[k]).is_file() for k in ('full', 'mouth')))
            got = json.loads((await call(film=str(clip), out=str(root), offset_ms=0)).content[0].text)
            self.assertEqual((got['measured']['verdict'], Path(got['full']).parent == root and Path(got['full']).is_file()), ('fail', True))
            for why, args in (('not both', {}), ('not both', dict(clip='film', film='x')), ('--judge-url', dict(clip='film', judge=True)),
                              ('producer_cut', dict(clip='nope')), ('offset', dict(clip='film', offset=1))):
                bad = await call(**args)
                self.assertTrue(bad.isError, args)
                self.assertIn(why, bad.content[0].text)


if __name__ == '__main__':
    unittest.main()
