"""Check marker classification, compiler discovery and reproducible command plans without a GPU."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import patch

from file_hash import digest
from rust_test_inventory import (MANIFEST, classify, command_plan, compiler_artifacts, declared_tests,
                                 discover, groups, ignored_tests, input_hashes, library_path, markers,
                                 read_local_sources, stripe, validate_inventory, verify_inputs)

FIXTURES = {'standard': {'directory': '/owned/all'}}
SOURCE = 'src/lib.rs'


def manifest():
    return {'schema_version': 3, 'scope': 'ignored only', 'fixture_policy': 'full copies',
            'suites': [{'id': 'core', 'target': 'core', 'kind': 'lib', 'sources': ['src']}],
            'input_sets': {'standard': ['a.x3f']}, 'additional_inputs': {},
            'unset_prefixes': ['FOVEONIC_'],
            'groups': {'core-gpu-macos': {'change_gate': True}, 'core-gpu-originals': {'shards': 3}}}


TESTS = {'source::decode': 'gpu originals', 'render::exact': 'originals gpu', 'sdk::one': 'gpu alone',
         'sdk::two': 'gpu alone', 'research::study': 'excluded: needs study data', 'display::race': 'gpu macos'}


def sources(tests=TESTS):
    """One source file declaring `tests`."""
    return {SOURCE: ''.join(f'#[test]\n#[ignore = "{reason}"]\n// a comment\nfn {name.rsplit("::", 1)[-1]}() {{}}\n'
                            for name, reason in tests.items())}


def declared(tests=TESTS):
    return declared_tests(manifest(), lambda paths: sources(tests))


def discovered(platform='macos', tests=TESTS):
    """The listing `platform` compiles: the macOS-only test only on macOS."""
    ignored = {name: {'reason': reason, 'source': SOURCE} for name, reason in tests.items()
               if 'macos' not in reason or platform == 'macos'}
    return [{'kind': 'lib', 'target': 'core', 'executable': '/owned/core-tests', 'binary_sha256': 'binary',
             'ignored': ignored}]


class InventoryTests(unittest.TestCase):
    def test_markers_make_the_groups(self):
        self.assertEqual(list(groups(manifest(), declared())),
                         ['core-gpu-alone', 'core-gpu-macos', 'core-gpu-originals'])
        named = groups(manifest(), declared())
        self.assertEqual(named['core-gpu-originals']['shards'], 3)
        self.assertEqual(named['core-gpu-macos']['platforms'], {'macos'})
        self.assertFalse(named['core-gpu-alone']['change_gate'])
        members, excluded = classify(manifest(), declared(), discovered(), 'macos')
        self.assertEqual(members, {'core-gpu-alone': ['sdk::one', 'sdk::two'], 'core-gpu-macos': ['display::race'],
                                   'core-gpu-originals': ['source::decode', 'render::exact']})
        self.assertEqual(excluded, [{'suite': 'core', 'test': 'research::study', 'reason': 'needs study data'}])
        self.assertNotIn('core-gpu-macos', classify(manifest(), declared(), discovered('linux'), 'linux')[0])
        extra = {'kind': 'bin', 'target': 'ordinary', 'ignored': {}}
        self.assertEqual(classify(manifest(), declared(), [*discovered('linux'), extra], 'linux'),
                         classify(manifest(), declared(), discovered('linux'), 'linux'))

    def test_reasons_name_known_markers_or_an_exclusion(self):
        self.assertEqual(markers('originals macos gpu'), ('gpu', 'originals', 'macos'))
        self.assertIsNone(markers('excluded: timing, not correctness'))
        for reason in ['', 'requires a GPU', 'gpu gpu', 'excluded:', 'excluded:  ']:
            with self.subTest(reason=reason), self.assertRaises(ValueError): markers(reason)
        for text in ['#[ignore]\nfn a() {}\n', '#[ignore = "gpu"]\nlet x = 1;\n']:
            with self.subTest(text=text), self.assertRaises(ValueError):
                declared_tests(manifest(), lambda paths: {SOURCE: text})

    def test_no_test_goes_unrun_without_saying_why(self):
        unmarked = {**TESTS, 'display::race': 'gpu'}
        for mutation in ['unknown_marker', 'undeclared', 'unmarked_platform', 'wrong_platform', 'unnamed_target',
                         'missing_target', 'duplicate_target', 'platform', 'stale_setting']:
            with self.subTest(mutation=mutation):
                document, tests, rows, platform = manifest(), declared(), discovered(), 'macos'
                if mutation == 'unknown_marker': tests = declared({**TESTS, 'new::test': 'requires a GPU'})
                elif mutation == 'undeclared': rows[0]['ignored']['new::test'] = {'reason': 'gpu', 'source': SOURCE}
                elif mutation == 'unmarked_platform':
                    # Compiled only on macOS but not marked so: Linux's listing lacks it.
                    tests, platform = declared(unmarked), 'linux'
                    rows = discovered('linux', {n: r for n, r in TESTS.items() if n != 'display::race'})
                elif mutation == 'wrong_platform': rows, platform = discovered('macos'), 'linux'
                elif mutation == 'unnamed_target': rows.append({'kind': 'test', 'target': 'new', 'ignored': {'t': {'reason': 'gpu', 'source': 'x'}}})
                elif mutation == 'missing_target': rows = []
                elif mutation == 'duplicate_target': rows.append(rows[0])
                elif mutation == 'platform': platform = 'solaris'
                else: document['groups']['core-exiftool'] = {}
                with self.assertRaises(ValueError): classify(document, tests, rows, platform)

    def test_inventory_settings_are_checked(self):
        for mutation in ['suite', 'sources', 'setting', 'gate', 'shards', 'schema']:
            with self.subTest(mutation=mutation):
                document = manifest()
                if mutation == 'suite': document['suites'].append(dict(document['suites'][0]))
                elif mutation == 'sources': document['suites'][0]['sources'] = []
                elif mutation == 'setting': document['groups']['core-gpu-macos'] = {'timeout': 3}
                elif mutation == 'gate': document['groups']['core-gpu-macos'] = {'change_gate': 'yes'}
                elif mutation == 'shards': document['groups']['core-gpu-macos'] = {'shards': 0}
                else: document['schema_version'] = 2
                with self.assertRaises(ValueError): validate_inventory(document)

    def test_plan_gives_each_group_its_environment_and_process_boundaries(self):
        plan = command_plan(manifest(), declared(), discovered(), FIXTURES,
                            {'PATH': '/runtime/dxc', 'FOVEONIC_DUMP': 'bad', 'OTHER': 'kept'}, 'macos')
        self.assertFalse(plan['test_execution_performed'])
        self.assertEqual(plan['counts'], {'required': 5, 'excluded': 1, 'commands': 4})
        self.assertEqual([c['group'] for c in plan['commands']],
                         ['core-gpu-alone', 'core-gpu-alone', 'core-gpu-macos', 'core-gpu-originals'])
        last = plan['commands'][-1]
        self.assertEqual(last['tests'], ['source::decode', 'render::exact'])
        self.assertEqual(last['argv'], ['/owned/core-tests', 'source::decode', 'render::exact', '--ignored', '--exact', '--test-threads=1'])
        self.assertEqual(last['environment'], {'FOVEONIC_FIXTURE_DIR': '/owned/all'})
        self.assertEqual(last['unset_environment'], ['FOVEONIC_DUMP'])
        self.assertEqual(last['library_path'], ['/owned'])
        self.assertTrue(all(c['serial_per_adapter'] for c in plan['commands']))
        self.assertEqual([c['tests'] for c in plan['commands'][:3]], [['sdk::one'], ['sdk::two'], ['display::race']])
        self.assertEqual([c['environment'] for c in plan['commands'][:3]], [{}, {}, {}])
        self.assertEqual([c['change_gate'] for c in plan['commands']], [False, False, True, False])
        linux = command_plan(manifest(), declared(), discovered('linux'), FIXTURES, {}, 'linux')
        self.assertEqual(linux['other_platform_groups'], ['core-gpu-macos'])
        self.assertEqual(linux['counts']['required'], 4)

    def test_exif_decisions_remain_visible_for_successful_checks(self):
        tests = {**TESTS, 'source::decode': 'gpu exiftool originals'}
        plan = command_plan(manifest(), declared(tests), discovered('linux', tests), FIXTURES, {}, 'linux')
        arguments = {c['group']: c['argv'] for c in plan['commands']}
        self.assertIn('--nocapture', arguments['core-gpu-exiftool-originals'])
        self.assertNotIn('--nocapture', arguments['core-gpu-originals'])

    def test_maintained_sources_declare_every_marker_and_the_gate(self):
        document = json.loads(MANIFEST.read_text())
        named = groups(document, declared_tests(document, read_local_sources))
        self.assertTrue(named)
        self.assertTrue(any(group['change_gate'] for group in named.values()))

    def test_fixture_copies_are_exact_and_not_mutated(self):
        with tempfile.TemporaryDirectory() as tmp:
            directory = Path(tmp) / 'standard'; directory.mkdir()
            path, extra = directory / 'a.x3f', directory / 'extra.x3f'
            path.write_bytes(b'original')
            source = Path(tmp) / 'source.x3f'; source.write_bytes(b'original')
            hashes = {'a.x3f': digest(path)}
            result = verify_inputs(manifest(), hashes, {'standard': directory})
            self.assertEqual(result['standard']['files'][0]['sha256'], hashes['a.x3f'])
            self.assertEqual(path.read_bytes(), b'original')
            for mutation in ['extra', 'missing', 'changed', 'symlink', 'hardlink']:
                if mutation == 'extra': extra.write_bytes(b'original')
                else:
                    path.unlink()
                    if mutation == 'changed': path.write_bytes(b'changed')
                    elif mutation == 'symlink': path.symlink_to(source)
                    elif mutation == 'hardlink': os.link(source, path)
                with self.subTest(mutation=mutation), self.assertRaises(ValueError):
                    verify_inputs(manifest(), hashes, {'standard': directory})
                if path.exists() or path.is_symlink(): path.unlink()
                if extra.exists(): extra.unlink()
                path.write_bytes(b'original')

    def test_listing_is_strict_and_never_ignores_a_truncated_summary(self):
        def listing(*names, tests=None, benchmarks=0):
            rows = [{'type': 'suite', 'event': 'discovery'}]
            rows += [{'type': 'test', 'event': 'discovered', 'name': name, 'ignore': False,
                      'ignore_message': 'gpu', 'source_path': 'src\\a.rs'} for name in names]
            if tests is not False:
                rows.append({'type': 'suite', 'event': 'completed', 'tests': len(names) if tests is None else tests,
                             'benchmarks': benchmarks})
            return '\n'.join(map(json.dumps, rows)) + '\n'
        self.assertEqual(ignored_tests(listing('a::one', 'a::two')),
                         dict.fromkeys(['a::one', 'a::two'], {'reason': 'gpu', 'source': 'src/a.rs'}))
        self.assertEqual(ignored_tests(listing()), {})
        for text in [listing('a', tests=False), listing('a', tests=2), listing('a', 'a'),
                     listing(tests=1, benchmarks=1), 'arbitrary output\n']:
            with self.subTest(text=text), self.assertRaises(ValueError): ignored_tests(text)

    def test_discovery_only_invokes_libtest_listing_and_hashes_binary(self):
        with tempfile.TemporaryDirectory() as tmp:
            exe = Path(tmp) / 'test binary'; exe.write_bytes(b'compiled tests')
            artifact = {'kind': 'lib', 'target': 'core', 'executable': str(exe)}
            def run(command, **kwargs):
                self.assertEqual(command, [str(exe), '--ignored', '--list', '--format', 'json', '-Z', 'unstable-options'])
                self.assertEqual(kwargs.pop('env')['RUSTC_BOOTSTRAP'], '1')
                self.assertEqual(kwargs, {'capture_output': True, 'text': True, 'check': True, 'timeout': 30})
                listing = [{'type': 'test', 'event': 'discovered', 'name': 'a', 'ignore_message': 'gpu', 'source_path': 'src/a.rs'},
                           {'type': 'suite', 'event': 'completed', 'tests': 1, 'benchmarks': 0}]
                return subprocess.CompletedProcess(command, 0, '\n'.join(map(json.dumps, listing)), '')
            row = discover([artifact], run)[0]
            self.assertEqual(row['binary_sha256'], digest(exe))
            self.assertEqual(row['ignored'], {'a': {'reason': 'gpu', 'source': 'src/a.rs'}})

    def test_proc_macro_discovery_supplies_rusts_shared_library_path(self):
        with tempfile.TemporaryDirectory() as tmp:
            exe = Path(tmp) / 'derive'
            exe.write_bytes(b'compiled tests')
            artifact = {'kind': 'proc-macro', 'target': 'derive', 'executable': str(exe)}
            def run(command, **kwargs):
                self.assertEqual(kwargs['env'][variable], os.pathsep.join(['rust-lib', 'existing']))
                listing = {'type': 'suite', 'event': 'completed', 'tests': 0, 'benchmarks': 0}
                return subprocess.CompletedProcess(command, 0, json.dumps(listing))
            for platform, variable in [('darwin', 'DYLD_LIBRARY_PATH'), ('linux', 'LD_LIBRARY_PATH'), ('win32', 'PATH')]:
                with self.subTest(platform=platform), patch('sys.platform', platform), \
                        patch.dict(os.environ, {variable: 'existing'}), \
                        patch('subprocess.check_output', return_value='rust-lib\n'):
                    self.assertEqual(discover([artifact], run)[0]['ignored'], {})

    def test_compiler_reported_executable_not_guessed_target_directory(self):
        with tempfile.TemporaryDirectory() as tmp:
            exe = Path(tmp) / 'release/build/core/hash/out/tests'; exe.parent.mkdir(parents=True); exe.write_bytes(b'tests')
            row = {'reason': 'compiler-artifact', 'profile': {'test': True},
                   'package_id': 'path+file:///owned/core#0.8.4',
                   'target': {'name': 'core', 'kind': ['lib']}, 'executable': str(exe)}
            ordinary = {**row, 'profile': {'test': False}}
            text = '\n'.join(json.dumps(x) for x in [ordinary, row, row, {'reason': 'build-finished', 'success': True}])
            self.assertEqual(len(compiler_artifacts(text)), 1)
            self.assertEqual(compiler_artifacts(text)[0]['executable'], str(exe.resolve()))
            for bad in [text + '\n' + json.dumps({'reason': 'build-finished', 'success': False}),
                        text + '\n' + json.dumps({**row, 'package_id': 'different-package'}),
                        json.dumps(ordinary), 'not Cargo JSON']:
                with self.subTest(bad=bad[-90:]), self.assertRaises(ValueError): compiler_artifacts(bad)

    def test_library_path_matches_cargo_for_both_executable_layouts(self):
        profile = Path('/target/release')
        expected = [str(profile / 'deps'), str(profile)]
        self.assertEqual(library_path(profile / 'build/core/hash/out/core-hash.exe'), expected)
        self.assertEqual(library_path(profile / 'deps/core-hash.exe'), expected)

    def test_library_built_for_linking_is_one_lib_test_target(self):
        with tempfile.TemporaryDirectory() as tmp:
            exe = Path(tmp) / 'tests'; exe.write_bytes(b'tests')
            end = {'reason': 'build-finished', 'success': True}
            for kind, expected in [(['staticlib', 'rlib'], 'lib'), (['lib', 'bin'], None)]:
                artifact = {'reason': 'compiler-artifact', 'profile': {'test': True},
                            'package_id': 'preview', 'target': {'name': 'preview', 'kind': kind},
                            'executable': str(exe)}
                text = '\n'.join(map(json.dumps, [artifact, end]))
                with self.subTest(kind=kind):
                    if expected is None:
                        with self.assertRaises(ValueError): compiler_artifacts(text)
                    else:
                        self.assertEqual(compiler_artifacts(text)[0]['kind'], expected)

    def test_truncated_or_merged_compiler_builds_cannot_establish_discovery(self):
        with tempfile.TemporaryDirectory() as tmp:
            exe = Path(tmp) / 'tests'; exe.write_bytes(b'tests')
            artifact = {'reason': 'compiler-artifact', 'profile': {'test': True},
                        'package_id': 'core', 'target': {'name': 'core', 'kind': ['lib']},
                        'executable': str(exe)}
            end = {'reason': 'build-finished', 'success': True}
            for messages in [[artifact], [artifact, end, end], [end, artifact]]:
                with self.subTest(messages=messages), self.assertRaises(ValueError):
                    compiler_artifacts('\n'.join(map(json.dumps, messages)))

    def test_input_hash_sources_cannot_override_each_other(self):
        document = manifest(); sha = 'a' * 64
        self.assertEqual(input_hashes(document, {'sample_hashes': {'a.x3f': sha}}, {'files': []})['a.x3f'], sha)
        for definitions, external in [({'sample_hashes': {}}, {'files': []}),
                                      ({'sample_hashes': {'a.x3f': sha}}, {'files': [{'file': 'a.x3f', 'sha256': sha}]})]:
            with self.assertRaises(ValueError): input_hashes(document, definitions, external)

    def test_stripes_split_a_group_every_nth_test_across_its_commands(self):
        commands = [{'group': 'g', 'markers': ['gpu'], 'tests': tests, 'argv': ['test-binary', *tests, '--ignored']}
                    for tests in (['a', 'b', 'c'], ['d'], ['e', 'f'])]
        stripes = [stripe(commands, f'{index}/2') for index in range(2)]
        self.assertEqual([[c['tests'] for c in part] for part in stripes], [[['a', 'c'], ['e']], [['b'], ['d'], ['f']]])
        self.assertEqual(stripes[0][0]['argv'], ['test-binary', 'a', 'c', '--ignored', '--exact', '--test-threads=1'])
        # Together the stripes cover every test exactly once.
        self.assertEqual(sorted(t for part in stripes for c in part for t in c['tests']), list('abcdef'))
        # A stripe can leave a command with no test, which is dropped.
        self.assertEqual([c['tests'] for c in stripe(commands, '3/4')], [['d']])
        for wrong in ('2/2', '1', 'a/b', '-1/2'):
            with self.assertRaises(ValueError):
                stripe(commands, wrong)


if __name__ == '__main__':
    unittest.main()
