# /// script
# requires-python = ">=3.11"
# dependencies = ["mcp==1.30.0", "numpy>=1.24", "pillow>=10.1"]
# ///
"""Run `uv run scripts/desk/test_clip.py`. No network, no money and no renderer: the voice and the replay are fakes."""
import asyncio
import base64
import io
import json
import subprocess
import threading
import time
import unittest
from pathlib import Path
from unittest import mock

import numpy as np
from mcp import types
from mcp.shared.memory import create_connected_server_and_client_session
from PIL import Image

import approved
import final
import preview
import render
import studio as studio_
import voice
from cards import AT, Refused
from common import LEFT, private, read, sha256, write
from render import SHOTS, Renderer
from server import application
from studio import Studio
from test_cards import Case
from voice import RATE, Voice

LINES = ['Three judges voted.', 'It was 3-0, Niko.', 'I made both.']
PICKS = [dict(take=1, gap_seconds=.5), dict(take=1, gap_seconds=.4), dict(take=1, gap_seconds=.6)]
NIKO = [{'word': 'Niko', 'as': 'Neeko'}]
MOVES = [dict(shot='desk', line=0), dict(shot='near', line=3, extra_seconds=-.2)]


class FakeVoice:
    """A tone for each line, 50 ms a character, with 100 ms of silence at each end. `then` runs after each call."""
    usd = 40.

    def __init__(self):
        self.said, self.broken, self.spoil, self.then = [], None, {}, lambda: None

    def speak(self, text, log=None):
        self.said.append(text)
        if self.broken:
            raise self.broken
        self.then()
        n = len(text)
        x = np.zeros(int(RATE * (.2 + n * .05)))
        t = np.arange(int(RATE * n * .05)) / RATE
        x[RATE // 10:RATE // 10 + len(t)] = .3 * np.sin(2 * np.pi * 220 * t)
        # The service times silence as part of the first and last characters.
        starts = [0., *(.1 + .05 * i for i in range(1, n))]
        reply = dict(audio=base64.b64encode(voice.wav(x)).decode(), characters=list(text), starts=starts, ends=[*starts[1:], len(x) / RATE])
        return json.dumps({**reply, **self.spoil.get(text, {})})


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

    def draft(self, lines=LINES, respell=None, cards=(('Blind vote', '3-0'),)):
        return self.studio.words_draft('film', [{'text': t, 'source': 'the vote', **({'respell': respell} if respell and i == 1 else {})} for i, t in enumerate(lines)],
                                       [{'text': list(c), 'source': 'the vote'} for c in cards])

    def agree(self, *a, **kw):
        self.studio.words_approve('film', self.draft(*a, **kw)['sha256'], 'yes, in the test')

    def spent(self):
        path = self.root / 'work/spend.jsonl'
        return [json.loads(row) for row in path.read_text().splitlines()] if path.is_file() else []

    def cut(self):
        self.studio.voice_take('film', 1, send=True)
        return self.studio.voice_cut('film', PICKS)

    def card(self):
        self.studio.card_data('film', 'score', 'Blind vote', '3-0')
        return self.studio.card_preview('film', [dict(card='score', line=2, word='3-0', until_line=2, how='slide')])

    # ---------- voice ----------

    def test_a_dry_run_sends_nothing_and_says_what_it_would_say(self):
        self.agree(respell=NIKO)
        got = self.studio.voice_take('film', 2)
        self.assertEqual((got['sent'], got['lines'][1]['said'], self.voice.said, self.spent()), (False, 'It was 3-0, Neeko.', [], []))
        self.assertEqual((got['calls'], got['characters'], got['estimated_usd']), (6, 2 * (19 + 18 + 12), 3.92))

    def test_unapproved_words_are_never_sent(self):
        self.studio.words_draft('film', [{'text': 'Other words.'}], [])
        with self.assertRaisesRegex(Refused, 'not approved'):
            self.studio.voice_take('film', 1, send=True)
        self.assertEqual(self.voice.said, [])

    def test_the_owner_sees_and_approves_what_the_voice_is_given(self):
        plain = self.draft()
        self.assertEqual((plain['approved'], 'voice is given' in plain['for_owner']), (True, False))      # as it was before respellings
        got = self.draft(respell=NIKO)
        self.assertIn('the voice is given: It was 3-0, Neeko.', got['for_owner'])
        self.assertEqual((got['approved'], got['sha256'] == plain['sha256']), (False, False))
        with self.assertRaisesRegex(Refused, 'not approved'):
            self.studio.voice_take('film', 1, send=True)
        self.studio.words_approve('film', got['sha256'], 'yes, in the test')
        with self.assertRaises(TypeError):
            self.studio.voice_take('film', 1, respell=[{'line': 1, 'word': 'Three', 'as': 'Nine'}], send=True)
        words = read(self.dir / 'words.json')
        words['lines'][1]['respell'][0]['as'] = 'Something else entirely'
        write(self.dir / 'words.json', words)
        with self.assertRaisesRegex(Refused, 'not approved'):
            self.studio.voice_take('film', 1, send=True)
        self.assertEqual(self.voice.said, [])

    def test_a_take_of_an_older_respelling_never_reaches_a_film(self):
        self.agree(respell=NIKO)
        self.cut()
        self.studio.desk_render('film', MOVES)
        self.card()
        listen = self.studio.producer_cut('film')['listen_for']
        self.assertEqual(listen, [dict(line=2, approved=LINES[1], voice_was_given='It was 3-0, Neeko.')])
        for swaps in ([{'word': 'Niko', 'as': 'Nicko'}], None):
            self.agree(respell=swaps)
            with self.subTest(swaps), self.assertRaisesRegex(Refused, 'line 2 take 1 was made from'):
                self.studio.voice_cut('film', PICKS)
            with self.subTest(swaps), self.assertRaisesRegex(Refused, 'line 2 was voiced from'):
                self.studio.producer_cut('film')
        self.assertEqual([row['to_buy'] for row in self.studio.voice_take('film', 1)['lines']], [0, 1, 0])

    def test_a_respelled_word_keeps_its_approved_spelling_and_time(self):
        self.agree(respell=NIKO)
        self.studio.voice_take('film', 1, [2], send=True)
        got = read(self.dir / 'voice/2-1.json')
        self.assertEqual((got['text'], got['said'], len(got['starts'])), (LINES[1], 'It was 3-0, Neeko.', len(LINES[1])))
        # N starts where Neeko starts, and the full stop starts where Neeko ends.
        self.assertAlmostEqual(got['starts'][12], .7, 3)
        self.assertAlmostEqual(got['ends'][15], .95, 3)
        self.assertAlmostEqual(got['starts'][16], .95, 3)

    def test_a_respelling_must_name_one_word_of_its_line(self):
        for word in ('Neeko', 'iko', 'niko'):
            with self.subTest(word), self.assertRaisesRegex(Refused, 'times'):
                self.draft(respell=[{'word': word, 'as': 'x'}])
        with self.assertRaisesRegex(Refused, 'overlap'):
            self.draft(respell=[{'word': 'It was', 'as': 'x'}, {'word': 'was 3-0', 'as': 'y'}])
        with self.assertRaisesRegex(Refused, 'must be a list'):
            self.draft(respell='Neeko')

    def test_asking_again_buys_only_what_is_missing(self):
        self.studio.voice_take('film', 2, [1], send=True)
        before = (self.dir / 'voice/1-1.audio').read_bytes()
        got = self.studio.voice_take('film', 2, send=True)
        self.assertEqual([(m['line'], m['take']) for m in got['made']], [(2, 1), (3, 1), (2, 2), (3, 2)])       # one of each before a second
        again = self.studio.voice_take('film', 2, send=True)
        self.assertEqual((again['sent'], again['made'], again['calls'], len(self.voice.said)), (False, [], 0, 6))
        self.assertEqual([m['take'] for m in self.studio.voice_take('film', 3, [1], send=True)['made']], [3])
        self.assertEqual((self.dir / 'voice/1-1.audio').read_bytes(), before)

    def test_one_send_stops_at_its_limits_and_says_what_is_left(self):
        for limit in ({'MAX_CALLS': 4}, {'MAX_SECONDS': -1}):
            with self.subTest(limit), mock.patch.multiple(studio_, **limit):
                got = self.studio.voice_take('film', 2, send=True)
                self.assertEqual((len(self.voice.said), got['still_missing']), (4, [dict(line=2, takes=1), dict(line=3, takes=1)]))
                self.assertIn('call again', ' '.join(got['notes']))
        self.assertEqual(self.studio.voice_take('film', 2, send=True)['still_missing'], [])

    def test_nothing_more_is_bought_once_the_caller_has_gone(self):
        left = threading.Event()
        token = LEFT.set(left)
        self.addCleanup(LEFT.reset, token)
        self.voice.then = left.set
        got = self.studio.voice_take('film', 4, send=True)
        self.assertEqual((len(self.voice.said), [(m['line'], m['take']) for m in got['made']]), (1, [(1, 1)]))     # the paid one is kept

    def test_other_words_approved_during_a_send_stop_it(self):
        self.voice.then = lambda: self.agree([LINES[0], 'It was 2-1, Niko.', LINES[2]])
        with self.assertRaisesRegex(Refused, 'before line 2: other words were approved .* 1 new takes are saved'):
            self.studio.voice_take('film', 1, send=True)
        self.assertEqual(self.voice.said, LINES[:1])

    def test_every_paid_call_is_logged_once_and_the_alarm_is_passed_on(self):
        self.studio.alarm_usd = 1.
        got = self.studio.voice_take('film', 1, send=True)              # 19, 17 and 12 characters at $40 a thousand
        self.assertEqual([(r['key'], r['characters'], r['usd']) for r in self.spent()],
                         [('film/voice/1-1', 19, .76), ('film/voice/2-1', 17, .68), ('film/voice/3-1', 12, .48)])
        self.assertEqual(got['estimated_usd'], 1.92)
        self.assertIn('$1.92 spent today', got['spend_note'])
        self.voice.broken = RuntimeError('the voice command exited 1; see voice.log')
        with self.assertRaisesRegex(Refused, r'may still have been charged\. 0 new takes.*\$2\.68 spent today'):
            self.studio.voice_take('film', 2, send=True)
        self.voice.broken = None
        self.assertEqual(self.studio.voice_take('film', 2, [1], send=True)['made'][0]['take'], 3)       # the lost call keeps its number
        self.assertEqual(len({r['key'] for r in self.spent()}), 5)

    def test_a_busy_voice_costs_nothing(self):
        self.voice.broken = Refused('the voice command is busy and did nothing')
        with self.assertRaisesRegex(Refused, 'line 1: the voice command is busy'):
            self.studio.voice_take('film', 1, send=True)
        self.assertEqual([(r['key'], r['usd']) for r in self.spent()], [('film/voice/1-1', .76), ('film/voice/1-1', 0)])

    def test_a_reply_that_cannot_be_used_is_kept_counted_and_tried_again_for_free(self):
        for spoil in ({'characters': ['x']}, {'characters': list('Three judges walked')}, {'audio': 'aGk='}, {'audio': None}, {'starts': [1.] * 18 + [0.]}):
            with self.subTest(spoil):
                self.setUp()
                self.voice.spoil = {LINES[0]: spoil}
                got = self.studio.voice_take('film', 2, send=True)
                self.assertEqual([(m['line'], m['take']) for m in got['made']], [(2, 1), (3, 1), (2, 2), (3, 2)])
                self.assertEqual((self.voice.said.count(LINES[0]), got['still_missing']), (1, [dict(line=1, takes=1)]))
                self.assertIn('1-1.reply.json is paid for but', got['notes'][0])
                self.assertEqual(read(self.dir / 'voice/1-1.reply.json')['said'], LINES[0])
                self.assertEqual(self.studio.voice_take('film', 1, send=True)['calls'], 0)
                fixed = read(self.dir / 'voice/1-1.reply.json')
                write(self.dir / 'voice/1-1.reply.json', dict(fixed, reply=FakeVoice().speak(LINES[0])))
                got = self.studio.voice_take('film', 1, [1], send=True)
                self.assertEqual((got['calls'], got['made'][0]['take'], got['sent']), (0, 1, False))
                self.assertFalse((self.dir / 'voice/1-1.reply.json').exists())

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
        # At 50 ms a character, "3-0" starts at the seventh of line 2 and "Niko" ends at the sixteenth.
        start = got['lines'][1]['starts']
        self.assertEqual(self.card()['show'], [['score', round((start + .35) * 30), round((start + .8) * 30) - 1, 'slide']])

    def test_a_take_of_older_words_is_refused(self):
        self.studio.voice_take('film', 1, send=True)
        self.agree([LINES[0], 'It was 2-1, Niko.', LINES[2]])
        with self.assertRaisesRegex(Refused, 'line 2 take 1 says'):
            self.studio.voice_cut('film', PICKS)

    def test_a_changed_take_is_refused(self):
        self.studio.voice_take('film', 1, send=True)
        (self.dir / 'voice/3-1.audio').write_bytes(voice.wav(np.ones(9000) * .2))
        with self.assertRaisesRegex(Refused, 'line 3 take 1 changed'):
            self.studio.voice_cut('film', PICKS)

    def test_a_take_with_backwards_times_leaves_the_last_cut_alone(self):
        self.cut()
        before = {p.name: p.read_bytes() for p in self.dir.glob('*.*') if p.is_file()}
        take = read(self.dir / 'voice/2-1.json')
        take['starts'][3], take['starts'][9] = take['starts'][9], take['starts'][3]
        write(self.dir / 'voice/2-1.json', take)
        with self.assertRaisesRegex(Refused, 'not usable'):
            self.studio.voice_cut('film', PICKS)
        self.assertEqual({p.name: p.read_bytes() for p in self.dir.glob('*.*') if p.is_file()}, before)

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

    def test_every_shot_keeps_his_ears_in_the_picture_and_off_the_card(self):
        up, side = .3625, .2354     # how far a lifted ear reaches above his face, and a resting one beside it, at zoom 1
        far_left, far_right = .282, .278    # the furthest each ear swings from his face in two minutes of body life
        for name, (zoom, x, y) in SHOTS.items():
            with self.subTest(name):
                if name in render.CROPS_EARS:       # deep enough into a resting ear to look meant
                    self.assertLessEqual((y - .35 / zoom) * 1080, -150)
                else:
                    self.assertGreaterEqual((y - up / zoom) * 1080, 30)
        self.assertGreater(SHOTS['near'][0] / SHOTS['tight'][0], 1.4)       # a punch-in he visibly jumps on
        zoom, x, _ = SHOTS['desk']
        self.assertLessEqual((x + side / zoom) * 1920, AT[0] - 30)
        self.assertGreaterEqual((x - far_left / zoom) * 1920, 10)
        self.assertLessEqual((x + far_right / zoom) * 1920, AT[0] - 30)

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

    def listen(self):
        write(self.style / 'settings.json', {'new_ears': True})
        return self.cut()

    def test_ears_land_on_the_word_and_one_can_flick_alone(self):
        cut = self.listen()
        got = self.studio.desk_render('film', MOVES, ears=[dict(move='up', line=2), dict(move='flick', ear='left', line=3, word='both')])
        track = self.renderer.takes[0]['ears']
        word = round(cut['lines'][1]['starts'] * 30)
        self.assertEqual((len(track), track[word - 2], track[word], track[word + 2]), (cut['frames'], [0, 0, 0], [.5, .5, 0], [1, 1, 0]))
        self.assertEqual(track[word + 18], [0, 0, 0])
        (up, flick) = got['ears']
        self.assertEqual(up, ['up', 'both', word - 2, word + 18, word + 2])
        self.assertEqual((flick[:2], track[flick[4]]), (['flick', 'left'], [.8, 0, 0]))
        self.assertEqual(read(self.dir / 'shot.json')['ears'], got['ears'])

    def test_ears_stay_back_as_long_as_asked_and_do_not_lift_while_flat(self):
        cut = self.listen()
        got = self.studio.desk_render('film', MOVES, ears=[dict(move='back', line=1, until_line=2), dict(move='up', line=2), dict(move='back', line=3)])
        track = self.renderer.takes[0]['ears']
        first, second = [round(cut['lines'][i]['starts'] * 30) for i in (0, 2)]
        until = got['ears'][0][3] - 11
        self.assertAlmostEqual(until, cut['lines'][1]['ends'] * 30, delta=2)
        self.assertEqual((track[first], track[first + 9], track[until], track[until + 11]), ([0, 0, 0], [0, 0, .55], [0, 0, .55], [0, 0, 0]))
        self.assertEqual(max(max(row[:2]) for row in track), 0)
        self.assertEqual([track[i] for i in (second + 9, -1)], [[0, 0, .55]] * 2)
        self.assertEqual(got['ears'][2], ['back', 'both', second, cut['frames'] - 1, second + 9])
        self.card()
        self.assertEqual(self.studio.producer_cut('film')['ears'], got['ears'])

    def test_ears_stay_still_while_a_shot_crops_them(self):
        cut = self.cut()
        write(self.style / 'settings.json', {'new_ears': True})
        punch = [MOVES[0], dict(shot='tight', line=3)]
        at = round(cut['lines'][2]['starts'] * 30)
        for moves, row in ((punch, dict(move='up', line=3)), (punch, dict(move='back', line=2)),
                           (punch, dict(move='up', line=3, extra_seconds=-.2)),        # still settling as the camera cuts in
                           ([MOVES[0], dict(shot='near', line=3, creep_to='tight')], dict(move='up', line=3))):
            with self.subTest(row=row, moves=moves), self.assertRaisesRegex(Refused, f'on tight for frames {at} to .* or use close'):
                self.studio.desk_render('film', moves, ears=[row])
        self.assertEqual(self.renderer.takes, [])
        got = self.studio.desk_render('film', punch, ears=[dict(move='up', line=1)])
        self.assertLess(got['ears'][0][3], at)
        self.assertEqual(self.renderer.takes[0]['camera'][at], list(SHOTS['tight']))

    def test_ear_moves_he_cannot_make_are_refused(self):
        self.cut()
        up = dict(move='up', line=2)
        with self.assertRaisesRegex(Refused, 'only the new ears'):
            self.studio.desk_render('film', MOVES, ears=[up])
        write(self.style / 'settings.json', {'new_ears': True})
        for row, why in ((dict(up, move='wiggle'), 'needs a move'), (dict(up, ear='middle'), 'left, right or both'), (dict(up, until_line=3), 'one quick move'),
                         (dict(move='back', ear='left', line=1), 'both ears'), (dict(up, line=1, extra_seconds=-2), 'outside the'),
                         (dict(move='back', line=3, until_line=1), 'must run forward'), (dict(up, word='nope'), '0 times')):
            with self.subTest(why), self.assertRaisesRegex(Refused, why):
                self.studio.desk_render('film', MOVES, ears=[row])
        self.assertEqual(self.renderer.takes, [])
        self.studio.desk_render('film', MOVES)
        self.assertNotIn('ears', self.renderer.takes[0])        # an older renderer still draws a clip with no ear moves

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
        log = self.root / 'log'
        self.assertEqual(json.loads(Voice(str(say), 1).speak('a', log))['characters'], ['a'])
        self.assertEqual(json.loads((self.root / 'say.in').read_text()), {'text': 'a'})
        self.assertEqual(Renderer(str(draw), '1920x1080').draw(Path('t'), Path('o'), (1920, 1080), log, 9), '1920x1080')
        with self.assertRaisesRegex(RuntimeError, 'exited 1'):
            Renderer(str(draw), '64x36').draw(Path('t'), Path('o'), (64, 36), log, 9)

    def script(self, body):
        path = self.root / 'command'
        path.write_text('#!/bin/sh\n' + body)
        path.chmod(0o755)
        return str(path)

    def test_what_a_private_command_prints_stays_in_its_log(self):
        log = self.root / 'log'
        log.write_text('older')
        log.chmod(0o644)
        for body, kind, why in (('echo host-7 key-9; echo host-7 key-9 >&2; exit 4', RuntimeError, 'the voice command exited 4; see log'),
                                ('echo host-7 key-9 >&2; exit 75', Refused, 'the voice command is busy and did nothing; see log, and try again later')):
            with self.subTest(why), self.assertRaises(kind) as e:
                private('voice', [self.script(body)], log, 9, b'')
            self.assertEqual(str(e.exception), why)
            self.assertIn('key-9', log.read_text())
        self.assertEqual(log.stat().st_mode & 0o777, 0o600)
        with self.assertRaises(RuntimeError) as e:
            private('voice', ['/secret/place/none'], log, 9, b'')
        self.assertNotIn('secret', str(e.exception))

    def test_a_command_that_hangs_is_stopped_with_everything_it_started(self):
        beat = self.root / 'beat'
        body = f"trap 'echo stopped >&2' TERM\n(trap '' TERM; while :; do echo x >> {beat}; sleep .05; done) &\nwait\nsleep .2\n"
        with self.assertRaisesRegex(RuntimeError, 'took over 1 s and was stopped'):
            private('render', [self.script(body)], self.root / 'log', 1)
        self.assertIn('stopped', (self.root / 'log').read_text())        # it was asked first, so it can stop a job elsewhere
        size = beat.stat().st_size
        time.sleep(.3)
        self.assertEqual(beat.stat().st_size, size)

    def test_a_shot_from_another_device_never_replaces_the_last_one(self):
        self.cut()
        self.studio.desk_render('film', MOVES)
        before = (self.dir / 'shot.mjpg').read_bytes(), read(self.dir / 'shot.json')
        for said, why in (('echo "device: llvmpipe on host-7"', 'drew on another device'), ('echo drawing on host-7', 'did not say which device'),
                          ('echo "device: The GPU"; echo "device: llvmpipe"', 'drew on another device')):
            self.studio.renderer = Renderer(self.script(f'mkdir "$2"; echo x > "$2/frames.mjpg"; echo x > "$2/trace.jsonl"; {said}\n'), 'The GPU')
            with self.subTest(said), self.assertRaisesRegex(RuntimeError, why) as e:
                self.studio.desk_render('film', MOVES)
            self.assertNotIn('host-7', str(e.exception))
        self.assertEqual(((self.dir / 'shot.mjpg').read_bytes(), read(self.dir / 'shot.json')), before)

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

    def test_the_preview_warns_of_a_creep_the_cut_would_refuse(self):
        self.cut()
        self.card()
        self.studio.desk_render('film', [dict(shot='desk', line=0, creep_to='near'), dict(shot='near', line=3, extra_seconds=-.2)])
        self.assertIn('desk, drifting to near, so producer_cut will refuse', self.card()['notes'][0])
        with self.assertRaisesRegex(Refused, 'desk, drifting to near'):
            self.studio.producer_cut('film')
        self.studio.desk_render('film', MOVES)
        self.assertEqual(self.card()['notes'], [])

    def test_other_words_approved_during_the_cut_leave_the_last_film_alone(self):
        self.whole()
        self.studio.producer_cut('film')
        before = (self.dir / 'clip.mp4').read_bytes(), read(self.dir / 'clip.json')
        inspect = final.inspect

        def swap(*a):
            self.agree(['Three rats voted.', *LINES[1:]])
            return inspect(*a)
        with mock.patch.object(final, 'inspect', swap), self.assertRaisesRegex(Refused, 'other words were approved'):
            self.studio.producer_cut('film')
        self.assertEqual(((self.dir / 'clip.mp4').read_bytes(), read(self.dir / 'clip.json')), before)
        self.assertEqual(list(self.dir.glob('.tmp-*')), [])

    def test_a_dead_encoder_is_not_blamed_on_the_shot(self):
        cut = self.cut()
        self.studio.desk_render('film', MOVES)
        with self.assertRaisesRegex(RuntimeError, 'ffmpeg stopped while writing the film. The shot is fine; see cut.log'):
            final.assemble(self.dir / 'shot.mjpg', self.dir / 'mix.wav', '/dev/full', self.dir / 'cut.log', cut['frames'], (1920, 1080), [], {}, {})
        with self.assertRaisesRegex(Refused, 'call desk_render again'):
            final.assemble(self.dir / 'shot.mjpg', self.dir / 'mix.wav', self.root / 'x.mp4', self.dir / 'cut.log', cut['frames'] + 1, (1920, 1080), [], {}, {})

    def test_approved_card_words_are_never_dropped_in_silence(self):
        self.agree(cards=(('Blind vote', '3-0'), ('Peer review',)))
        self.whole()
        self.assertEqual(self.studio.producer_cut('film')['approved_but_not_shown'], [['PEER REVIEW']])
        (self.dir / 'cues.json').unlink()
        with self.assertRaisesRegex(Refused, 'include card text'):
            self.studio.producer_cut('film', no_cards=True)

    def test_a_clip_without_cards_must_say_so(self):
        self.agree(cards=())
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
    async def test_a_cancelled_call_stops_buying(self):
        began = asyncio.Event()
        loop = asyncio.get_running_loop()
        gone = threading.Event()

        def hold():
            loop.call_soon_threadsafe(began.set)
            gone.wait(10)
        self.voice.then = hold
        async with create_connected_server_and_client_session(application(self.studio)) as s:
            number = s._request_id
            call = asyncio.create_task(s.call_tool('voice_take', {'clip': 'film', 'takes': 4, 'send': True}))
            await asyncio.wait_for(began.wait(), 10)
            await s.send_notification(types.ClientNotification(types.CancelledNotification(
                method='notifications/cancelled', params=types.CancelledNotificationParams(requestId=number))))
            with self.assertRaisesRegex(Exception, 'cancelled'):
                await call
            gone.set()
            for _ in range(100):                # the paid reply is still saved
                if (self.dir / 'voice/1-1.json').is_file():
                    break
                await asyncio.sleep(.05)
            again = await s.call_tool('voice_take', {'clip': 'film', 'takes': 1})
        self.assertEqual((self.voice.said, json.loads(again.content[0].text)['calls']), (LINES[:1], 2))

    async def test_the_studio_lists_every_tool_and_the_card_desk_only_its_own(self):
        async with create_connected_server_and_client_session(application(self.studio)) as s:
            tools = {t.name: t for t in (await s.list_tools()).tools}
            self.assertEqual(len(tools), 13)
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
    for name in vars(Server):
        if name.startswith('test_'):
            suite.addTest(Server(name))
    return suite


if __name__ == '__main__':
    unittest.main()
