"""Hash profiling inputs and tools without retaining their contents, and reuse a settled file's digest within a run."""

import hashlib
import os
from pathlib import Path
import time

# A file left alone this long before it was hashed shows any later ordinary write in its
# modification time, even where that ticks coarsely, so its digest is reused while its path,
# identity, size and modification time are unchanged. The path keeps files apart where inode
# numbers are not stable. A writer that puts the old modification time back is not seen. Runs hash the same app, renderer and originals for every case. Linking the
# originals into each case changes their status time, so that is not part of the identity.
SETTLED_NS = 2_000_000_000
_settled = {}


def digest(path):
    path = Path(path)
    started = time.time_ns()
    with path.open('rb') as stream:
        status = os.fstat(stream.fileno())
        key = (str(path.resolve()), status.st_dev, status.st_ino, status.st_size, status.st_mtime_ns)
        if key in _settled:
            return _settled[key]
        result = hashlib.sha256()
        for block in iter(lambda: stream.read(1024 * 1024), b''):
            result.update(block)
    value = result.hexdigest()
    if started - status.st_mtime_ns >= SETTLED_NS:
        _settled[key] = value
    return value
