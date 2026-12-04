"""Render coordinator steps as scripts for a host's shell: POSIX sh or Windows PowerShell."""

import base64
import shlex

# Exit status of a lock step when another owner holds the lock (EX_TEMPFAIL).
LOCK_HELD = 75
# Exit status of a lock owner step when there is no lock.
NO_LOCK = 3


class Posix:
    """sh on macOS and Linux hosts."""

    def argv(self, script):
        return ['sh', '-c', script]

    def command(self, entry, cwd, environment, argv):
        """Enter the host's environment, then run argv in cwd.

        The terminal starts in the home directory, but the entry snippet may change directory,
        so a relative cwd is resolved from home again.
        """
        lines = ['set -e', entry, 'cd ~', f'cd {shlex.quote(cwd)}']
        lines += [f'export {name}={shlex.quote(value)}' for name, value in environment.items()]
        lines.append('exec ' + shlex.join(argv))
        return self.argv('\n'.join(line for line in lines if line))

    def lock(self, path, owner):
        quoted = shlex.quote(path)
        return self.argv(f'set -e\ncd ~\nmkdir -p "$(dirname -- {quoted})"\n'
                         f'if mkdir -- {quoted} 2>/dev/null; then\n'
                         f'  printf "%s\\n" {shlex.quote(owner)} > {quoted}/owner.json\n'
                         f'  exit 0\nfi\n'
                         # mkdir also fails for reasons other than an existing lock.
                         f'[ -d {quoted} ] || exit 1\n'
                         f'echo "lock {path} is held:"; cat {quoted}/owner.json 2>/dev/null || true\n'
                         f'exit {LOCK_HELD}')

    def unlock(self, path):
        return self.argv(f'cd ~ && rm -rf -- {shlex.quote(path)}')

    def owner(self, path):
        """Print the lock's owner.json, or exit NO_LOCK when there is no lock."""
        quoted = shlex.quote(path)
        return self.argv(f'cd ~ && {{ [ -d {quoted} ] || exit {NO_LOCK}; }} && cat -- {quoted}/owner.json')


def _ps(value):
    return "'" + value.replace("'", "''") + "'"


class PowerShell:
    """Windows PowerShell 5.1, which every Windows host has."""

    def argv(self, script):
        # An encoded command reaches PowerShell intact, whatever quoting the Windows
        # command line would otherwise need.
        encoded = base64.b64encode(script.encode('utf-16-le')).decode('ascii')
        return ['powershell', '-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass',
                '-EncodedCommand', encoded]

    def command(self, entry, cwd, environment, argv):
        lines = ["$ErrorActionPreference = 'Stop'", entry, 'Set-Location -LiteralPath $HOME',
                 f'Set-Location -LiteralPath {_ps(cwd)}']
        lines += [f'$env:{name} = {_ps(value)}' for name, value in environment.items()]
        lines += ['& ' + ' '.join(_ps(arg) for arg in argv), 'exit $LASTEXITCODE']
        return self.argv('\n'.join(line for line in lines if line))

    def lock(self, path, owner):
        # New-Item fails when the folder exists, which is what makes this a lock.
        return self.argv(f"$ErrorActionPreference = 'Stop'\nSet-Location -LiteralPath $HOME\n"
                         f'$lock = {_ps(path)}\n'
                         '$parent = Split-Path -Parent $lock\n'
                         'if ($parent) { New-Item -ItemType Directory -Force -Path $parent | Out-Null }\n'
                         'try { New-Item -ItemType Directory -Path $lock | Out-Null } catch {\n'
                         '  if (-not (Test-Path -LiteralPath $lock -PathType Container)) { throw }\n'
                         f'  "lock $lock is held:"; Get-Content -ErrorAction SilentlyContinue -LiteralPath "$lock/owner.json"\n'
                         f'  exit {LOCK_HELD}\n'
                         '}\n'
                         f'Set-Content -LiteralPath "$lock/owner.json" -Value {_ps(owner)}\n'
                         'exit 0')

    def unlock(self, path):
        return self.argv(f"$ErrorActionPreference = 'Stop'\nSet-Location -LiteralPath $HOME\n"
                         f'Remove-Item -Recurse -Force -LiteralPath {_ps(path)}')

    def owner(self, path):
        return self.argv(f"$ErrorActionPreference = 'Stop'\nSet-Location -LiteralPath $HOME\n"
                         f'$lock = {_ps(path)}\n'
                         f'if (-not (Test-Path -LiteralPath $lock -PathType Container)) {{ exit {NO_LOCK} }}\n'
                         'Get-Content -Raw -LiteralPath "$lock/owner.json"')


SHELLS = {'macos': Posix(), 'linux': Posix(), 'windows': PowerShell()}
