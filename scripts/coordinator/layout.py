"""Where the coordinator keeps things on a test host, read by both the coordinator and the host tool.

The coordinator copies this file beside the host tool every run.
"""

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
# Held while a run uses the host. Taking it is creating the folder, which fails when it exists.
LOCK = 'host.lock'
LOCK_OWNER = 'owner.json'
# Inside the run folder: the prepared test inputs, and in them the test plan's full-size copies of the
# originals, deleted when the host is put back. The plan keeps their hashes.
INPUTS = 'inputs'
FIXTURES = 'rust-fixtures'
BUNDLE = 'revision.bundle'
HOST_TOOL = 'host_tool.py'
# The environment in which the coordinator names the run and the task of a stage or job step, which
# the host tool reports as a Rex program status.
STATUS_RUN, STATUS_TASK = 'COORDINATOR_RUN', 'COORDINATOR_TASK'


def in_work_folder(*parts):
    """A path relative to the host's home."""
    return '/'.join((WORK_FOLDER, *parts))


def from_checkout(*parts):
    """A path relative to the checkout, where steps run."""
    return '/'.join(('..', *parts))
