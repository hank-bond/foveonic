//! Native targets use the standard library's threads, locks, channels and file system directly.

pub mod thread {
    pub use std::thread::*;

    /// Operating-system threads are preempted, so long work needs no yields.
    #[inline(always)]
    pub fn yield_if_due() {}
}

pub mod sync {
    pub use std::sync::{Condvar, Mutex, MutexGuard, WaitTimeoutResult};

    pub mod mpsc {
        pub use std::sync::mpsc::*;

        /// Wait up to `interval` before the caller checks `receiver` again.
        /// This is a sleep, not a timed receive: Windows rounds timed parking
        /// up to its 15.6 ms timer tick, while sleep uses a high-resolution timer.
        pub fn pause_for<T>(_receiver: &Receiver<T>, interval: std::time::Duration) {
            std::thread::sleep(interval)
        }
    }
}

pub fn process_id() -> u32 {
    std::process::id()
}

/// Wait for a GPU future on the calling thread.
pub fn block_on<F: std::future::Future>(future: F) -> F::Output {
    pollster::block_on(future)
}

/// Opens originals, reads what the file system records about them, and creates exports.
pub mod files {
    use std::io;
    use std::path::{Path, PathBuf};
    use std::time::{Duration, UNIX_EPOCH};

    pub type File = std::fs::File;
    pub type NewFile = std::fs::File;

    pub struct Metadata {
        pub is_file: bool,
        pub is_folder: bool,
        pub length: u64,
        /// Time since the Unix epoch.
        pub modified: Duration,
    }

    pub fn open(path: &Path) -> io::Result<File> {
        File::open(path)
    }
    pub fn length(file: &File) -> io::Result<u64> {
        Ok(file.metadata()?.len())
    }
    pub fn metadata(path: &Path) -> io::Result<Metadata> {
        let metadata = std::fs::metadata(path)?;
        Ok(Metadata {
            is_file: metadata.is_file(),
            is_folder: metadata.is_dir(),
            length: metadata.len(),
            modified: metadata
                .modified()?
                .duration_since(UNIX_EPOCH)
                .map_err(io::Error::other)?,
        })
    }
    pub fn canonicalize(path: &Path) -> io::Result<PathBuf> {
        path.canonicalize()
    }
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Kind {
        File,
        Folder,
        /// Symbolic links and special files, which are not followed.
        Other,
    }
    /// Entries directly inside `folder`, in no particular order.
    pub fn list(folder: &Path) -> io::Result<Vec<(PathBuf, Kind)>> {
        std::fs::read_dir(folder)?
            .map(|entry| {
                let entry = entry?;
                let kind = entry.file_type()?;
                let kind = if kind.is_file() {
                    Kind::File
                } else if kind.is_dir() {
                    Kind::Folder
                } else {
                    Kind::Other
                };
                Ok((entry.path(), kind))
            })
            .collect()
    }
    pub fn create_dir(path: &Path) -> io::Result<()> {
        std::fs::create_dir(path)
    }
    pub fn create_dir_all(path: &Path) -> io::Result<()> {
        std::fs::create_dir_all(path)
    }
    /// Create a file that must not exist yet. Pass it to `finish` once written.
    pub fn create_new(path: &Path) -> io::Result<NewFile> {
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
    }
    /// Lock a file shared with other processes, failing at once if one holds it.
    pub fn try_lock_exclusive(file: &std::fs::File) -> io::Result<()> {
        fs2::FileExt::try_lock_exclusive(file)
    }
    pub fn lock_contended(error: &io::Error) -> bool {
        let raw = error.raw_os_error();
        error.kind() == io::ErrorKind::WouldBlock
            || (raw.is_some() && raw == fs2::lock_contended_error().raw_os_error())
    }
    /// The file is complete at the path once its handle closes.
    pub fn finish(file: NewFile) -> io::Result<()> {
        drop(file);
        Ok(())
    }
}

/// Small records, such as settings and editing recipes, kept as files.
pub mod storage {
    use std::io::{self, Read, Write};
    use std::path::Path;

    /// The record's bytes, or `None` when there is none. A record over `limit`
    /// is `InvalidData`, so callers can tell it from one that cannot be read.
    pub fn read(path: &Path, limit: u64) -> io::Result<Option<Vec<u8>>> {
        let file = match std::fs::File::open(path) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        let mut bytes = Vec::new();
        file.take(limit.saturating_add(1)).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > limit {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("{} exceeds {limit} bytes", path.display()),
            ));
        }
        Ok(Some(bytes))
    }

    /// Replace the file through a synced temporary file beside it, so a failure
    /// keeps the old contents. The parent directory must exist. On Unix only the
    /// user can read the file, which is how the temporary file is created.
    pub fn replace(path: &Path, bytes: &[u8]) -> io::Result<()> {
        let parent = path
            .parent()
            .ok_or_else(|| io::Error::other("a JSON file needs a parent directory"))?;
        let mut temporary = tempfile::NamedTempFile::new_in(parent)?;
        temporary.write_all(bytes)?;
        temporary.as_file().sync_all()?;
        temporary.persist(path)?;
        Ok(())
    }
}
