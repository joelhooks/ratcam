"""Single event-loop owner. Only the trusted call monitor may drive lifecycle.

Idle -> open (new id persisted) -> idle (end, stale heartbeat or shutdown).
A connection is not a call. Reconnecting must not restore the cue budget.
"""
import asyncio
from dataclasses import dataclass
from pathlib import Path
import re
import sqlite3
import time


# The offline recorder and MCP advertise exactly the same subset. Keep this
# list closed: no paths, coordinates, raw labels or arbitrary RPC methods.
TOOLS = {
    'camera_cut': ('Cut to a fixed shot.', {'name': ('wide', 'medium', 'close')}),
    'camera_push_in': ('Ease in once for a punchline.', {}),
    'graphic_show': ('Place a reviewed still over the shoulder.', {'id': ('bargain_bin',)}),
    'graphic_hide': ('Clear the shoulder graphic.', {}),
}


@dataclass
class Call:
    id: str
    deadline: float
    next_beat: float = 0.
    used: int = 0
    pushed: bool = False
    graphic_until: float = 0.
    clear_at: float = 0.
    shot_until: float = 0.
    shot: str = 'wide'


@dataclass(frozen=True)
class Pending:
    owner: Call | None
    cue: dict
    deadline: float


class Booth:
    def __init__(self, ledger: Path, clock=time.monotonic):
        self.clock = clock
        self.db = sqlite3.connect(ledger, timeout=0)
        self.db.execute('CREATE TABLE IF NOT EXISTS started (id TEXT PRIMARY KEY)')
        self.call = None
        self.outbox = asyncio.Queue(maxsize=1)

    def start(self, call_id: str) -> bool:
        """Trusted local interface, deliberately not an MCP tool or HTTP route."""
        self.expire()
        if self.call or not re.fullmatch('[a-zA-Z0-9_-]{16,128}', call_id):
            return False
        try:
            with self.db:
                self.db.execute('INSERT INTO started VALUES (?)', (call_id,))
        except sqlite3.IntegrityError:
            return False
        self.call = Call(call_id, self.clock() + 15)
        return True

    def active(self, call_id: str) -> bool:
        self.expire()
        return self.call is not None and self.call.id == call_id

    def heartbeat(self, call_id: str) -> bool:
        if not self.active(call_id):
            return False
        self.call.deadline = self.clock() + 15
        return True

    def end(self, call_id: str):
        if self.call and self.call.id == call_id:
            self.call = None
            # Discard any unconsumed punchline. A reset outranks all cues.
            if not self.outbox.empty():
                self.outbox.get_nowait()
                self.outbox.task_done()
            self.outbox.put_nowait(Pending(None, {'tool': 'neutral'}, float('inf')))

    def expire(self):
        if self.call and self.clock() >= self.call.deadline:
            self.end(self.call.id)

    def submit(self, call_id: str, name: str, arguments: dict) -> dict:
        if not self.active(call_id):
            return {'accepted': False, 'reason': 'inactive'}
        if name not in TOOLS or not isinstance(arguments, dict):
            return {'accepted': False, 'reason': 'unknown tool or arguments'}
        fields = TOOLS[name][1]
        if arguments.keys() != fields.keys() or any(arguments[k] not in fields[k] for k in fields):
            return {'accepted': False, 'reason': 'invalid arguments'}
        now = self.clock()
        call = self.call
        push = name == 'camera_push_in'
        showing = now < call.graphic_until
        if now < call.clear_at and name != 'graphic_hide':
            return {'accepted': False, 'reason': 'graphic still clearing'}
        if name == 'graphic_hide' and not showing:
            return {'accepted': False, 'reason': 'no graphic'}
        shot = call.shot if now < call.shot_until else 'wide'
        if name == 'graphic_show' and shot not in ('wide', 'medium'):
            return {'accepted': False, 'reason': 'cut to wide or medium first'}
        if name == 'camera_cut' and arguments['name'] == shot:
            return {'accepted': False, 'reason': 'unchanged shot'}
        if call.used >= 8 or (push and call.pushed):
            return {'accepted': False, 'reason': 'budget'}
        if now < call.next_beat:
            return {'accepted': False, 'reason': 'cooldown'}
        if self.outbox.full():
            return {'accepted': False, 'reason': 'busy'}
        self.outbox.put_nowait(Pending(call, {'tool': name, **arguments}, now + .25))
        call.next_beat = now + 2
        if name.startswith('graphic_'):
            call.graphic_until = now + 6 if name == 'graphic_show' else now
            call.clear_at = call.graphic_until + 1
        else:
            call.shot = arguments.get('name', 'pushed')
            call.shot_until = now + 8
        call.pushed |= push
        call.used += 1
        return {'accepted': True}

    async def pump(self, send):
        """Consume on a separate task. Never wait for delivery on the tool path.

        The renderer must also own a local expiry in case the bridge exits.
        A lost or timed-out write is never retried as a new beat.
        """
        while True:
            self.expire()
            try:
                item = await asyncio.wait_for(self.outbox.get(), .1)
            except TimeoutError:
                continue
            try:
                self.expire()
                if item.owner and (item.owner is not self.call or self.clock() >= item.deadline):
                    continue
                await asyncio.wait_for(send(item.cue), .15)
            except (TimeoutError, OSError):
                continue
            finally:
                self.outbox.task_done()
