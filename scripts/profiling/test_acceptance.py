"""Check acceptance selection and incomplete evidence handling without launching the app."""

import json
import copy
import sys
from pathlib import Path
import re
import tempfile
import unittest
from unittest.mock import patch

import acceptance


class AcceptanceTests(unittest.TestCase):
    def setUp(self):
        self.catalog = acceptance.load_catalog()

    def test_explicit_selection_and_unknown_names(self):
        with self.assertRaises(ValueError):
            acceptance.select(self.catalog, [], [], False)
        with self.assertRaises(ValueError):
            acceptance.select(self.catalog, ['unknown'], [], False)
        with self.assertRaises(ValueError):
            acceptance.select(self.catalog, ['editor'], [], True)
        jobs, paths = acceptance.select(self.catalog, ['browser'], [], False)
        self.assertTrue(any(j['id'] == 'smoke-browser' for j in jobs))
        self.assertTrue(any(j['id'] == 'scenario-browser-journey' for j in jobs))
        jobs, _ = acceptance.select(self.catalog, ['editor'], [], False)
        self.assertIn('scenario-lifecycle-journey', {job['id'] for job in jobs})

    def test_change_gate_selects_its_declared_jobs_and_narrows_the_slider_matrix(self):
        with patch.object(acceptance, 'PLATFORM', 'linux'):
            jobs, paths = acceptance.select(self.catalog, [], [], False, True)
        self.assertEqual({job['id'] for job in jobs}, set(self.catalog['change_gate']['jobs']))
        self.assertTrue(paths)
        slider = next(job for job in jobs if job['driver'] == 'behavioral')
        class Args:
            binary = fixtures = slider_cases = renderer = Path(__file__)
            foreground = False
            slider_stripe = None
        with tempfile.TemporaryDirectory() as tmp:
            cmd, _, _ = acceptance.command(slider, Args(), Path(tmp)/'out')
        self.assertNotIn('--full', cmd)
        self.assertIn('exposure-scrub', cmd)
        for selectors in ((['startup'], []), (['startup'], ['smoke-workspace']), ([], ['latency-initial-1'])):
            with self.assertRaises(ValueError):
                acceptance.select(self.catalog, *selectors, False, True)
        with self.assertRaises(ValueError):
            acceptance.select(self.catalog, [], [], True, True)

    def test_the_change_gate_holds_every_smoke_and_scenario_job_and_no_latency_job(self):
        drivers = {job['id']: job['driver'] for job in self.catalog['jobs']}
        gate = set(self.catalog['change_gate']['jobs'])
        self.assertLessEqual({name for name, driver in drivers.items() if driver in ('smoke', 'scenario')}, gate)
        self.assertFalse({name for name in gate if drivers[name] == 'latency'})

    def test_jobs_narrow_the_change_gate_and_keep_its_selection(self):
        jobs, paths = acceptance.select(self.catalog, [], ['slider-matrix'], False, True)
        self.assertEqual([job['id'] for job in jobs], ['slider-matrix'])
        self.assertEqual(jobs[0]['selection'], self.catalog['change_gate']['jobs']['slider-matrix']['selection'])
        self.assertTrue(paths)
        self.assertTrue(all('slider-matrix' in path['jobs'] for path in paths))

    def test_a_repeated_change_gate_job_key_is_rejected(self):
        text = acceptance.CATALOG.read_text().replace('"smoke-multi": {},', '"smoke-multi": {},\n      "smoke-multi": {},', 1)
        self.assertNotEqual(text, acceptance.CATALOG.read_text())
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp)/'catalog.json'; path.write_text(text)
            with self.assertRaisesRegex(ValueError, 'repeats a key: smoke-multi'):
                acceptance.load_catalog(path)

    def test_duplicate_jobs_or_paths_are_rejected(self):
        acceptance.select(self.catalog, [], [], True)
        for key in ('jobs', 'paths'):
            with self.subTest(key=key):
                catalog = {**self.catalog, key: self.catalog[key] + self.catalog[key][:1]}
                with self.assertRaisesRegex(ValueError, 'must be unique'):
                    acceptance.select(catalog, [], [], True)

    def test_missing_and_partial_are_never_covered(self):
        paths = [{'domain':'x', 'path':'a', 'jobs':['one']},
                 {'domain':'x', 'path':'b', 'jobs':[]}]
        rows = acceptance.inventory(paths, [{'id':'one', 'outcome':'passed'}])
        self.assertEqual([r['status'] for r in rows], ['partial', 'missing'])
        self.assertEqual(acceptance.inventory(paths, [{'id':'one', 'outcome':'failed'}])[0]['status'], 'missing')
        declared = {'domain':'x','path':'a','jobs':['one','two'],'checks':['expected state']}
        self.assertEqual(acceptance.inventory([declared],[{'id':'one','outcome':'passed'}])[0]['status'],'partial')
        results=[{'id':job,'outcome':'passed'} for job in ('one','two')]
        self.assertEqual(acceptance.inventory([declared],results)[0]['status'],'covered')
        self.assertEqual(acceptance.inventory([declared],[results[0],{**results[1],'coverage_complete':False}])[0]['status'],'partial')
        self.assertEqual(acceptance.inventory([{**declared,'gaps':['unexercised transition']}],results)[0]['status'],'partial')

    def test_catalog_integrity(self):
        jobs = self.catalog['jobs']
        ids = [j['id'] for j in jobs]
        self.assertEqual(len(ids), len(set(ids)))
        for path in self.catalog['paths']:
            self.assertTrue(set(path['jobs']) <= set(ids))

    def test_only_jobs_depending_on_launch_or_exit_need_a_clean_start(self):
        marked = {job['id'] for job in self.catalog['jobs'] if 'clean_start' in job}
        self.assertEqual(marked, {job['id'] for job in self.catalog['jobs'] if job['driver'] == 'latency'}
                         | {'scenario-initial', 'scenario-warm-disk', 'capture-save-exit', 'shutdown-pending'})
        self.assertTrue(all(job['id'] in marked for job in self.catalog['jobs']
                            if job.get('save_on_exit') or job.get('exit_with_pending')))

    def test_clean_start_must_give_its_reason(self):
        for value in (True, '', ' '):
            with self.subTest(value=value), tempfile.TemporaryDirectory() as tmp:
                catalog = copy.deepcopy(self.catalog)
                catalog['jobs'][0]['clean_start'] = value
                path = Path(tmp)/'catalog.json'; path.write_text(json.dumps(catalog))
                with self.assertRaisesRegex(ValueError, 'clean_start must give the reason'):
                    acceptance.load_catalog(path)

    def test_progress_report_is_incomplete_until_all_selected_jobs_finish(self):
        paths = [{'domain':'x','path':'a','jobs':['one'],'checks':['expected state']}]
        results = [{'id':'one','outcome':'passed'}]
        pending = acceptance.build_report(paths, results, 2)
        self.assertFalse(pending['jobs_passed'])
        self.assertFalse(pending['coverage_complete'])
        done = acceptance.build_report(paths, results, 1)
        self.assertTrue(done['jobs_passed'])
        self.assertTrue(done['coverage_complete'])

    def test_latency_jobs_are_left_to_the_build_comparison(self):
        jobs, paths = acceptance.select(self.catalog, [], [], True)
        self.assertFalse(any(job['driver'] == 'latency' for job in jobs))
        self.assertFalse(any(p['domain'] == 'latency' for p in paths))
        # Only latency jobs are left out: every other path stays, including one with no jobs yet.
        self.assertEqual(len(paths), len([p for p in self.catalog['paths'] if p['domain'] != 'latency']))
        self.assertTrue(any(not p['jobs'] for p in paths))
        startup, startup_paths = acceptance.select(self.catalog, ['startup'], [], False)
        self.assertEqual({p['domain'] for p in startup_paths}, {'startup'})
        self.assertTrue(startup)
        for domains, jobs in ((['latency'], []), ([], ['latency-warm-edit-quality-1'])):
            with self.subTest(domains=domains, jobs=jobs), self.assertRaisesRegex(ValueError, 'perf_compare.py'):
                acceptance.select(self.catalog, domains, jobs, False)

    def test_transition_forwards_seed_and_action_count(self):
        class Args:
            foreground = False
            seed = 42
            action_count = 7
        with tempfile.TemporaryDirectory() as tmp:
            args = Args()
            args.binary = args.cases = Path(tmp) / 'input'
            args.binary.touch()
            args.renderer = args.binary
            args.trace_processor = args.binary
            job = next(j for j in self.catalog['jobs'] if j['id'] == 'scenario-transition-journey')
            cmd, _, _ = acceptance.command(job, args, Path(tmp) / 'out')
            self.assertEqual(cmd[cmd.index('--seed') + 1], '42')
            self.assertEqual(cmd[cmd.index('--action-count') + 1], '7')
            self.assertIn('--compare-images',cmd)

    def test_batch_verification_only_reaches_off_correctness_with_images(self):
        class Args:
            foreground = False
            batch_image_verification = True
            seed = 1
            action_count = 12
        with tempfile.TemporaryDirectory() as tmp:
            args = Args()
            args.binary = args.cases = args.choice_cases = args.renderer = args.trace_processor = Path(tmp) / 'input'
            args.binary.touch()
            for job in self.catalog['jobs']:
                if job['driver'] != 'scenario':
                    continue
                with self.subTest(job=job['id']):
                    cmd, _, _ = acceptance.command(job, args, Path(tmp) / job['id'])
                    expected = job.get('mode', 'off') == 'off' and '--compare-images' in cmd
                    self.assertEqual('--batch-image-verification' in cmd, expected)
                    if '--compare-images' in cmd:
                        self.assertEqual(cmd[cmd.index('--compare-images') + 1], str(args.renderer.resolve()))

    def test_cache_budgets_are_forwarded_for_scenarios(self):
        class Args:
            foreground = False
        with tempfile.TemporaryDirectory() as tmp:
            args=Args(); args.binary=args.cases=Path(tmp)/'input';args.binary.touch()
            args.trace_processor=args.binary
            for job in self.catalog['jobs']:
                if job['driver'] not in ('scenario', 'latency'):
                    continue
                budget=job.get('disk_cache_bytes',0)
                self.assertIsInstance(budget, int)
                self.assertGreaterEqual(budget, 0)
                if job['scenario'] == 'warm-disk':
                    self.assertGreater(budget, 0)
            job=next(j for j in self.catalog['jobs'] if j['id']=='scenario-warm-disk')
            cmd,_,_=acceptance.command(job,args,Path(tmp)/'out')
            self.assertEqual(cmd[cmd.index('--disk-cache-bytes')+1],str(job['disk_cache_bytes']))

    def test_smart_normal_and_low_memory_jobs_keep_explicit_budgets(self):
        class Args:
            foreground = False
            seed = 0
            action_count = 1
        with tempfile.TemporaryDirectory() as tmp:
            args = Args()
            args.binary = args.cases = args.renderer = args.trace_processor = Path(tmp) / 'input'
            args.binary.touch()
            for name, budget in [('scenario-transition-journey', 2147483648),
                                 ('scenario-smart-low-memory', 1073741824)]:
                job = next(j for j in self.catalog['jobs'] if j['id'] == name)
                cmd, _, _ = acceptance.command(job, args, Path(tmp) / name)
                self.assertEqual(cmd[cmd.index('--memory-cache-bytes') + 1], str(budget))
                self.assertEqual(cmd[cmd.index('--count') + 1], '4')
                self.assertEqual(cmd[cmd.index('--step-timeout') + 1], '150')

    def test_behavioral_cache_defaults_to_disabled(self):
        class Args:
            foreground = False
            slider_stripe = None
        with tempfile.TemporaryDirectory() as tmp:
            root=Path(tmp); args=Args()
            args.binary=args.fixtures=args.slider_cases=args.renderer=root/'input'
            args.binary.touch()
            job=next(j for j in self.catalog['jobs'] if j['id']=='slider-matrix')
            cmd,_,_=acceptance.command(job,args,root/'out')
            self.assertEqual(cmd[cmd.index('--disk-cache-bytes')+1],'0')
            self.assertNotIn('--clean-start', cmd)
            separate,_,_=acceptance.command({**job, 'clean_start':'needs a new launch'},args,root/'separate')
            self.assertIn('--clean-start', separate)

    def test_a_slider_stripe_runs_one_stripe_of_the_declared_selection(self):
        class Args:
            foreground = False
            slider_stripe = '2/10'
        with tempfile.TemporaryDirectory() as tmp:
            root=Path(tmp); args=Args()
            args.binary=args.fixtures=args.slider_cases=args.renderer=root/'input'
            args.binary.touch()
            declared = ['--fixture', 'merrill-high', '--case', 'exposure-scrub']
            job={**next(j for j in self.catalog['jobs'] if j['id']=='slider-matrix'), 'selection': declared}
            cmd,_,_=acceptance.command(job,args,root/'out')
            at=cmd.index('--fixture')
            self.assertEqual(cmd[at:at+6], [*declared, '--stripe', '2/10'])

    def test_smoke_records_its_isolated_launch_and_explicit_cache_budget(self):
        class Args:
            foreground = False
        with tempfile.TemporaryDirectory() as tmp:
            root=Path(tmp); args=Args();args.binary=root/'gui';args.binary.write_bytes(b'binary')
            source=root/'photo.x3f';source.write_bytes(b'fixture');args.source=[source]
            job=next(j for j in self.catalog['jobs'] if j['id']=='smoke-browser')
            _,env,_=acceptance.command(job,args,root/'run')
            launch=json.loads((root/'run/launch.json').read_text())
            self.assertEqual(launch['disk_cache_bytes'],0)
            self.assertEqual(env['FOVEONIC_GUI_SMOKE_DISK_CACHE_BYTES'],'0')
            self.assertEqual(launch['cache_namespace'],env['FOVEONIC_DIAGNOSTICS_CACHE_NAMESPACE'])
            self.assertIn('binary_sha256',launch)

    def test_monochrome_capture_jobs_list_their_merrill_and_quattro_photos(self):
        class Args:
            foreground = False
            batch_image_verification = False
        with tempfile.TemporaryDirectory() as tmp:
            root=Path(tmp);args=Args();args.binary=root/'gui';args.binary.write_bytes(b'binary')
            args.source=[root/'merrill.x3f'];args.quattro_source=root/'quattro.x3f'
            for source in (*args.source, args.quattro_source): source.write_bytes(b'fixture')
            args.cases=args.renderer=args.binary
            for job_id, staged in (('smoke-base-response-monochrome-capture', 'merrill'),
                                   ('smoke-base-response-monochrome-capture-quattro', 'quattro')):
                job=next(j for j in self.catalog['jobs'] if j['id']==job_id)
                _,env,_=acceptance.command(job,args,root/job_id)
                self.assertEqual(env['FOVEONIC_TEST_MONOCHROME_CAPTURES'],str(root/job_id/'inputs'/f'00-{staged}.x3f'))
            job=next(j for j in self.catalog['jobs'] if j['id']=='scenario-lifecycle-journey-monochrome-capture')
            cmd,_,_=acceptance.command(job,args,root/'journey')
            self.assertEqual(cmd[cmd.index('--count')+1],'3')
            self.assertEqual([cmd[i+1] for i,a in enumerate(cmd) if a=='--monochrome-capture'],['0','2'])

    def test_a_smoke_job_naming_a_build_runs_the_app_kept_under_that_name(self):
        job = {'id': 'smoke-keys', 'binary': 'key-drive'}
        self.assertEqual(acceptance.smoke_binary(job, Path('release/foveonic-gui.exe')),
                         Path('release/foveonic-gui-key-drive.exe'))
        self.assertEqual(acceptance.smoke_binary({'id': 'smoke-browser'}, Path('release/foveonic-gui')),
                         Path('release/foveonic-gui'))

    def test_a_smoke_job_without_an_app_file_names_the_missing_build(self):
        class Args:
            foreground = False
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp); args = Args(); args.binary = root
            args.source = [root/f'{index}.x3f' for index in range(3)]
            for source in args.source: source.write_bytes(b'fixture')
            for job_id, app in (('smoke-browser', root), ('smoke-keys', root.with_name(root.name + '-key-drive'))):
                job = next(j for j in self.catalog['jobs'] if j['id'] == job_id)
                with self.assertRaisesRegex(ValueError, 'missing app build: ' + re.escape(str(app))):
                    acceptance.command(job, args, root/'out')

    def test_the_x11_smoke_hides_the_wayland_session_and_runs_on_linux_only(self):
        class Args:
            foreground = False
        job = next(j for j in self.catalog['jobs'] if j['id'] == 'smoke-display-x11')
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp); args = Args(); args.binary = root/'gui'; args.binary.write_bytes(b'binary')
            source = root/'photo.x3f'; source.write_bytes(b'fixture'); args.source = [source]
            with patch.object(acceptance, 'PLATFORM', 'linux'), patch.dict('os.environ', {'WAYLAND_DISPLAY': 'wayland-0'}):
                _, env, _ = acceptance.command(job, args, root/'linux')
            self.assertNotIn('WAYLAND_DISPLAY', env)
            self.assertEqual(env['FOVEONIC_GUI_SMOKE_DISPLAY'], '1')
            with patch.object(acceptance, 'PLATFORM', 'macos'), self.assertRaisesRegex(ValueError, 'linux only'):
                acceptance.command(job, args, root/'macos')
        for platform, expected in (('linux', True), ('macos', False)):
            with patch.object(acceptance, 'PLATFORM', platform):
                for selection in ((['inspect'], [], False), ([], [], True), ([], [], False, True)):
                    jobs, _ = acceptance.select(self.catalog, *selection)
                    self.assertEqual('smoke-display-x11' in {j['id'] for j in jobs}, expected, (platform, selection))
                named, _ = acceptance.select(self.catalog, [], ['smoke-display-x11'], False)
                self.assertEqual([j['id'] for j in named], ['smoke-display-x11'])

    def test_choice_journey_uses_separate_inputs_and_renderer(self):
        class Args:
            foreground = False
        with tempfile.TemporaryDirectory() as tmp:
            root=Path(tmp);args=Args()
            args.binary=root/'app';args.binary.touch()
            args.choice_cases=root/'choices';args.choice_cases.touch()
            args.renderer=root/'renderer';args.renderer.touch()
            job=next(j for j in self.catalog['jobs'] if j['id']=='scenario-choice-journey')
            cmd,_,_=acceptance.command(job,args,root/'out')
            self.assertEqual(cmd[cmd.index('--cases')+1],str(args.choice_cases.resolve()))
            self.assertEqual(cmd[cmd.index('--count')+1],'2')
            self.assertEqual(cmd[cmd.index('--compare-images')+1],str(args.renderer.resolve()))
            del args.choice_cases
            with self.assertRaisesRegex(ValueError,'missing --choice-cases'):
                acceptance.command(job,args,root/'out')

    def test_missing_completion_is_failure(self):
        class Args:
            timeout = 1
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            job = {'id':'missing', 'driver':'scenario', 'evidence':'test'}
            with patch.object(acceptance, 'command', return_value=([sys.executable, '-c', ''], None, root/'missing.json')):
                result = acceptance.execute(job, Args(), root)
            self.assertEqual(result['outcome'], 'failed')

    def merge_input(self, root, jobs, name='report'):
        results = [{'id':job['id'], 'driver':job['driver'], 'outcome':'passed',
                    'returncode':0, 'command':['remote-runner', job['id']],
                    'evidence':'/retained-host/'+job['id']+'/completion.json',
                    'log':'/retained-host/'+job['id']+'.log', 'completion_sha256':'a'*64}
                   for job in jobs]
        report = acceptance.build_report([], results, len(jobs))
        report.update(execution_identity={**acceptance.contract_identity(), 'platform':'darwin',
                      'binary_sha256':'b'*64, 'renderer_sha256':'c'*64},
                      selected_job_ids=[job['id'] for job in jobs])
        path = root/(name+'.json')
        path.write_text(json.dumps(report))
        return path, report

    def test_full_merge_retains_exact_jobs_remote_evidence_and_input_hashes(self):
        jobs, paths = acceptance.select(self.catalog, [], [], True)
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            first, a = self.merge_input(root, jobs[:2], 'first')
            second, b = self.merge_input(root, jobs[2:], 'second')
            merged = acceptance.merge_reports([second, first], self.catalog, jobs, paths)
            self.assertTrue(merged['jobs_passed'])
            self.assertEqual(merged['jobs'], a['jobs']+b['jobs'])
            self.assertEqual(merged['selected_job_ids'], [j['id'] for j in jobs])
            self.assertEqual(merged['paths'], acceptance.inventory(paths, merged['jobs']))
            self.assertEqual(merged['merged_from'][0]['sha256'], acceptance.digest(second))
            self.assertEqual(merged['execution_identity'], a['execution_identity'])

    def test_merge_rejects_incomplete_failed_duplicate_and_unpinned_reports(self):
        jobs = self.catalog['jobs'][:2]
        mutations = [
            lambda d:d.update(jobs_passed=False),
            lambda d:d.update(jobs=[]),
            lambda d:d.update(selected_job_ids=[]),
            lambda d:d.update(selected_job_ids=d['selected_job_ids']*2),
            lambda d:d.update(jobs=d['jobs']*2),
            lambda d:d.pop('execution_identity'),
            lambda d:d['execution_identity'].pop('renderer_sha256'),
            lambda d:d['execution_identity'].update(profiling_contract_sha256='d'*64),
            lambda d:d['jobs'][0].update(outcome='failed'),
            lambda d:d['jobs'][0].update(outcome='observed'),
            lambda d:d['jobs'][0].update(returncode=1),
            lambda d:d['jobs'][0].update(returncode=False),
            lambda d:d['jobs'][0].pop('completion_sha256'),
            lambda d:d['jobs'][0].update(completion_sha256='bad'),
            lambda d:d['jobs'][0].update(command=[]),
            lambda d:d['jobs'][0].update(evidence=''),
            lambda d:d['jobs'][0].update(driver='unknown'),
            lambda d:d['jobs'][0].update(id='unknown'),
        ]
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            path, original = self.merge_input(root, jobs)
            for mutate in mutations:
                with self.subTest(mutate=mutate):
                    report = copy.deepcopy(original); mutate(report)
                    path.write_text(json.dumps(report))
                    with self.assertRaises(ValueError):
                        acceptance.merge_reports([path], self.catalog, jobs, [])
            path.write_text(json.dumps(original))
            for inputs, selected in [([path, path], jobs), ([], jobs), ([path], self.catalog['jobs'][:3]),
                                     ([path], jobs[:1])]:
                with self.assertRaises(ValueError):
                    acceptance.merge_reports(inputs, self.catalog, selected, [])

    def test_merge_rejects_candidate_renderer_and_platform_mismatch(self):
        jobs = self.catalog['jobs'][:2]
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            first, _ = self.merge_input(root, jobs[:1], 'first')
            second, original = self.merge_input(root, jobs[1:], 'second')
            for key, value in [('platform','win32'), ('binary_sha256','d'*64),
                               ('renderer_sha256','d'*64)]:
                report=copy.deepcopy(original); report['execution_identity'][key]=value
                second.write_text(json.dumps(report))
                with self.assertRaisesRegex(ValueError, 'identities differ'):
                    acceptance.merge_reports([first,second], self.catalog, jobs, [])

    def test_merge_validation_precedes_output_creation(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp); output=root/'output'
            path, report=self.merge_input(root, self.catalog['jobs'][:1])
            report['jobs_passed']=False;path.write_text(json.dumps(report))
            with patch('sys.argv',['acceptance','--full','--merge',str(path),'--directory',str(output)]):
                with self.assertRaises(SystemExit):acceptance.main()
            self.assertFalse(output.exists())

    def test_execution_records_selected_ids_identity_and_completion_hash(self):
        with tempfile.TemporaryDirectory() as tmp:
            root=Path(tmp); binary=root/'app';binary.write_bytes(b'app');output=root/'run'
            job=self.catalog['jobs'][0]
            def run(*_):
                return {'id':job['id'],'driver':job['driver'],'outcome':'passed'}
            with patch('sys.argv',['acceptance','--job',job['id'],'--binary',str(binary),'--directory',str(output)]), \
                    patch.object(acceptance,'execute',side_effect=run):
                acceptance.main()
            report=json.loads((output/'acceptance.json').read_text())
            self.assertEqual(report['selected_job_ids'],[job['id']])
            self.assertEqual(report['execution_identity']['binary_sha256'],acceptance.digest(binary))
            evidence=root/'completion.json';evidence.write_text('{"passed":true}')
            args=type('Args',(),{'timeout':1})()
            with patch.object(acceptance,'command',return_value=([sys.executable,'-c','pass'],None,evidence)):
                result=acceptance.execute({'id':'test','driver':'scenario','evidence':'test'},args,root)
            self.assertEqual(result['completion_sha256'],acceptance.digest(evidence))
            self.assertEqual(result['outcome'],'passed')

    def test_frozen_contract_pins_driver_changes_but_not_tests_or_baselines(self):
        with tempfile.TemporaryDirectory() as tmp:
            root=Path(tmp)
            for name in ('acceptance_cases.json','test_inputs.json','external_raw_samples.json'):
                (root/name).write_text('{}')
            driver=root/'scenarios.py';driver.write_text('before')
            with patch.object(acceptance,'HERE',root), patch.object(acceptance,'CATALOG',root/'acceptance_cases.json'):
                original=acceptance.contract_identity()
                (root/'test_example.py').write_text('test only')
                baseline=root/'baselines';baseline.mkdir();(baseline/'observations.json').write_text('{}')
                self.assertEqual(acceptance.contract_identity(),original)
                driver.write_text('after')
                self.assertNotEqual(acceptance.contract_identity()['profiling_contract_sha256'],
                                    original['profiling_contract_sha256'])


if __name__ == '__main__':
    unittest.main()
