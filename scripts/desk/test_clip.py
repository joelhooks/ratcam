# /// script
# requires-python = ">=3.11"
# dependencies = ["mcp==1.30.0", "numpy>=1.24", "pillow>=10.1"]
# ///
"""Run `uv run scripts/desk/test_clip.py`. No network, no money and no renderer: the voice and the replay are fakes."""
import base64
import io
import json
import subprocess
import unittest
from pathlib import Path

import numpy as np
from mcp.shared.memory import create_connected_server_and_client_session
from PIL import Image

import approved
import final
import render
import voice
from cards import Refused
from common import read, sha256, write
from render import SHOTS, Renderer
from server import application
from studio import Studio
from test_cards import Case
from voice import RATE, Voice

LINES = ['Three judges voted.', 'It was 3-0, Myk.', 'I made both.']
PICKS = [dict(take=1, gap_seconds=.5), dict(take=1, gap_seconds=.4), dict(take=1, gap_seconds=.6)]
MOVES = [dict(shot='desk', line=0), dict(shot='near', line=3, extra_seconds=-.2)]


class FakeVoice:
    """A tone for each line, 50 ms a character, with 100 ms of silence at each end."""

    def __init__(self):
        self.said, self.broken = [], None

    def speak(self, text):
        self.said.append(text)
        if self.broken:
            raise self.broken
        n = len(text)
        x = np.zeros(int(RATE * (.2 + n * .05)))
        t = np.arange(int(RATE * n * .05)) / RATE
        x[RATE // 10:RATE // 10 + len(t)] = .3 * np.sin(2 * np.pi * 220 * t)
        # The service times silence as part of the first and last characters.
        starts = [0., *(.1 + .05 * i for i in range(1, n))]
        return dict(audio=base64.b64encode(voice.wav(x)).decode(), characters=list(text), starts=starts, ends=[*starts[1:], len(x) / RATE])


class FakeRenderer:
    """Plain grey frames, darker as they go. `shut` lists the frames he blinks on."""

    def __init__(self):
        self.takes, self.shut, self.short, self.lids = [], [], 0, True

    def draw(self, take, out, size, log, timeout):
        take = json.loads(take.read_text())
        self.takes.append(take)
        out.mkdir()
        n = len(take['levels']) - self.short
        with open(out / 'frames.mjpg', 'wb') as f:
            for i in range(n):
                Image.new('RGB', size, (200 - i % 100,) * 3).save(f, 'JPEG', quality=80)
        rows = [dict(frame=i, **({'lids': .9 if i in self.shut else .12} if self.lids else {})) for i in range(n)]
        (out / 'trace.jsonl').write_text('\n'.join(map(json.dumps, rows)))
        return 'test card'


class Clip(Case):
    def setUp(self):
        super().setUp()
        self.voice, self.renderer = FakeVoice(), FakeRenderer()
        self.studio = Studio(self.root / 'work', self.style, self.fake, voice=self.voice, renderer=self.renderer)
        self.dir = self.root / 'work/film'
        Image.new('RGB', (1920, 1080), (90, 90, 90)).save(self.style / 'shot.png')      # to preview on before there is a shot
        self.agree()

    def agree(self, lines=LINES, clip='film'):
        saved = self.studio.words_draft(clip, [{'text': t, 'source': 'the vote'} for t in lines], [{'text': ['Blind vote', '3-0'], 'source': 'the vote'}])
        self.studio.words_approve(clip, saved['sha256'], 'yes, in the test')

    def cut(self):
        self.studio.voice_take('film', 1, send=True)
        return self.studio.voice_cut('film', PICKS)

    def card(self):
        self.studio.card_data('film', 'score', 'Blind vote', '3-0')
        return self.studio.card_preview('film', [dict(card='score', line=2, word='3-0', until_line=2, how='slide')])

    # ---------- voice ----------

    def test_a_dry_run_sends_nothing_and_says_what_it_would_say(self):
        got = self.studio.voice_take('film', 2, respell=[{'line': 2, 'word': 'Myk', 'as': 'Mike'}])
        self.assertEqual((got['sent'], got['lines'][1]['said'], self.voice.said), (False, 'It was 3-0, Mike.', []))
        self.assertEqual(got['characters'], 2 * (19 + 17 + 12))

    def test_unapproved_words_are_never_sent(self):
        self.studio.words_draft('film', [{'text': 'Other words.'}], [])
        with self.assertRaisesRegex(Refused, 'not approved'):
            self.studio.voice_take('film', 1, send=True)
        self.assertEqual(self.voice.said, [])

    def test_a_respelled_word_keeps_its_approved_spelling_and_time(self):
        self.studio.voice_take('film', 1, [2], [{'line': 2, 'word': 'Myk', 'as': 'Mike'}], send=True)
        got = read(self.dir / 'voice/2-1.json')
        self.assertEqual((got['text'], got['said'], len(got['starts'])), (LINES[1], 'It was 3-0, Mike.', len(LINES[1])))
        # M starts where Mike starts, and the full stop starts where Mike ends.
        self.assertAlmostEqual(got['starts'][12], .7, 3)
        self.assertAlmostEqual(got['ends'][14], .9, 3)
        self.assertAlmostEqual(got['starts'][15], .9, 3)

    def test_a_respelling_must_name_one_word_of_one_line(self):
        for line, word in ((2, 'Mike'), (2, 'yk'), (1, 'myk')):
            with self.subTest(word), self.assertRaisesRegex(Refused, 'times'):
                self.studio.voice_take('film', respell=[{'line': line, 'word': word, 'as': 'x'}])
        with self.assertRaisesRegex(Refused, 'overlap'):
            self.studio.voice_take('film', respell=[{'line': 1, 'word': 'Three judges', 'as': 'x'}, {'line': 1, 'word': 'judges voted', 'as': 'y'}])
        with self.assertRaisesRegex(Refused, 'not being taken'):
            self.studio.voice_take('film', lines=[1], respell=[{'line': 2, 'word': 'Myk', 'as': 'Mike'}])

    def test_new_takes_never_replace_old_ones(self):
        self.studio.voice_take('film', 2, [1], send=True)
        before = (self.dir / 'voice/1-1.audio').read_bytes()
        got = self.studio.voice_take('film', 1, [1], send=True)
        self.assertEqual([m['take'] for m in got['made']], [3])
        self.assertEqual((self.dir / 'voice/1-1.audio').read_bytes(), before)

    def test_a_failure_says_what_was_saved(self):
        self.voice.broken = OSError('no route')
        with self.assertRaisesRegex(Refused, 'line 1: no route. 0 takes are saved'):
            self.studio.voice_take('film', 1, send=True)

    def test_a_voice_that_says_other_words_is_caught(self):
        reply = FakeVoice().speak('Three judges walked.')
        with self.assertRaisesRegex(RuntimeError, '"voted\\." on'):
            voice.timed(LINES[0], LINES[0], [], reply)

    def test_the_cut_puts_each_word_where_the_sound_is(self):
        got = self.cut()
        self.assertEqual(got['lines'][0]['starts'], .52)                # the gap, then 20 ms of lead
        self.assertAlmostEqual(got['lines'][0]['ends'], .52 + 19 * .05, 2)
        self.assertAlmostEqual(got['lines'][1]['starts'] - got['lines'][0]['ends'], .42, 2)
        x = voice.samples(self.dir / 'mix.wav')
        self.assertEqual(len(x), got['frames'] * voice.STEP)
        self.assertLessEqual(np.abs(x).max(), voice.PEAK + 1e-3)
        loud = np.flatnonzero(np.abs(x) > voice.SOUND)
        self.assertAlmostEqual(loud[0] / RATE, .52, 2)
        # At 50 ms a character, "3-0" starts at the seventh of line 2 and "Myk" ends at the fifteenth.
        start = got['lines'][1]['starts']
        self.assertEqual(self.card()['show'], [['score', round((start + .35) * 30), round((start + .75) * 30) - 1, 'slide']])

    def test_a_take_of_older_words_is_refused(self):
        self.studio.voice_take('film', 1, send=True)
        self.agree([LINES[0], 'It was 2-1, Myk.', LINES[2]])
        with self.assertRaisesRegex(Refused, 'line 2 take 1 says'):
            self.studio.voice_cut('film', PICKS)

    def test_a_changed_take_is_refused(self):
        self.studio.voice_take('film', 1, send=True)
        (self.dir / 'voice/3-1.audio').write_bytes(voice.wav(np.ones(9000) * .2))
        with self.assertRaisesRegex(Refused, 'line 3 take 1 changed'):
            self.studio.voice_cut('film', PICKS)

    def test_a_new_cut_sets_the_old_parts_aside_and_the_same_cut_does_not(self):
        self.cut()
        self.card()
        self.studio.desk_render('film', MOVES)
        self.assertEqual(self.studio.voice_cut('film', PICKS)['set_aside'], [])
        self.assertTrue((self.dir / 'shot.mjpg').is_file())
        got = self.studio.voice_cut('film', [dict(PICKS[0], gap_seconds=.9), *PICKS[1:]])
        self.assertEqual(got['set_aside'], ['cues.json', 'preview.jpg', 'shot.mjpg', 'shot.json'])
        self.assertFalse((self.dir / 'shot.mjpg').exists())
        self.assertTrue((self.dir / 'old-shot.mjpg').is_file())

    def test_wrong_picks_are_refused(self):
        self.studio.voice_take('film', 1, send=True)
        for picks, why in ((PICKS[:2], 'each of the 3'), ([dict(take=9, gap_seconds=0), *PICKS[1:]], 'no take 9'),
                           ([dict(take=True, gap_seconds=0), *PICKS[1:]], 'take must'), ([dict(take=1, gap_seconds=float('nan')), *PICKS[1:]], 'gap_seconds must')):
            with self.subTest(why), self.assertRaisesRegex(Refused, why):
                self.studio.voice_cut('film', picks)

    # ---------- picture ----------

    def test_the_camera_moves_on_the_word(self):
        cut = self.cut()
        got = self.studio.desk_render('film', MOVES)
        at = round((cut['lines'][2]['starts'] - .2) * 30)
        self.assertEqual(got['moves'], [['desk', 0, at - 1, None], ['near', at, cut['frames'] - 1, None]])
        take = self.renderer.takes[0]
        self.assertEqual((take['camera'][at - 1], take['camera'][at]), (list(SHOTS['desk']), list(SHOTS['near'])))
        self.assertEqual(len(take['camera']), len(take['levels']))
        self.assertEqual((take['seed'], take['settings']['setup_shot'], got['device']), (19, False, 'test card'))

    def test_a_creep_starts_and_ends_softly(self):
        _, track = render.camera([dict(shot='wide', line=0, creep_to='close')], 60, [])
        zoom = [row[0] for row in track]
        self.assertEqual(track[0], list(SHOTS['wide']))
        self.assertEqual(zoom, sorted(zoom, reverse=True))
        self.assertLess(zoom[0] - zoom[1], .001)
        self.assertLess(zoom[-1] - SHOTS['close'][0], .001)

    def test_moves_must_start_at_the_top_and_run_forward(self):
        self.cut()
        for moves, why in (([dict(shot='desk', line=1)], 'first move'), ([MOVES[0], dict(shot='wide', line=0)], 'before frame 0|before frame'),
                           ([MOVES[0], dict(shot='near', line=3), dict(shot='wide', line=2)], 'must start before'),
                           ([dict(shot='desk', line=0, word='It')], 'line 0'), ([dict(shot='mars', line=0)], 'shots are'),
                           ([MOVES[0], dict(shot='near', line=2, word='nope')], '0 times')):
            with self.subTest(why), self.assertRaisesRegex(Refused, why):
                self.studio.desk_render('film', moves)
        self.assertEqual(self.renderer.takes, [])

    def test_eyes_stay_open_from_the_word_and_a_late_blink_is_named(self):
        cut = self.cut()
        self.renderer.shut = [3, 4, cut['frames'] - 2]
        got = self.studio.desk_render('film', MOVES, eyes_open=[dict(line=3)])
        hold = [round(cut['lines'][2]['starts'] * 30), cut['frames'] - 1]
        self.assertEqual(self.renderer.takes[0]['no_blink'], [hold])
        self.assertEqual((got['blinks'], got['shut_in_hold']), ([[3, 4], [hold[1] - 1] * 2], [hold[1] - 1]))
        self.assertIn('another seed', got['note'])

    def test_private_settings_come_from_the_style_folder(self):
        self.cut()
        write(self.style / 'settings.json', {'new_eyes': True, 'setup_shot': True})
        self.studio.desk_render('film', MOVES, seed=7, hands=False)
        take = self.renderer.takes[0]
        self.assertEqual([take['settings'][k] for k in ('new_eyes', 'setup_shot', 'talking_gestures', 'acting')], [True, False, False, True])
        self.assertEqual(take['seed'], 7)

    def test_a_short_or_old_renderer_never_replaces_the_shot(self):
        self.cut()
        self.studio.desk_render('film', MOVES)
        before = read(self.dir / 'shot.json')
        for change in (dict(short=2), dict(short=0, lids=False)):
            vars(self.renderer).update(change)
            with self.subTest(change), self.assertRaisesRegex(RuntimeError, 'did not report'):
                self.studio.desk_render('film', MOVES)
        self.assertEqual(read(self.dir / 'shot.json'), before)
        self.assertEqual([p.name for p in self.dir.glob('.render-*')], [])

    def test_the_real_commands_are_run_and_their_failures_told(self):
        say, draw = self.root / 'say', self.root / 'draw'
        say.write_text('#!/bin/sh\ncat > "$0.in"; echo \'{"audio": "aGk=", "characters": ["a"], "starts": [0], "ends": [1]}\'\n')
        draw.write_text('#!/bin/sh\necho "device: $3"; [ "$3" = 1920x1080 ]\n')
        for f in (say, draw):
            f.chmod(0o755)
        self.assertEqual(Voice(str(say)).speak('a')['characters'], ['a'])
        self.assertEqual(json.loads((self.root / 'say.in').read_text()), {'text': 'a'})
        log = self.root / 'log'
        self.assertEqual(Renderer(str(draw)).draw(Path('t'), Path('o'), (1920, 1080), log, 9), '1920x1080')
        with self.assertRaisesRegex(RuntimeError, 'exited 1'):
            Renderer(str(draw)).draw(Path('t'), Path('o'), (64, 36), log, 9)

    # ---------- the finished clip ----------

    def whole(self):
        cut = self.cut()
        self.card()
        self.studio.desk_render('film', MOVES)
        return cut, self.card()['show'][0]

    def frame(self, n):
        raw = subprocess.check_output(['ffmpeg', '-v', 'error', '-i', str(self.dir / 'clip.mp4'), '-vf', f'select=eq(n\\,{n})', '-frames:v', '1', '-f', 'rawvideo', '-pix_fmt', 'rgb24', '-'])
        return np.frombuffer(raw, np.uint8).reshape(1080, 1920, 3).astype(int)

    def test_the_film_has_the_card_on_its_frames_and_nowhere_else(self):
        cut, (_, first, last, _) = self.whole()
        got = self.studio.producer_cut('film')
        self.assertEqual((got['frames'], got['sha256']), (cut['frames'], sha256((self.dir / 'clip.mp4').read_bytes())))
        self.assertEqual([(c['card'], c['first'], c['last'], c['text']) for c in got['cards']], [('score', first, last, ['BLIND VOTE', '3-0'])])
        there = {n: np.ptp(self.frame(n)[300, 1250:1750]) > 60 for n in (first - 1, first + final.SLIDE, last, last + 1)}
        self.assertEqual(list(there.values()), [False, True, True, False])
        grey = self.frame(0)[900, 200]
        self.assertLessEqual(np.abs(grey - 200).max(), 3)               # the plain picture keeps its colour
        self.assertTrue((self.dir / 'check.jpg').is_file())
        self.assertEqual(read(self.dir / 'clip.json')['words_sha256'], approved.require(self.dir))

    def test_a_card_slides_in_from_the_edge_and_lands_exactly(self):
        rgba = np.zeros((1080, 1920, 4), np.uint8)
        rgba[200:300, 1200:1800] = 255
        card = final.Card(rgba, 740)
        left = []
        for since in [*range(final.SLIDE + 1), None]:
            frame = np.zeros((1080, 1920, 3), np.uint8)
            card.lay(frame, since)
            left.append(np.flatnonzero(frame[250].any(1))[0])
        self.assertEqual(left, sorted(left, reverse=True))
        self.assertGreater(left[0], 1600)
        self.assertEqual(left[-3:], [1200] * 3)

    def test_a_card_may_not_ride_over_a_camera_move(self):
        self.whole()
        self.studio.desk_render('film', [MOVES[0], dict(shot='close', line=2, word='was')])
        with self.assertRaisesRegex(Refused, 'score is still up on frame .* camera is on close'):
            self.studio.producer_cut('film')
        self.assertFalse((self.dir / 'clip.mp4').exists())

    def test_every_changed_part_is_refused(self):
        self.whole()
        self.studio.card_data('film', 'score', 'Blind vote', '3-0')     # same words and same art: still good
        self.studio.producer_cut('film')
        good = (self.dir / 'clip.mp4').read_bytes()
        for name, change, why in (('mix.wav', voice.wav(np.zeros(1600)), 'mix.wav'), ('shot.mjpg', b'x', 'shot.mjpg'),
                                  ('score/overlay.png', b'x', 'does not match'), ('timing.json', b'{}', 'timing.json')):
            before = (self.dir / name).read_bytes()
            (self.dir / name).write_bytes(change)
            with self.subTest(name), self.assertRaisesRegex(Refused, why):
                self.studio.producer_cut('film')
            (self.dir / name).write_bytes(before)
        self.assertEqual((self.dir / 'clip.mp4').read_bytes(), good)
        words = read(self.dir / 'words.json')
        words['lines'][0]['text'] = 'Four judges voted.'
        write(self.dir / 'words.json', words)
        with self.assertRaisesRegex(Refused, 'not approved'):
            self.studio.producer_cut('film')

    def test_a_clip_without_cards_must_say_so(self):
        self.cut()
        self.studio.desk_render('film', MOVES)
        with self.assertRaisesRegex(Refused, 'pass no_cards'):
            self.studio.producer_cut('film')
        self.assertEqual(self.studio.producer_cut('film', no_cards=True)['cards'], [])

    def test_two_long_jobs_never_run_on_one_clip(self):
        self.cut()
        draw = self.renderer.draw

        def nosy(*a):
            with self.assertRaisesRegex(Refused, 'already being worked on'):
                self.studio.producer_cut('film')
            return draw(*a)
        self.renderer.draw = nosy
        self.studio.desk_render('film', MOVES)
        self.assertEqual(len(self.renderer.takes), 1)


class Server(Clip, unittest.IsolatedAsyncioTestCase):
    async def test_the_studio_lists_every_tool_and_the_card_desk_only_its_own(self):
        async with create_connected_server_and_client_session(application(self.studio)) as s:
            tools = {t.name: t for t in (await s.list_tools()).tools}
            self.assertEqual(len(tools), 12)
            self.assertTrue(all(t.inputSchema['additionalProperties'] is False for t in tools.values()))
            got = await s.call_tool('voice_take', {'clip': 'film', 'takes': 1})
            self.assertFalse(json.loads(got.content[0].text)['sent'])
            for name, args in (('voice_cut', {'clip': 'film', 'picks': [{'take': 1}]}), ('desk_render', {'clip': 'film', 'moves': [{'shot': 'mars', 'line': 0}]}),
                               ('voice_take', {'clip': '../x'}), ('producer_cut', {'clip': 'film', 'force': True})):
                self.assertTrue((await s.call_tool(name, args)).isError, name)
        async with create_connected_server_and_client_session(application(self.desk)) as s:
            self.assertNotIn('producer_cut', [t.name for t in (await s.list_tools()).tools])
            self.assertTrue((await s.call_tool('producer_cut', {'clip': 'film'})).isError)


def load_tests(loader, *_):
    """`Server` inherits the fixtures, not a second run of every test."""
    suite = loader.loadTestsFromTestCase(type('ClipTest', (Clip, unittest.TestCase), {}))
    suite.addTest(Server('test_the_studio_lists_every_tool_and_the_card_desk_only_its_own'))
    return suite


if __name__ == '__main__':
    unittest.main()
