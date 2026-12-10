"""Run commands and copy files on one host through the Rex command-line tool."""

import json
import subprocess
import time

# Session, capture and copy requests are short. A wait has its step's limit plus this.
REQUEST_SECONDS = 120


class RexError(RuntimeError):
    """Rex itself failed, as opposed to a command that ran and returned an exit status.
    The coordinator takes it as lost contact with the host.
    """


class StepTimeout(Exception):
    """A command ran past its time limit, or showed no progress for too long. Rex answered, so this
    fails the command, not the host.
    """


class Rex:
    """One Rex server, addressed as `-S ADDRESS`, driven through the CLI at `cli`."""

    def __init__(self, cli, address, runner=subprocess.run):
        self.cli, self.address, self.runner = cli, address, runner

    def _call(self, *arguments, timeout=REQUEST_SECONDS):
        try:
            # In its own process group, so Ctrl-C in the terminal reaches only the coordinator, which
            # stops between steps, and not a step's wait, which would look like lost contact.
            return self.runner([self.cli, '-S', self.address, *arguments], capture_output=True, text=True,
                               timeout=timeout, check=False, start_new_session=True)
        except subprocess.TimeoutExpired as error:
            raise RexError(f'{self.address}: rex {arguments[0]} gave no answer in {timeout:.0f} s') from error

    def _checked(self, *arguments):
        result = self._call(*arguments)
        if result.returncode:
            raise RexError(f'{self.address}: rex {arguments[0]} failed: {result.stderr.strip()}')
        return result.stdout

    def _json(self, *arguments):
        stdout = self._checked(*arguments)
        try:
            return json.loads(stdout)
        except ValueError as error:
            raise RexError(f'{self.address}: rex {arguments[0]} printed no JSON') from error

    def new_session(self, label):
        return self._json('new', label, '--json')['session_id']

    def run(self, session, argv, label, cwd=None, environment=None):
        """Start argv directly, not through a shell, in a new terminal of session labelled `label`,
        and return its block.

        `--keep-open` keeps the terminal after the command exits, so its output can still be captured.
        """
        options = ['--label', label, *(['--cwd', cwd] if cwd else []),
                   *(option for name, value in (environment or {}).items() for option in ('--env', f'{name}={value}'))]
        created = self._json('run', '-s', session, '--keep-open', '--focus=false', '--shell=none', '--json',
                             *options, '--', *argv)
        return created['block_ids'][0]

    def wait(self, session, block, limit):
        """The command's exit status and Rex's description of how it ended, such as `signal: killed`
        for a command a signal ended, whose status is -1.

        A wait can be repeated, and returns at once for a command that has ended. When it ends without
        a status, the block's process tells the cases apart: the command has ended after all, it is
        still running past `limit` (StepTimeout), or the wait broke off early or the host cannot be
        reached (RexError).
        """
        started = time.monotonic()
        result = self._call('wait', '-s', session, block, '--json', '--for', f'{limit:.0f}s',
                            timeout=limit + REQUEST_SECONDS)
        try:
            ended = json.loads(result.stdout)
        except ValueError:
            ended = None
        if not (isinstance(ended, dict) and isinstance(ended.get('exit_code'), int)):
            ended = self.process(session, block)['last_exit']
            if ended is None and time.monotonic() - started < limit:
                raise RexError(f'{self.address}: rex wait broke off: {result.stderr.strip()}')
            if ended is None:
                raise StepTimeout(f'{self.address}: the step ran past its time limit of {limit:.0f} s')
        return ended['exit_code'], ended.get('error')

    def process(self, session, block):
        """The terminal's process: `home`, the home folder, and `last_exit`, the child's end, which is
        None while it runs.
        """
        return self._json('block', 'call', '-s', session, '-b', block, 'process')

    def progress(self, session, block):
        """What the terminal shows of the command's progress, which changes whenever it does: the
        length of its screen and scrollback, and the program statuses it reported (OSC 7501) without
        their report times, since the host tool repeats an unchanged status.
        """
        # Asking for one byte returns the whole output's length without sending the output.
        shown = self._json('block', 'call', '-s', session, '-b', block, 'format', '{"max_bytes": 1}')
        statuses = self._json('block', 'call', '-s', session, '-b', block, 'program_status')['records']
        return shown.get('total', 0), [{name: value for name, value in record.items() if name != 'updated_at'}
                                       for record in statuses]

    def capture(self, session, block):
        """The terminal's screen and scrollback (about 64 MiB) as plain text."""
        return self._checked('capture', '-s', session, '-b', block, '--trim', '--unwrap')

    # Rex copies only while the server holds a session.
    def copy_to(self, remote, *local):
        """Copy local files to a path relative to the host's home: one file to its new name, or several
        into a folder, given with a trailing slash. Its folder must exist. A missing source fails the
        whole copy.
        """
        self._checked('cp', *map(str, local), ':' + remote)

    def copy_from(self, remote, local):
        """Copy a file from a path relative to the host's home to a local path."""
        self._checked('cp', ':' + remote, str(local))

    def sessions(self):
        """(ID, label) of every session the server holds."""
        return [(session['session_id'], session.get('label') or '') for session in self._json('ls', '--json')['sessions']]

    def kill(self, *sessions):
        self._checked('kill', *sessions)
