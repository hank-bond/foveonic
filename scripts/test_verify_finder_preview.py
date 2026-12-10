"""Check the Finder preview verifier finds the current settings file and judges previews by their color."""

from pathlib import Path
import struct
import unittest

import verify_finder_preview as finder


def bmp(rows, bits=24, top_down=False):
    """An uncompressed BMP holding rows of RGB pixels."""
    step = bits // 8
    width = len(rows[0])
    stride = (width * step + 3) & ~3
    body = b''
    for row in (rows if top_down else reversed(rows)):
        line = b''.join(bytes((b, g, r)) + b'\xff' * (step - 3) for r, g, b in row)
        body += line + b'\0' * (stride - len(line))
    header = struct.pack('<2sIHHI', b'BM', 54 + len(body), 0, 0, 54)
    info = struct.pack('<IiiHHIIiiII', 40, width, -len(rows) if top_down else len(rows),
                       1, bits, 0, len(body), 0, 0, 0, 0)
    return header + info + body


class FinderPreviewTests(unittest.TestCase):
    def test_the_settings_file_is_the_one_the_source_names(self):
        path = finder.settings_file('/Users/someone')
        self.assertEqual(path.parent, Path('/Users/someone/Library/Application Support/foveonic'))
        self.assertRegex(path.name, r'^settings\.v\d+\.json$')

    def test_bitmaps_read_back_in_screen_order(self):
        rows = [[(255, 0, 0), (0, 255, 0), (0, 0, 255)], [(9, 8, 7), (6, 5, 4), (3, 2, 1)]]
        for bits in (24, 32):
            for top_down in (False, True):
                self.assertEqual(finder.read_bmp(bmp(rows, bits, top_down)), (3, 2, rows))
        with self.assertRaises(ValueError):
            finder.read_bmp(b'PNG')

    def test_only_a_preview_that_shows_and_loses_its_color_passes(self):
        desktop = [(40, 60, 90)] * 10
        def screen(preview):
            return [desktop, [preview] * 5 + desktop[5:]]
        empty = [desktop, desktop]
        camera = screen((200, 120, 40))
        self.assertNotIn('failure', finder.compare(empty, camera, screen((130, 130, 130))))
        self.assertIn('kept its color', finder.compare(empty, camera, screen((120, 200, 60)))['failure'])
        # A gray desktop where the second preview should be does not pass for one without color.
        gray = [(128, 128, 128)] * 10
        self.assertIn('without color did not show', finder.compare([gray, gray], [gray, [(200, 120, 40)] * 5 + gray[5:]],
                                                     [gray, gray])['failure'])
        self.assertIn('camera preview did not show', finder.compare(empty, empty, camera)['failure'])


if __name__ == '__main__':
    unittest.main()
