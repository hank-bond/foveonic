"""Check that a run names what it left on a host and how to clean it up, and where a comparison runs."""

import contextlib
import io
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest
from unittest import mock

import coordinate
from coordinate import combine_coverage, comparison_host, comparison_outcome, report_left_behind
from coordinator import layout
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

    def test_a_split_test_group_whose_shards_bring_back_no_reports_has_no_coverage(self):
        # Group shards copy back no evidence, so there is no coverage to combine.
        shards = [{'id': f'gpu.{index}-of-2', 'shard_of': 'gpu', 'outcome': 'passed', 'evidence': []} for index in (1, 2)]
        result = {'hosts': {'a': {'jobs': shards[:1]}, 'b': {'jobs': shards[1:]}},
                  'jobs': [{'host': None, 'job': 'gpu', 'outcome': 'passed',
                            'shards': [{'id': shard['id']} for shard in shards]}]}
        combine_coverage(WorkingTree(), 'HEAD', result)
        self.assertEqual(result['jobs'][0], {'host': None, 'job': 'gpu', 'outcome': 'passed',
                                             'shards': [{'id': 'gpu.1-of-2'}, {'id': 'gpu.2-of-2'}]})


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

    def test_a_finished_comparison_prints_its_summary_whether_or_not_it_found_a_regression(self):
        self.assertEqual(comparison_outcome(self.host('passed', 'within noise')), 'the summary')
        # perf_compare.py exits with status 1 on a regression, which fails the job.
        self.assertEqual(comparison_outcome(self.host('failed', 'regression', reason='step compare failed')),
                         'the summary')

    def test_an_unfinished_comparison_prints_the_workflows_it_finished_and_why_it_failed(self):
        text = comparison_outcome(self.host('failed', 'regression', ['a'], 'step compare failed', False))
        self.assertEqual(text, 'a: regression\nFAILED: step compare failed')
        self.assertEqual(comparison_outcome(self.host('failed', reason='no evidence', summary=False)),
                         'FAILED: no evidence')

    def test_a_host_that_never_ran_the_comparison_gives_its_own_reason(self):
        self.assertEqual(comparison_outcome({'reason': 'the host lock is held', 'jobs': []}),
                         'FAILED: the host lock is held')


# A stand-in for the tested revision's perf_compare.py: it lists the real catalog's workflows, and a
# comparison records its arguments and reports the verdict in FAKE_VERDICT, exiting 1 on a regression.
FAKE_PERF_COMPARE = '''import json, os, subprocess, sys
from pathlib import Path
if '--list' in sys.argv:
    sys.exit(subprocess.run([sys.executable, os.environ['REAL_PERF_COMPARE'], *sys.argv[1:]]).returncode)
directory = Path(sys.argv[sys.argv.index('--directory') + 1])
directory.mkdir(parents=True)
verdict = os.environ['FAKE_VERDICT']
(directory / 'arguments.json').write_text(json.dumps(sys.argv[1:]))
(directory / 'comparison.json').write_text(json.dumps({'verdict': verdict, 'workflows': []}))
(directory / 'summary.txt').write_text(f'overall: {verdict}\\n')
sys.exit(1 if verdict == 'regression' else 0)
'''


