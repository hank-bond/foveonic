"""Check reused file digests save rereads and still follow every write."""

import hashlib
import os
from pathlib import Path
import tempfile
import unittest
from unittest import mock

import file_hash
from file_hash import digest


def settle(path):
    settled = path.stat().st_mtime_ns - 2 * file_hash.SETTLED_NS
    os.utime(path, ns=(settled, settled))


class DigestTests(unittest.TestCase):
    def setUp(self):
        file_hash._settled.clear()

    def test_a_settled_file_is_read_once(self):
        with tempfile.TemporaryDirectory() as temporary:
            path = Path(temporary)/'tool'
            path.write_bytes(b'first')
            settle(path)
            with mock.patch.object(file_hash.hashlib, 'sha256', wraps=hashlib.sha256) as sha256:
                self.assertEqual(digest(path), digest(path))
            self.assertEqual(sha256.call_count, 1)

    def test_a_same_size_rewrite_right_after_hashing_is_hashed_again(self):
        with tempfile.TemporaryDirectory() as temporary:
            path = Path(temporary)/'tool'
            path.write_bytes(b'first')
            self.assertEqual(digest(path), hashlib.sha256(b'first').hexdigest())
            path.write_bytes(b'other')
            self.assertEqual(digest(path), hashlib.sha256(b'other').hexdigest())

    def test_a_settled_digest_is_not_reused_after_a_write(self):
        with tempfile.TemporaryDirectory() as temporary:
            path = Path(temporary)/'tool'
            path.write_bytes(b'first')
            settle(path)
            self.assertEqual(digest(path), hashlib.sha256(b'first').hexdigest())
            path.write_bytes(b'other')
            self.assertEqual(digest(path), hashlib.sha256(b'other').hexdigest())


if __name__ == '__main__':
    unittest.main()
