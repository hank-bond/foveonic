"""Check that a run names what it left on a host and how to clean it up, and where a comparison runs."""

import contextlib
import io
import json
from pathlib import Path
import shutil
import tempfile
import unittest

import coordinate
from coordinate import combine_coverage, comparison_host, comparison_outcome, report_left_behind
from coordinator.jobs import compare_job
from coordinator.test_jobs import DESKTOP, host, registry

SCRIPTS = Path(__file__).resolve().parent


class LeftBehindTests(unittest.TestCase):
    def test_each_left_behind_host_gets_its_cleanup_command_on_stderr_and_in_the_result(self):
        result = {'left_behind': {'linux': {'lock': 'work/host.lock', 'teardown': [['sh', 'display.sh', 'teardown']],
                                            'sessions': ['coord-run-a']}}}
        errors = io.StringIO()
        with contextlib.redirect_stderr(errors):
            report_left_behind(result, 'my hosts.json')
        script, registry = Path(coordinate.__file__).resolve(), Path('my hosts.json').resolve()
        command = f"python3 {script} cleanup --hosts '{registry}' --host linux"
        self.assertEqual(result['left_behind']['linux']['cleanup'], command)
        text = errors.getvalue()
        for part in ('work/host.lock may be held', 'sh display.sh teardown', 'coord-run-a', command):
            self.assertIn(part, text)



class WorkingTree:
    """Stands in for the repository, giving the working tree's files as the tested revision's."""

    def extract(self, revision, path, directory):
        shutil.copytree(SCRIPTS.parent / path, Path(directory) / path)


def stripe_report(folder, name, coverage):
    path = Path(folder) / name / 'acceptance.json'
    path.parent.mkdir(parents=True)
    path.write_text(json.dumps({'jobs': [{'id': 'slider-matrix', 'driver': 'behavioral', 'coverage': coverage}]}))
    return str(path)


class CoverageTests(unittest.TestCase):
    def test_a_split_slider_job_gets_the_coverage_of_its_stripes_together(self):
        def facts(fixture, family):
            # Each stripe tested every control it saw, in both processing modes, for its one fixture.
            return {'facts': {'fixtures': fixtures, 'tested': [[fixture, 'dark', mode, '/exposure'] for mode in modes],
                              'observed': [{'key': [fixture, 'dark', mode, '/exposure'],
                                            'controls': [{'label': 'Exposure', 'enabled': True, 'visible': True}]}
                                           for mode in modes],
                              'passed': [[fixture, family, mode] for mode in modes]}}
        modes = ('quality', 'speed')
        names = (('m', 'merrill'), ('c', 'classic'), ('q', 'quattro'), ('t', 'tiger'))
        fixtures = [{'name': name, 'family': family} for name, family in names]
        with tempfile.TemporaryDirectory() as folder:
            reports = [stripe_report(folder, name, facts(name, family)) for name, family in names]
            result = sharded_result(reports, len(reports))
            combine_coverage(WorkingTree(), 'HEAD', result)
        job = result['jobs'][0]
        self.assertNotIn('coverage_error', job)
        self.assertTrue(job['coverage_complete'])
        self.assertEqual(job['coverage']['tested_controls'], 8)

    def test_a_shard_without_its_report_leaves_the_coverage_uncombined(self):
        with tempfile.TemporaryDirectory() as folder:
            reports = [stripe_report(folder, name, {}) for name in ('a', 'b')]
            result = sharded_result(reports, 3)
            combine_coverage(WorkingTree(), 'HEAD', result)
        job = result['jobs'][0]
        self.assertEqual(job['coverage_error'], 'not exactly one report from shards slider-matrix.3')
        self.assertNotIn('coverage', job)


def sharded_result(reports, shards):
    """A passed slider job of `shards` shards, the first of which brought back `reports`, one each."""
    ran = [{'id': f'slider-matrix.{index + 1}', 'shard_of': 'slider-matrix', 'outcome': 'passed', 'evidence': [report]}
           for index, report in enumerate(reports)]
    return {'hosts': {'a': {'jobs': ran[::2]}, 'b': {'jobs': ran[1::2]}},
            'jobs': [{'host': None, 'job': 'slider-matrix', 'outcome': 'passed',
                      'shards': [{'id': f'slider-matrix.{index + 1}'} for index in range(shards)]}]}


class ComparisonOutcomeTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.folder = Path(temporary.name)

    def host(self, outcome, verdict=None, finished=(), reason=None, summary=True):
        evidence = []
        if verdict is not None:
            path = self.folder / 'comparison.json'
            path.write_text(json.dumps({'verdict': verdict, 'workflows': [{'workflow': name, 'verdict': verdict}
                                                                            for name in finished]}))
            evidence.append(str(path))
        if summary:
            (self.folder / 'summary.txt').write_text('the summary\n')
            evidence.append(str(self.folder / 'summary.txt'))
        return {'reason': 'host reason', 'jobs': [{'id': 'compare', 'outcome': outcome, 'reason': reason,
                                                  'evidence': evidence}]}

    def test_a_passed_comparison_prints_its_summary_and_says_whether_it_regressed(self):
        self.assertEqual(comparison_outcome(self.host('passed', 'within noise')), ('the summary', False))
        self.assertEqual(comparison_outcome(self.host('passed', 'regression')), ('the summary', True))

    def test_a_failed_comparison_prints_the_workflows_it_finished_and_why_it_failed(self):
        text, regressed = comparison_outcome(self.host('failed', 'regression', ['a'], 'step compare failed', False))
        self.assertEqual((text, regressed), ('a: regression\nFAILED: step compare failed', True))
        self.assertEqual(comparison_outcome(self.host('failed', reason='no evidence', summary=False)),
                         ('FAILED: no evidence', False))

    def test_a_host_that_never_ran_the_comparison_gives_its_own_reason(self):
        self.assertEqual(comparison_outcome({'reason': 'the host lock is held', 'jobs': []}),
                         ('FAILED: the host lock is held', False))


class ComparisonHostTests(unittest.TestCase):
    hosts = registry(host('win', 'windows', **DESKTOP, trusted_timing=True), host('mac', 'macos', **DESKTOP),
                     host('linux', 'linux', **DESKTOP, trusted_timing=True),
                     host('timed-mac', 'macos', **DESKTOP, trusted_timing=True))

    def test_the_first_unix_desktop_trusted_for_timing_is_the_default(self):
        self.assertEqual(comparison_host(self.hosts, compare_job('b', [])).name, 'linux')
        self.assertEqual(comparison_host(self.hosts, compare_job('b', [], memory=True)).name, 'timed-mac')
        with self.assertRaisesRegex(ValueError, 'no registered host can compare builds'):
            comparison_host(registry(host('mac', 'macos', **DESKTOP)), compare_job('b', []))

    def test_a_named_host_that_cannot_compare_says_what_it_lacks(self):
        self.assertEqual(comparison_host(self.hosts, compare_job('b', []), 'timed-mac').name, 'timed-mac')
        for name, missing in (('mac', 'lacks trusted_timing'), ('win', 'linux or macos, not windows')):
            with self.subTest(name=name), self.assertRaisesRegex(ValueError, missing):
                comparison_host(self.hosts, compare_job('b', []), name)
        with self.assertRaisesRegex(ValueError, 'macos, not linux'):
            comparison_host(self.hosts, compare_job('b', [], memory=True), 'linux')


if __name__ == '__main__':
    unittest.main()
