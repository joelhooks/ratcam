"""Small helpers the desk tools share."""
import fcntl
import hashlib
import json
import os
import signal
import subprocess
import tempfile
from contextlib import contextmanager
from contextvars import ContextVar
from pathlib import Path

BUSY = 75                                   # a private command exits with this to say it did nothing, so try again later
LEFT = ContextVar('LEFT', default=None)     # an Event the server sets when the caller has gone


class Refused(Exception):
    """A request the caller can fix. The message says what to do next."""


def caller_left():
    return LEFT.get() is not None and LEFT.get().is_set()


def private(name, command, log, timeout, given=None):
    """Run one of the owner's own commands. What it prints can hold hosts, voice ids or keys, so that goes in `log`
    and a failure tells the caller only the exit code. With `given` on stdin, what it prints on stdout is returned."""
    with open(os.open(log, os.O_CREAT | os.O_WRONLY | os.O_TRUNC, 0o600), 'wb') as f:
        os.fchmod(f.fileno(), 0o600)            # an older log may be open to others
        try:
            p = subprocess.Popen(command, stdin=subprocess.DEVNULL if given is None else subprocess.PIPE, stdout=f if given is None else subprocess.PIPE,
                                 stderr=f, start_new_session=True)
        except OSError as e:
            raise RuntimeError(f'the {name} command could not be started ({type(e).__name__})') from None
        try:
            out, _ = p.communicate(given, timeout)
        except subprocess.TimeoutExpired:
            for sign in (signal.SIGTERM, signal.SIGKILL):       # the whole group, and time to stop a job it started elsewhere
                try:
                    os.killpg(p.pid, sign)
                    p.communicate(timeout=10)
                except (OSError, subprocess.TimeoutExpired):
                    pass
            raise RuntimeError(f'the {name} command took over {timeout} s and was stopped; see {log.name}') from None
        if p.returncode == BUSY:
            raise Refused(f'the {name} command is busy and did nothing; see {log.name}, and try again later')
        if p.returncode:
            f.write(out or b'')
            raise RuntimeError(f'the {name} command exited {p.returncode}; see {log.name}')
    return out


def sha256(data):
    return hashlib.sha256(data).hexdigest()


def write(path, data, durable=False):
    """Replace `path` whole, so a reader never sees half a file. `durable` also waits for the disk,
    which can take a while on a busy machine: only for records of money spent."""
    if not isinstance(data, bytes):
        data = json.dumps(data, indent=1, ensure_ascii=False).encode()
    fd, tmp = tempfile.mkstemp(dir=path.parent, prefix='.tmp-')
    try:
        with os.fdopen(fd, 'wb') as f:
            f.write(data)
            f.flush()
            if durable:
                os.fsync(f.fileno())
        os.replace(tmp, path)
    except BaseException:
        Path(tmp).unlink(missing_ok=True)
        raise


def read(path):
    return json.loads(path.read_text())


def one_line(name, value, limit, optional=False):
    if value is None and optional:
        return None
    value = value.strip() if isinstance(value, str) else ''
    if not value or len(value) > limit or any(ord(c) < 32 for c in value):
        raise Refused(f'{name} must be one line of 1 to {limit} characters')
    return value


@contextmanager
def locked(folder):
    """One change at a time to a folder's records, across processes. Never held during a paid call."""
    with open(folder / '.lock', 'a') as f:
        fcntl.flock(f, fcntl.LOCK_EX)
        yield
