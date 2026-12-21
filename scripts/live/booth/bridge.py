"""Carry admitted cues to `ratcam live --booth SOCKET`. Connects out; listens on nothing.

    call monitor --open/beat/end--> Bridge --booth.*--> renderer
    producer ------adapter cues---> Booth ----pump----^

Every failure ends in the same place: the plain, undirected camera.
The renderer keeps its own guards, lease and timers, so it never needs this process to
clean up. Nothing here makes a heartbeat; each one must come from the call monitor.
"""
import asyncio
from contextlib import asynccontextmanager
import json

from guard import Booth, Pending


class Renderer:
    """One connection, one request at a time, from a fixed list of methods."""

    def __init__(self, path: str, timeout: float = .15):
        self.path, self.timeout = path, timeout
        self.lock = asyncio.Lock()
        self.link = None
        self.id = 0

    async def open(self, call: str) -> bool:
        # A renderer that restarted between calls left a dead connection behind.
        return await self._ask('booth.open', {'call': call}, fresh=True)

    async def beat(self, call: str) -> bool:
        return await self._ask('booth.beat', {'call': call})

    async def cue(self, call: str, frame: int, cue: dict) -> bool:
        return await self._ask('booth.cue', {'call': call, 'frame': frame, 'cue': cue})

    async def end(self, call: str) -> bool:
        return await self._ask('booth.end', {'call': call})

    async def _ask(self, method: str, params: dict, fresh: bool = False) -> bool:
        """True or False is the renderer's answer. OSError means nobody knows."""
        async with asyncio.timeout(self.timeout), self.lock:
            try:
                if fresh:
                    self.close()
                if self.link is None:
                    self.link = await asyncio.open_unix_connection(self.path)
                reader, writer = self.link
                self.id += 1
                writer.write(json.dumps({'jsonrpc': '2.0', 'id': self.id,
                                         'method': method, 'params': params}).encode() + b'\n')
                await writer.drain()
                reply = json.loads(await reader.readline())
                if reply['id'] != self.id:
                    raise ValueError('reply out of step')
                return 'result' in reply
            except BaseException as e:
                # A late reply would answer the wrong request, so drop the connection.
                self.close()
                if isinstance(e, (ValueError, KeyError, TypeError)):
                    raise ConnectionError('bad reply from the renderer') from e
                raise

    def close(self):
        if self.link:
            self.link[1].close()
            self.link = None


class Bridge:
    """The call monitor's local interface. No network route reaches these methods."""

    def __init__(self, booth: Booth, renderer: Renderer):
        self.booth, self.renderer = booth, renderer

    async def open(self, call: str) -> bool:
        """False means the call goes ahead undirected. The id is spent either way."""
        if not self.booth.claim(call):
            return False
        try:
            # Our frame clock starts on the renderer's reply, so it can trail but never lead.
            return await self.renderer.open(call) and self.booth.activate(call)
        except OSError:
            return False

    async def heartbeat(self, call: str) -> bool:
        if not self.booth.heartbeat(call):
            return False
        try:
            if not await self.renderer.beat(call):
                # The renderer restarted or closed the call. Never reopen it.
                self.booth.end(call)
                return False
        except OSError:
            pass  # Its lease outlives two lost beats, and closes the shot after a third.
        return True

    def end(self, call: str):
        self.booth.end(call)

    async def send(self, item: Pending):
        if item.cue['tool'] == 'neutral':
            await self.renderer.end(item.owner.id)
        else:
            await self.renderer.cue(item.owner.id, item.frame, item.cue)

    @asynccontextmanager
    async def running(self):
        """Run the pump for the life of the block. If it dies, so does the block."""
        try:
            async with asyncio.TaskGroup() as group:
                pump = group.create_task(self.booth.pump(self.send))
                try:
                    yield self
                finally:
                    pump.cancel()
        finally:
            if call := self.booth.call:
                self.booth.end(call.id)
            try:
                while not self.booth.outbox.empty():
                    await self.send(self.booth.outbox.get_nowait())
                    self.booth.outbox.task_done()
            except OSError:
                pass  # The renderer's lease finishes the job.
            self.renderer.close()
