"""Where the coordinator keeps things on a test host, read by both the coordinator and the host tool.

The coordinator copies this file beside the host tool every run.
"""
import re

# One folder under the host's home holds everything; deleting it removes the coordinator from the host.
WORK_FOLDER = 'foveonic-coordinator'

# Inside the work folder. Every step runs in the checkout, so a step names the others as `../NAME`.
CHECKOUT = 'checkout'
# Cargo's build output, kept between runs so an unchanged revision is not rebuilt.
TARGET = 'target'
# One run's shared inputs and evidence, emptied when a run prepares.
RUN = 'run'
# The host tool, this file, and the host's command wrapper and hook files, copied every run.
TOOLS = 'tools'
# Example originals the coordinator copies to the host, kept between runs, and the run folder's list of them.
PHOTOGRAPHS = 'photographs'
PHOTOGRAPH_LIST = 'photographs.json'
# The browser check's evidence, in the run folder.
WEB_CHECK = 'web-check'
# Held while a run uses the host. Taking it is creating the folder, which fails when it exists.
LOCK = 'host.lock'
LOCK_OWNER = 'owner.json'
# Inside the run folder: the prepared test inputs, and in them the test plan's full-size copies of the
# originals, deleted when the host is put back. The plan keeps their hashes.
INPUTS = 'inputs'
FIXTURES = 'rust-fixtures'
BUNDLE = 'revision.bundle'
HOST_TOOL = 'host_tool.py'
# Builds compared against, kept between runs: one folder per commit with its app, and the source
# checkout and Cargo target they are built in, apart from the tested checkout's.
BUILDS = 'builds'
BUILD_SOURCE = 'source'
BUILD_TARGET = 'target'
# Measurements of those builds that later comparisons reuse.
BEFORE_SETS = 'before-sets'
# A comparison's output in the run folder.
COMPARISON = 'compare'
# Every step's temporary folder (TMPDIR, TMP and TEMP), so what the app and the tools leave in temporary
# storage stays in the work folder. It is deleted when the host is put back.
TEMPORARY = 'tmp'
# The names of the lines in which the host tool's state command prints the host's clock, its free disk
# and the work folder's size, and the count of build output files dated after that clock.
CLOCK, DISK, FUTURE = 'clock', 'disk', 'future'
GIB = 1 << 30
# The environment in which the coordinator names the run and the task of a stage or job step, which
# the host tool reports as a Rex program status.
STATUS_RUN, STATUS_TASK = 'COORDINATOR_RUN', 'COORDINATOR_TASK'


def in_work_folder(*parts):
    """A path relative to the host's home."""
    return '/'.join((WORK_FOLDER, *parts))


def from_checkout(*parts):
    """A path relative to the checkout, where steps run."""
    return '/'.join(('..', *parts))


def state_lines(clock, free, used, future):
    return [f'{CLOCK} {clock:.3f}', f'{DISK} {free} {used}', f'{FUTURE} {future}']


def parse_state(text):
    """The host's clock in seconds since the epoch, its free disk and the work folder's size in bytes, and
    its future-dated build output files, from the last state_lines in `text`, or None. A terminal's status
    records may share their lines."""
    clock = re.findall(rf'\b{CLOCK} (\d+(?:\.\d+)?)', text)
    disk = re.findall(rf'\b{DISK} (\d+) (\d+)', text)
    future = re.findall(rf'\b{FUTURE} (\d+)', text)
    if not (clock and disk and future):
        return None
    return float(clock[-1]), int(disk[-1][0]), int(disk[-1][1]), int(future[-1])
