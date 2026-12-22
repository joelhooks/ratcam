"""Small helpers the desk tools share."""
import fcntl
import hashlib
import json
import os
import tempfile
from contextlib import contextmanager
from pathlib import Path


class Refused(Exception):
    """A request the caller can fix. The message says what to do next."""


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
