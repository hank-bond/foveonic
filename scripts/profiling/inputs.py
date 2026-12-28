"""Stage owned test inputs and recipes without modifying the supplied originals."""

import hashlib
import json
import os
from pathlib import Path

from file_hash import digest

# The app and the renderer read the originals this lists as shot in the camera's monochrome mode.
MONOCHROME_CAPTURES = 'FOVEONIC_TEST_MONOCHROME_CAPTURES'
SIDECAR_VERSION = 2


def sidecar_path(source):
    return source.parent / 'foveonic' / f'v{SIDECAR_VERSION}' / (source.name + '.json')


def stage_inputs(cases, directory):
    """Hard links isolate sidecars without copying RAW bytes or modifying caller files."""
    directory.mkdir(parents=True, exist_ok=False)
    inputs = []
    for index, case in enumerate(cases):
        source = Path(case['source'])
        staged = directory / f'{index:02}-{source.name}'
        try:
            os.link(source, staged)
        except OSError as error:
            raise ValueError('scenario inputs must support hard links into the owned run directory') from error
        record = {'source': str(source), 'staged_source': str(staged),
                  'sha256': digest(source), 'length': source.stat().st_size,
                  'modified_ns': source.stat().st_mtime_ns, 'label': case.get('label', source.name)}
        if 'settings' in case:
            sidecar = sidecar_path(staged)
            sidecar.parent.mkdir(parents=True, exist_ok=True)
            payload = json.dumps({'format':'foveonic-editing','version':SIDECAR_VERSION,'recipe':case['settings']}, indent=2).encode()
            if len(payload) > 64 * 1024:
                raise ValueError('declared scenario recipe exceeds the application sidecar limit')
            sidecar.write_bytes(payload)
            record['settings'] = case['settings']
            record['sidecar_sha256'] = hashlib.sha256(payload).hexdigest()
        else:
            record['settings'] = 'camera-defaults'
        inputs.append(record)
    return inputs
