# /// script
# requires-python = ">=3.11"
# dependencies = ["mcp==1.30.0", "numpy>=1.24", "pillow>=10.1"]
# ///
"""Run `uv run scripts/desk/test_lipsync.py`. No network: the films are drawn here and the judge is a fake on this machine."""
import base64
import http.server
import json
import subprocess
import tempfile
import threading
import unittest
from pathlib import Path

import numpy as np
from mcp.shared.memory import create_connected_server_and_client_session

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


def film(path, early=0., mouth=None, stretch=1., still=False, seed=3):
    """A face with a mouth that opens for each syllable, and a buzz `early` ms before it. `stretch` makes the sound drift."""
    talk, n = syllables(seed), FPS * SECONDS
    t = np.arange(RATE * SECONDS) / RATE
    said = openness((t + early / 1000) * stretch, talk)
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
                          '-c:v', 'libx264', '-preset', 'ultrafast', '-pix_fmt', 'yuv420p', '-c:a', 'aac', str(path)], stdin=subprocess.PIPE)
    for i in range(n):
        sway = 6 * np.sin(i / 40)
        g = face + noise.normal(0, 3, face.shape)
        g[(xx - 200) ** 2 + (yy - 120) ** 2 < 18 ** 2] = 20                      # an eye that never moves
        if not still:
            g[((xx - 330 - sway) / 42) ** 2 + ((yy - 250) / (1 + 24 * mouth[i])) ** 2 < 1] = 15
        p.stdin.write(np.clip(g, 0, 255).astype(np.uint8).tobytes())
    p.stdin.close()
    assert p.wait() == 0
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
                self.assertEqual(got['verdict'], 'fail')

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
                self.assertEqual([c['result'] for c in self.look(path, limits=limits)['checks']], want)

    def test_a_face_that_never_moves_is_unclear_not_a_pass(self):
        got = self.look(film(self.films / 'still.mp4', still=True))
        self.assertEqual((got['verdict'], got['offset_ms'], got['measured_from']), ('unclear', None, None))

    def test_a_mouth_saying_something_else_does_not_pass(self):
        got = self.look(film(self.films / 'other.mp4', mouth=openness(np.arange(FPS * SECONDS) / FPS, syllables(8))))
        self.assertNotEqual(got['verdict'], 'pass')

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

    def test_the_driver_stands_in_when_no_mouth_can_be_seen(self):
        got = self.look(film(self.films / 'still2.mp4', still=True), driver=self.driver())
        self.assertEqual((got['verdict'], got['measured_from']), ('pass', 'driver'))
        self.assertIn('rests on the driver alone', got['notes'][0])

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
        self.assertEqual(got['verdict'], 'pass')                    # a flag, not a verdict

    def test_which_letters_shut_the_lips(self):
        said = [(c, i / 10, (i + 1) / 10, w) for i, (c, w) in enumerate((c, w) for w in ('happy', 'phone', 'climb', 'psalm', 'number') for c in w)]
        self.assertEqual([(c['sound'], c['word']) for c in lipsync.closures(said)],
                         [('P', 'happy'), ('M', 'climb'), ('M', 'psalm'), ('M', 'number'), ('B', 'number')])

    def test_a_mouth_left_open_in_silence_is_flagged(self):
        talk, t = syllables(), np.arange(FPS * SECONDS) / FPS
        mouth, end = openness(t, talk), talk[-1][1]
        mouth[(t > end) & (t < end + .7)] = .8
        got = self.look(film(self.films / 'hang.mp4', mouth=mouth))
        self.assertEqual(len(got['open_in_silence']), 1)
        self.assertAlmostEqual(got['open_in_silence'][0]['end'], end + .7, delta=.1)
        self.assertEqual(self.look(self.good)['open_in_silence'], [])

    def test_bad_input_is_refused_plainly(self):
        silent = self.out / 'silent.mp4'
        subprocess.run(['ffmpeg', '-v', 'error', '-i', str(self.good), '-an', '-c', 'copy', str(silent)], check=True)
        (self.out / 'junk.jsonl').write_text('{"jaw": 1}')
        for why, path, kw in (('needs both', silent, {}), ('no film', self.out / 'none.mp4', {}), ('driver must be', self.good, dict(driver=self.out / 'junk.jsonl')),
                              ('timing.json needs', self.good, dict(timing=self.out / 'junk.jsonl')), ('mouth is', self.good, dict(mouth=[.5, 0, .2, 1])),
                              ('audio_delay_ms', self.good, dict(audio_delay_ms=float('nan')))):
            with self.subTest(why), self.assertRaisesRegex(Refused, why):
                self.look(path, **kw)

    # ---------- the judge ----------

    def judged(self, status, says, path=None, key='printf secret-key'):
        server = http.server.ThreadingHTTPServer(('127.0.0.1', 0), Judge)
        self.addCleanup(server.server_close)
        self.addCleanup(server.shutdown)
        threading.Thread(target=server.serve_forever, daemon=True).start()
        server.asked, server.says = [], (status, says)
        listener = hear.Listener(f'http://127.0.0.1:{server.server_port}/v1/responses', key)
        return server, listener, lipsync.review(path or self.good, out=self.out, listener=listener)

    def test_nothing_is_sent_unless_asked(self):
        got = lipsync.review(self.good, out=self.out)
        self.assertEqual((got['judge'], (self.out / 'lipsync-calls.jsonl').exists()), (dict(status='not asked'), False))
        self.assertIn('Nothing was sent', (self.out / 'lipsync.md').read_text())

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
        self.assertNotIn('secret-key', ''.join(p.read_text() for p in self.out.iterdir()))
        lipsync.review(self.good, out=self.out, listener=listener)
        self.assertEqual((len(server.asked), len((self.out / 'lipsync-calls.jsonl').read_text().splitlines())), (1, 1))     # the same question is not bought twice

    def test_the_judge_hears_the_same_delay_that_was_measured(self):
        server, listener, _ = self.judged(200, reply(0, SECONDS - 1))
        lipsync.review(self.good, out=self.out, listener=listener, audio_delay_ms=250)
        before, after = [np.frombuffer(base64.b64decode(b['input'][0]['content'][1]['audio_url'].split(',')[1])[44:], '<i2').astype(float) for _, b in server.asked]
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
                self.assertIn(why, (self.out / 'lipsync.md').read_text())
                for p in self.out.glob('lipsync-judge-*'):
                    p.unlink()
        _, _, got = self.judged(200, seconds, key='exit 1')
        self.assertIn('key command', got['judge']['why'])

    def test_a_judge_that_disagrees_is_pointed_out(self):
        _, _, got = self.judged(200, reply(0, SECONDS - 1, 'sound_late'))
        self.assertEqual((got['measured']['verdict'], got['agree']), ('pass', False))
        self.assertIn('disagrees', (self.out / 'lipsync.md').read_text())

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
            got = json.loads((await call(film=str(clip), out=str(root), offset_ms=0)).content[0].text)
            self.assertEqual((got['measured']['verdict'], (root / 'lipsync.json').is_file()), ('fail', True))
            for why, args in (('not both', {}), ('not both', dict(clip='film', film='x')), ('--judge-url', dict(clip='film', judge=True)),
                              ('producer_cut', dict(clip='nope')), ('offset', dict(clip='film', offset=1))):
                bad = await call(**args)
                self.assertTrue(bad.isError, args)
                self.assertIn(why, bad.content[0].text)


if __name__ == '__main__':
    unittest.main()
