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
            shard = lambda index, outcome: {'shard_of': 'slider-matrix', 'outcome': outcome, 'evidence': [reports[index]]}
            result = {'hosts': {'a': {'jobs': [shard(0, 'passed'), shard(1, 'passed')]},
                                'b': {'jobs': [shard(2, 'passed'), shard(3, 'passed')]}},
                      'jobs': [{'host': None, 'job': 'slider-matrix', 'outcome': 'passed'}]}
            combine_coverage(WorkingTree(), 'HEAD', result)
        job = result['jobs'][0]
        self.assertNotIn('coverage_error', job)
        self.assertTrue(job['coverage_complete'])
        self.assertEqual(job['coverage']['tested_controls'], 8)


if __name__ == '__main__':
    unittest.main()
