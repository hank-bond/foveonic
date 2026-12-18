"""Group ignored Rust tests by the markers in their ignore reasons and print pinned, serial libtest commands without running tests."""

import argparse
import json
import os
from collections import Counter
from pathlib import Path
import re
import subprocess
import sys

from file_hash import digest

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
MANIFEST = HERE / 'rust_test_inventory.json'
# Rust's target_os names for the platforms the app ships on.
PLATFORMS = ('macos', 'windows', 'linux')
HOST_PLATFORM = {'darwin': 'macos', 'win32': 'windows', 'linux': 'linux'}.get(sys.platform)
# The words an ignored test's reason may hold, in the order group names use: what the test needs
# to run, `alone` for a test that needs a process of its own, `slow` for one that needs nothing
# else but is too slow for the ordinary run, and the platform it compiles on when it compiles on
# only one. A reason starting `excluded:` keeps the test out of every group and says why.
MARKERS = ('gpu', 'exiftool', 'originals', 'alone', 'slow', *PLATFORMS)
EXCLUDED = 'excluded:'
# An ignore attribute, any attributes and comments after it, and the test function it marks.
IGNORED = re.compile(r'#\[ignore = "([^"]*)"\]\s*(?:(?:#\[[^\]]*\]|//[^\n]*)\s*)*(?:pub(?:\([^)]*\))? )?fn (\w+)')


def markers(reason, test=''):
    """The markers an ignored test's reason names, in vocabulary order, or None when it is excluded."""
    if reason.startswith(EXCLUDED):
        if not reason[len(EXCLUDED):].strip():
            raise ValueError(f'{test}: an excluded test needs a reason after "{EXCLUDED}"')
        return None
    words = reason.split()
    if not words or len(words) != len(set(words)) or not set(words) <= set(MARKERS):
        raise ValueError(f'{test}: unrecognised ignore reason {reason!r}: name markers from '
                         f'{list(MARKERS)} or start with "{EXCLUDED}"')
    return tuple(marker for marker in MARKERS if marker in words)


def platforms(marked):
    """The platforms a test or group compiles on: those its markers name, or every one."""
    return frozenset(marked).intersection(PLATFORMS) or frozenset(PLATFORMS)


def declared_tests(document, read_sources=None):
    """Every ignored test in the suites' sources, as (suite, path, function, reason).
    `read_sources(paths)` gives the text of each Rust file under the paths, by path; by default,
    this checkout's.
    """
    validate_inventory(document)
    read_sources = read_sources or read_local_sources
    declared = []
    for suite in document['suites']:
        for path, text in sorted(read_sources(suite['sources']).items()):
            found = IGNORED.findall(text)
            if len(found) != text.count('#[ignore'):
                raise ValueError(f'{path}: write each ignore as #[ignore = "MARKERS"] directly above its test')
            declared += [(suite['id'], path, function, reason) for reason, function in found]
    return declared


def read_local_sources(paths):
    """The text of each Rust file under `paths` in this checkout, by repository path."""
    files = [file for path in paths for file in ([ROOT / path] if path.endswith('.rs') else (ROOT / path).rglob('*.rs'))]
    return {file.relative_to(ROOT).as_posix(): file.read_text(encoding='utf-8') for file in files}


def groups(document, declared):
    """The groups the declared tests' markers make, by name: each suite's tests with one set of
    markers, with the inventory's settings for that group. A setting for no group fails.
    """
    found = {}
    for suite, path, function, reason in declared:
        marked = markers(reason, f'{path} {function}')
        if marked is not None:
            name = '-'.join((suite, *marked))
            if found.get(name, {'suite': suite})['suite'] != suite:
                raise ValueError(f'two suites make the group name {name}')
            found[name] = {'suite': suite, 'markers': marked, 'platforms': platforms(marked),
                           'change_gate': False, 'shards': 1}
    for name, settings in document['groups'].items():
        if name not in found:
            raise ValueError(f'the inventory has settings for {name}, which no test makes')
        found[name].update(settings)
    return dict(sorted(found.items()))


def validate_inventory(document):
    """Reject ambiguous declarations before reading sources, binaries or inputs."""
    if document.get('schema_version') != 3:
        raise ValueError('unsupported Rust inventory schema')
    ids, keys = set(), set()
    for suite in document['suites']:
        key = (suite['kind'], suite['target'])
        if (re.fullmatch(r'[A-Za-z0-9_-]+', suite['id']) is None or suite['id'] in ids or key in keys
                or not suite['sources'] or not all(isinstance(path, str) and path for path in suite['sources'])):
            raise ValueError('inventory suites need unique identities and their sources')
        ids.add(suite['id'])
        keys.add(key)
    for name, settings in document['groups'].items():
        if (not set(settings) <= {'change_gate', 'shards'}
                or not isinstance(settings.get('change_gate', False), bool)
                or not isinstance(settings.get('shards', 1), int) or settings.get('shards', 1) < 1):
            raise ValueError(f'invalid settings for group {name}')
    for names in document['input_sets'].values():
        if not names or len(names) != len(set(names)) or any(Path(n).name != n for n in names):
            raise ValueError('fixture sets need unique source basenames')
    if not all(isinstance(prefix, str) and prefix for prefix in document['unset_prefixes']):
        raise ValueError('unset prefixes must be nonempty strings')


