"""Ship a tested commit to hosts as Git bundles, incremental from the commit each host already has."""
import io
from pathlib import Path
import subprocess
import tarfile


class Repository:
    """The coordinating machine's repository, which holds every tested commit."""

    def __init__(self, root):
        self.root = Path(root)

    def git(self, *arguments, check=True):
        result = subprocess.run(['git', *arguments], cwd=self.root, capture_output=True, text=True)
        if check and result.returncode:
            raise subprocess.CalledProcessError(result.returncode, ['git', *arguments], result.stdout, result.stderr)
        return result

    def commit(self, revision):
        return self.git('rev-parse', '--verify', revision + '^{commit}').stdout.strip()

    def working_tree(self):
        """A commit of the tracked working tree, or HEAD when it has no changes.

        `git stash create` makes the commit object without touching the branch, the index or the
        stash list. Untracked files are not included.
        """
        return self.git('stash', 'create').stdout.strip() or self.commit('HEAD')

    def read(self, revision, path):
        """A file's text at revision, or None when the revision has no such file."""
        shown = self.git('show', f'{revision}:{path}', check=False)
        return None if shown.returncode else shown.stdout

    def extract(self, revision, path, directory):
        """Write the files under `path` at `revision` into `directory`, keeping their paths."""
        archive = subprocess.run(['git', 'archive', '--format=tar', revision, path], cwd=self.root,
                                 capture_output=True, check=True).stdout
        with tarfile.open(fileobj=io.BytesIO(archive)) as files:
            files.extractall(directory, filter='data')

    def has_commit(self, revision):
        return self.git('cat-file', '-e', revision + '^{commit}', check=False).returncode == 0

    def contains(self, ancestor, revision):
        return self.git('merge-base', '--is-ancestor', ancestor, revision, check=False).returncode == 0


class Shipment:
    """One revision, held under `ref` while hosts fetch it, bundled for each host from what it has."""

    def __init__(self, repository, revision, ref):
        self.repository, self.revision, self.ref = repository, revision, ref

    def __enter__(self):
        self.repository.git('update-ref', self.ref, self.revision)
        return self

    def __exit__(self, *exception):
        self.repository.git('update-ref', '-d', self.ref)

    def bundle(self, base, path):
        """Write the bundle a host holding `base` (or None) needs, and describe it.

        `present`: the host already has the revision, so nothing is written. `incremental`: only
        the commits after `base`. `full`: the whole history, when the host has nothing this
        repository knows.
        """
        if base and self.repository.has_commit(base):
            if self.repository.contains(self.revision, base):
                return {'kind': 'present', 'base': base, 'bytes': 0}
            self.repository.git('bundle', 'create', '--quiet', str(path), self.ref, '^' + base)
            kind = 'incremental'
        else:
            self.repository.git('bundle', 'create', '--quiet', str(path), self.ref)
            kind = 'full'
        return {'kind': kind, 'base': base, 'bytes': Path(path).stat().st_size}
