"""Check workflow selection, trial commands and order, the before-set cache and verdicts of build comparisons."""

import contextlib
from copy import deepcopy
import io
import json
import sys
from pathlib import Path
import tempfile
import unittest
from unittest import mock

import acceptance
import perf_compare
import scenarios
from perf_compare import (CACHE_HOURS, DRIFT_TRIALS, MINIMUM_TRIALS, BeforeCache, compare_builds, exact_peak, pooled,
                          scenario_command, select, summary, trial_order, version_one_recipe)
from interaction_latency import value_hash
from test_compare import report, workload


class ThresholdTests(unittest.TestCase):
    def test_comparisons_use_the_previous_camera_scales(self):
        for family, ev, amount in [('Merrill', 1., None), ('Quattro', None, .75), ('Tiger', None, .75)]:
            old = version_one_recipe({'highlight_threshold': .75}, family)
            self.assertNotIn('highlight_threshold', old)
            self.assertEqual((old['highlight_threshold_ev'], old['highlight_amount']), (ev, amount))


class SelectionTests(unittest.TestCase):
    catalog = acceptance.load_catalog()

    def test_the_default_full_and_named_selections(self):
        self.assertEqual([job['id'] for job in select(self.catalog, [], False)], self.catalog['build_comparison']['default'])
        full = select(self.catalog, [], True)
        self.assertEqual({job['id'] for job in full},
                         {job['id'] for job in self.catalog['jobs'] if job['driver'] == 'latency'})
        self.assertEqual([job['id'] for job in select(self.catalog, ['latency-slider-drag-2'], False)],
                         ['latency-slider-drag-2'])
        for names, full in ((['scenario-initial'], False), (['latency-initial-1'] * 2, False),
                            (['latency-initial-1'], True)):
            with self.subTest(names=names, full=full), self.assertRaises(ValueError):
                select(self.catalog, names, full)
        # Renamed workflows stay gone rather than matching something else.
        for old in ('latency-warm-edit', 'latency-warm-edit-full-1', 'latency-warm-edit-fast-1'):
            with self.subTest(old=old), self.assertRaises(ValueError):
                select(self.catalog, [old], False)

    def test_each_workflow_runs_one_distinct_natural_off_trial(self):
        commands = set()
        for job in select(self.catalog, [], True):
            command = scenario_command(job, Path('app'), Path('cases.json'), Path('out'))
            self.assertEqual([command[command.index(option) + 1] for option in ('--mode', '--trials')], ['off', '1'])
            self.assertIn('--background', command)
            self.assertEqual(command[command.index('--disk-cache-bytes') + 1], str(job.get('disk_cache_bytes', 0)))
            commands.add(tuple(command))
        self.assertEqual(len(commands), len(full := select(self.catalog, [], True)))
        for quality in ('quality', 'speed'):
            job = next(job for job in full if job['id'] == f'latency-warm-edit-{quality}-1')
            command = scenario_command(job, Path('app'), Path('cases.json'), Path('out'))
            self.assertEqual(command[command.index('--quality') + 1], quality)
            self.assertNotIn('--max-memory-mb', command)

    def test_both_sidecars_and_the_observed_edits_drive_the_comparison(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            source = root / 'photo.x3f'
            source.write_bytes(b'example photo')
            declaration = {'exposure': -0.15, 'exposure_auto': False,
                           'detail': {'sharpening': {'camera_amount': 3.25}}}
            cases = root / 'cases.json'
            cases.write_text(json.dumps([{'source':str(source), 'family':'quattro', 'settings':declaration}]))
            command = scenario_command({'scenario':'initial'}, Path(sys.executable), cases, root/'trial')
            args = scenarios.argument_parser().parse_args(command[2:])
            prepared = scenarios.prepare_trial(args, scenarios.validated_inputs(args), args.directory, 'tree')
            staged = Path(prepared['inputs'][0]['staged_source'])
            folder = staged.parent / 'foveonic'
            current = json.loads((folder/'v3'/(staged.name+'.json')).read_text())
            prior = json.loads((folder/(staged.name+'.foveonic.json')).read_text())
            self.assertEqual(current, {'format':'foveonic-editing', 'version':3, 'recipe':declaration})
            self.assertEqual(prior['version'], 1)
            self.assertEqual(prior['settings']['exposure'], -0.15)
            self.assertIs(prior['settings']['exposure_auto'], False)
            self.assertEqual(prior['settings']['sharpen_amount'], 1.25)
            self.assertEqual(prior['settings']['reconstruction'], {})

            # Simulate the two initial frames. Keep the native result in its own spelling.
            def observed(settings):
                _, native = workload()
                photo = native['steps'][0]['photos'][0]
                photo.update(source=str(staged), family='Quattro', settings=settings, display_density=.1)
                native.update(passed=True, memory_cache_bytes=args.memory_cache_bytes,
                              disk_cache={'enabled':False, 'max_bytes':0})
                (prepared['evidence']/'scenario-result.json').write_text(json.dumps(native))
                trial = scenarios.collect_trial(args, prepared, {}, True)
                self.assertEqual(trial['steps'][0]['photos'][0]['settings'], settings)
                return trial['workload_key']

            old = prior['settings']
            old['reconstruction'].update(chroma=3, detail_enabled=True)
            old['monochrome']['detail_enabled'] = True
            new = current['recipe']
            new['noise'] = {'chroma':3}
            new['detail']['restoration'] = {'enabled':True}
            key = observed(new)
            self.assertTrue(key['descriptor']['first_current_complete'])
            self.assertEqual(key, observed(old))
            with self.assertRaisesRegex(ValueError, 'declared'):
                observed(dict(old, repair=None))
            self.assertNotEqual(key, observed(dict(new, noise={'chroma':1})))
            self.assertNotEqual(key, observed(dict(old, monochrome={'detail_enabled':False})))
            with self.assertRaisesRegex(ValueError, 'declared'):
                observed(dict(old, sharpen_amount=None))
            for settings in (old, new):
                with self.assertRaisesRegex(ValueError, 'declared'):
                    observed(dict(settings, exposure=0.))

    def test_quattro_fractional_amount_survives_the_app_float_precision(self):
        recipe = {'detail': {'sharpening': {'camera_amount': 3.1}}}
        self.assertEqual(perf_compare.version_one_recipe(recipe, 'quattro')['sharpen_amount'],
                         1.0999999046325684)

    def test_trials_alternate_so_each_build_goes_first_equally_often(self):
        orders = [trial_order(index) for index in range(6)]
        self.assertEqual(orders[:2], [('before', 'after'), ('after', 'before')])
        self.assertEqual(sum(order[0] == 'before' for order in orders), 3)


def elsewhere(trial):
    """The trial as if measured on another display: another, matching workload key."""
    descriptor = deepcopy(trial['workload_key']['descriptor'])
    descriptor['geometry']['display_scale'] = 3
    key = {**trial['workload_key'], 'descriptor': descriptor, 'sha256': value_hash(descriptor)}
    return {**trial, 'workload_key': key, 'trials': [{**row, 'workload_key': key} for row in trial['trials']]}


class CompareBuildsTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.folder = Path(temporary.name)
        self.before, self.after, self.cases = (self.folder / name for name in ('before-app', 'after-app', 'cases.json'))
        for path, text in ((self.before, 'one build'), (self.after, 'another build'), (self.cases, '[]')):
            path.write_text(text)
        self.jobs = select(acceptance.load_catalog(), ['latency-initial-1', 'latency-cached-switch-8'], False)
        self.calls, self.warm_ups, self.now = [], [], 1_000_000.0
        # Trial times: the after build is slower by `slowdown` ms and the before build by `drift`; the
        # trials spread by `jitter`.
        self.slowdown = self.drift = 0
        self.jitter = [0, 2, -2, 1, -1, 0]
        # Builds whose trials report another workload.
        self.moved = set()

    def fake_trial(self, job, binary, cases, directory, memory):
        side = 'before' if binary == self.before else 'after'
        self.assertEqual(directory.parent.parent.name, 'memory' if memory else 'timing')
        self.calls.append((job['id'], side, directory.name))
        jitter = self.jitter[int(directory.name[-2:]) % 6]
        value = 200 + jitter + (self.slowdown if side == 'after' else self.drift)
        trial = report([value])
        return (elsewhere(trial) if side in self.moved else trial), ((1000. + jitter, 'test peak') if memory else None)

    def fake_warm_up(self, job, binary, cases, directory):
        self.warm_ups.append((job['id'], 'before' if binary == self.before else 'after'))

    def compare(self, cache=None, directory='run', memory=False):
        with mock.patch.object(perf_compare, 'run_trial', self.fake_trial), \
                mock.patch.object(perf_compare, 'warm_up', self.fake_warm_up), \
                mock.patch.object(perf_compare.sys, 'platform', 'darwin'):
            return compare_builds(self.jobs, self.before, self.after, self.cases, self.folder / directory, 6,
                                  cache, memory=memory, log=lambda line: None)

    def before_calls(self):
        return sum(side == 'before' for _, side, _ in self.calls)

    def test_both_builds_alternate_on_each_workflow_in_turn_after_one_discarded_launch_each(self):
        result = self.compare()
        first = 'latency-initial-1'
        self.assertEqual(self.warm_ups, [(job['id'], side) for job in self.jobs for side in ('before', 'after')])
        self.assertEqual(self.calls[:4], [(first, 'before', 'trial-00'), (first, 'after', 'trial-00'),
                                          (first, 'after', 'trial-01'), (first, 'before', 'trial-01')])
        self.assertEqual({workflow for workflow, _, _ in self.calls[12:]}, {'latency-cached-switch-8'})
        self.assertEqual(len(self.calls), 2 * 2 * 6)
        written = json.loads((self.folder / 'run' / 'comparison.json').read_text())
        self.assertEqual(written['verdict'], result['verdict'])
        self.assertEqual((result['verdict'], [row['verdict'] for row in result['workflows']]),
                         ('within noise', ['within noise'] * 2))
        self.assertIn('overall: within noise', summary(result))

    def test_a_slower_build_is_a_regression_and_a_faster_one_an_improvement(self):
        self.slowdown = 50
        result = self.compare()
        self.assertEqual(result['verdict'], 'regression')
        row = result['workflows'][0]['actions'][0]
        self.assertEqual((row['trial_median']['delta_ms'], row['verdict']), (50, 'regression'))
        self.slowdown = -50
        self.assertEqual(self.compare(directory='again')['verdict'], 'improvement')

    def test_trials_that_overlap_are_within_noise_even_past_the_floors(self):
        self.jitter, self.slowdown = [0, 60, -60, 30, -30, 0], 30
        row = self.compare()['workflows'][0]['actions'][0]
        self.assertGreater(row['trial_median']['delta_ms'], row['trial_median']['floor_ms'])
        self.assertEqual(row['verdict'], 'within noise')

    def test_memory_peaks_come_from_trials_of_their_own_with_their_own_verdict(self):
        self.assertIsNone(self.compare()['workflows'][0]['memory'])
        self.calls.clear()
        result = self.compare(directory='memory', memory=True)
        self.assertEqual(len(self.calls), 2 * 2 * 2 * 6)
        memory = result['workflows'][0]['memory']
        self.assertEqual((memory['before'], memory['verdict'], memory['measures']), (1000., 'within noise', 'test peak'))
        self.assertIn('peak memory', summary(result))

    def test_memory_must_measure_the_same_workload_as_timing(self):
        trial = self.fake_trial

        def moved_memory(job, binary, cases, directory, memory):
            result, peak = trial(job, binary, cases, directory, memory)
            return (elsewhere(result) if memory else result), peak

        self.fake_trial = moved_memory
        with self.assertRaisesRegex(ValueError, 'different workload keys'):
            self.compare(memory=True)

    def test_a_cached_before_set_is_checked_by_a_few_new_trials_until_it_expires(self):
        cache = BeforeCache(self.folder / 'cache', False, now=lambda: self.now)
        self.compare(cache)
        self.assertEqual(len(list((self.folder / 'cache').glob('*.json'))), 2)
        self.calls.clear()
        result = self.compare(cache, 'second')
        # Each workflow measures the before build DRIFT_TRIALS times, in the first rounds, alternating.
        self.assertEqual(self.before_calls(), 2 * DRIFT_TRIALS)
        self.assertEqual([side for workflow, side, _ in self.calls if workflow == 'latency-initial-1'][:4],
                         ['before', 'after', 'after', 'before'])
        self.assertTrue(all(row['before_cached'] for row in result['workflows']))
        self.calls.clear()
        self.compare(BeforeCache(self.folder / 'cache', True, now=lambda: self.now), 'fresh')
        self.assertEqual(self.before_calls(), 12)
        self.calls.clear()
        self.now += CACHE_HOURS * 3600
        self.compare(cache, 'expired')
        self.assertEqual(self.before_calls(), 12)

    def test_a_before_build_that_drifted_from_its_cached_set_is_measured_again_alternating(self):
        cache = BeforeCache(self.folder / 'cache', False, now=lambda: self.now)
        self.compare(cache)
        self.calls.clear()
        self.drift = 40
        result = self.compare(cache, 'drifted')
        self.assertEqual(self.before_calls(), 2 * (DRIFT_TRIALS + 6))
        self.assertTrue(all(row['before_cached'] is None for row in result['workflows']))
        # The fresh comparison sees the before build slower now, not a regression of the after build.
        self.assertEqual(result['verdict'], 'improvement')

    def test_a_cached_set_of_another_workload_is_a_miss_and_only_a_difference_between_the_builds_fails(self):
        cache = BeforeCache(self.folder / 'cache', False, now=lambda: self.now)
        self.compare(cache)
        self.calls.clear()
        self.moved = {'before', 'after'}
        result = self.compare(cache, 'moved')
        self.assertEqual(self.before_calls(), 2 * (DRIFT_TRIALS + 6))
        self.assertEqual(result['verdict'], 'within noise')
        self.moved = {'after'}
        with self.assertRaisesRegex(ValueError, 'different workload keys'):
            self.compare(directory='apart')

    def test_another_before_build_or_trial_count_misses_the_cache(self):
        cache = BeforeCache(self.folder / 'cache', False, now=lambda: self.now)
        job, sha, cases = self.jobs[0], 'a' * 64, 'c' * 64
        path = cache.path(job, sha, cases, 6, False)
        self.assertNotEqual(path, cache.path(job, 'b' * 64, cases, 6, False))
        self.assertNotEqual(path, cache.path(job, sha, cases, 8, False))
        self.assertNotEqual(path, cache.path(job, sha, cases, 6, True))
        self.assertNotEqual(path, cache.path(self.jobs[1], sha, cases, 6, False))

    def test_a_set_whose_writing_was_interrupted_leaves_the_last_one_readable(self):
        cache = BeforeCache(self.folder / 'cache', False, now=lambda: self.now)
        path = cache.path(self.jobs[0], 'a' * 64, 'c' * 64, 6, False)
        cache.store(path, {'first': True}, [])
        with mock.patch.object(Path, 'replace', side_effect=OSError('stopped')), self.assertRaises(OSError):
            cache.store(path, {'second': True}, [])
        self.assertEqual(cache.load(path)['report'], {'first': True})

    def test_a_failure_keeps_the_finished_workflows(self):
        fake = self.fake_trial

        def failing(job, *arguments):
            if job['id'] == 'latency-cached-switch-8':
                raise RuntimeError('the scenario failed')
            return fake(job, *arguments)
        self.fake_trial = failing
        with self.assertRaisesRegex(RuntimeError, 'failed'):
            self.compare()
        written = json.loads((self.folder / 'run' / 'comparison.json').read_text())
        self.assertEqual([row['workflow'] for row in written['workflows']], ['latency-initial-1'])

    def test_too_few_or_an_odd_number_of_trials_are_refused(self):
        for count in (MINIMUM_TRIALS - 2, MINIMUM_TRIALS + 1):
            with self.subTest(count=count), self.assertRaisesRegex(ValueError, 'trials'):
                compare_builds(self.jobs, self.before, self.after, self.cases, self.folder / 'x', count)

    def test_the_command_exits_with_status_1_on_a_regression(self):
        for verdict, status in (('regression', 1), ('within noise', 0), ('improvement', 0)):
            result = {'verdict': verdict, 'workflows': []}
            argv = ['perf_compare.py', '--before', str(self.before), '--after', str(self.after), '--cases',
                    str(self.cases), '--directory', str(self.folder / verdict)]
            with self.subTest(verdict=verdict), mock.patch.object(sys, 'argv', argv), \
                    mock.patch.object(perf_compare, 'compare_builds', return_value=result), \
                    contextlib.redirect_stdout(io.StringIO()):
                self.assertEqual(perf_compare.main(), status)


class TrialFileTests(unittest.TestCase):
    def test_pooled_trials_read_as_one_report(self):
        combined = pooled([report([1]), report([2]), report([3])])
        self.assertEqual((len(combined['trials']), combined['trials_requested']), (3, 3))
        self.assertTrue(combined['workload_consistent'] and combined['passed'] and combined['timing_valid'])
        other = report([4])
        other['workload_key'] = {**other['workload_key'], 'sha256': 'different'}
        self.assertFalse(pooled([report([1]), other])['workload_consistent'])

    def test_the_peak_is_the_trials_exact_peak_with_its_metric(self):
        report = {'trials': [{'process_peak': {'metric': 'host peak', 'bytes': 3 << 20}}]}
        self.assertEqual(exact_peak(report), (3., 'host peak'))


if __name__ == '__main__':
    unittest.main()