LIBRARY_KINDS = {'lib', 'rlib', 'staticlib', 'cdylib', 'dylib'}


def compiler_artifacts(text):
    """Read Cargo's JSON messages, including compiler-reported test executable paths."""
    artifacts, build_finished = {}, 0
    for line in text.splitlines():
        if not line.strip():
            continue
        row = json.loads(line)
        if row.get('reason') == 'build-finished':
            build_finished += 1
            if build_finished != 1 or row.get('success') is not True:
                raise ValueError('compiler JSON requires exactly one successful build-finished record')
        if (row.get('reason') != 'compiler-artifact' or not row.get('executable')
                or row.get('profile', {}).get('test') is not True):
            continue
        if build_finished:
            raise ValueError('test artifact appears after build-finished')
        target = row['target']
        kinds = set(target['kind'])
        # A library also built for linking, such as a static library, still runs one lib test.
        if len(kinds) > 1 and kinds <= LIBRARY_KINDS:
            kinds = {'lib'}
        if len(kinds) != 1:
            raise ValueError('ambiguous test target kind')
        key = (kinds.pop(), target['name'])
        artifact = {'kind': key[0], 'target': key[1], 'package_id': row['package_id'],
                    'executable': str(Path(row['executable']).resolve(strict=True))}
        if key in artifacts and artifacts[key] != artifact:
            raise ValueError(f'ambiguous compiler test target: {key}')
        artifacts[key] = artifact
    if build_finished != 1:
        raise ValueError('compiler JSON requires exactly one successful build-finished record')
    if not artifacts:
        raise ValueError('compiler JSON contains no test executables')
    return list(artifacts.values())


def ignored_tests(text):
    """Each ignored test's reason and source file by name, from libtest's JSON listing; no test body is invoked."""
    tests, summary = {}, None
    for line in text.splitlines():
        row = json.loads(line)
        if row.get('type') == 'test' and row.get('event') == 'discovered':
            if row['name'] in tests:
                raise ValueError(f"duplicate ignored test name: {row['name']}")
            tests[row['name']] = {'reason': row.get('ignore_message') or '', 'source': row['source_path'].replace('\\', '/')}
        elif row.get('type') == 'suite' and row.get('event') == 'completed':
            if summary is not None:
                raise ValueError('ignored-test listing has two summaries')
            summary = (row['tests'], row['benchmarks'])
    if summary != (len(tests), 0):
        raise ValueError('ignored-test listing is incomplete or contains unclassified benchmarks')
    return tests


# libtest's JSON listing is unstable, so it needs RUSTC_BOOTSTRAP on a stable toolchain.
LIST_ARGUMENTS = ['--ignored', '--list', '--format', 'json', '-Z', 'unstable-options']


def discover(artifacts, runner=subprocess.run):
    """Launch test binaries in listing mode only, retaining binary and list identities."""
    found = []
    for artifact in artifacts:
        command = [artifact['executable'], *LIST_ARGUMENTS]
        env = {**os.environ, 'RUSTC_BOOTSTRAP': '1'}
        # Proc-macro tests link Rust's shared standard library. Direct execution
        # bypasses the loader search path Cargo supplies for host tests.
        if artifact['kind'] == 'proc-macro':
            variable = {'darwin': 'DYLD_LIBRARY_PATH', 'win32': 'PATH'}.get(sys.platform, 'LD_LIBRARY_PATH')
            libdir = subprocess.check_output(['rustc', '--print', 'target-libdir'], text=True).strip()
            env[variable] = os.pathsep.join(filter(None, (libdir, env.get(variable))))
        output = runner(command, capture_output=True, text=True, check=True, timeout=30, env=env)
        found.append({**artifact, 'binary_sha256': digest(artifact['executable']),
                      'list_command': command, 'ignored': ignored_tests(output.stdout)})
    return found


