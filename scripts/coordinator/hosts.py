"""Load and validate the local host registry that names the coordinator's test hosts."""

from dataclasses import dataclass
import json
from pathlib import Path
import re

PLATFORMS = ('macos', 'windows', 'linux')
CAPABILITIES = ('gpu', 'display', 'interactive_desktop', 'trusted_timing')


@dataclass(frozen=True)
class Host:
    name: str
    rex_address: str
    rex_cli: str
    platform: str
    gpu: str
    capabilities: frozenset
    work_folder: str
    environment: str
    # Arguments placed before every command a step runs, such as a wrapper that enters a development shell.
    command_prefix: tuple
    lock: str
    # Commands run from home in the plain login shell, without environment or command_prefix:
    # setup while preparing, teardown before the lock is released whenever it was taken, so a host
    # setting that setup changes is always put back.
    setup: tuple
    teardown: tuple
    # Cached example originals and an optional Perfetto Trace Processor, relative to home.
    example_photographs: str
    trace_processor: str
    # Arguments placed before every native GUI command, such as one that keeps the display awake.
    gui_prefix: tuple


@dataclass(frozen=True)
class Registry:
    rex_cli: str
    hosts: tuple

    def host(self, name):
        for host in self.hosts:
            if host.name == name:
                return host
        raise ValueError(f'unknown host: {name}')


def _text(row, key, empty=False):
    value = row.get(key)
    if not isinstance(value, str) or not (empty or value.strip()):
        raise ValueError(f"host {row.get('name')!r}: {key} must be {'a' if empty else 'a nonempty'} string")
    return value


def parse_registry(document):
    """Validate a registry document. Unknown keys fail so a misspelled setting is never ignored."""
    if not isinstance(document, dict) or document.get('schema_version') != 1:
        raise ValueError('unsupported host registry schema')
    if set(document) != {'schema_version', 'rex_cli', 'hosts'}:
        raise ValueError('host registry needs exactly schema_version, rex_cli and hosts')
    rows = document['hosts']
    if not isinstance(rows, list) or not rows:
        raise ValueError('host registry lists no hosts')
    hosts = []
    keys = {'name', 'rex_address', 'rex_cli', 'platform', 'gpu', 'capabilities', 'work_folder', 'environment',
            'command_prefix', 'lock', 'setup', 'teardown', 'example_photographs', 'trace_processor', 'gui_prefix'}
    for row in rows:
        if not isinstance(row, dict) or set(row) != keys:
            raise ValueError(f"host {row.get('name') if isinstance(row, dict) else row!r}: "
                             f"needs exactly {', '.join(sorted(keys))}")
        name = _text(row, 'name')
        if re.fullmatch(r'[A-Za-z0-9_.-]+', name) is None or name in {h.name for h in hosts}:
            raise ValueError(f'host names must be unique and simple: {name!r}')
        if row['platform'] not in PLATFORMS:
            raise ValueError(f'host {name!r}: platform must be one of {", ".join(PLATFORMS)}')
        capabilities = row['capabilities']
        if (not isinstance(capabilities, dict) or set(capabilities) != set(CAPABILITIES)
                or not all(isinstance(value, bool) for value in capabilities.values())):
            raise ValueError(f'host {name!r}: capabilities must set each of {", ".join(CAPABILITIES)} to true or false')
        for key in ('setup', 'teardown'):
            commands = row[key]
            if (not isinstance(commands, list) or not all(
                    isinstance(argv, list) and argv and all(isinstance(arg, str) for arg in argv) for argv in commands)):
                raise ValueError(f'host {name!r}: {key} must list commands, each a nonempty list of strings')
        for key in ('command_prefix', 'gui_prefix'):
            if not isinstance(row[key], list) or not all(isinstance(arg, str) and arg for arg in row[key]):
                raise ValueError(f'host {name!r}: {key} must be a list of nonempty strings')
        hosts.append(Host(name=name, rex_address=_text(row, 'rex_address'), rex_cli=_text(row, 'rex_cli'),
                          platform=row['platform'], gpu=_text(row, 'gpu'),
                          capabilities=frozenset(key for key, value in capabilities.items() if value),
                          work_folder=_text(row, 'work_folder'), environment=_text(row, 'environment', empty=True),
                          command_prefix=tuple(row['command_prefix']), lock=_text(row, 'lock'),
                          setup=tuple(tuple(argv) for argv in row['setup']),
                          teardown=tuple(tuple(argv) for argv in row['teardown']),
                          example_photographs=_text(row, 'example_photographs'),
                          trace_processor=_text(row, 'trace_processor', empty=True), gui_prefix=tuple(row['gui_prefix'])))
    if not isinstance(document['rex_cli'], str) or not document['rex_cli'].strip():
        raise ValueError('host registry: rex_cli must be a nonempty string')
    return Registry(rex_cli=document['rex_cli'], hosts=tuple(hosts))


def load_registry(path):
    return parse_registry(json.loads(Path(path).read_text()))
