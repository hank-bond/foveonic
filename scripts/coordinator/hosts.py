"""Load and validate the local host registry that names the coordinator's test hosts."""

import dataclasses
from dataclasses import dataclass
import json
from pathlib import Path
import re

PLATFORMS = ('macos', 'windows', 'linux')
# Version 3 added each host's display and dropped the virtual_display capability; version 4
# added each host's startup limit.
REGISTRY_SCHEMA = 4
CAPABILITIES = ('gpu', 'display', 'interactive_desktop', 'trusted_timing')


@dataclass(frozen=True)
class Host:
    name: str
    rex_address: str
    platform: str
    gpu: str
    capabilities: frozenset
    # Arguments placed before every command a step runs: the host's wrapper, from `files`, which
    # sets up the build and test tools and then runs the command it is given.
    command_prefix: tuple
    # (name in the host's tools folder, local path) of files copied there every run. The registry
    # maps names to paths relative to the registry file.
    files: tuple
    # Commands run in the checkout without command_prefix: setup while preparing, teardown when
    # the host is put back, so a host setting that setup changes is always restored.
    setup: tuple
    teardown: tuple
    # An optional Perfetto Trace Processor, relative to home.
    trace_processor: str
    # Arguments placed before every native GUI command, such as one that keeps the display awake.
    gui_prefix: tuple
    # The monitor, by the system's name for it, that acceptance commands open their windows on,
    # such as a test monitor beside one a person watches, or empty for the app's own choice.
    display: str
    # Seconds a native GUI test launch may take to become ready before it fails, longer on a
    # slower host.
    startup_limit_seconds: int


@dataclass(frozen=True)
class Registry:
    rex_cli: str
    # The coordinating machine's verified example originals, copied to hosts that lack them.
    example_photographs: Path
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


def _seconds(name, key, value):
    if not isinstance(value, int) or isinstance(value, bool) or value <= 0:
        raise ValueError(f'host {name!r}: {key} must be a positive whole number')
    return value


def _arguments(name, key, value, nonempty=False):
    if not isinstance(value, list) or not all(isinstance(arg, str) and arg for arg in value) or nonempty and not value:
        raise ValueError(f"host {name!r}: {key} must be a {'nonempty ' if nonempty else ''}list of nonempty strings")
    return tuple(value)


def parse_registry(document, folder=Path('.')):
    """Validate a registry document, resolving host files against `folder`. Unknown keys fail,
    so a misspelled setting is never ignored.
    """
    if not isinstance(document, dict) or document.get('schema_version') != REGISTRY_SCHEMA:
        raise ValueError(f'host registry schema_version must be {REGISTRY_SCHEMA}')
    if set(document) != {'schema_version', 'rex_cli', 'example_photographs', 'hosts'}:
        raise ValueError('host registry needs exactly schema_version, rex_cli, example_photographs and hosts')
    photographs = Path(folder) / str(document['example_photographs'])
    if not isinstance(document['example_photographs'], str) or not photographs.is_dir():
        raise ValueError(f"host registry: no example photographs folder {document['example_photographs']!r}")
    if not isinstance(document['rex_cli'], str) or not document['rex_cli'].strip():
        raise ValueError('host registry: rex_cli must be a nonempty string')
    rows = document['hosts']
    if not isinstance(rows, list) or not rows:
        raise ValueError('host registry lists no hosts')
    keys = {field.name for field in dataclasses.fields(Host)}
    hosts = []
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
        files = row['files']
        if not isinstance(files, dict) or not all(
                isinstance(target, str) and re.fullmatch(r'[A-Za-z0-9_.-]+', target) and isinstance(source, str)
                for target, source in files.items()):
            raise ValueError(f'host {name!r}: files must map simple file names to paths')
        for target, source in files.items():
            if not (Path(folder) / source).is_file():
                raise ValueError(f'host {name!r}: no file {source} for {target}')
        for key in ('setup', 'teardown'):
            if not isinstance(row[key], list):
                raise ValueError(f'host {name!r}: {key} must list commands')
        hosts.append(Host(
            name=name, rex_address=_text(row, 'rex_address'), platform=row['platform'], gpu=_text(row, 'gpu'),
            capabilities=frozenset(key for key, value in capabilities.items() if value),
            command_prefix=_arguments(name, 'command_prefix', row['command_prefix']),
            files=tuple((target, (Path(folder) / source).resolve()) for target, source in files.items()),
            setup=tuple(_arguments(name, 'setup', argv, nonempty=True) for argv in row['setup']),
            teardown=tuple(_arguments(name, 'teardown', argv, nonempty=True) for argv in row['teardown']),
            trace_processor=_text(row, 'trace_processor', empty=True),
            gui_prefix=_arguments(name, 'gui_prefix', row['gui_prefix']),
            display=_text(row, 'display', empty=True),
            startup_limit_seconds=_seconds(name, 'startup_limit_seconds', row['startup_limit_seconds'])))
    return Registry(rex_cli=document['rex_cli'], example_photographs=photographs.resolve(), hosts=tuple(hosts))


def load_registry(path):
    path = Path(path)
    return parse_registry(json.loads(path.read_text()), path.parent)
