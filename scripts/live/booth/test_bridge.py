# /// script
# requires-python = ">=3.11"
# dependencies = ["pillow==12.0.0"]
# ///
"""Run `uv run scripts/live/booth/test_bridge.py path/to/ratcam`. Takes about 40 seconds.

Drives a real `ratcam live --booth` process through the real bridge, with a one-triangle
stand-in for the character. Private sockets, a free loopback port and no producer listener.
"""
import asyncio
import contextlib
import io
import json
import os
from pathlib import Path
import random
import secrets
import signal
import socket
import struct
import subprocess
import sys
import tempfile
import time
import unittest
import urllib.request

from PIL import Image

from bridge import Bridge, Renderer
from guard import Booth

EXE = None
SOCKETS = 'head_top brow eye_l eye_r ear_l ear_r nose neck back prop_r'.split()


def pack(root: Path):
    """The smallest pack the renderer accepts: one red triangle plus its named sockets."""
    data = struct.pack('<9f4B', -.4, -.5, 0, .4, -.5, 0, 0, .3, 0, 0, 1, 2, 0)
    nodes = [{'name': name} for name in SOCKETS] + [{'mesh': 0}]
    doc = json.dumps({
        'asset': {'version': '2.0'}, 'scene': 0, 'nodes': nodes,
        'scenes': [{'nodes': list(range(len(nodes)))}],
        'buffers': [{'byteLength': 40}],
        'bufferViews': [{'buffer': 0, 'byteLength': 36}, {'buffer': 0, 'byteOffset': 36, 'byteLength': 3}],
        'accessors': [
            {'bufferView': 0, 'componentType': 5126, 'count': 3, 'type': 'VEC3',
             'min': [-.4, -.5, 0], 'max': [.4, .3, 0]},
            {'bufferView': 1, 'componentType': 5121, 'count': 3, 'type': 'SCALAR'}],
        'materials': [{'pbrMetallicRoughness': {'baseColorFactor': [1, 0, 0, 1]}}],
        'meshes': [{'primitives': [{'attributes': {'POSITION': 0}, 'indices': 1, 'material': 0}]}],
    }).encode()
    doc += b' ' * (-len(doc) % 4)
    (root / 'triangle.glb').write_bytes(
        struct.pack('<4sII', b'glTF', 2, 28 + len(doc) + len(data))
        + struct.pack('<I4s', len(doc), b'JSON') + doc
        + struct.pack('<I4s', len(data), b'BIN\0') + data)
    (root / 'character.json').write_text('{"model":"triangle.glb","version":4,"metersPerHeadUnit":1}')


def rpc(path: Path, method: str, params=None) -> dict:
    with socket.socket(socket.AF_UNIX) as s:
        s.settimeout(5)
        s.connect(str(path))
        s.sendall(json.dumps({'jsonrpc': '2.0', 'id': 1, 'method': method, 'params': params or {}}).encode() + b'\n')
        return json.loads(s.makefile().readline())