class CompareEndToEndTests(unittest.TestCase):
    """The compare command's options, through its job's steps and the host tool, to the tested revision's
    perf_compare.py, on a fake host: a work folder here whose base build is already made."""
    base, revision = 'b' * 40, 'a' * 40

    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.work = Path(temporary.name).resolve() / layout.WORK_FOLDER
        self.checkout = self.work / layout.CHECKOUT
        tools = self.work / layout.TOOLS
        tools.mkdir(parents=True)
        for name in (layout.HOST_TOOL, 'layout.py'):
            shutil.copy(SCRIPTS / 'coordinator' / name, tools / name)
        (self.checkout / 'scripts/profiling').mkdir(parents=True)
        (self.checkout / 'scripts/profiling/perf_compare.py').write_text(FAKE_PERF_COMPARE)
        python = self.checkout / '.local/test-python/bin/python'
        python.parent.mkdir(parents=True)
        python.symlink_to(sys.executable)
        built = self.work / layout.BUILDS / self.base / 'foveonic-gui'
        built.parent.mkdir(parents=True)
        built.write_text('base app')
        self.registry = registry(host('mac', 'macos', **DESKTOP, trusted_timing=True))
        self.environment = {**os.environ, 'REAL_PERF_COMPARE': str(SCRIPTS / 'profiling/perf_compare.py'),
                            'CARGO_TARGET_DIR': '../target'}
        for name in (layout.STATUS_RUN, layout.STATUS_TASK):
            self.environment.pop(name, None)

    def execute(self, args, registry, repository, revision, snapshot, planned, *others):
        """Run the planned job's steps in the fake host's checkout, as the runner would."""
        self.assertEqual((revision, others), (self.revision, (self.base,)))
        (placement,) = planned.placements
        (host_row,) = placement.hosts
        failed = None
        for step in placement.job.steps(host_row):
            code = subprocess.run(step.argv, cwd=self.checkout, env=self.environment, capture_output=True).returncode
            if code:
                failed = f'step {step.name} failed'
                break
        evidence = [str(self.work / layout.RUN / path) for path in placement.job.evidence]
        report = {'id': 'compare', 'outcome': 'failed' if failed else 'passed', 'reason': failed,
                  'evidence': [path for path in evidence if Path(path).is_file()]}
        return {'hosts': {host_row.name: {'reason': None, 'jobs': [report]}}, 'passed': not failed,
                'left_behind': {}}, self.work

    def compare(self, verdict, *options):
        self.environment['FAKE_VERDICT'] = verdict
        args = coordinate.main_parser().parse_args(['compare', '--hosts', 'hosts.json', *options])
        repository = mock.Mock(commit=lambda name: self.base, extract=WorkingTree().extract)
        output = io.StringIO()
        with mock.patch.object(coordinate, 'Repository', return_value=repository), \
                mock.patch.object(coordinate, 'tested_revision', return_value=(self.revision, None)), \
                mock.patch.object(coordinate, 'execute', self.execute), contextlib.redirect_stdout(output):
            status = coordinate.compare(args, self.registry)
        return status, output.getvalue()

    def test_options_reach_the_tested_revisions_comparison_with_the_base_build_and_its_status_decides(self):
        status, output = self.compare('within noise', '--workflow', 'latency-slider-drag-2', '--memory',
                                      '--trials', '8', '--fresh-base')
        self.assertEqual(status, 0)
        self.assertIn('overall: within noise', output)
        arguments = json.loads((self.work / layout.RUN / layout.COMPARISON / 'arguments.json').read_text())
        value = dict(zip(arguments, arguments[1:]))
        self.assertEqual(Path(value['--before']), self.work / layout.BUILDS / self.base / 'foveonic-gui')
        self.assertEqual(Path(value['--cache']), self.work / layout.BEFORE_SETS)
        self.assertEqual(arguments[-4:], ['--workflow=latency-slider-drag-2', '--memory', '--trials=8', '--fresh-before'])
        shutil.rmtree(self.work / layout.RUN)
        status, output = self.compare('regression')
        self.assertEqual(status, 1)
        self.assertIn('overall: regression', output)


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