def classify(document, declared, discovered, platform=HOST_PLATFORM):
    """Each group's tests on `platform`, in listing order, and the excluded tests.

    The compiled tests must be the declared tests whose markers admit this platform: a test that
    compiles only on some platforms without saying so, or one the sources do not declare, fails.
    So do ignored tests in a test target the inventory does not name.
    """
    if platform not in PLATFORMS:
        raise ValueError(f'unsupported platform: {platform}')
    named = groups(document, declared)
    suites = {(suite['kind'], suite['target']): suite['id'] for suite in document['suites']}
    expected = Counter((suite, path, function, reason) for suite, path, function, reason in declared
                       if not reason.startswith(EXCLUDED) and platform in platforms(markers(reason)))
    listed, compiled, members, excluded = set(), Counter(), {}, []
    for row in discovered:
        key = (row['kind'], row['target'])
        if key in listed:
            raise ValueError(f'duplicate discovered test target: {key}')
        listed.add(key)
        if key not in suites:
            if row['ignored']:
                raise ValueError(f'ignored tests in a test target the inventory does not name: {key}')
            continue
        suite = suites[key]
        for name, test in row['ignored'].items():
            marked = markers(test['reason'], f'{suite} {name}')
            if marked is None:
                excluded.append({'suite': suite, 'test': name, 'reason': test['reason'][len(EXCLUDED):].strip()})
                continue
            compiled[(suite, test['source'], name.rsplit('::', 1)[-1], test['reason'])] += 1
            members.setdefault('-'.join((suite, *marked)), []).append(name)
    if missing := set(suites) - listed:
        raise ValueError(f'missing compiler test targets: {sorted(missing)}')
    problems = [f'{suite} {path} {function} ({reason!r}): declared but not compiled on {platform}; '
                f'check its cfg, and if it compiles only on some platforms, mark them' for suite, path, function, reason in expected - compiled]
    problems += [f'{suite} {path} {function} ({reason!r}): compiled on {platform} but not declared '
                 f'for it in the sources' for suite, path, function, reason in compiled - expected]
    if problems:
        raise ValueError('\n'.join(sorted(problems)))
    return {name: members[name] for name in named if name in members}, excluded


def input_hashes(document, definitions, external):
    """Reuse maintained identities, adding only the retained audit's extra originals."""
    hashes = dict(definitions['sample_hashes'])
    for row in external['files']:
        if row['file'] in hashes:
            raise ValueError('duplicate shared input identity')
        hashes[row['file']] = row['sha256']
    for name, row in document['additional_inputs'].items():
        if name in hashes:
            raise ValueError('inventory duplicates a shared input identity')
        hashes[name] = row['sha256']
    required = {name for names in document['input_sets'].values() for name in names}
    if any(name not in hashes or re.fullmatch(r'[0-9a-f]{64}', hashes[name]) is None for name in required):
        raise ValueError('fixture set has no valid pinned input identity')
    return hashes


def verify_inputs(document, hashes, directories):
    """Check disposable fixture copies without modifying them or staging new files."""
    receipts = {}
    for identity, expected in document['input_sets'].items():
        directory = Path(directories[identity]).resolve(strict=True)
        actual = {p.name for p in directory.iterdir() if p.suffix.lower() == '.x3f'}
        if actual != set(expected):
            raise ValueError(f'{identity}: fixture membership differs: missing={sorted(set(expected)-actual)}, extra={sorted(actual-set(expected))}')
        files = []
        for name in expected:
            path = directory / name
            if not path.is_file() or path.is_symlink() or path.stat().st_nlink != 1:
                raise ValueError(f'{path}: tests require disposable full file copies')
            checksum = digest(path)
            if checksum != hashes[name]:
                raise ValueError(f'{path}: pinned fixture SHA-256 differs')
            extra = document['additional_inputs'].get(name)
            if extra is not None and path.stat().st_size != extra['bytes']:
                raise ValueError(f'{path}: pinned fixture byte length differs')
            files.append({'file': name, 'sha256': checksum, 'bytes': path.stat().st_size})
        receipts[identity] = {'directory': str(directory), 'files': files}
    return receipts


def library_path(executable):
    """Directories Cargo adds to the library search path when it runs a test itself.

    Windows finds the staged DirectX shader compiler DLLs only through this path,
    because Cargo builds test executables under build/*/out, away from them.
    """
    path = Path(executable)
    for parent in path.parents:
        if parent.name in ('build', 'deps'):
            return [str(parent.parent / 'deps'), str(parent.parent)]
    return [str(path.parent)]


def libtest_arguments(executable, names, markers):
    """A serial libtest command running exactly the named ignored tests."""
    arguments = [executable, *names, '--ignored', '--exact', '--test-threads=1']
    # Keep ExifTool's export warnings visible in passing runs.
    if 'exiftool' in markers:
        arguments.append('--nocapture')
    return arguments