class BridgeTests(unittest.IsolatedAsyncioTestCase):
    async def asyncSetUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        pack(self.root)
        self.control, self.sock = self.root / 'control.sock', self.root / 'booth.sock'
        with socket.socket() as s:
            s.bind(('127.0.0.1', 0))
            self.port = s.getsockname()[1]
        self.process = None
        self.addCleanup(self.stop)
        self.launch()
        self.booth = Booth(self.root / 'calls.db')
        self.addCleanup(self.booth.db.close)
        self.bridge = Bridge(self.booth, Renderer(str(self.sock)))

    def launch(self):
        env = {k: v for k, v in os.environ.items() if k != 'RATCAM_GLB'} | {'RATCAM_SOCKET': str(self.control)}
        self.process = subprocess.Popen(
            [EXE, 'live', '--data-dir', str(self.root), '--size', '640x360', '--port', str(self.port),
             '--booth', str(self.sock)], env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        for _ in range(100):
            try:
                reply = rpc(self.control, 'live.set', {'close_frame': True, 'idle': False})
                break
            except OSError:
                self.assertIsNone(self.process.poll(), 'the renderer exited')
                time.sleep(.05)
        self.assertIn('result', reply, reply)

    def stop(self):
        if self.process:
            self.process.kill()
            self.process.wait()

    def status(self) -> dict:
        return rpc(self.control, 'booth.status')['result']

    def panel(self) -> bool:
        """Whether the box's own colour is in the published frame, not just in some state."""
        with urllib.request.urlopen(f'http://127.0.0.1:{self.port}/frame.jpg', timeout=2) as r:
            pixels = Image.open(io.BytesIO(r.read())).convert('RGB').tobytes()
        near = (all(abs(a - b) < 12 for a, b in zip(p, (30, 77, 92))) for p in zip(*[iter(pixels)] * 3))
        return sum(near) > 500

    async def cue(self, call, tool, /, **arguments):
        answer = self.booth.submit(call, tool, arguments)
        self.assertTrue(answer['accepted'], answer)
        await asyncio.wait_for(self.booth.outbox.join(), 1)

    def last(self) -> int:
        return self.status()['journal']['events'][-1]['frame']

    async def at(self, frame):
        await asyncio.sleep(self.booth.call.started + (frame + .5) / 30 - time.monotonic())

    async def test_a_whole_arc_reaches_the_published_frame(self):
        call = secrets.token_hex(16)
        async with self.bridge.running():
            self.assertTrue(await self.bridge.open(call))
            self.assertFalse(self.panel())
            await self.cue(call, 'camera_cut', name='medium')
            cut = self.last()
            await self.at(cut + 62)
            await self.cue(call, 'graphic_show', id='bargain_bin')
            shown = self.last()
            await self.at(shown + 38)
            self.assertTrue(self.panel())
            await self.at(shown + 48)
            await self.cue(call, 'graphic_hide')
            await self.at(self.last() + 32)
            self.assertFalse(self.panel())
            await self.cue(call, 'camera_push_in')
            self.assertTrue(await self.bridge.heartbeat(call))
            got = self.status()
            self.assertEqual((got['phase'], got['refused']), ('open', 0))
            self.assertEqual([e['cue']['tool'] for e in got['journal']['events']],
                             ['camera_cut', 'graphic_show', 'graphic_hide', 'camera_push_in'])
            self.assertNotIn(call, json.dumps(got))
            # The live journal is a legal offline journal, so a take can be replayed.
            lines = ''.join(json.dumps(e) + '\n' for e in got['journal']['events'])
            out = self.root / 'journal.json'
            subprocess.run([EXE, 'booth', 'record', '--frames', '400', '--out', str(out)],
                           input=lines, text=True, check=True, stdout=subprocess.DEVNULL)
            self.assertEqual(json.loads(out.read_text()), got['journal'])
            self.bridge.end(call)
            await asyncio.wait_for(self.booth.outbox.join(), 1)
            self.assertEqual(self.status()['phase'], 'closing')
            await asyncio.sleep(1.2)
            self.assertEqual(self.status()['phase'], 'idle')

    async def test_clocks_agree_at_any_phase(self):
        rng = random.Random(19)
        async with self.bridge.running():
            for _ in range(60):
                call = secrets.token_hex(16)
                self.assertTrue(await self.bridge.open(call))
                await asyncio.sleep(rng.random() * .1)
                await self.cue(call, 'camera_cut', name='medium')
                got = self.status()
                self.assertEqual((got['refused'], len(got['journal']['events'])), (0, 1))
                self.bridge.end(call)
                await asyncio.wait_for(self.booth.outbox.join(), 1)

    async def test_a_dead_bridge_still_gets_a_wide_shot(self):
        call = secrets.token_hex(16)
        async with self.bridge.running():
            await self.bridge.open(call)
            await self.cue(call, 'camera_cut', name='medium')
            self.bridge.renderer.close()
            # Leave the block without telling the renderer, as a killed process would.
            self.booth.call = None
        self.assertEqual(self.status()['phase'], 'open')
        await asyncio.sleep(16.2)
        self.assertEqual(self.status()['phase'], 'idle')

    async def test_a_restarted_renderer_never_resumes_the_call(self):
        call = secrets.token_hex(16)
        async with self.bridge.running():
            self.assertTrue(await self.bridge.open(call))
            self.stop()
            start = time.monotonic()
            await self.cue(call, 'camera_cut', name='medium')
            self.assertLess(time.monotonic() - start, .3)
            self.assertTrue(await self.bridge.heartbeat(call), 'one lost beat is not the end')
            self.launch()
            self.assertFalse(await self.bridge.heartbeat(call))
            self.assertEqual(self.booth.submit(call, 'camera_push_in', {})['reason'], 'inactive')
            self.assertEqual(self.status()['journal']['events'], [])
            self.assertFalse(await self.bridge.open(call))
            self.assertTrue(await self.bridge.open(secrets.token_hex(16)))

    async def test_a_restart_between_calls_costs_nothing(self):
        call = secrets.token_hex(16)
        async with self.bridge.running():
            self.assertTrue(await self.bridge.open(call))
            self.bridge.end(call)
            await asyncio.wait_for(self.booth.outbox.join(), 1)
            self.stop()
            self.launch()
            self.assertTrue(await self.bridge.open(secrets.token_hex(16)))

    async def test_a_frozen_renderer_drops_the_cue_and_never_blocks_the_producer(self):
        call = secrets.token_hex(16)
        async with self.bridge.running():
            self.assertTrue(await self.bridge.open(call))
            await asyncio.sleep(.2)
            self.process.send_signal(signal.SIGSTOP)
            try:
                start = time.monotonic()
                self.assertTrue(self.booth.submit(call, 'camera_cut', {'name': 'close'})['accepted'])
                self.assertLess(time.monotonic() - start, .01)
                await asyncio.wait_for(self.booth.outbox.join(), 1)
                await asyncio.sleep(.5)
            finally:
                self.process.send_signal(signal.SIGCONT)
            await asyncio.sleep(.3)
            got = self.status()
            self.assertEqual((got['refused'], got['journal']['events']), (1, []))
            self.assertTrue(await self.bridge.heartbeat(call))

    async def test_a_changed_lens_ends_the_direction(self):
        call = secrets.token_hex(16)
        async with self.bridge.running():
            self.assertTrue(await self.bridge.open(call))
            rpc(self.control, 'live.set', {'close_frame': False})
            await asyncio.sleep(.2)
            self.assertFalse(await self.bridge.heartbeat(call))
            self.assertFalse(await self.bridge.open(secrets.token_hex(16)))

    async def test_the_booth_socket_carries_nothing_else(self):
        for method in ('live.set', 'batch', 'snapshot.render', 'commands.list', 'fit.equip', '', 'Booth.open'):
            reply = rpc(self.sock, method, {'commands': []} if method == 'batch' else {})
            self.assertEqual(reply['error']['code'], -32601, method)
        self.assertEqual(rpc(self.sock, 'booth.status')['result']['phase'], 'idle')
        for bad in ({'tool': 'camera_cut', 'name': '../x'}, {'tool': 'neutral'}, {'tool': 'graphic_show', 'id': 'x'}):
            self.assertIn('error', rpc(self.sock, 'booth.cue', {'call': 'a' * 16, 'frame': 0, 'cue': bad}))
        self.assertEqual(self.sock.stat().st_mode & 0o777, 0o600)

    async def test_a_flooding_client_cannot_stall_the_picture(self):
        def connect():
            s = socket.socket(socket.AF_UNIX)
            self.addCleanup(s.close)
            s.settimeout(2)
            s.connect(str(self.sock))
            return s

        big = connect()
        with contextlib.suppress(BrokenPipeError):
            big.sendall(b'x' * 1_000_000)
        with contextlib.suppress(ConnectionResetError):
            self.assertEqual(big.recv(1), b'')

        ask = json.dumps({'jsonrpc': '2.0', 'id': 1, 'method': 'booth.status', 'params': {}}).encode() + b'\n'
        old, new = connect(), connect()
        new.sendall(ask)
        self.assertIn(b'result', new.recv(65536))
        with contextlib.suppress(ConnectionResetError):
            self.assertEqual(old.recv(1), b'')

        def stats():
            return rpc(self.control, 'live.status')['result']['stats']

        def late():
            return stats()['late_frames']

        frames, missed, replies = stats()['frames'], late(), 0
        stop = time.monotonic() + 3
        new.setblocking(False)
        while time.monotonic() < stop:
            with contextlib.suppress(BlockingIOError):
                new.send(ask * 50)
            with contextlib.suppress(BlockingIOError):
                replies += new.recv(1 << 20).count(b'\n')
        self.assertGreater(replies, 50)
        self.assertGreater(stats()['frames'] - frames, 80, 'under 27 fps while flooded')
        print(f'flood: {replies} replies, {late() - missed} late frames', file=sys.stderr)


if __name__ == '__main__':
    EXE = str(Path(sys.argv.pop(1)).resolve())
    unittest.main()
