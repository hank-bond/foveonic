"""Check exact ignored-test accounting, compiler discovery and reproducible command plans without a GPU."""

import copy
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest

from file_hash import digest
from rust_test_inventory import (MANIFEST, markers, command_plan, compiler_artifacts, discover,
                                 ignored_tests, input_hashes, library_path, reconcile, stripe,
                                 validate_inventory, verify_inputs)


def manifest():
    return {'schema_version': 1, 'scope': 'ignored only', 'fixture_policy': 'full copies',
            'suites': [{'id': 'core', 'target': 'core', 'kind': 'lib'}],
            'input_sets': {'standard': ['a.x3f'], 'merrill_high_only': ['a.x3f']},
            'additional_inputs': {},
            'environments': {'original': {'SOURCE': {'file': 'a.x3f'},
                                          'FIXTURES': {'directory': 'merrill_high_only'}},
                             'none': {}},
            'unset_environment': {'names': ['OPTIONAL_OUTPUT'],
                                  'prefixes': ['FOVEONIC_'], 'suffixes': ['_REFERENCE']},
            'groups': [{'id': 'originals', 'suite': 'core', 'environment': 'original',
                        'markers': ['gpu', 'originals'], 'resource': 'gpu', 'one_test_per_process': False,
                        'tests': ['source::decode', 'render::exact']},
                       {'id': 'sdk', 'suite': 'core', 'environment': 'none',
                        'markers': ['gpu', 'alone'], 'resource': 'gpu_sdk', 'one_test_per_process': True,
                        'tests': ['sdk::one', 'sdk::two']}],
            'excluded': [{'suite': 'core', 'test': 'research::study',
                          'reason': 'requires independent study data',
                          'requirements': 'STUDY_INPUT', 'source': 'src/study.rs'}]}


def discovered():
    return [{'kind': 'lib', 'target': 'core', 'executable': '/owned/core-tests',
             'binary_sha256': 'binary',
             'ignored': {'source::decode': 'gpu originals', 'render::exact': 'gpu originals',
                         'sdk::one': 'gpu alone', 'sdk::two': 'gpu alone', 'research::study': 'excluded: study data'}}]


