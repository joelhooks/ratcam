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
    'camera_push_in': ('Ease in once from a settled wide or medium shot.', {}),
    'graphic_show': ('Place a reviewed still over the shoulder.', {'id': ('bargain_bin',)}),
    'graphic_hide': ('Clear after 15 fully visible frames. Cleanup costs no beat.', {}),
}


@dataclass
class Call:
    id: str
    deadline: float
    started: float
    # Cue guards use call-relative 30 Hz frames, not wall-clock deadlines.
    next_beat: int = 0
    used: int = 0
    pushed: bool = False
    can_hide_at: int = 0
    graphic_until: int = 0
    clear_at: int = 0
    shot_until: int = 0
    shot: str = 'wide'


@dataclass(frozen=True)
class Pending:
    owner: Call
    # The admission frame. The renderer checks and draws from this same number.
    frame: int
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
        return self.claim(call_id) and self.activate(call_id)

    def claim(self, call_id: str) -> bool:
        """Spend an id for good, before anything can be admitted under it."""
        self.expire()
        if self.call or not re.fullmatch('[a-zA-Z0-9_-]{16,128}', call_id):
            return False
        try:
            with self.db:
                self.db.execute('INSERT INTO started VALUES (?)', (call_id,))
        except sqlite3.IntegrityError:
            return False
        return True

    def activate(self, call_id: str) -> bool:
        """Start the frame clock for a claimed id."""
        if self.call:
            return False
        started = self.clock()
        self.call = Call(call_id, started + 15, started)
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
            owner, self.call = self.call, None
            # Discard any unconsumed punchline. A reset outranks all cues.
            if not self.outbox.empty():
                self.outbox.get_nowait()
                self.outbox.task_done()
            self.outbox.put_nowait(Pending(owner, 0, {'tool': 'neutral'}, float('inf')))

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
        timestamp = self.clock()
        call = self.call
        # Snap only floating-point roundoff at exact frame boundaries.
        now = int(round((timestamp - call.started) * 30, 7))
        push = name == 'camera_push_in'
        cleanup = name == 'graphic_hide'
        if cleanup:
            if now >= call.graphic_until:
                return {'accepted': False, 'reason': 'no graphic'}
            if now < call.can_hide_at:
                return {'accepted': False, 'reason': 'reveal hold'}
        elif now < call.clear_at:
            return {'accepted': False, 'reason': 'graphic still clearing'}
        # A graphic can defer the return. Once due, the logical shot is
        # wide, but a new box must not appear during the one-second ease.
        due = max(call.shot_until, call.clear_at)
        shot = call.shot if now < due else 'wide'
        if (push or name == 'graphic_show') and call.shot != 'wide' and due <= now < due + 30:
            return {'accepted': False, 'reason': 'camera returning'}
        if (push or name == 'graphic_show') and shot not in ('wide', 'medium'):
            return {'accepted': False, 'reason': 'cut to wide or medium first'}
        if name == 'camera_cut' and arguments['name'] == shot:
            return {'accepted': False, 'reason': 'unchanged shot'}
        if not cleanup and (call.used >= 8 or (push and call.pushed)):
            return {'accepted': False, 'reason': 'budget'}
        if not cleanup and now < call.next_beat:
            return {'accepted': False, 'reason': 'cooldown'}
        if self.outbox.full():
            return {'accepted': False, 'reason': 'busy'}
        self.outbox.put_nowait(Pending(call, now, {'tool': name, **arguments}, timestamp + .25))
        if cleanup:
            call.graphic_until = now
            call.clear_at = now + 30
            return {'accepted': True}
        call.next_beat = now + 60
        if name == 'graphic_show':
            call.shot = shot
            call.can_hide_at = now + 45  # 30 reveal frames + 15 fully visible
            call.graphic_until = now + 180
            call.clear_at = call.graphic_until + 30
        else:
            call.shot = arguments.get('name', 'pushed')
            # A medium cut waits longer for its punchline than close or a push.
            call.shot_until = now + (360 if call.shot == 'medium' else 240)
        call.pushed |= push
        call.used += 1
        return {'accepted': True}

    async def pump(self, send):
        """Hand each `Pending` to `send` on a separate task. Never wait for delivery on the tool path.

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
                if item.cue['tool'] != 'neutral' and (item.owner is not self.call or self.clock() >= item.deadline):
                    continue
                await asyncio.wait_for(send(item), .15)
            except (TimeoutError, OSError):
                continue
            finally:
                self.outbox.task_done()
