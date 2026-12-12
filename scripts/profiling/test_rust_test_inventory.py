"""Check marker classification, compiler discovery and reproducible command plans without a GPU."""

import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from file_hash import digest
from rust_test_inventory import (MANIFEST, classify, command_plan, compiler_artifacts, discover,
                                 ignored_tests, input_hashes, library_path, markers, stripe,
                                 validate_inventory, verify_inputs)

FIXTURES = {'standard': {'directory': '/owned/all'}}


def manifest():
    return {'schema_version': 2, 'scope': 'ignored only', 'fixture_policy': 'full copies',
            'suites': [{'id': 'core', 'target': 'core', 'kind': 'lib'}],
            'input_sets': {'standard': ['a.x3f']}, 'additional_inputs': {},
            'unset_prefixes': ['FOVEONIC_'],
            'groups': [{'id': 'originals', 'suite': 'core', 'markers': ['gpu', 'originals']},
                       {'id': 'sdk', 'suite': 'core', 'markers': ['gpu', 'alone']},
                       {'id': 'mac', 'suite': 'core', 'markers': ['gpu', 'macos'], 'change_gate': True}]}


def discovered(*mac):
    """One listing; the macOS-only test only when `mac` names it."""
    ignored = {'source::decode': 'gpu originals', 'render::exact': 'originals gpu',
               'sdk::one': 'gpu alone', 'sdk::two': 'gpu alone', 'research::study': 'excluded: needs study data'}
    return [{'kind': 'lib', 'target': 'core', 'executable': '/owned/core-tests', 'binary_sha256': 'binary',
             'ignored': {**ignored, **dict.fromkeys(mac, 'gpu macos')}}]


