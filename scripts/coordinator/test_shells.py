"""Check that steps render as Windows PowerShell commands that keep their quoting."""

import base64
import unittest

from coordinator.shells import PowerShell


def script(argv):
    return base64.b64decode(argv[-1]).decode('utf-16-le')


class PowerShellTests(unittest.TestCase):
    def test_scripts_are_encoded_so_quotes_survive_the_windows_command_line(self):
        argv = PowerShell().command('. env.ps1', 'work/checkout', {'A': "it's"}, ['cargo', 'test', 'a b'])
        self.assertEqual(argv[:2], ['powershell', '-NoProfile'])
        text = script(argv)
        self.assertIn("$env:A = 'it''s'", text)
        self.assertIn("& 'cargo' 'test' 'a b'\nexit $LASTEXITCODE", text)
        self.assertLess(text.index('. env.ps1'), text.index('Set-Location -LiteralPath $HOME'))

    def test_lock_scripts_stop_on_errors_and_quote_the_path(self):
        for argv in (PowerShell().lock("it's/host.lock", '{}'), PowerShell().unlock("it's/host.lock"),
                     PowerShell().owner("it's/host.lock")):
            text = script(argv)
            self.assertIn("$ErrorActionPreference = 'Stop'", text)
            self.assertIn("'it''s/host.lock'", text)


if __name__ == '__main__':
    unittest.main()
