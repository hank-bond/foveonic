"""Check and record actual app, compiler and measurement processes that can contaminate timings."""

import argparse
import csv
import json
import os
from pathlib import Path
import re
import subprocess
import time


def is_workload(command):
    executable, _, arguments = command.strip().partition(' ')
    name = Path(executable).name
    if name == 'cargo':
        return any(verb in arguments.split() for verb in ['test', 'build', 'clippy', 'run'])
    return (is_workload_executable(executable)
            or '/deps/foveonic' in executable)


def is_workload_executable(executable):
    name = Path(executable).name
    return (name in {'cargo', 'rustc', 'clang', 'clang++', 'cc', 'cc1', 'ld',
                    'foveonic', 'foveonic-gui', 'Foveonic', 'vmmap', 'footprint',
                    'profile_pipeline', 'profile_editing', 'profile_checkpoints',
                     'profile_noise_resources', 'profile_smart_preview', 'profile_wide', 'browser_pipeline'}
             or ('/deps/' in executable and name.startswith(('foveonic-', 'foveonic_gui-')))
             or re.fullmatch(r'(?:foveonic|foveonic_gui)-[0-9a-f]{16}', name) is not None)


def processes():
    """Each running process ID with the program it executes."""
    if os.name == 'nt':
        # Windows has no ps. Image names are enough for the workload names, and
        # an undecodable name cannot be one of them.
        return tasklist_processes(subprocess.check_output(
            ['tasklist', '/fo', 'csv', '/nh'], text=True, errors='replace'))
    # comm identifies the executing program, preserving spaces in its path.
    # Arguments mentioning rustc/Foveonic are not evidence that either is running.
    rows = subprocess.check_output(['ps', '-axo', 'pid=,comm='], text=True).splitlines()
    found = []
    for row in rows:
        pid, _, executable = row.strip().partition(' ')
        if pid:
            found.append((int(pid), executable.strip()))
    return found


def tasklist_processes(output):
    rows = csv.reader(output.splitlines())
    return [(int(row[1]), row[0].removesuffix('.exe')) for row in rows if len(row) > 1]


def running_workloads(exclude_pids=()):
    excluded = {os.getpid(), *exclude_pids}
    return [{'pid': pid, 'executable': executable} for pid, executable in processes()
            if pid not in excluded and is_workload_executable(executable)]


def require_quiet():
    found = running_workloads()
    if found:
        details = ', '.join(f"{item['pid']} {item['executable']}" for item in found)
        raise RuntimeError(f'profiling postponed while other workloads are running: {details}')
    return {'monotonic_ns': time.monotonic_ns(), 'potential_workloads': []}


def concurrent_workloads(path, owned_pids=()):
    """Report interference separately from behavioral correctness, excluding our child app."""
    samples = [json.loads(line) for line in Path(path).read_text().splitlines()]
    excluded = set(owned_pids)
    found = {(item['pid'], item['executable']) for sample in samples
             for item in sample['potential_workloads'] if item['pid'] not in excluded}
    return {'checked': True, 'uncontended': not found, 'samples': len(samples),
            'other_workloads': [{'pid': pid, 'executable': exe} for pid, exe in sorted(found)]}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('output', type=Path)
    args = parser.parse_args()
    with args.output.open('x') as output:
        while True:
            output.write(json.dumps({'monotonic_ns': time.monotonic_ns(),
                                     'potential_workloads': running_workloads()}) + '\n')
            output.flush()
            time.sleep(.5)


if __name__ == '__main__':
    main()
