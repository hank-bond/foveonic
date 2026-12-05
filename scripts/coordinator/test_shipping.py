"""Check bundles ship only the commits a host lacks, and that a working-tree snapshot touches no branch or stash."""

import os
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest import mock

from coordinator.shipping import Repository, Shipment

# A fetch starts git's automatic maintenance in the background, which can still be writing
# into a test repository's .git while the temporary folder is removed (4 in 30 on media-box).
NO_BACKGROUND_MAINTENANCE = {'GIT_CONFIG_COUNT': '1', 'GIT_CONFIG_KEY_0': 'maintenance.auto',
                             'GIT_CONFIG_VALUE_0': 'false'}


def git(directory, *arguments):
    return subprocess.run(['git', *arguments], cwd=directory, capture_output=True, text=True,
                          check=True).stdout.strip()


def commit(directory, name, text):
    (Path(directory) / name).write_text(text)
    git(directory, 'add', name)
    git(directory, '-c', 'user.name=t', '-c', 'user.email=t@t', 'commit', '-q', '-m', name)
    return git(directory, 'rev-parse', 'HEAD')


class ShippingTests(unittest.TestCase):
    def setUp(self):
        environment = mock.patch.dict(os.environ, NO_BACKGROUND_MAINTENANCE)
        environment.start()
        self.addCleanup(environment.stop)
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.folder = Path(temporary.name)
        self.source = self.folder / 'source'
        self.source.mkdir()
        git(self.source, 'init', '-q')
        self.first = commit(self.source, 'a', 'one\n')
        self.second = commit(self.source, 'b', 'two\n')
        self.repository = Repository(self.source)

    def fetch(self, host, shipment, shipped, refs):
        """Fetch a bundle into the host the way a host checkout does, then check out the revision."""
        git(host, 'fetch', '-q', str(shipped), *refs)
        git(host, 'checkout', '-q', '--detach', shipment.revision)
        return git(host, 'rev-parse', 'HEAD')

    def test_a_new_host_gets_the_full_history_and_a_known_one_only_the_new_commits(self):
        host = self.folder / 'host'
        git(self.folder, 'init', '-q', str(host))
        bundle = self.folder / 'first.bundle'
        with Shipment(self.repository, 'refs/coordinator/a', self.first) as shipment:
            shipped = shipment.bundle(None, bundle)
            self.assertEqual(shipped['kind'], 'full')
            self.assertEqual(self.fetch(host, shipment, bundle, shipped['refs']), self.first)
        update = self.folder / 'update.bundle'
        with Shipment(self.repository, 'refs/coordinator/b', self.second) as shipment:
            shipped = shipment.bundle(self.first, update)
            self.assertEqual((shipped['kind'], shipped['base']), ('incremental', self.first))
            self.assertEqual(self.fetch(host, shipment, update, shipped['refs']), self.second)
        # The update lacks the first commit, so a host without it cannot use the update alone.
        empty = self.folder / 'empty'
        git(self.folder, 'init', '-q', str(empty))
        self.assertNotEqual(subprocess.run(['git', 'fetch', '-q', str(update)], cwd=empty,
                                           capture_output=True).returncode, 0)
        self.assertEqual(git(self.source, 'for-each-ref', 'refs/coordinator'), '')

    def test_a_host_that_has_the_revision_gets_nothing_and_an_unknown_base_gets_everything(self):
        with Shipment(self.repository, 'refs/coordinator/a', self.first) as shipment:
            # The host is ahead of the revision, so it already has it.
            self.assertEqual(shipment.bundle(self.second, self.folder / 'none.bundle')['kind'], 'present')
            self.assertEqual(shipment.bundle(self.first, self.folder / 'none.bundle')['kind'], 'present')
            self.assertFalse((self.folder / 'none.bundle').exists())
            self.assertEqual(shipment.bundle('0' * 40, self.folder / 'all.bundle')['kind'], 'full')

    def test_another_revision_ships_with_the_tested_one_unless_the_host_has_it(self):
        side = git(self.source, 'rev-parse', 'HEAD~1')
        git(self.source, 'checkout', '-q', '-b', 'side', side)
        other = commit(self.source, 'c', 'side\n')
        host = self.folder / 'host'
        git(self.folder, 'init', '-q', str(host))
        bundle = self.folder / 'both.bundle'
        with Shipment(self.repository, 'refs/coordinator/r', self.second, other) as shipment:
            shipped = shipment.bundle(None, bundle)
            self.assertEqual(self.fetch(host, shipment, bundle, shipped['refs']), self.second)
            self.assertEqual(git(host, 'cat-file', '-t', other), 'commit')
            # A host holding the tested revision gets only the other one.
            later = shipment.bundle(self.second, self.folder / 'other.bundle')
            self.assertEqual((later['kind'], later['refs']), ('incremental', ['refs/coordinator/r/1']))
            self.assertEqual(shipment.bundle(other, self.folder / 'none.bundle')['refs'], ['refs/coordinator/r/0'])
        with Shipment(self.repository, 'refs/coordinator/r', other, self.first) as shipment:
            self.assertEqual(shipment.bundle(other, self.folder / 'none.bundle')['kind'], 'present')
        self.assertEqual(git(self.source, 'for-each-ref', 'refs/coordinator'), '')

    def test_a_working_tree_snapshot_is_a_commit_outside_every_branch_and_the_stash(self):
        self.assertEqual(self.repository.working_tree(), self.second)
        (self.source / 'b').write_text('changed\n')
        snapshot = self.repository.working_tree()
        self.assertNotEqual(snapshot, self.second)
        self.assertEqual(git(self.source, 'show', f'{snapshot}:b'), 'changed')
        self.assertEqual(git(self.source, 'rev-parse', 'HEAD'), self.second)
        self.assertEqual(git(self.source, 'stash', 'list'), '')
        self.assertEqual((self.source / 'b').read_text(), 'changed\n')


if __name__ == '__main__':
    unittest.main()
