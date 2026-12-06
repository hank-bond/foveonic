"""Check that a run names what it left on a host and how to clean it up."""

import contextlib
import io
import json
from pathlib import Path
import shutil
import tempfile
import unittest

import coordinate
from coordinate import combine_coverage, report_left_behind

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


if __name__ == '__main__':
    unittest.main()


class RunIdTests(unittest.TestCase):
    def test_coordinators_started_in_the_same_second_on_one_commit_get_different_run_ids(self):
        # Each run holds its commit under refs/coordinator/<run id> and deletes that ref when it
        # ends, so a shared id let one run delete the ref another was still bundling from.
        now = coordinate.datetime.datetime(2026, 12, 5, 17, 45, 48)
        revision = 'f7698ddd' + '0' * 32
        self.assertNotEqual(coordinate.new_run_id(revision, now, pid=89994),
                            coordinate.new_run_id(revision, now, pid=89996))