class InventoryTests(unittest.TestCase):
    def test_markers_place_each_test_in_its_group(self):
        members, excluded = classify(manifest(), discovered('display::race'), 'macos')
        self.assertEqual(members, {'originals': ['source::decode', 'render::exact'],
                                   'sdk': ['sdk::one', 'sdk::two'], 'mac': ['display::race']})
        self.assertEqual(excluded, [{'suite': 'core', 'test': 'research::study', 'reason': 'needs study data'}])
        # Elsewhere the macOS group is not expected.
        self.assertNotIn('mac', classify(manifest(), discovered(), 'linux')[0])
        extra = {'kind': 'bin', 'target': 'ordinary', 'ignored': {}}
        self.assertEqual(classify(manifest(), [*discovered(), extra], 'linux')[0],
                         classify(manifest(), discovered(), 'linux')[0])

    def test_reasons_name_known_markers_or_an_exclusion(self):
        self.assertEqual(markers('gpu originals macos'), {'gpu', 'originals', 'macos'})
        self.assertIsNone(markers('excluded: timing, not correctness'))
        for reason in ['', 'requires a GPU', 'gpu gpu', 'excluded:', 'excluded:  ']:
            with self.subTest(reason=reason), self.assertRaises(ValueError): markers(reason)

    def test_no_test_goes_unrun_without_saying_why(self):
        for mutation in ['unknown_marker', 'no_group', 'wrong_platform', 'empty_group', 'unnamed_target',
                         'missing_target', 'duplicate_target', 'platform']:
            with self.subTest(mutation=mutation):
                rows, platform = discovered('display::race'), 'macos'
                if mutation == 'unknown_marker': rows[0]['ignored']['new::test'] = 'requires a GPU'
                elif mutation == 'no_group': rows[0]['ignored']['new::test'] = 'gpu'
                elif mutation == 'wrong_platform': platform = 'linux'
                elif mutation == 'empty_group': rows = discovered()
                elif mutation == 'unnamed_target': rows.append({'kind': 'test', 'target': 'new', 'ignored': {'t': 'gpu'}})
                elif mutation == 'missing_target': rows = []
                elif mutation == 'duplicate_target': rows.append(rows[0])
                else: platform = 'solaris'
                with self.assertRaises(ValueError): classify(manifest(), rows, platform)

    def test_groups_are_unambiguous_rules(self):
        for mutation in ['id', 'rule', 'marker', 'repeated', 'empty', 'suite', 'gate', 'schema']:
            with self.subTest(mutation=mutation):
                document = manifest(); group = document['groups'][0]
                if mutation == 'id': document['groups'].append({**group, 'markers': ['gpu']})
                elif mutation == 'rule': document['groups'].append({**group, 'id': 'other', 'markers': ['originals', 'gpu']})
                elif mutation == 'marker': group['markers'] = ['gpu', 'network']
                elif mutation == 'repeated': group['markers'] = ['gpu', 'gpu', 'originals']
                elif mutation == 'empty': group['markers'] = []
                elif mutation == 'suite': group['suite'] = 'unknown'
                elif mutation == 'gate': group['change_gate'] = 'yes'
                else: document['schema_version'] = 1
                with self.assertRaises(ValueError): validate_inventory(document)

    def test_plan_gives_each_group_its_environment_and_process_boundaries(self):
        plan = command_plan(manifest(), discovered('display::race'), FIXTURES,
                            {'PATH': '/runtime/dxc', 'FOVEONIC_DUMP': 'bad', 'OTHER': 'kept'}, 'macos')
        self.assertFalse(plan['test_execution_performed'])
        self.assertEqual(plan['counts'], {'required': 5, 'excluded': 1, 'commands': 4})
        first = plan['commands'][0]
        self.assertEqual(first['tests'], ['source::decode', 'render::exact'])
        self.assertEqual(first['argv'], ['/owned/core-tests', 'source::decode', 'render::exact', '--ignored', '--exact', '--test-threads=1'])
        self.assertEqual(first['environment'], {'FOVEONIC_FIXTURE_DIR': '/owned/all'})
        self.assertEqual(first['unset_environment'], ['FOVEONIC_DUMP'])
        self.assertEqual(first['library_path'], ['/owned'])
        self.assertTrue(all(c['serial_per_adapter'] for c in plan['commands']))
        self.assertEqual([c['tests'] for c in plan['commands'][1:]], [['sdk::one'], ['sdk::two'], ['display::race']])
        self.assertEqual([c['environment'] for c in plan['commands'][1:]], [{}, {}, {}])
        self.assertEqual([c['change_gate'] for c in plan['commands']], [False, False, False, True])
        self.assertEqual(plan['excluded'][0]['reason'], 'needs study data')
        linux = command_plan(manifest(), discovered(), FIXTURES, {}, 'linux')
        self.assertEqual(linux['other_platform_groups'], ['mac'])
        self.assertEqual(linux['counts']['required'], 4)

    def test_exif_decisions_remain_visible_for_successful_checks(self):
        document = manifest(); document['groups'][0]['markers'] = ['gpu', 'exiftool', 'originals']
        rows = discovered(); rows[0]['ignored'].update({'source::decode': 'gpu exiftool originals',
                                                        'render::exact': 'gpu exiftool originals'})
        plan = command_plan(document, rows, FIXTURES, {}, 'linux')
        self.assertIn('--nocapture', plan['commands'][0]['argv'])
        self.assertNotIn('--nocapture', plan['commands'][1]['argv'])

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

    def test_maintained_inventory_is_valid_and_gates_the_structural_groups(self):
        document = json.loads(MANIFEST.read_text()); validate_inventory(document)
        gated = {g['id'] for g in document['groups'] if g.get('change_gate')}
        self.assertEqual(gated, {'core_synthetic-none', 'core_synthetic-none-macos',
                                 'gui_correctness-standard', 'gui_correctness-standard-macos'})

    def test_listing_is_strict_and_never_ignores_a_truncated_summary(self):
        def listing(*names, tests=None, benchmarks=0):
            rows = [{'type': 'suite', 'event': 'discovery'}]
            rows += [{'type': 'test', 'event': 'discovered', 'name': name, 'ignore': False,
                      'ignore_message': 'gpu'} for name in names]
            if tests is not False:
                rows.append({'type': 'suite', 'event': 'completed', 'tests': len(names) if tests is None else tests,
                             'benchmarks': benchmarks})
            return '\n'.join(map(json.dumps, rows)) + '\n'
        self.assertEqual(ignored_tests(listing('a::one', 'a::two')), {'a::one': 'gpu', 'a::two': 'gpu'})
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
                listing = [{'type': 'test', 'event': 'discovered', 'name': 'a', 'ignore_message': 'gpu'},
                           {'type': 'suite', 'event': 'completed', 'tests': 1, 'benchmarks': 0}]
                return subprocess.CompletedProcess(command, 0, '\n'.join(map(json.dumps, listing)), '')
            row = discover([artifact], run)[0]
            self.assertEqual(row['binary_sha256'], digest(exe))
            self.assertEqual(row['ignored'], {'a': 'gpu'})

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