class InventoryTests(unittest.TestCase):
    def test_exact_required_and_excluded_names_reconcile(self):
        result = reconcile(manifest(), discovered())
        self.assertEqual(list(result), ['core'])
        extra = {'kind': 'bin', 'target': 'ordinary', 'ignored': {}}
        self.assertEqual(reconcile(manifest(), [*discovered(), extra]), result)
        for platform in ['macos', 'windows', 'linux']:
            self.assertEqual(reconcile(manifest(), discovered(), platform), result)

    def test_unknown_missing_and_duplicate_discovery_fail(self):
        for mutation in ['unknown', 'missing_required', 'missing_excluded', 'duplicate', 'target', 'missing_target']:
            with self.subTest(mutation=mutation):
                rows = discovered()
                if mutation == 'unknown': rows[0]['ignored']['new::not_classified'] = 'gpu'
                elif mutation == 'missing_required': del rows[0]['ignored']['source::decode']
                elif mutation == 'missing_excluded': del rows[0]['ignored']['research::study']
                elif mutation == 'duplicate': rows.append(rows[0])
                elif mutation == 'target': rows.append({'kind': 'test', 'target': 'new', 'ignored': {'new_test': 'gpu'}})
                else: rows = []
                with self.assertRaises(ValueError): reconcile(manifest(), rows)

    def test_tests_of_another_platform_are_neither_expected_nor_planned(self):
        document = manifest()
        document['groups'][1]['platforms'] = ['macos']
        document['excluded'][0]['platforms'] = ['macos']
        fixtures = {'standard': {'directory': '/owned/all'},
                    'merrill_high_only': {'directory': '/owned/merrill'}}
        self.assertEqual(len(command_plan(document, discovered(), fixtures, {}, 'macos')['commands']), 3)
        linux = discovered()
        linux[0]['ignored'] = {'source::decode': 'gpu originals', 'render::exact': 'gpu originals'}
        plan = command_plan(document, linux, fixtures, {}, 'linux')
        self.assertEqual([c['group'] for c in plan['commands']], ['originals'])
        self.assertEqual(plan['other_platform_groups'], ['sdk'])
        self.assertEqual(plan['counts']['required'], 2)
        # A test the platform compiles but the inventory gives to another is unclassified.
        with self.assertRaises(ValueError): reconcile(document, discovered(), 'linux')
        with self.assertRaises(ValueError): reconcile(document, linux, 'solaris')
        for platforms in [[], ['macos', 'macos'], ['darwin'], 'macos']:
            with self.subTest(platforms=platforms):
                document['groups'][1]['platforms'] = platforms
                with self.assertRaises(ValueError): validate_inventory(document)

    def test_classification_cannot_hide_duplicates_or_dependencies(self):
        for mutation in ['group', 'test', 'excluded_required', 'reason', 'requirements', 'suite', 'environment', 'gate']:
            with self.subTest(mutation=mutation):
                document = manifest()
                if mutation == 'group': document['groups'].append(copy.deepcopy(document['groups'][0]))
                elif mutation == 'test': document['groups'][0]['tests'].append('source::decode')
                elif mutation == 'excluded_required': document['excluded'][0]['test'] = 'source::decode'
                elif mutation in ('reason', 'requirements'): document['excluded'][0][mutation] = ''
                elif mutation == 'suite': document['groups'][0]['suite'] = 'unknown'
                elif mutation == 'gate': document['groups'][0]['change_gate'] = 'yes'
                else: document['environments']['original']['SOURCE'] = {'file': 'unknown.x3f'}
                with self.assertRaises(ValueError): validate_inventory(document)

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

    def test_reasons_name_known_markers_or_an_exclusion(self):
        self.assertEqual(markers('gpu originals macos'), {'gpu', 'originals', 'macos'})
        self.assertIsNone(markers('excluded: timing, not correctness'))
        for reason in ['', 'requires a GPU', 'gpu gpu', 'excluded:', 'excluded:  ']:
            with self.subTest(reason=reason), self.assertRaises(ValueError): markers(reason)
        rows = discovered(); rows[0]['ignored']['render::exact'] = 'gpu'
        with self.assertRaises(ValueError): reconcile(manifest(), rows)
        rows = discovered(); rows[0]['ignored']['research::study'] = 'gpu'
        with self.assertRaises(ValueError): reconcile(manifest(), rows)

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

    def test_plan_preserves_groups_env_overrides_and_sdk_process_boundaries(self):
        fixtures = {'standard': {'directory': '/owned/all'},
                    'merrill_high_only': {'directory': '/owned/merrill'}}
        plan = command_plan(manifest(), discovered(), fixtures,
                            {'PATH': '/runtime/dxc', 'FOVEONIC_DUMP': 'bad', 'PRIVATE_REFERENCE': 'bad'})
        self.assertFalse(plan['test_execution_performed'])
        self.assertEqual(plan['counts'], {'required': 4, 'excluded': 1, 'commands': 3})
        first = plan['commands'][0]
        self.assertEqual(first['tests'], ['source::decode', 'render::exact'])
        self.assertEqual(first['argv'], ['/owned/core-tests', 'source::decode', 'render::exact', '--ignored', '--exact', '--test-threads=1'])
        self.assertEqual(first['environment'], {'SOURCE': '/owned/all/a.x3f', 'FIXTURES': '/owned/merrill'})
        self.assertEqual(first['unset_environment'], ['FOVEONIC_DUMP', 'OPTIONAL_OUTPUT', 'PRIVATE_REFERENCE'])
        self.assertEqual(first['library_path'], ['/owned'])
        self.assertTrue(all(c['serial_per_adapter'] for c in plan['commands']))
        self.assertEqual([c['tests'] for c in plan['commands'][1:]], [['sdk::one'], ['sdk::two']])
        self.assertEqual(plan['excluded'][0]['requirements'], 'STUDY_INPUT')
        self.assertEqual([c['change_gate'] for c in plan['commands']], [False, False, False])
        document = manifest(); document['groups'][0]['change_gate'] = True
        gated = command_plan(document, discovered(), fixtures)
        self.assertEqual([c['change_gate'] for c in gated['commands']], [True, False, False])

    def test_library_path_matches_cargo_for_both_executable_layouts(self):
        profile = Path('/target/release')
        expected = [str(profile / 'deps'), str(profile)]
        self.assertEqual(library_path(profile / 'build/core/hash/out/core-hash.exe'), expected)
        self.assertEqual(library_path(profile / 'deps/core-hash.exe'), expected)

    def test_literal_variants_replace_inherited_controls_after_environment_removal(self):
        document = manifest()
        document['environments']['original']['FOVEONIC_SAMPLE_CONTROL'] = {'value': '2'}
        plan = command_plan(document, discovered(),
                            {'standard': {'directory': '/owned/all'},
                             'merrill_high_only': {'directory': '/owned/merrill'}},
                            {'FOVEONIC_SAMPLE_CONTROL': 'serial'})
        command = plan['commands'][0]
        self.assertIn('FOVEONIC_SAMPLE_CONTROL', command['unset_environment'])
        self.assertEqual(command['environment']['FOVEONIC_SAMPLE_CONTROL'], '2')
        self.assertEqual(command['environment']['SOURCE'], '/owned/all/a.x3f')
        for value in ['', 2, None, {'file': 'a.x3f'}]:
            with self.subTest(value=value):
                document['environments']['original']['FOVEONIC_SAMPLE_CONTROL'] = {'value': value}
                with self.assertRaises(ValueError):
                    validate_inventory(document)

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

    def test_exif_decisions_remain_visible_for_successful_checks(self):
        document = manifest(); document['groups'][0]['resource'] = 'gpu_exiftool'
        plan = command_plan(document, discovered(),
                            {'standard': {'directory': '/owned/all'},
                             'merrill_high_only': {'directory': '/owned/merrill'}}, {})
        self.assertIn('--nocapture', plan['commands'][0]['argv'])

    def test_fixture_copies_are_exact_and_not_mutated(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp); directories = {}
            for name in ['standard', 'merrill_high_only']:
                directory = root / name; directory.mkdir(); (directory / 'a.x3f').write_bytes(b'original')
                directories[name] = directory
            hashes = {'a.x3f': digest(directories['standard'] / 'a.x3f')}
            result = verify_inputs(manifest(), hashes, directories)
            self.assertEqual(result['standard']['files'][0]['sha256'], hashes['a.x3f'])
            self.assertEqual((directories['standard'] / 'a.x3f').read_bytes(), b'original')
            for mutation in ['extra', 'missing', 'changed', 'symlink', 'hardlink']:
                path = directories['merrill_high_only'] / 'a.x3f'
                extra = directories['merrill_high_only'] / 'extra.x3f'
                if mutation == 'extra': extra.write_bytes(b'original')
                else:
                    path.unlink()
                    if mutation == 'changed': path.write_bytes(b'changed')
                    elif mutation == 'symlink': path.symlink_to(directories['standard'] / 'a.x3f')
                    elif mutation == 'hardlink': os.link(directories['standard'] / 'a.x3f', path)
                with self.subTest(mutation=mutation), self.assertRaises(ValueError): verify_inputs(manifest(), hashes, directories)
                if path.exists(): path.unlink()
                if extra.exists(): extra.unlink()
                path.write_bytes(b'original')

    def test_input_hash_sources_cannot_override_each_other(self):
        document = manifest(); sha = 'a' * 64
        self.assertEqual(input_hashes(document, {'sample_hashes': {'a.x3f': sha}}, {'files': []})['a.x3f'], sha)
        for definitions, external in [({'sample_hashes': {}}, {'files': []}),
                                      ({'sample_hashes': {'a.x3f': sha}}, {'files': [{'file': 'a.x3f', 'sha256': sha}]})]:
            with self.assertRaises(ValueError): input_hashes(document, definitions, external)

    def test_maintained_plan_cannot_inherit_reduced_correctness_coverage(self):
        document = json.loads(MANIFEST.read_text())
        suites = validate_inventory(document)
        reasons = {(g['suite'], name): ' '.join(g['markers']) for g in document['groups'] for name in g['tests']}
        found = [{'kind': suite['key'][0], 'target': suite['key'][1],
                  'executable': '/owned/'+name, 'binary_sha256': 'a'*64,
                  'ignored': {test: reasons.get((name, test), 'excluded: x') for test in suite['tests']}}
                 for name, suite in suites.items()]
        plan = command_plan(document, found,
                            {'standard': {'directory': '/owned/all'},
                             'merrill_high_only': {'directory': '/owned/merrill'}},
                            {'WHITE_BALANCE_SCALES': '64', 'SMALL_PREVIEW_SCALES': '64',
                             'SMALL_PREVIEW_CASE': 'neutral', 'PATH': '/runtime/dxc'}, 'macos')
        for command in plan['commands']:
            self.assertTrue({'WHITE_BALANCE_SCALES', 'SMALL_PREVIEW_SCALES', 'SMALL_PREVIEW_CASE'}
                            <= set(command['unset_environment']))
            self.assertTrue({'WHITE_BALANCE_SCALES', 'SMALL_PREVIEW_SCALES', 'SMALL_PREVIEW_CASE'}
                            .isdisjoint(command['environment']))
            self.assertNotIn('PATH', command['unset_environment'])
        self.assertEqual(plan['counts']['required'], sum(len(group['tests']) for group in document['groups']))

    def test_maintained_inventory_keeps_macos_only_tests_to_macos(self):
        document = json.loads(MANIFEST.read_text()); validate_inventory(document)
        groups = {name: g for g in document['groups'] for name in g['tests']}
        # These tests compile only on macOS. Elsewhere planning must not expect them.
        for name in ['display::tests::a_surface_reconfigure_racing_a_submission_keeps_its_work_done_callbacks',
                     'render::scheduler::tests::a_failed_edit_leaves_earlier_stages_unchanged',
                     'gpu::scheduling_tests::a_readback_whose_copy_failed_fails']:
            self.assertEqual(groups[name]['platforms'], ['macos'])

    def test_stripes_split_a_group_every_nth_test_across_its_commands(self):
        commands = [{'group': 'g', 'resource': 'gpu', 'tests': tests, 'argv': ['test-binary', *tests, '--ignored']}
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
