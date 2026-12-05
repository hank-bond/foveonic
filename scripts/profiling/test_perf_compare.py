"""Check workflow selection, trial commands and order, the before-set cache and verdicts of build comparisons."""

import json
from pathlib import Path
import tempfile
import unittest
from unittest import mock

import acceptance
import perf_compare
from perf_compare import (CACHE_HOURS, MEMORY_GUARD_MB, BeforeCache, compare_builds, peak_footprint, pooled,
                          scenario_command, select, summary, trial_order)
from test_compare import report


class SelectionTests(unittest.TestCase):
    catalog = acceptance.load_catalog()

    def test_the_default_full_and_named_selections(self):
        self.assertEqual([job['id'] for job in select(self.catalog, [], False)], self.catalog['compare_default'])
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
            command = scenario_command(job, Path('app'), Path('cases.json'), Path('out'), memory=False)
            self.assertEqual([command[command.index(option) + 1] for option in ('--mode', '--trials')], ['off', '1'])
            self.assertIn('--background', command)
            self.assertEqual(command[command.index('--disk-cache-bytes') + 1], str(job.get('disk_cache_bytes', 0)))
            commands.add(tuple(command))
        self.assertEqual(len(commands), len(full := select(self.catalog, [], True)))
        for quality in ('quality', 'speed'):
            job = next(job for job in full if job['id'] == f'latency-warm-edit-{quality}-1')
            command = scenario_command(job, Path('app'), Path('cases.json'), Path('out'), memory=True)
            self.assertEqual(command[command.index('--quality') + 1], quality)
            self.assertEqual(command[command.index('--max-memory-mb') + 1], str(MEMORY_GUARD_MB))

    def test_trials_alternate_so_each_build_goes_first_equally_often(self):
        orders = [trial_order(index) for index in range(6)]
        self.assertEqual(orders[:2], [('before', 'after'), ('after', 'before')])
        self.assertEqual(sum(order[0] == 'before' for order in orders), 3)


class CompareBuildsTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.folder = Path(temporary.name)
        self.before, self.after, self.cases = (self.folder / name for name in ('before-app', 'after-app', 'cases.json'))
        for path, text in ((self.before, 'one build'), (self.after, 'another build'), (self.cases, '[]')):
            path.write_text(text)
        self.jobs = select(acceptance.load_catalog(), ['latency-initial-1', 'latency-cached-switch-8'], False)
        self.calls, self.now = [], 1_000_000.0
        # Trial times by build: the after build is slower by `self.slowdown` ms.
        self.slowdown = 0

    def fake_trial(self, job, binary, cases, directory, memory):
        side = 'before' if binary == self.before else 'after'
        self.assertEqual(directory.parent.parent.name, 'memory' if memory else 'timing')
        self.calls.append((job['id'], side, directory.name))
        jitter = [0, 2, -2, 1, -1, 0][int(directory.name[-2:]) % 6]
        value = 200 + jitter + (self.slowdown if side == 'after' else 0)
        return report([value]), (1000. + jitter if memory else None)

    def compare(self, cache=None, directory='run', memory=False):
        with mock.patch.object(perf_compare, 'run_trial', self.fake_trial), \
                mock.patch.object(perf_compare.sys, 'platform', 'darwin'):
            return compare_builds(self.jobs, self.before, self.after, self.cases, self.folder / directory, 6,
                                  cache, memory=memory, log=lambda line: None)

    def test_both_builds_alternate_on_each_workflow_in_turn(self):
        result = self.compare()
        first = 'latency-initial-1'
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

    def test_memory_peaks_come_from_trials_of_their_own_with_their_own_verdict(self):
        self.assertIsNone(self.compare()['workflows'][0]['memory'])
        self.calls.clear()
        result = self.compare(directory='memory', memory=True)
        self.assertEqual(len(self.calls), 2 * 2 * 2 * 6)
        memory = result['workflows'][0]['memory']
        self.assertEqual((memory['before'], memory['verdict']), (1000., 'within noise'))
        self.assertIn('peak footprint', summary(result))

    def test_a_cached_before_set_is_reused_until_it_expires_or_a_fresh_one_is_asked_for(self):
        cache = BeforeCache(self.folder / 'cache', False, now=lambda: self.now)
        self.compare(cache)
        self.assertEqual(len(list((self.folder / 'cache').glob('*.json'))), 2)
        self.calls.clear()
        result = self.compare(cache, 'second')
        self.assertEqual({side for _, side, _ in self.calls}, {'after'})
        self.assertTrue(all(row['before_cached'] for row in result['workflows']))
        self.calls.clear()
        self.compare(BeforeCache(self.folder / 'cache', True, now=lambda: self.now), 'fresh')
        self.assertEqual(sum(side == 'before' for _, side, _ in self.calls), 12)
        self.calls.clear()
        self.now += CACHE_HOURS * 3600
        self.compare(cache, 'expired')
        self.assertEqual(sum(side == 'before' for _, side, _ in self.calls), 12)

    def test_another_before_build_or_trial_count_misses_the_cache(self):
        cache = BeforeCache(self.folder / 'cache', False, now=lambda: self.now)
        job, sha, cases = self.jobs[0], 'a' * 64, 'c' * 64
        path = cache.path(job, sha, cases, 6, False)
        self.assertNotEqual(path, cache.path(job, 'b' * 64, cases, 6, False))
        self.assertNotEqual(path, cache.path(job, sha, cases, 8, False))
        self.assertNotEqual(path, cache.path(job, sha, cases, 6, True))
        self.assertNotEqual(path, cache.path(self.jobs[1], sha, cases, 6, False))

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

    def test_a_cached_before_set_of_another_workload_asks_for_a_fresh_one(self):
        cache = BeforeCache(self.folder / 'cache', False, now=lambda: self.now)
        self.compare(cache)
        fake = self.fake_trial

        def elsewhere(*arguments):
            trial, peak = fake(*arguments)
            trial['workload_key'] = {**trial['workload_key'], 'sha256': 'another display'}
            return trial, peak
        self.fake_trial = elsewhere
        with self.assertRaisesRegex(ValueError, 'cached before-set does not match.*--fresh-before'):
            self.compare(cache, 'moved')

    def test_too_few_trials_are_refused(self):
        with self.assertRaisesRegex(ValueError, 'at least'):
            compare_builds(self.jobs, self.before, self.after, self.cases, self.folder / 'x', 2)


class TrialFileTests(unittest.TestCase):
    def test_pooled_trials_read_as_one_report(self):
        combined = pooled([report([1]), report([2]), report([3])])
        self.assertEqual((len(combined['trials']), combined['trials_requested']), (3, 3))
        self.assertTrue(combined['workload_consistent'] and combined['passed'] and combined['timing_valid'])
        other = report([4])
        other['workload_key'] = {**other['workload_key'], 'sha256': 'different'}
        self.assertFalse(pooled([report([1]), other])['workload_consistent'])

    def test_the_peak_footprint_is_the_largest_sample(self):
        with tempfile.TemporaryDirectory() as folder:
            samples = Path(folder) / 'trial-00' / 'physical-memory.jsonl'
            samples.parent.mkdir()
            samples.write_text(''.join(json.dumps({'physical_footprint_bytes': value}) + '\n'
                                       for value in (1 << 20, 3 << 20, 2 << 20)))
            self.assertEqual(peak_footprint(Path(folder)), 3.)


if __name__ == '__main__':
    unittest.main()