class ExecTests(unittest.TestCase):
    """The exec command's plan, waiting and exit status, with a stand-in for the run that answers
    each attempt in turn: busy, or running the planned command here."""
    revision = 'a' * 40
    hooked = registry({**host('linux', 'linux'), 'setup': [['sh', 'display.sh', 'setup']],
                       'teardown': [['sh', 'display.sh', 'teardown']]})

    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.folder = Path(temporary.name)
        self.attempts, self.slept, self.now = [], [], 0

    def execute(self, args, registry, repository, revision, snapshot, planned, *others, command=None):
        (placement,) = planned.placements
        (host_row,) = placement.hosts
        self.attempts.append((placement.job, host_row, command))
        answer = self.answers.pop(0)
        if answer == 'busy':
            report = {'status': 'busy', 'reason': 'the host lock is held: {"command": ["cargo", "build"]}', 'jobs': []}
            return {'hosts': {host_row.name: report}, 'left_behind': {}}, self.folder
        (step,) = placement.job.steps(host_row)
        ran = subprocess.run(step.argv, capture_output=True, text=True)
        log = self.folder / f'{len(self.attempts)}.log'
        log.write_text(ran.stdout)
        report = {'status': 'ran', 'reason': None,
                  'jobs': [{'id': placement.job.id, 'steps': [{'returncode': ran.returncode, 'log': str(log)}]}]}
        return {'hosts': {host_row.name: report}, 'left_behind': answer}, self.folder

    def sleep(self, seconds):
        self.slept.append(seconds)
        self.now += seconds

    def exec_(self, *arguments, answers=({},)):
        self.answers = list(answers)
        args = coordinate.main_parser().parse_args(['exec', '--hosts', 'hosts.json', '--host', 'linux', *arguments])
        output, errors = io.StringIO(), io.StringIO()
        with mock.patch.object(coordinate, 'Repository'), \
                mock.patch.object(coordinate, 'tested_revision', return_value=(self.revision, None)), \
                mock.patch.object(coordinate, 'execute', self.execute), contextlib.redirect_stdout(output), \
                contextlib.redirect_stderr(errors):
            status = coordinate.exec_command(args, self.hooked, sleep=self.sleep, clock=lambda: self.now)
        return status, output.getvalue(), errors.getvalue()

    def test_the_command_runs_alone_on_the_host_prints_its_output_and_gives_its_status(self):
        status, output, _ = self.exec_('--', 'sh', '-c', 'echo built; exit 3')
        self.assertEqual((status, output), (3, 'built\n'))
        ((job, host_row, command),) = self.attempts
        (step,) = job.steps(host_row)
        self.assertEqual((job.id, job.stages, step.argv, step.stall_seconds), ('exec', (), ('sh', '-c', 'echo built; exit 3'), None))
        # The lock's owner names the command, so a waiting agent sees what holds the host.
        self.assertEqual(command, ['sh', '-c', 'echo built; exit 3'])

    def test_display_setup_runs_only_for_gui_work_and_teardown_always(self):
        self.exec_('--', 'true')
        self.exec_('--gui', '--', 'true')
        (_, plain, _), (_, gui, _) = self.attempts
        registered = self.hooked.hosts[0]
        self.assertEqual((plain.setup, plain.teardown), ((), registered.teardown))
        self.assertEqual((gui.setup, gui.teardown), (registered.setup, registered.teardown))

    def test_a_stall_limit_in_minutes_reaches_the_step(self):
        self.exec_('--stall-minutes', '2.5', '--', 'true')
        ((job, host_row, _),) = self.attempts
        self.assertEqual(job.steps(host_row)[0].stall_seconds, 150)
        for minutes in ('0', '0.001'):
            with self.subTest(minutes=minutes), self.assertRaisesRegex(ValueError, 'at least a second'):
                self.exec_('--stall-minutes', minutes, '--', 'true')

    def test_a_busy_host_fails_at_once_naming_the_holder(self):
        status, output, errors = self.exec_('--', 'true', answers=['busy'])
        self.assertEqual((status, output, len(self.attempts), self.slept), (1, '', 1, []))
        self.assertIn('"command": ["cargo", "build"]', errors)

    def test_waiting_tries_a_busy_host_again_until_it_is_free_or_the_time_is_up(self):
        status, output, _ = self.exec_('--wait', '5', '--', 'echo', 'done', answers=['busy', 'busy', {}])
        self.assertEqual((status, output), (0, 'done\n'))
        self.assertEqual(self.slept, [coordinate.WAIT_RETRY_SECONDS] * 2)
        self.attempts, self.now = [], 0
        status, _, _ = self.exec_('--wait', '2', '--', 'true', answers=['busy'] * 10)
        # Tried at 0, 1 and 2 minutes.
        self.assertEqual((status, len(self.attempts)), (1, 3))

    def test_a_host_not_put_back_fails_even_when_the_command_passed(self):
        status, _, _ = self.exec_('--', 'true', answers=[{'linux': {'lock': 'work/host.lock'}}])
        self.assertEqual(status, 1)


class RunIdTests(unittest.TestCase):
    def test_coordinators_started_in_the_same_second_on_one_commit_get_different_run_ids(self):
        # Each run holds its commit under refs/coordinator/<run id> and deletes that ref when it
        # ends, so a shared id let one run delete the ref another was still bundling from.
        now = coordinate.datetime.datetime(2026, 12, 5, 17, 45, 48)
        revision = 'f7698ddd' + '0' * 32
        self.assertNotEqual(coordinate.new_run_id(revision, now, pid=89994),
                            coordinate.new_run_id(revision, now, pid=89996))


if __name__ == '__main__':
    unittest.main()
