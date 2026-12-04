"""Run commands and copy files on one host through the Rex command-line tool."""

import json
import subprocess
import time

# Session, capture and copy requests are short. Steps set their own limit.
REQUEST_SECONDS = 120


class RexError(RuntimeError):
    """Rex itself failed, as opposed to a command that ran and returned an exit status.
    The coordinator takes it as lost contact with the host.
    """


class StepTimeout(Exception):
    """A command ran past its time limit. Rex answered, so this fails the command, not the host."""


def _json(text):
    """The first JSON value in text. Rex prints one creation or exit payload per call."""
    try:
        return json.JSONDecoder().raw_decode(text.lstrip())[0]
    except ValueError:
        return None


class Rex:
    """One Rex server, addressed as `-S ADDRESS`, driven through the CLI at `cli`."""

    def __init__(self, cli, address, runner=subprocess.run):
        self.cli, self.address, self.runner = cli, address, runner

    def _call(self, *arguments, timeout=REQUEST_SECONDS, step=False):
        """`step`: the call waits for a command, so running out of time means the command overran."""
        try:
            return self.runner([self.cli, '-S', self.address, *arguments], capture_output=True, text=True,
                               timeout=timeout, check=False)
        except subprocess.TimeoutExpired as error:
            if step:
                raise StepTimeout(f'{self.address}: the step ran past its time limit of {timeout:.0f} s') from error
            raise RexError(f'{self.address}: rex {arguments[0]} gave no answer in {timeout} s') from error

    def _checked(self, *arguments, timeout=REQUEST_SECONDS):
        result = self._call(*arguments, timeout=timeout)
        if result.returncode:
            raise RexError(f'{self.address}: rex {arguments[0]} failed: {result.stderr.strip()}')
        return result.stdout

    def new_session(self, label):
        created = _json(self._checked('new', label, '--json'))
        if not isinstance(created, dict) or 'session_id' not in created:
            raise RexError(f'{self.address}: rex new returned no session')
        return created['session_id']

    def run(self, session, argv, timeout):
        """Run argv in a new terminal of session and return (exit status, block ID).

        `--keep-open` keeps the terminal, so its output can be captured after the command
        exits. A second `wait` on the block reads the exit payload, which tells a command's
        own exit status apart from Rex failing. It returns at once for an ended command and
        resumes waiting if the first wait lost its connection.
        """
        deadline = time.monotonic() + timeout
        started = self._call('run', '-s', session, '--keep-open', '--focus=false', '--json', '--wait',
                             '--', *argv, timeout=timeout, step=True)
        created = _json(started.stdout)
        if not isinstance(created, dict) or not created.get('block_ids'):
            raise RexError(f'{self.address}: rex run started no terminal (status {started.returncode}): '
                           + started.stderr.strip())
        block = created['block_ids'][0]
        # The wait shares the step's limit, but has a request's time to answer for an ended command.
        remaining = max(deadline - time.monotonic(), REQUEST_SECONDS)
        ended = _json(self._call('wait', '-s', session, block, '--json', timeout=remaining, step=True).stdout)
        if not isinstance(ended, dict) or not isinstance(ended.get('exit_code'), int):
            raise RexError(f'{self.address}: no exit status for {block}')
        return ended['exit_code'], block

    def capture(self, session, block):
        """The terminal's screen and scrollback (about 64 MiB) as plain text."""
        return self._checked('capture', '-s', session, '-b', block, '--trim', '--unwrap')

    def copy_to(self, local, remote):
        """Copy a local file or folder to a path relative to the host's home. Its parent must exist."""
        self._checked('cp', '-r', str(local), ':' + remote)

    def copy_from(self, remote, local):
        """Copy a file from a path relative to the host's home to a local path."""
        self._checked('cp', ':' + remote, str(local))

    def sessions(self):
        """(ID, label) of every session the server holds."""
        listed = _json(self._checked('ls', '--json'))
        if not isinstance(listed, dict) or not isinstance(listed.get('sessions'), list):
            raise RexError(f'{self.address}: rex ls returned no session list')
        return [(session['session_id'], session.get('label') or '') for session in listed['sessions']]

    def kill(self, *sessions):
        self._checked('kill', *sessions)
