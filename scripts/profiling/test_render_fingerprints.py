"""Checks that a fingerprint comparison fails on any changed render and records what it compared."""

from contextlib import redirect_stdout
import io
import json
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

import render_fingerprints
from file_hash import digest

RENDERER = '''#!{python}
import sys
from pathlib import Path
arguments = sys.argv[1:]
out, floats = Path(arguments[1]), Path(arguments[arguments.index('--goldens') + 1])
if {fails}:
    sys.exit('renderer failed')
for directory, name in [(floats, 'photo.f32'), (out, 'photo.tif')]:
    directory.mkdir(parents=True)
    changed = {changed!r} in arguments
    (directory / name).write_bytes(b'samples' + (b' changed' if changed else b''))
'''


class RenderFingerprintTests(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory()
        self.root = Path(self.temporary.name)
        source = self.root / 'photo.x3f'
        source.write_bytes(b'original')
        self.cases = self.root / 'cases.json'
        self.cases.write_text(json.dumps([
            {'label': 'photo', 'source': str(source), 'options': ['--wb', 'Sunlight'],
             'resolutions': ['full', 'fast', 'thumb'], 'processing_qualities': ['quality']},
            {'label': 'photo-mono', 'source': str(source), 'options': ['--rendering', 'monochrome']},
        ]))

    def tearDown(self):
        self.temporary.cleanup()

    def renderer(self, name, *, changed='', fails=False):
        path = self.root / 'renderers' / name / 'profile_pipeline'
        path.parent.mkdir(parents=True)
        path.write_text(RENDERER.format(python=sys.executable, changed=changed, fails=fails))
        path.chmod(0o755)
        return path

    def compare(self, before, after):
        with redirect_stdout(io.StringIO()):
            return render_fingerprints.compare([self.cases], self.root / 'report',
                                               {'before': (before, 'abc123'), 'after': (after, 'abc123-dirty')})

    def test_identical_renders_record_revisions_binaries_and_originals(self):
        report, matched = self.compare(self.renderer('a'), self.renderer('b'))
        self.assertEqual(matched, 6)
        self.assertEqual(sorted(report['cases']), sorted(
            ['photo-full-quality', 'photo-fast-quality', 'photo-mono-full-quality', 'photo-mono-full-speed',
             'photo-mono-fast-quality', 'photo-mono-fast-speed']))
        self.assertEqual(report['renderers']['before']['source_revision'], 'abc123')
        self.assertEqual(report['renderers']['after']['source_revision'], 'abc123-dirty')
        self.assertEqual(report['renderers']['before']['binary_sha256'],
                         digest(self.root / 'renderers/a/profile_pipeline'))
        self.assertEqual(report['sources'], {str(self.root / 'photo.x3f'): digest(self.root / 'photo.x3f')})
        self.assertEqual(json.loads((self.root / 'report/fingerprints.json').read_text()), report)

    def test_a_changed_render_or_a_failed_render_fails_the_comparison(self):
        for name, after in [('changed', {'changed': 'monochrome'}), ('failed', {'fails': True})]:
            with self.subTest(name):
                arguments = ['render_fingerprints.py', '--cases', str(self.cases),
                             '--directory', str(self.root / name), 'before=one', 'after=two']
                renderers = {'one': (self.renderer(name + '-before'), 'one'),
                             'two': (self.renderer(name + '-after', **after), 'two')}
                with patch.object(sys, 'argv', arguments), \
                        patch('render_fingerprints.build', lambda revision: renderers[revision]), \
                        redirect_stdout(io.StringIO()):
                    self.assertEqual(render_fingerprints.main(), 1)
                report = json.loads((self.root / name / 'fingerprints.json').read_text())
                differing = [key for key, row in report['cases'].items() if row['before'] != row['after']]
                self.assertEqual(differing, list(report['cases']) if name == 'failed' else
                                 [key for key in report['cases'] if key.startswith('photo-mono')])

    def test_a_label_repeated_across_case_files_is_rejected_before_rendering(self):
        with self.assertRaisesRegex(ValueError, 'repeat a label: photo, photo-mono$'):
            with redirect_stdout(io.StringIO()):
                render_fingerprints.compare([self.cases, self.cases], self.root / 'report',
                                            {'before': (self.renderer('a'), 'a'), 'after': (self.renderer('b'), 'b')})
        self.assertFalse((self.root / 'report').exists())

    def test_identical_renders_pass(self):
        arguments = ['render_fingerprints.py', '--cases', str(self.cases),
                     '--directory', str(self.root / 'same'), 'before=one', 'after=two']
        renderers = {'one': (self.renderer('one'), 'one'), 'two': (self.renderer('two'), 'two')}
        with patch.object(sys, 'argv', arguments), \
                patch('render_fingerprints.build', lambda revision: renderers[revision]), \
                redirect_stdout(io.StringIO()):
            self.assertEqual(render_fingerprints.main(), 0)


if __name__ == '__main__':
    unittest.main()
