"""Check the host tool in a work folder laid out as on a host: its tool check, Git setup, idempotent
checkout, plan groups and stripes, acceptance arguments and the program status it reports.
"""

import base64
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import unittest

from coordinator import layout
from coordinator.test_shipping import commit, git

HERE = Path(__file__).parent
PROFILING = HERE.parent / 'profiling'
# A stand-in for the tested revision's acceptance runner that prints the arguments it was given.
PRINT_ARGUMENTS = 'import json, sys; print(json.dumps(sys.argv[1:]))\n'
STATUS_RUN, STATUS_TASK = layout.STATUS_RUN, layout.STATUS_TASK
STATUS_RECORD = re.compile('\x1b\\]7501;([^\x1b]*)\x1b\\\\')
# Without a run, as when these tests themselves run in a coordinated step, the tool reports no status.
UNCOORDINATED = {name: value for name, value in os.environ.items() if name not in (STATUS_RUN, STATUS_TASK)}


def status_records(output):
    """The program status records in `output`, with title and message decoded."""
    records = []
    for match in STATUS_RECORD.finditer(output):
        record = dict(field.split('=', 1) for field in match.group(1).split(':'))
        for name in ('title', 'msg'):
            record[name] = base64.b64decode(record[name]).decode()
        records.append(record)
    return records


class HostToolTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.work = Path(temporary.name).resolve()
        tools = self.work / layout.TOOLS
        tools.mkdir()
        for name in (layout.HOST_TOOL, 'layout.py'):
            shutil.copy(HERE / name, tools / name)
        self.checkout = self.work / layout.CHECKOUT
        self.checkout.mkdir()
        self.run_folder = self.work / layout.RUN
        self.run_folder.mkdir()

    def tool(self, *arguments, environment=UNCOORDINATED):
        return subprocess.run([sys.executable, str(self.work / layout.TOOLS / layout.HOST_TOOL), *arguments],
                              cwd=self.checkout, capture_output=True, text=True, env=environment)

    def coordinated(self, task, **environment):
        return {**UNCOORDINATED, STATUS_RUN: '20261204-120000-abcdef12', STATUS_TASK: task, **environment}

    def test_the_tool_check_names_every_missing_tool(self):
        result = self.tool('check-tools', environment={**UNCOORDINATED, 'PATH': str(self.work)})
        self.assertEqual(result.returncode, 1)
        self.assertIn('missing: git', result.stdout.splitlines())
        self.assertIn('missing: cargo', result.stdout.splitlines())

    def test_init_makes_a_repository_that_keeps_the_repository_line_endings(self):
        self.assertEqual(self.tool('init').returncode, 0)
        self.assertEqual(git(self.checkout, 'config', 'core.autocrlf'), 'false')
        # Running it again on the existing checkout is harmless.
        self.assertEqual(self.tool('init').returncode, 0)

    def test_checkout_at_the_same_clean_revision_does_not_rewrite_the_index(self):
        # The core crate's build script watches the index, so a rewrite recompiles the workspace crates.
        git(self.checkout, 'init', '-q')
        revision = commit(self.checkout, 'a', 'one\n')
        index = self.checkout / '.git/index'
        before = index.stat().st_mtime_ns
        result = self.tool('checkout', revision)
        self.assertEqual((result.returncode, result.stdout.strip()), (0, f'already at {revision}'))
        self.assertEqual(index.stat().st_mtime_ns, before)
        (self.checkout / 'a').write_text('edited\n')
        self.assertEqual(self.tool('checkout', revision).returncode, 0)
        self.assertEqual((self.checkout / 'a').read_text(), 'one\n')

    def write_plan(self, *commands):
        (self.run_folder / 'plan.json').write_text(json.dumps({'commands': list(commands)}))

    def test_a_group_runs_each_command_with_its_environment_and_stops_at_a_failure(self):
        script = 'import os, sys; print(os.environ.get("A"), os.environ.get("DROP")); sys.exit(int(sys.argv[1]))'

        def command(group, partition, code):
            return {'group': group, 'partition': partition, 'tests': ['t'], 'argv': [sys.executable, '-c', script, str(code)],
                    'unset_environment': ['DROP'], 'environment': {'A': 'set'}, 'library_path': [str(self.work)]}
        self.write_plan(command('g', 0, 0), command('g', 1, 3), command('g', 2, 0), command('other', 0, 0))
        result = self.tool('group', 'g', environment={**UNCOORDINATED, 'DROP': 'x'})
        self.assertEqual(result.returncode, 3)
        self.assertEqual(result.stdout.split('\n'), ['g partition 0', 'set None', 'g partition 1', 'set None', ''])
        self.assertEqual(self.tool('group', 'missing').returncode, 1)

    @unittest.skipIf(sys.platform == 'win32', 'runs a script as the test binary')
    def test_a_stripe_uses_the_tested_revision_planner(self):
        planner = self.checkout / 'scripts/profiling'
        planner.mkdir(parents=True)
        for name in ('rust_test_inventory.py', 'file_hash.py'):
            shutil.copy(PROFILING / name, planner / name)
        binary = self.work / 'test-binary'
        binary.write_text(f'#!{sys.executable}\n{PRINT_ARGUMENTS}')
        binary.chmod(0o755)
        self.write_plan({'group': 'g', 'partition': 0, 'resource': 'gpu', 'tests': ['a', 'b', 'c'],
                         'argv': [str(binary), 'a', 'b', 'c', '--ignored'], 'unset_environment': [],
                         'environment': {}, 'library_path': []})
        result = self.tool('group', 'g', '--stripe', '1/2')
        self.assertEqual(result.returncode, 0, result.stderr)
        lines = result.stdout.splitlines()
        self.assertEqual(lines[0], 'g stripe 1/2: 1 tests')
        self.assertEqual(json.loads(lines[-1]), ['b', '--ignored', '--exact', '--test-threads=1'])

    def test_acceptance_runs_the_built_app_with_the_prepared_inputs(self):
        runner = self.checkout / 'scripts/profiling/acceptance.py'
        runner.parent.mkdir(parents=True)
        runner.write_text(PRINT_ARGUMENTS)
        inputs = self.run_folder / 'inputs'
        inputs.mkdir()
        (inputs / 'scenario-cases.json').write_text(json.dumps([{'source': 'a.x3f'}, {'source': 'b.x3f'}]))
        (inputs / 'smoke-sources.json').write_text(json.dumps([{'source_requirement': 'dehaze', 'source': 'h.x3f'}]))
        result = self.tool('acceptance', 'slider-matrix', 'slider-matrix.2-of-10', '--slider-stripe', '1/10',
                           '--trace-processor', 'tools/tp',
                           environment={**UNCOORDINATED, 'CARGO_TARGET_DIR': 'out'})
        self.assertEqual(result.returncode, 0, result.stderr)
        argv = json.loads(result.stdout)
        release = self.checkout / 'out/release'
        self.assertEqual(argv[:4], ['--job', 'slider-matrix', '--slider-stripe', '1/10'])
        self.assertEqual(argv[argv.index('--binary') + 1], str(release / f'foveonic-gui{layout_suffix()}'))
        self.assertEqual(argv[6:10], ['--source', 'a.x3f', '--source', 'b.x3f'])
        self.assertEqual(argv[argv.index('--fixtures') + 1], str(inputs / 'fixtures.json'))
        self.assertEqual(argv[argv.index('--dehaze-source') + 1], 'h.x3f')
        self.assertEqual(argv[argv.index('--directory') + 1], str(self.run_folder / 'acceptance/slider-matrix.2-of-10'))
        self.assertEqual(argv[-2:], ['--trace-processor', str(Path.home() / 'tools/tp')])

    def test_acceptance_passes_no_smoke_sources_for_a_revision_that_prepares_none(self):
        runner = self.checkout / 'scripts/profiling/acceptance.py'
        runner.parent.mkdir(parents=True)
        runner.write_text(PRINT_ARGUMENTS)
        inputs = self.run_folder / 'inputs'
        inputs.mkdir()
        (inputs / 'scenario-cases.json').write_text(json.dumps([{'source': 'a.x3f'}]))
        result = self.tool('acceptance', 'smoke-workspace', 'smoke-workspace', environment=UNCOORDINATED)
        self.assertEqual(result.returncode, 0, result.stderr)
        argv = json.loads(result.stdout)
        self.assertEqual([argument for argument in argv if argument.endswith('-source')], ['--source'])

    def test_a_group_reports_its_test_count_and_failures_under_the_run(self):
        # With --nocapture a test's own output comes between its name and its outcome.
        outcomes = ('print("test a ... ok"); print("test b ... ", end=""); print("noise"); print("FAILED");'
                    ' print("test c ... ignored", end=""); raise SystemExit(101)')
        self.write_plan({'group': 'g', 'partition': 0, 'tests': ['a', 'b', 'c'],
                         'argv': [sys.executable, '-c', outcomes], 'unset_environment': [], 'environment': {},
                         'library_path': []})
        result = self.tool('group', 'g', environment=self.coordinated('g'))
        self.assertEqual(result.returncode, 101)
        # The test binary's own output passes through.
        self.assertIn('test b ... noise', result.stdout)
        records = status_records(result.stdout)
        self.assertEqual([(r['state'], r['msg'], r.get('progress')) for r in records],
                         [('working', 'running', None), ('working', '1/3 tests', '33'),
                          ('working', '2/3 tests, 1 failed', '66'), ('working', '3/3 tests, 1 failed', '100'),
                          ('error', '3/3 tests, 1 failed', None)])
        self.assertEqual((records[0]['id'], records[0]['app'], records[0]['title']),
                         ('20261204-120000-abcdef12/g', 'foveonic', 'g'))

    def test_a_stripe_with_no_tests_on_this_platform_passes(self):
        planner = self.checkout / 'scripts/profiling'
        planner.mkdir(parents=True)
        for name in ('rust_test_inventory.py', 'file_hash.py'):
            shutil.copy(PROFILING / name, planner / name)
        self.write_plan({'group': 'g', 'partition': 0, 'resource': 'gpu', 'tests': ['a'],
                         'argv': ['missing-binary', 'a'], 'unset_environment': [], 'environment': {},
                         'library_path': []})
        result = self.tool('group', 'g', '--stripe', '3/6', environment=self.coordinated('g.4-of-6'))
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(status_records(result.stdout)[-1]['msg'], '0/0 tests')

    def test_a_name_that_is_no_status_id_segment_is_shortened_with_a_digest(self):
        (self.checkout / 'scripts/profiling').mkdir(parents=True)
        (self.checkout / 'scripts/profiling/rust_test_inventory.py').write_text('')
        task = 'a task name that runs well past thirty-two characters'
        result = self.tool('plan', environment=self.coordinated(task))
        self.assertEqual(result.returncode, 0, result.stderr)
        records = status_records(result.stdout)
        self.assertEqual([(r['state'], r['msg']) for r in records], [('working', 'running'), ('done', 'finished')])
        segment = records[0]['id'].split('/')[1]
        self.assertRegex(segment, r'^a_task_name_that_runs_w-[0-9a-f]{8}$')
        self.assertEqual(records[0]['title'], task)

    def test_acceptance_reports_the_finished_jobs_and_slider_cases(self):
        runner = self.checkout / 'scripts/profiling/acceptance.py'
        runner.parent.mkdir(parents=True)
        runner.write_text(
            'import json, sys\nfrom pathlib import Path\n'
            'root = Path(sys.argv[sys.argv.index("--directory") + 1])\n'
            '(root / "slider-matrix").mkdir(parents=True)\n'
            'rows = [{"passed": True}, {"passed": False}]\n'
            '(root / "slider-matrix/behavioral-report.json").write_text(json.dumps({"selected_runs": 4, "results": rows}))\n'
            '(root / "acceptance.json").write_text(json.dumps({"selected_job_ids": ["smoke", "slider-matrix"], "jobs": [{}]}))\n'
            'sys.exit(1)\n')
        inputs = self.run_folder / 'inputs'
        inputs.mkdir()
        (inputs / 'scenario-cases.json').write_text('[]')
        result = self.tool('acceptance', 'slider-matrix', 'gate', environment=self.coordinated('gate'))
        self.assertEqual(result.returncode, 1)
        records = status_records(result.stdout)
        self.assertEqual(records[0]['state'], 'working')
        self.assertEqual((records[-1]['state'], records[-1]['msg']),
                         ('error', '1/2 jobs, slider-matrix 2/4 cases, 1 failed'))


def layout_suffix():
    return '.exe' if sys.platform == 'win32' else ''


if __name__ == '__main__':
    unittest.main()
