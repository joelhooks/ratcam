# /// script
# requires-python = ">=3.11"
# dependencies = ["mcp==1.30.0", "numpy>=1.24", "pillow>=10.1"]
# ///
"""Run `uv run scripts/desk/test_cards.py`. No network, no money: the image service is a fake."""
import io
import json
import subprocess
import tempfile
import threading
import unittest
from datetime import datetime, timezone
from pathlib import Path
from unittest import mock

import numpy as np
from mcp.shared.memory import create_connected_server_and_client_session
from PIL import Image, ImageFont

import cards
from cards import Desk, Executor, Refused
from server import application


def png(colour=(120, 90, 60), size=(800, 600)):
    out = io.BytesIO()
    Image.new('RGB', size, colour).save(out, 'PNG')
    return out.getvalue()


class Fake:
    """Counts paid calls. `fail` and `broken` stand in for a dead call and a dead download."""

    def __init__(self):
        self.paid, self.fail, self.broken, self.reply = [], None, False, None

    def account(self):
        return 'acc_00'

    def generate(self, account, endpoint, body):
        self.paid.append((endpoint, body))
        if self.fail:
            raise self.fail
        if self.reply is not None:
            return self.reply
        return json.dumps({'value': {'images': [{'url': f'u{i}'} for i in range(body['num_images'])], 'usage': {'cost': .28}}})

    def fetch(self, url):
        if self.broken:
            raise OSError('connection reset')
        return png((int(url[1:]) * 40, 90, 60))


FIRST = dict(concept='blind vote', scene='Three rats at a table.', odd_detail='They wear masks.',
             accent='the masks', clear_surface='a plain table front')


class Case:
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        # Real flushes can stall for a minute on a busy disk, and none of these tests pull the plug.
        flush = mock.patch.object(cards.os, 'fsync')
        self.fsync = flush.start()
        self.addCleanup(flush.stop)
        self.style = self.root / 'style'
        self.style.mkdir()
        (self.style / 'prompt.txt').write_text('Photo. {scene} Odd: {odd_detail} Pink: {accent}. Below: {clear_surface}.')
        (self.style / 'callback.txt').write_text('Same photo. Change only: {change}')
        (self.style / 'font.ttf').write_bytes(ImageFont.load_default(20).font_bytes)
        self.fake = Fake()
        self.desk = self.make()
        self.approve(['peer review'], ['peer reveiw'], ['Blind vote', '3-0'], ['Blind vote', '4-0'], ['a', '3'],
                     *(['Rats', f] for f in ('47%', '3 of 4', '-5', '2 → 9')))

    def approve(self, *texts, clip='clip'):
        saved = self.desk.words_draft(clip, [{'text': 'Hello.'}], [{'text': t, 'source': 'a joke'} for t in texts])
        self.desk.words_approve(clip, saved['sha256'], 'yes, in the test')

    def make(self, **kw):
        return Desk(self.root / 'work', self.style, self.fake, **kw)

    def refused(self, words, f, *a, **kw):
        with self.assertRaises(Refused) as e:
            f(*a, **kw)
        self.assertIn(words, str(e.exception))