def stripe(commands, selected):
    """A group's plan commands narrowed to the stripe `selected`, given as INDEX/COUNT: every COUNTth
    test from the INDEXth, in plan order, so hosts can split the group. Commands left with no test
    are dropped.
    """
    try:
        index, count = (int(part) for part in selected.split('/'))
    except ValueError:
        raise ValueError(f'a stripe is INDEX/COUNT, not {selected!r}') from None
    if not 0 <= index < count:
        raise ValueError(f'stripe {selected} needs 0 <= INDEX < COUNT')
    narrowed, position = [], 0
    for command in commands:
        tests = command['tests']
        kept = [test for offset, test in enumerate(tests) if (position + offset) % count == index]
        position += len(tests)
        if kept:
            narrowed.append({**command, 'tests': kept,
                             'argv': libtest_arguments(command['argv'][0], kept, command['markers'])})
    return narrowed


def command_plan(document, declared, discovered, fixtures, environ=None, platform=HOST_PLATFORM):
    """Print ordinary serial libtest groups; this module never executes these commands."""
    members, excluded = classify(document, declared, discovered, platform)
    named = groups(document, declared)
    artifacts = {(row['kind'], row['target']): row for row in discovered}
    suites = {suite['id']: (suite['kind'], suite['target']) for suite in document['suites']}
    unset = sorted(name for name in (os.environ if environ is None else environ)
                   if name.startswith(tuple(document['unset_prefixes'])))
    commands = []
    for name, names in members.items():
        group = named[name]
        artifact = artifacts[suites[group['suite']]]
        environment = {'FOVEONIC_FIXTURE_DIR': fixtures['standard']['directory']} if 'originals' in group['markers'] else {}
        selections = [[test] for test in names] if 'alone' in group['markers'] else [names]
        for index, tests in enumerate(selections):
            commands.append({'group': name, 'partition': index, 'markers': group['markers'],
                             'change_gate': group['change_gate'], 'serial_per_adapter': True,
                             'suite': group['suite'], 'binary_sha256': artifact['binary_sha256'], 'tests': tests,
                             'argv': libtest_arguments(artifact['executable'], tests, group['markers']),
                             'unset_environment': unset, 'environment': environment,
                             'library_path': library_path(artifact['executable']),
                             'environment_order': 'unset first, then apply environment, then prepend library_path to PATH; preserve other host settings'})
    return {'schema_version': 3, 'classification_complete': True, 'test_execution_performed': False,
            'scope': document['scope'], 'fixture_policy': document['fixture_policy'],
            'platform': platform,
            'other_platform_groups': [name for name, group in named.items() if platform not in group['platforms']],
            'counts': {'required': sum(map(len, members.values())), 'excluded': len(excluded),
                       'commands': len(commands)},
            'discovered': discovered, 'fixtures': fixtures, 'commands': commands, 'excluded': excluded}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--groups', action='store_true',
                        help="print the groups this checkout's ignored tests make, and nothing else")
    parser.add_argument('--compiler-json', type=Path,
                        help='stdout from cargo test --workspace --no-run --message-format=json; never builds here')
    parser.add_argument('--manifest', type=Path, default=MANIFEST)
    parser.add_argument('--fixture-dir', type=Path, help='disposable full-copy directory with the declared original set')
    parser.add_argument('--output', type=Path, help='new JSON command-plan file; default stdout')
    args = parser.parse_args()
    if not args.groups and not (args.compiler_json and args.fixture_dir):
        parser.error('a plan needs --compiler-json and --fixture-dir')
    try:
        document = json.loads(args.manifest.read_text())
        declared = declared_tests(document)
        if args.groups:
            print(json.dumps({name: {**group, 'platforms': sorted(group['platforms'])}
                              for name, group in groups(document, declared).items()}, indent=2))
            return
        found = discover(compiler_artifacts(args.compiler_json.read_text()))
        hashes = input_hashes(document, json.loads((HERE / 'test_inputs.json').read_text()),
                              json.loads((HERE / 'external_raw_samples.json').read_text()))
        fixtures = verify_inputs(document, hashes, {'standard': args.fixture_dir})
        report = command_plan(document, declared, found, fixtures)
        report['inputs'] = {name: {'path': str(path.resolve()), 'sha256': digest(path)} for name, path in
                            [('inventory', args.manifest), ('compiler_json', args.compiler_json),
                             ('input_definitions', HERE / 'test_inputs.json'),
                             ('external_samples', HERE / 'external_raw_samples.json')]}
        if args.output is None:
            print(json.dumps(report, indent=2))
        else:
            with args.output.open('x') as stream:
                stream.write(json.dumps(report, indent=2) + '\n')
    except (OSError, ValueError, KeyError, TypeError, subprocess.SubprocessError) as error:
        parser.exit(1, str(error) + '\n')


if __name__ == '__main__':
    main()
