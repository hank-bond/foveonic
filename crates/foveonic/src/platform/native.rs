//! Native targets use the standard library's threads, locks, channels and file system directly.

pub mod thread {
    pub use std::thread::*;

    /// Operating-system threads are preempted, so long work needs no yields.
    #[inline(always)]
    pub fn yield_if_due() {}

    use crate::platform::Urgency;

    /// Ask the scheduler to treat the calling thread with this urgency. Only
    /// macOS has quality-of-service classes; elsewhere this does nothing.
    pub fn set_urgency(urgency: Urgency) {
        #[cfg(macos)]
        set_qos(match urgency {
            Urgency::Background => QOS_BACKGROUND,
            Urgency::Utility => QOS_UTILITY,
            Urgency::UserInitiated => QOS_USER_INITIATED,
        });
        #[cfg(not(macos))]
        let _ = urgency;
    }

    /// Lower a dedicated background thread. Linux children inherit their parent's niceness.
    pub fn lower_priority() {
        #[cfg(macos)]
        set_qos(QOS_BACKGROUND);
        #[cfg(linux)]
        {
            // Reused workers need no repeated scheduling calls.
            if PRIORITY_APPLIED.with(|applied| applied.replace(true)) {
                return;
            }
            unsafe extern "C" {
                fn getpriority(which: i32, who: u32) -> i32;
                fn setpriority(which: i32, who: u32, value: i32) -> i32;
            }
            unsafe {
                const PRIO_PROCESS: i32 = 0;
                const BACKGROUND_NICE: i32 = 10;
                // Pool threads may already inherit this value. Never add it twice.
                let inherited = getpriority(PRIO_PROCESS, 0);
                setpriority(PRIO_PROCESS, 0, inherited.max(BACKGROUND_NICE));
            }
        }
    }

    #[cfg(linux)]
    thread_local! {
        static PRIORITY_APPLIED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }

    #[cfg(macos)]
    pub(crate) const QOS_BACKGROUND: u32 = 0x09;
    #[cfg(macos)]
    pub(crate) const QOS_UTILITY: u32 = 0x11;
    #[cfg(macos)]
    pub(crate) const QOS_USER_INITIATED: u32 = 0x19;
    #[cfg(macos)]
    fn set_qos(class: u32) {
        unsafe extern "C" {
            fn pthread_set_qos_class_self_np(class: u32, relative_priority: i32) -> i32;
        }
        unsafe {
            pthread_set_qos_class_self_np(class, 0);
        }
    }
}

pub mod sync {
    pub use std::sync::{Condvar, Mutex, MutexGuard, OnceLock, RwLock, WaitTimeoutResult};

    /// A pause between polls for GPU completions. A native poll runs the
    /// completion callbacks itself, so the pause is a plain sleep and a wake
    /// does nothing.
    #[derive(Debug, Default)]
    pub struct PollPause;
    impl PollPause {
        pub fn wait(&self, interval: std::time::Duration) {
            std::thread::sleep(interval)
        }
        pub fn wake(&self) {}
    }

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

/// Bytes that change when the machine restarts, where the system reports them.
pub fn boot_id() -> Option<Vec<u8>> {
    #[cfg(macos)]
    return std::process::Command::new("/usr/sbin/sysctl")
        .args(["-n", "kern.boottime"])
        .output()
        .ok()
        .filter(|out| out.status.success())
        .map(|out| out.stdout);
    #[cfg(linux)]
    return std::fs::read("/proc/sys/kernel/random/boot_id").ok();
    #[cfg(not(any(macos, linux)))]
    None
}

/// Wait for a future, such as GPU or desktop-service work, on the calling thread.
pub fn block_on<F: std::future::Future>(future: F) -> F::Output {
    pollster::block_on(future)
}

/// Opens originals, reads what the file system records about them, and creates exports.
pub mod files {
    use std::io;
    use std::path::{Path, PathBuf};
    use std::time::UNIX_EPOCH;

    pub type File = std::fs::File;
    pub type NewFile = std::fs::File;

    pub use crate::platform::Metadata;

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
                .modified()
                .ok()
                .and_then(|modified| modified.duration_since(UNIX_EPOCH).ok()),
        })
    }
    pub fn canonicalize(path: &Path) -> io::Result<PathBuf> {
        path.canonicalize()
    }
    pub use crate::platform::Kind;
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

    /// Where the disk cache keeps its files.
    pub fn temporary_directory() -> Option<PathBuf> {
        Some(std::env::temp_dir())
    }

    /// An output written in a temporary folder beside its destination, so a
    /// failure leaves the destination as it was. Dropping it removes the folder.
    pub struct Staged {
        _folder: tempfile::TempDir,
        path: PathBuf,
    }
    pub fn stage(destination: &Path) -> io::Result<Staged> {
        let parent = destination
            .parent()
            .ok_or_else(|| io::Error::other("destination has no parent"))?;
        let name = destination
            .file_name()
            .ok_or_else(|| io::Error::other("destination has no filename"))?;
        let folder = tempfile::tempdir_in(parent)?;
        let path = folder.path().join(name);
        Ok(Staged {
            _folder: folder,
            path,
        })
    }
    impl Staged {
        /// Where to write the output.
        pub fn path(&self) -> &Path {
            &self.path
        }
        pub fn sync(&self) -> io::Result<()> {
            // Windows requires write access when flushing the completed output.
            File::options().write(true).open(&self.path)?.sync_all()
        }
        /// A replacement keeps the permissions of the file it replaces.
        pub fn keep_permissions(&self, destination: &Path) -> io::Result<()> {
            crate::file_permissions::keep_permissions(&self.path, destination)
        }
        /// Move the output to `destination`, replacing a file there only when `replace` is set.
        pub fn publish(self, destination: &Path, replace: bool) -> io::Result<()> {
            let temporary = tempfile::TempPath::try_from_path(&self.path)?;
            let published = if replace {
                temporary.persist(destination)
            } else {
                temporary.persist_noclobber(destination)
            };
            published.map_err(|error| error.error)
        }
    }
}

/// Small records, such as settings and editing recipes, kept as files.
pub mod storage {
    use std::io::{self, Read, Write};
    use std::path::Path;

    pub fn exists(path: &Path) -> io::Result<bool> {
        path.try_exists()
    }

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
    /// keeps the old contents. The parent directory must exist. A new file gets
    /// the permissions of an ordinary write and a replaced file keeps its own.
    pub fn replace(path: &Path, bytes: &[u8]) -> io::Result<()> {
        write(path, bytes, true)
    }

    /// Publish only if no other writer has created the record first.
    pub fn create(path: &Path, bytes: &[u8]) -> io::Result<()> {
        write(path, bytes, false)
    }

    fn write(path: &Path, bytes: &[u8], replace: bool) -> io::Result<()> {
        let mut temporary = crate::file_permissions::temporary_beside(path)?;
        temporary.write_all(bytes)?;
        temporary.as_file().sync_all()?;
        if replace {
            crate::file_permissions::keep_permissions(temporary.path(), path)?;
            temporary.persist(path)?;
        } else {
            temporary.persist_noclobber(path)?;
        }
        Ok(())
    }

    /// Remove the record. A record that is already gone is not an error.
    pub fn remove(path: &Path) -> io::Result<()> {
        match std::fs::remove_file(path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            result => result,
        }
    }
}