class CardTests(Case, unittest.TestCase):
    def test_plan_fills_the_template_once_and_checks_every_field(self):
        plan = self.desk.card_plan('clip', 'one', **{**FIRST, 'scene': 'A sign with {accent}.'}, caption='peer review')
        self.assertIn('A sign with {accent}.', plan['prompt'])
        self.assertIn('Pink: the masks.', plan['prompt'])
        for clip in ('../up', 'A', '', 'a/b', '-a', 'a\n', None):
            self.refused('clip must be', self.desk.card_plan, clip, 'one', **FIRST)
        self.refused('scene must be', self.desk.card_plan, 'clip', 'one', **{**FIRST, 'scene': None})
        self.refused('scene must be', self.desk.card_plan, 'clip', 'one', **{**FIRST, 'scene': 'x' * 901})
        self.refused('six words', self.desk.card_plan, 'clip', 'one', **FIRST, caption='a b c d e f g')
        self.refused('too long', self.desk.card_plan, 'clip', 'one', **FIRST, caption='W' * 40)
        self.refused('font has no', self.desk.card_plan, 'clip', 'one', **FIRST, caption='rat 鼠')
        self.refused('need callback_to', self.desk.card_plan, 'clip', 'one', **FIRST, change='peek')

    def test_dry_run_is_free_and_send_pays_once(self):
        self.refused('call card_plan first', self.desk.card_render, 'clip', 'one')
        self.desk.card_plan('clip', 'one', **FIRST)
        dry = self.desk.card_render('clip', 'one')
        self.assertEqual((dry['sent'], dry['estimated_usd'], self.fake.paid), (False, .32, []))
        for count in (0, 5, True, 2.0):
            self.refused('count must be', self.desk.card_render, 'clip', 'one', count=count, send=True)
        self.refused('send must be', self.desk.card_render, 'clip', 'one', send='yes')
        done = self.desk.card_render('clip', 'one', send=True)
        self.assertEqual((len(done['images']), done['reported_usd'], done['sent']), (4, .28, True))
        again = self.desk.card_render('clip', 'one', send=True)
        self.assertEqual((again['sent'], len(self.fake.paid)), (False, 1))

    def test_the_send_is_on_disk_before_any_money_moves(self):
        self.desk.card_plan('clip', 'one', **FIRST)
        self.assertEqual(self.fsync.call_count, 0)
        pay, seen = self.fake.generate, []

        def generate(*a):
            seen.append((self.fsync.call_count, json.loads((self.root / 'work/clip/one/sent.json').read_text())['count']))
            return pay(*a)
        self.fake.generate = generate
        self.desk.card_render('clip', 'one', send=True)
        self.assertEqual(seen, [(2, 4)], 'the budget line and the marker')

    def test_an_unknown_outcome_is_never_retried(self):
        self.desk.card_plan('clip', 'one', **FIRST)
        self.fake.fail = TimeoutError('timed out for acc_1234')
        with self.assertRaises(Refused) as e:
            self.desk.card_render('clip', 'one', send=True)
        self.assertIn('may still have been charged', str(e.exception))
        self.assertNotIn('1234', str(e.exception))
        self.fake.fail = None
        self.refused('may have been charged', self.make().card_render, 'clip', 'one', send=True)
        self.assertEqual(len(self.fake.paid), 1)

    def test_a_failed_download_resumes_without_paying(self):
        self.desk.card_plan('clip', 'one', **FIRST)
        self.fake.broken = True
        self.refused('only repeats the download', self.desk.card_render, 'clip', 'one', send=True)
        self.refused('no finished render', self.desk.card_composite, 'clip', 'one', 1)
        self.fake.broken = False
        self.assertEqual(len(self.make().card_render('clip', 'one')['images']), 4)
        self.assertEqual(len(self.fake.paid), 1)

    def test_an_empty_or_garbled_reply_is_reported(self):
        for i, reply in enumerate(('{"images": []}', 'not json')):
            self.desk.card_plan('clip', f'c{i}', **FIRST)
            self.fake.reply = reply
            self.refused('returned no image', self.desk.card_render, 'clip', f'c{i}', send=True)
            self.refused('Check the image service before', self.desk.card_render, 'clip', f'c{i}', send=True)
        self.assertEqual(len(self.fake.paid), 2)

    def test_a_plan_changed_while_a_render_starts_is_not_sent(self):
        self.desk.card_plan('clip', 'one', **FIRST)

        def slow_account():
            self.make().card_plan('clip', 'one', **{**FIRST, 'scene': 'Something else.'})
            return 'acc_00'
        self.fake.account = slow_account
        self.refused('changed while', self.desk.card_render, 'clip', 'one', send=True)
        self.assertEqual((self.fake.paid, (self.root / 'work/spend.jsonl').exists()), ([], False))
        self.fake.account = lambda: 'acc_00'
        self.desk.card_render('clip', 'one', send=True)
        self.assertIn('Something else.', self.fake.paid[0][1]['prompt'])

    def test_after_a_send_only_the_caption_can_change(self):
        self.desk.card_plan('clip', 'one', **FIRST, caption='peer reveiw')
        pay = self.fake.generate

        def generate(*a):       # someone plans again while the paid call is out
            self.refused('only its caption', self.make().card_plan, 'clip', 'one', **{**FIRST, 'scene': 'Something else.'})
            return pay(*a)
        self.fake.generate = generate
        self.desk.card_render('clip', 'one', send=True)
        first = self.desk.card_composite('clip', 'one', 1)
        self.assertIn('card_composite again', self.desk.card_plan('clip', 'one', **FIRST, caption='peer review')['note'])
        fixed = self.desk.card_composite('clip', 'one', 1)
        self.assertEqual((first['caption_changed_after_render'], fixed['caption_changed_after_render']), (False, True))
        self.assertEqual((fixed['text'], fixed['art_sha256']), (['PEER REVIEW'], first['art_sha256']))
        self.assertNotEqual(fixed['overlay_sha256'], first['overlay_sha256'])
        for key in ('scene', 'odd_detail', 'accent', 'clear_surface'):
            self.refused('only its caption', self.desk.card_plan, 'clip', 'one', **{**FIRST, key: 'new'})
        self.assertEqual(len(self.fake.paid), 1)
        path = self.root / 'work/clip/one/plan.json'
        path.write_text(json.dumps({**json.loads(path.read_text()), 'prompt': 'swapped'}))
        self.refused('not the one that was rendered', self.desk.card_composite, 'clip', 'one', 1)

    def test_the_account_is_chosen_by_name_or_not_at_all(self):
        def listing(*accounts, app='fal'):
            return json.dumps({'items': [{'input': 'accountId: "acc_99"'}], 'namespaces': [
                *({'path': 'tools.fal', 'app': app, 'accounts': a} for a in accounts),
                {'path': 'tools.fal.queue', 'app': 'fal', 'router': 'Fal Queue API'}]})
        service = Executor('false', 'main')
        for text, want in (
                (listing('main: acc_1 (fal (fleet))'), 'acc_1'),
                (listing('other: acc_2 (x), main: acc_1 (y)'), 'acc_1'),
                (listing('main: acc_1 (x)', 'main: acc_1 (x)'), 'acc_1'),
                (listing('main: acc_1 (x)', 'main: acc_2 (y)'), 'found 2'),
                (listing('other: acc_2 (x)'), 'Listed: other'),
                (listing('not-main: acc_2 (x)'), 'found 0'),
                (listing('main: acc_1 (x)', app='elsewhere'), 'found 0'),
                (listing(), 'Listed: none'), ('{}', 'could not read'), ('acc_1', 'could not read')):
            with mock.patch.object(service, 'run', return_value=text):
                if want.startswith('acc_'):
                    self.assertEqual(service.account(), want)
                else:
                    self.refused(want, service.account)

    def test_the_daily_alarm_notes_a_send_and_never_stops_it(self):
        day = [datetime(2026, 1, 1, tzinfo=timezone.utc)]
        desk = self.make(alarm_usd=.62, now=lambda: day[0])
        for c in ('a', 'b', 'c', 'd'):
            desk.card_plan('clip', c, **FIRST)
        self.assertIsNone(desk.card_render('clip', 'a', send=True)['spend_note'])       # holds 0.32, settles at 0.28
        self.assertIsNone(desk.card_render('clip', 'b', send=True)['spend_note'])       # 0.60 is under
        self.assertIn('$0.88', desk.card_render('clip', 'c', send=True)['spend_note'])  # sent, and noted
        self.assertIn('$0.88', desk.card_render('clip', 'c')['spend_note'])
        day[0] = datetime(2026, 1, 2, tzinfo=timezone.utc)
        self.assertIsNone(desk.card_render('clip', 'd', send=True)['spend_note'])
        self.assertEqual(len(self.fake.paid), 4)
        rows = [json.loads(r) for r in (self.root / 'work/spend.jsonl').read_text().splitlines()]
        self.assertEqual([r['over'] for r in rows if 'over' in r], [False, False, True, False])

    def test_two_callers_at_once_pay_once(self):
        self.desk.card_plan('clip', 'one', **FIRST)
        gate = threading.Barrier(8)
        self.fake.account = lambda: gate.wait() and 'acc_00' or 'acc_00'
        results = []

        def go():
            try:
                results.append(self.make().card_render('clip', 'one', send=True)['sent'])
            except Refused:
                results.append('refused')
        threads = [threading.Thread(target=go) for _ in range(8)]
        [t.start() for t in threads]
        [t.join() for t in threads]
        self.assertEqual((len(self.fake.paid), results.count(True)), (1, 1))

    def test_callback_sends_the_pick_and_nothing_else_new(self):
        self.refused('call card_plan first', self.desk.card_plan, 'clip', 'two', 'peek', callback_to='one', callback_pick=1, change='x')
        self.desk.card_plan('clip', 'one', **FIRST)
        self.desk.card_render('clip', 'one', send=True)
        self.refused('pick must be', self.desk.card_plan, 'clip', 'two', 'peek', callback_to='one', callback_pick=5, change='x')
        self.refused('takes only change', self.desk.card_plan, 'clip', 'two', callback_to='one', callback_pick=1, change='x', **FIRST)
        self.desk.card_plan('clip', 'two', 'peek', callback_to='one', callback_pick=2, change='One rat peeks.')
        self.desk.card_render('clip', 'two', send=True)
        endpoint, body = self.fake.paid[-1]
        self.assertEqual(endpoint, cards.EDIT)
        self.assertEqual(len(body['image_urls']), 1)
        self.assertTrue(body['image_urls'][0].startswith('data:image/jpeg;base64,'))
        self.desk.card_plan('clip', 'three', 'peek', callback_to='one', callback_pick=2, change='Two rats peek.')
        (self.root / 'work/clip/one/art-2.png').write_bytes(png())
        self.refused('changed after', self.desk.card_render, 'clip', 'three', send=True)
        self.assertEqual(len(self.fake.paid), 2)

    def test_composite_places_the_card_the_bite_and_the_shadow(self):
        self.desk.card_plan('clip', 'one', **FIRST, caption='peer review')
        self.desk.card_render('clip', 'one', send=True)
        made = self.desk.card_composite('clip', 'one', 3)
        self.assertEqual(made['overlay_sha256'], cards.sha256((Path(made['folder']) / made['overlay']).read_bytes()))
        self.assertEqual(json.loads((self.root / 'work/clip/one/card.json').read_text()), {k: v for k, v in made.items() if k != 'folder'})
        self.assertEqual((made['contract'], made['kind'], made['text']), (1, 'photo', ['PEER REVIEW']))
        a = np.asarray(Image.open(Path(made['folder']) / made['overlay'])).astype(int)
        self.assertEqual(a.shape, (1080, 1920, 4))
        x, y = cards.AT
        self.assertEqual(tuple(a[y + 200, x + 300]), (80, 90, 60, 255), 'the picked art')
        self.assertEqual(tuple(a[y + 200, x + 3]), (*cards.CREAM, 255), 'the frame')
        self.assertEqual(tuple(a[y + 368, x + 20]), (*cards.TEAL, 255), 'the caption band')
        bitten, corner = a[y + 6, x + 632], a[y + 200, x + 660]
        self.assertTrue(0 < bitten[3] < 120 and not bitten[:3].any(), 'only shadow in the bite')
        self.assertTrue(0 < corner[3] < 120 and not corner[:3].any(), 'shadow beside the box')
        self.assertFalse(a[:, :1000, 3].any(), 'clear over the rat')

    def test_data_card_draws_a_title_and_a_figure_for_free(self):
        made = self.desk.card_data('clip', 'vote', 'Blind  vote', '3-0')
        self.assertEqual((made['kind'], made['text'], self.fake.paid), ('data', ['BLIND VOTE', '3-0'], []))
        self.assertFalse((self.root / 'work/spend.jsonl').exists())
        a = np.asarray(Image.open(Path(made['folder']) / made['overlay'])).astype(int)
        self.assertEqual(made['overlay_sha256'], cards.sha256((Path(made['folder']) / 'overlay.png').read_bytes()))
        x, y = cards.AT
        card = a[y:y + 480, x:x + 640]
        self.assertEqual(tuple(card[440 - 6, 320]), (*cards.PINK, 255), 'the panel')
        self.assertEqual(tuple(card[460, 320]), (*cards.TEAL, 255), 'teal below it')
        self.assertTrue(0 < card[6, 632, 3] < 120, 'the same bite')

        def spread(colour, area):
            hit = np.argwhere(np.abs(area[..., :3] - colour).max(2) < 3)
            return hit.min(0), hit.max(0)
        top, bottom = spread(cards.INK, card)
        self.assertTrue(top[0] >= 184 and top[1] >= 68 and bottom[0] <= 416 and bottom[1] <= 572, 'the figure stays in its panel')
        top, bottom = spread(cards.CREAM, card[30:158, 36:604])
        self.assertTrue(top[0] >= 6 and bottom[0] <= 118, 'the title stays in its space')
        again = self.desk.card_data('clip', 'vote', 'Blind vote', '4-0')
        self.assertEqual(again['text'][1], '4-0', "Pillow's own font has no en dash")
        with mock.patch.object(cards.Type, 'has', return_value=True):
            self.approve(['Rats', '4-0'], ['Rats', '47%'], ['Rats', '3 of 4'], ['Rats', '-5'], ['Rats', '2 → 9'])
            self.assertEqual(self.desk.card_data('clip', 'n', 'Rats', '4 - 0')['text'][1], '4–0')
        for figure, want in (('47%', '47%'), ('3 of 4', '3 OF 4'), ('-5', '-5'), ('2 → 9', '2 → 9')):
            self.assertEqual(self.desk.card_data('clip', 'n', 'Rats', figure)['text'][1], want)

    def test_data_card_refuses_what_it_cannot_draw_or_would_replace(self):
        for title, figure, words in (('', '3', 'title must be'), ('a', ' ', 'figure must be'), ('a', '3' * 17, 'figure must be'),
                                     ('a', 'W' * 16, 'figure is too long'), ('a b c d e', '1 of 2', 'six words'),
                                     ('W' * 40, '3', 'title is too long'), ('鼠', '3', 'reword the title'), ('a', '鼠', 'reword the figure')):
            self.refused(words, self.desk.card_data, 'clip', 'vote', title, figure)
        self.assertFalse((self.root / 'work/clip/vote').exists())
        self.refused('clip must be', self.desk.card_data, '../up', 'vote', 'a', '3')
        self.desk.card_plan('clip', 'one', **FIRST)
        self.refused('is a photo card', self.desk.card_data, 'clip', 'one', 'a', '3')
        self.desk.card_data('clip', 'vote', 'a', '3')
        self.refused('is a data card', self.desk.card_plan, 'clip', 'vote', **FIRST)

    def test_words_need_an_approval_of_the_exact_text(self):
        d, lines = self.desk, [{'text': 'We won 3-0.', 'source': 'the vote log'}, {'text': 'Only forward.'}]
        shown = [{'text': ['Blind vote', '3-0'], 'source': 'the vote log'}, {'text': ['the  ratchet'], 'source': 'a joke'}]
        self.refused('no words file', d.card_data, 'new', 'vote', 'Blind vote', '3-0')
        self.refused('no words file', d.words_approve, 'new', '0' * 64, 'yes')
        saved = d.words_draft('new', lines, shown)
        self.assertFalse(saved['approved'])
        for words in ('We won 3-0. (source: the vote log)', '2. Only forward.', 'BLIND VOTE / 3-0', 'THE RATCHET (source: a joke)'):
            self.assertIn(words, saved['for_owner'])
        self.refused('not approved', d.card_data, 'new', 'vote', 'Blind vote', '3-0')
        self.refused('not the words', d.words_approve, 'new', '0' * 64, 'yes')
        self.refused('reference must be', d.words_approve, 'new', saved['sha256'], ' ')
        d.words_approve('new', saved['sha256'], 'yes')
        self.assertEqual(d.card_data('new', 'vote', 'blind vote', '3-0')['words_sha256'], saved['sha256'])
        self.assertTrue(d.words_draft('new', lines, shown)['approved'], 'the same words stay approved')
        for title, figure in (('Blind vote', '4-0'), ('The ratchet', '3-0'), ('Only', 'one')):
            self.refused('not in the approved', d.card_data, 'new', 'x', title, figure)
        self.refused('not in the approved', d.card_plan, 'new', 'one', **FIRST, caption='peer review')
        self.assertEqual(d.card_plan('new', 'one', **FIRST, caption='The ratchet')['caption'], 'THE RATCHET')
        path = self.root / 'work/new/words.json'        # someone edits the file by hand
        path.write_text(path.read_text().replace('Only forward', 'Only backward'))
        self.refused('changed since', d.card_data, 'new', 'vote', 'Blind vote', '3-0')

    def test_unapproved_words_stop_the_paid_call_and_the_finished_card(self):
        self.desk.card_plan('new', 'one', **FIRST)
        self.assertFalse(self.desk.card_render('new', 'one')['sent'], 'a dry run needs no approval')
        self.refused('no words file', self.desk.card_render, 'new', 'one', send=True)
        self.approve(['hello'], clip='new')
        self.desk.card_plan('new', 'one', **FIRST, caption='hello')
        self.approve(['goodbye'], clip='new')
        self.refused('not in the approved', self.desk.card_render, 'new', 'one', send=True)
        self.assertEqual(self.fake.paid, [])
        self.approve(['hello'], clip='new')
        self.desk.card_render('new', 'one', send=True)
        self.approve(['goodbye'], clip='new')
        self.refused('not in the approved', self.desk.card_composite, 'new', 'one', 1)
        self.assertEqual([json.loads(r).get('alarm_usd') for r in (self.root / 'work/spend.jsonl').read_text().splitlines()], [5., None])

    def test_a_words_draft_refuses_missing_sources_and_cards_that_will_not_fit(self):
        good, card = [{'text': 'Hello.'}], {'text': ['hello'], 'source': 's'}
        for lines, shown, words in (([], [], 'lines must be'), ('Hello.', [], 'lines must be'), ([{'text': 'All 3.'}], [], 'needs a source'),
                                    ([{'text': 'a\nb'}], [], 'line 1 must be'), (good, [{'text': ['hello']}], 'source for card 1'),
                                    (good, [{**card, 'text': 'hello'}], 'card text must be'), (good, [{**card, 'text': ['a', 'b', 'c']}], 'card text must be'),
                                    (good, [{**card, 'text': ['W' * 40]}], 'too long'), (good, [{**card, 'text': ['a', 'W' * 16]}], 'figure is too long'),
                                    (good, [{**card, 'text': ['a b c d e f g']}], 'six words')):
            self.refused(words, self.desk.words_draft, 'new', lines, shown)
        self.assertFalse((self.root / 'work/new/words.json').exists())
        self.assertIn('No words on screen', self.desk.words_draft('new', good)['for_owner'])
        self.refused('clip must be', self.desk.words_draft, '../up', good)

    def clip(self, said=('Hello.', 'We won 3-0 and he won.')):
        """A finished data card, approved words and voice timings: one character every 0.05 s, 1 s between lines."""
        lines, t = [], .5
        for text in said:
            starts = [round(t + i * .05, 3) for i in range(len(text))]
            lines.append({'text': text, 'starts': starts, 'ends': [round(s + .05, 3) for s in starts]})
            t = starts[-1] + 1.05
        saved = self.desk.words_draft('c', [{'text': 'Hello.'}, {'text': 'We won 3-0 and he won.', 'source': 's'}],
                                      [{'text': ['Blind vote', '3-0'], 'source': 's'}, {'text': ['Rats', '2'], 'source': 's'}])
        self.desk.words_approve('c', saved['sha256'], 'yes, in the test')
        self.desk.card_data('c', 'vote', 'Blind vote', '3-0')
        self.desk.card_data('c', 'rats', 'Rats', '2')
        self.d = self.root / 'work/c'
        (self.d / 'timing.json').write_text(json.dumps({'frames': 120, 'lines': lines}))
        Image.new('RGB', (1920, 1080), (90, 90, 90)).save(self.style / 'shot.png')

    def test_cues_come_from_the_words(self):
        self.clip()         # line 1 is 0.50 to 0.80 s, line 2 starts at 1.80 s and "3-0" at 2.15 s
        made = self.desk.card_preview('c', [{'card': 'rats', 'line': 0, 'how': 'slide'}, {'card': 'vote', 'line': 2, 'word': '3-0'}])
        self.assertEqual(made['show'], [['rats', 0, 63, 'slide'], ['vote', 64, 119, 'cut']])
        self.assertEqual((made['shot'], made['held_seconds']), ('house still', [2.13, 1.87]))
        self.assertIn('does not show camera moves', made['notes'][0])
        saved = json.loads((self.d / 'cues.json').read_text())
        self.assertEqual((saved['show'], saved['frames'], saved['fps']), (made['show'], 120, 30))
        self.assertEqual(saved['overlays']['vote'], json.loads((self.d / 'vote/card.json').read_text())['overlay_sha256'])
        sheet = np.asarray(Image.open(made['preview'])).astype(int)
        self.assertEqual(sheet.shape, (2 * 416 + 12, 2 * 652 + 12, 3))
        self.assertLess(np.abs(sheet[56 + 100, 12 + 100] - 90).max(), 6, 'the shot')
        self.assertLess(np.abs(sheet[56 + (104 + 172) // 3, 12 + (1180 + 60) // 3] - cards.PINK).max(), 12, 'the card on it')
        one = self.desk.card_preview('c', [{'card': 'vote', 'line': 2, 'until_line': 2, 'until_word': '3-0', 'extra_seconds': .5}])
        self.assertEqual(one['show'], [['vote', 54, 83, 'cut']])
        timing = json.loads((self.d / 'timing.json').read_text())
        timing['lines'][-1]['ends'][-1] = 9.       # the full stop carries silence, some of it cut off
        timing['lines'][-1]['ends'][-2] = 2.9      # the last letter
        (self.d / 'timing.json').write_text(json.dumps(timing))
        self.assertEqual(self.desk.card_preview('c', [{'card': 'vote', 'line': 2, 'until_line': 2}])['show'][0][2], 86)

    def test_cues_that_cannot_work_are_refused(self):
        self.clip()
        good = {'card': 'vote', 'line': 2}
        for cues, words in (([], 'at least one'), ([{**good, 'line': 3}], 'line must be 1 to 2'), ([{**good, 'word': 'won'}], '2 times'),
                            ([{**good, 'word': 'lost'}], '0 times'), ([{**good, 'word': '3'}, good], 'must end after'),
                            ([good, {'card': 'rats', 'line': 1}], 'must end after'), ([{**good, 'until_line': 2, 'extra_seconds': 9}], 'must end after'),
                            ([{**good, 'until_word': '3-0'}], 'need until_line'), ([{'card': 'rats', 'line': 1}, {**good, 'how': 'slide'}], 'only the first'),
                            ([{**good, 'card': 'new'}], 'not finished'), ([{**good, 'card': '../up'}], 'card must be')):
            self.refused(words, self.desk.card_preview, 'c', cues)
        self.assertFalse((self.d / 'cues.json').exists())
        (self.d / 'vote/overlay.png').write_bytes(png())
        self.refused('make the card again', self.desk.card_preview, 'c', [good])

    def test_the_voice_must_say_the_approved_script(self):
        cue = [{'card': 'vote', 'line': 1}]
        self.clip(said=('Hello.', 'We won 4-0 and he won.'))
        self.refused('at line 2', self.desk.card_preview, 'c', cue)
        self.clip(said=('Hello.',))
        self.refused("Said: 'nothing'", self.desk.card_preview, 'c', cue)
        self.clip()
        good = json.loads((self.d / 'timing.json').read_text())
        for broken in ({}, {**good, 'frames': 10}, {**good, 'lines': [{**good['lines'][0], 'ends': []}]}, {**good, 'lines': good['lines'][::-1]}):
            (self.d / 'timing.json').write_text(json.dumps(broken))
            self.refused('not usable', self.desk.card_preview, 'c', cue)
        (self.d / 'timing.json').unlink()
        self.refused('no timing.json', self.desk.card_preview, 'c', cue)

    def test_a_clip_with_a_shot_is_previewed_on_its_own_frames(self):
        self.clip()
        ramp = np.repeat(np.arange(120, dtype=np.uint8), 192 * 108 * 3) * 2      # frame n is grey 2n
        made = subprocess.run(['ffmpeg', '-nostdin', '-v', 'error', '-f', 'rawvideo', '-pix_fmt', 'rgb24', '-s', '192x108', '-r', '30', '-i', '-',
                               '-c:v', 'mjpeg', '-q:v', '2', str(self.d / 'shot.mjpg')], input=ramp.tobytes())
        self.assertEqual(made.returncode, 0)
        out = self.desk.card_preview('c', [{'card': 'vote', 'line': 2, 'word': '3-0'}])
        self.assertEqual((out['shot'], out['show']), ('shot.mjpg', [['vote', 64, 119, 'cut']]))
        sheet = np.asarray(Image.open(out['preview'])).astype(int)
        self.assertLess(abs(sheet[150, 100, 1] - 128), 6)
        self.assertLess(abs(sheet[150, 752, 1] - 238), 6)
        self.assertEqual(out['notes'], [])
        (self.d / 'shot.json').write_text(json.dumps({'moves': [['desk', 0, 99, None], ['close', 100, 119, None]]}))
        long, short = {'card': 'vote', 'line': 2, 'word': '3-0'}, {'until_line': 2, 'until_word': 'he won'}
        [note] = self.desk.card_preview('c', [long])['notes']
        self.assertIn('vote is up on frame 100, when the camera is on close', note)
        self.assertEqual(self.desk.card_preview('c', [{**long, **short}])['notes'], [])
        timing = json.loads((self.d / 'timing.json').read_text())
        (self.d / 'timing.json').write_text(json.dumps({**timing, 'frames': 130}))
        self.refused('shorter than', self.desk.card_preview, 'c', [{'card': 'vote', 'line': 2}])

    def test_a_sheet_shows_every_candidate(self):
        self.desk.card_plan('clip', 'one', **FIRST, caption='peer review')
        self.refused('no finished render', self.desk.card_sheet, 'clip', 'one')
        self.desk.card_render('clip', 'one', count=3, send=True)
        made = self.desk.card_sheet('clip', 'one')
        with Image.open(made['sheet']) as sheet:
            self.assertEqual((made['picks'], sheet.size), (3, (2 * 824 + 12, 2 * 536 + 12)))

    def test_type_keeps_one_size_floor_two_rows_and_a_drawn_arrow(self):
        font = self.style / 'font.ttf'
        self.assertEqual(cards.layout(font, 'rat')[1], ['RAT'])
        t, rows = cards.layout(font, 'one eye → all the wisdom')
        self.assertEqual(len(rows), 2)
        self.assertGreaterEqual(t.caps, cards.MIN_CAPS * cards.K)
        art = Image.new('RGB', (640, 480))
        self.assertTrue((np.abs(np.asarray(cards.box(art, font, 'a → b'))[..., :3].astype(int) - cards.PINK).max(2) < 3).sum() > 300)
        self.refused('4:3', cards.box, Image.new('RGB', (640, 640)), font)

    def test_downloads_stay_on_the_image_host(self):
        for url in ('http://v3.fal.media/a', 'https://fal.media.example.com/a', 'file:///etc/passwd', 'https://example.com/a'):
            with self.assertRaises(RuntimeError):
                Executor('false', 'main').fetch(url)

    def test_style_folder_must_be_complete(self):
        (self.style / 'callback.txt').unlink()
        with self.assertRaises(ValueError):
            self.make()


class ServerTests(Case, unittest.IsolatedAsyncioTestCase):
    async def test_mcp_lists_strict_tools_and_reports_refusals(self):
        async with create_connected_server_and_client_session(application(self.desk)) as s:
            tools = {t.name: t for t in (await s.list_tools()).tools}
            self.assertEqual(sorted(tools), ['card_composite', 'card_data', 'card_plan', 'card_preview', 'card_render', 'card_sheet', 'words_approve', 'words_draft'])
            self.assertTrue(all(t.inputSchema['additionalProperties'] is False for t in tools.values()))
            saved = json.loads((await s.call_tool('words_draft', {'clip': 'clip', 'lines': [{'text': 'Hello.'}], 'cards': [
                {'text': ['Blind vote', '3-0'], 'source': 'the vote log'}]})).content[0].text)
            early = await s.call_tool('card_data', {'clip': 'clip', 'card': 'vote', 'title': 'Blind vote', 'figure': '3-0'})
            self.assertTrue(early.isError and 'not approved' in early.content[0].text)
            await s.call_tool('words_approve', {'clip': 'clip', 'sha256': saved['sha256'], 'reference': 'yes, in the test'})
            bad = await s.call_tool('card_plan', {'clip': 'clip', 'card': 'one', **FIRST, 'path': '/tmp/x'})
            self.assertTrue(bad.isError)
            self.assertFalse((await s.call_tool('card_plan', {'clip': 'clip', 'card': 'one', **FIRST})).isError)
            dry = await s.call_tool('card_render', {'clip': 'clip', 'card': 'one'})
            self.assertFalse(json.loads(dry.content[0].text)['sent'])
            early = await s.call_tool('card_composite', {'clip': 'clip', 'card': 'one', 'pick': 1})
            self.assertTrue(early.isError and 'card_render first' in early.content[0].text)
            await s.call_tool('card_render', {'clip': 'clip', 'card': 'one', 'send': True})
            done = await s.call_tool('card_composite', {'clip': 'clip', 'card': 'one', 'pick': 1})
            self.assertEqual(json.loads(done.content[0].text)['box'], [1180, 104, 640, 480])
            vote = await s.call_tool('card_data', {'clip': 'clip', 'card': 'vote', 'title': 'Blind vote', 'figure': '3-0'})
            self.assertEqual(json.loads(vote.content[0].text)['kind'], 'data')


if __name__ == '__main__':
    unittest.main()
