# /// script
# requires-python = ">=3.11"
# dependencies = ["mcp==1.30.0"]
# ///
"""Run `uv run scripts/live/booth/test_adapter.py`. No network listener."""
import asyncio
import secrets
import tempfile
from pathlib import Path
import unittest

import httpx
from mcp import ClientSession
from mcp.client.streamable_http import streamable_http_client

from adapter import application
from guard import Booth


class AdapterTests(unittest.IsolatedAsyncioTestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.path = Path(self.tmp.name) / 'calls.db'
        self.now = 0
        self.call = secrets.token_hex(16)
        self.b = Booth(self.path, lambda: self.now)
        self.addCleanup(self.b.db.close)
        self.assertTrue(self.b.start(self.call))

    def test_lifetime_and_restart(self):
        self.now = 9
        self.assertTrue(self.b.heartbeat(self.call))
        self.now = 16
        self.assertTrue(self.b.active(self.call))
        self.assertFalse(self.b.heartbeat('wrong'))
        self.now = 24
        self.assertFalse(self.b.heartbeat(self.call))
        self.assertEqual(self.b.outbox.get_nowait().cue, {'tool': 'neutral'})
        fresh = Booth(self.path)
        self.addCleanup(fresh.db.close)
        self.assertFalse(fresh.start(self.call))
        self.assertTrue(fresh.start(secrets.token_hex(16)))

    def test_budget_and_no_zoom_over_graphic(self):
        def submit(name, **args):
            return self.b.submit(self.call, name, args)['accepted']
        self.assertFalse(submit('camera_cut', extra='close'))
        self.assertFalse(self.b.submit(self.call, 'camera_cut', {'name': 'other'})['accepted'])
        self.assertFalse(submit('graphic_show', id='other'))
        self.assertTrue(submit('graphic_show', id='bargain_bin'))
        self.b.outbox.get_nowait()
        self.now = 3
        self.assertFalse(submit('camera_push_in'))
        self.now = 6
        self.assertFalse(submit('graphic_hide'))
        self.assertFalse(submit('camera_push_in'))
        self.now = 7
        self.assertTrue(submit('camera_push_in'))
        self.b.outbox.get_nowait()
        self.now = 9
        self.assertFalse(submit('camera_push_in'))
        self.assertFalse(submit('graphic_show', id='bargain_bin'))
        for i in range(7):
            self.now = 9 + i * 2
            self.assertTrue(self.b.heartbeat(self.call))
            cue = {'name': 'medium' if i % 2 else 'close'}
            self.assertEqual(self.b.submit(self.call, 'camera_cut', cue)['accepted'], i < 6)
            if i < 6:
                self.b.outbox.get_nowait()
                self.assertFalse(submit('graphic_show', id='bargain_bin'))

    def offer(self, frame, tool, **args):
        self.now = frame / 30
        self.assertTrue(self.b.heartbeat(self.call))
        ok = self.b.submit(self.call, tool, args)['accepted']
        if ok:
            self.b.outbox.get_nowait()
            self.b.outbox.task_done()
        return ok

    def test_cleanup_is_free_but_must_hold_and_clear(self):
        self.assertTrue(self.offer(0, 'graphic_show', id='bargain_bin'))
        self.assertFalse(self.offer(44, 'graphic_hide'))
        self.assertTrue(self.offer(45, 'graphic_hide'))
        self.assertFalse(self.offer(74, 'camera_push_in'))
        self.assertTrue(self.offer(75, 'camera_push_in'))
        self.assertEqual(self.b.call.used, 2)

    def test_cleanup_on_fractional_second_frame_boundary(self):
        self.assertTrue(self.offer(14, 'graphic_show', id='bargain_bin'))
        self.assertTrue(self.offer(59, 'graphic_hide'))
        self.assertFalse(self.offer(59, 'camera_push_in'))
        self.assertFalse(self.offer(58, 'camera_push_in'))
        self.assertTrue(self.offer(89, 'camera_push_in'))

    def test_cleanup_after_budget_exhaustion(self):
        for i in range(7):
            self.assertTrue(self.offer(60*i, 'camera_cut', name='wide' if i%2 else 'medium'))
        self.assertTrue(self.offer(420, 'graphic_show', id='bargain_bin'))
        self.assertTrue(self.offer(465, 'graphic_hide'))
        self.assertEqual(self.b.call.used, 8)
        self.assertFalse(self.offer(495, 'camera_cut', name='wide'))

    def test_push_requires_settled_wide_or_medium(self):
        self.assertTrue(self.offer(0, 'camera_cut', name='close'))
        for f in (60, 239, 240, 269):
            self.assertFalse(self.offer(f, 'camera_push_in'))
        self.assertTrue(self.offer(270, 'camera_push_in'))
        self.assertEqual(self.b.call.used, 2)

    def test_no_box_during_camera_return_even_after_deferral(self):
        self.assertTrue(self.offer(0, 'camera_cut', name='medium'))
        for f in (360, 371, 389):
            self.assertFalse(self.offer(f, 'graphic_show', id='bargain_bin'))
        self.assertTrue(self.offer(390, 'graphic_show', id='bargain_bin'))
        self.assertTrue(self.offer(600, 'camera_cut', name='medium'))
        self.assertTrue(self.offer(940, 'graphic_show', id='bargain_bin'))
        self.assertFalse(self.offer(1179, 'graphic_show', id='bargain_bin'))
        self.assertTrue(self.offer(1180, 'graphic_show', id='bargain_bin'))

    def test_medium_waits_for_a_late_punchline_and_the_push_still_leaves(self):
        self.assertTrue(self.offer(108, 'camera_cut', name='medium'))
        self.assertTrue(self.offer(427, 'camera_push_in'))
        self.assertFalse(self.offer(667, 'graphic_show', id='bargain_bin'))
        self.assertTrue(self.offer(697, 'graphic_show', id='bargain_bin'))

    async def test_slow_sink_never_queues_a_second_or_late_beat(self):
        self.assertTrue(self.b.submit(self.call, 'camera_cut', {'name': 'medium'})['accepted'])
        self.now = 2
        self.assertEqual(self.b.submit(self.call, 'camera_push_in', {})['reason'], 'busy')
        received = asyncio.Queue()
        task = asyncio.create_task(self.b.pump(received.put))
        try:
            await asyncio.wait_for(self.b.outbox.join(), 1)
            self.assertTrue(received.empty())
        finally:
            task.cancel()
            with self.assertRaises(asyncio.CancelledError):
                await task

    async def test_end_supersedes_queued_work(self):
        self.b.submit(self.call, 'camera_push_in', {})
        self.b.end(self.call)
        received = asyncio.Queue()
        task = asyncio.create_task(self.b.pump(received.put))
        try:
            item = await asyncio.wait_for(received.get(), 1)
            self.assertEqual((item.owner.id, item.cue), (self.call, {'tool': 'neutral'}))
            self.assertTrue(received.empty())
        finally:
            task.cancel()
            with self.assertRaises(asyncio.CancelledError):
                await task

    async def test_in_process_sdk(self):
        key = secrets.token_urlsafe(32)
        app = application(self.b, 'studio.invalid', key.encode())
        url = 'https://studio.invalid/mcp'
        async with app.router.lifespan_context(app), httpx.AsyncClient(
            transport=httpx.ASGITransport(app=app), trust_env=False,
        ) as http:
            self.assertEqual((await http.post(url)).status_code, 401)
            http.headers['Authorization'] = 'Bearer ' + key
            self.assertEqual((await http.post(url)).status_code, 403)
            http.headers['X-Ratcam-Call'] = self.call
            async with streamable_http_client(url, http_client=http) as (r, w, _):
                async with ClientSession(r, w) as client:
                    await client.initialize()
                    tools = await client.list_tools()
                    self.assertEqual({t.name for t in tools.tools}, {
                        'camera_cut', 'camera_push_in', 'graphic_show', 'graphic_hide'})
                    malformed = await client.call_tool('camera_cut', {'name': 'medium', 'extra': 1})
                    self.assertTrue(malformed.isError)
                    self.assertTrue(self.b.outbox.empty())
                    result = await client.call_tool('camera_cut', {'name': 'medium'})
                    self.assertEqual(result.structuredContent, {'accepted': True}, result)
                    self.assertEqual(self.b.outbox.get_nowait().cue, {'tool': 'camera_cut', 'name': 'medium'})
                    result = await client.call_tool('camera_push_in', {})
                    self.assertEqual(result.structuredContent['reason'], 'cooldown')


if __name__ == '__main__':
    unittest.main()
