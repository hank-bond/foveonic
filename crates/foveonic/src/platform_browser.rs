//! Spike: browser stand-ins for threads, blocking locks, channels and files, built on cooperative tasks.
//!
//! Everything runs on one thread, so the `Send` and `Sync` claims below are
//! sound only while the build has no worker threads.

use crate::cooperative;
use std::time::Duration;

/// Polling waits spin through this many event-loop turns before backing off,
/// so an active pipeline stays quick and an idle one stays cheap.
const QUICK_POLLS: u32 = 200;
const IDLE_POLL: Duration = Duration::from_millis(4);

/// Give way inside a polling wait. `attempt` counts polls since the wait began.
#[track_caller]
pub fn pause(attempt: u32) {
    if cooperative::current() == cooperative::HOST {
        panic!("the page's own call would block here; only a task can wait");
    }
    if attempt < QUICK_POLLS {
        cooperative::yield_turn();
    } else {
        cooperative::wait(Some(IDLE_POLL));
    }
}

fn wake_all(waiters: &std::sync::Mutex<Vec<u32>>) {
    let waiting = std::mem::take(&mut *waiters.lock().unwrap());
    for task in waiting {
        cooperative::wake(task);
    }
}
fn wait_among(waiters: &std::sync::Mutex<Vec<u32>>, timeout: Option<Duration>) {
    waiters.lock().unwrap().push(cooperative::current());
    cooperative::wait(timeout);
}

pub mod thread {
    use super::cooperative;
    use std::sync::Arc;
    pub use std::thread::{available_parallelism, current, panicking, Result};

    /// Scoped work runs inline when spawned. Callers fan work out to use more
    /// cores and collect results afterwards, so none waits on a sibling.
    pub fn scope<'env, F, T>(body: F) -> T
    where
        F: for<'scope> FnOnce(&'scope Scope<'scope, 'env>) -> T,
    {
        body(&Scope(std::marker::PhantomData))
    }
    pub struct Scope<'scope, 'env: 'scope>(std::marker::PhantomData<(&'scope (), &'env ())>);
    pub struct ScopedJoinHandle<'scope, T>(T, std::marker::PhantomData<&'scope ()>);
    impl<'scope> Scope<'scope, '_> {
        pub fn spawn<F: FnOnce() -> T + 'scope, T: 'scope>(
            &'scope self,
            body: F,
        ) -> ScopedJoinHandle<'scope, T> {
            ScopedJoinHandle(body(), std::marker::PhantomData)
        }
    }
    impl<T> ScopedJoinHandle<'_, T> {
        pub fn join(self) -> Result<T> {
            Ok(self.0)
        }
    }

    struct Outcome<T> {
        value: std::sync::Mutex<Option<T>>,
        joiners: std::sync::Mutex<Vec<u32>>,
    }
    pub struct JoinHandle<T>(Arc<Outcome<T>>);
    // SAFETY: the browser build runs every task on one thread.
    unsafe impl<T> Send for JoinHandle<T> {}
    unsafe impl<T> Sync for JoinHandle<T> {}
    impl<T> JoinHandle<T> {
        pub fn is_finished(&self) -> bool {
            self.0.value.lock().unwrap().is_some()
        }
        pub fn join(self) -> Result<T> {
            loop {
                if let Some(value) = self.0.value.lock().unwrap().take() {
                    return Ok(value);
                }
                super::wait_among(&self.0.joiners, None);
            }
        }
    }

    pub struct Builder {
        stack_bytes: usize,
    }
    impl Default for Builder {
        fn default() -> Self {
            Self::new()
        }
    }
    impl Builder {
        pub fn new() -> Self {
            Self {
                stack_bytes: cooperative::DEFAULT_STACK_BYTES,
            }
        }
        pub fn name(self, _name: String) -> Self {
            self
        }
        pub fn stack_size(mut self, bytes: usize) -> Self {
            self.stack_bytes = bytes;
            self
        }
        pub fn spawn<F: FnOnce() -> T + 'static, T: 'static>(
            self,
            body: F,
        ) -> std::io::Result<JoinHandle<T>> {
            let outcome = Arc::new(Outcome {
                value: std::sync::Mutex::new(None),
                joiners: std::sync::Mutex::new(Vec::new()),
            });
            let finished = outcome.clone();
            cooperative::start(self.stack_bytes, move || {
                let value = body();
                *finished.value.lock().unwrap() = Some(value);
                super::wake_all(&finished.joiners);
            });
            Ok(JoinHandle(outcome))
        }
    }
    pub fn spawn<F: FnOnce() -> T + 'static, T: 'static>(body: F) -> JoinHandle<T> {
        Builder::new().spawn(body).unwrap()
    }
    /// The page's own calls cannot sleep, so there this returns at once.
    pub fn sleep(duration: std::time::Duration) {
        if cooperative::current() == cooperative::HOST {
            return;
        }
        let until = web_time::Instant::now() + duration;
        loop {
            let now = web_time::Instant::now();
            if now >= until {
                return;
            }
            cooperative::wait(Some(until - now));
        }
    }
    pub fn yield_now() {
        if cooperative::current() != cooperative::HOST {
            cooperative::yield_turn();
        }
    }
}

pub mod sync {
    use super::cooperative;
    use std::ops::{Deref, DerefMut};
    use std::sync::{LockResult, TryLockError, TryLockResult};
    use std::time::Duration;

    /// A lock whose contended waiters give way instead of blocking the thread.
    #[derive(Default, Debug)]
    pub struct Mutex<T>(std::sync::Mutex<T>);
    // SAFETY: the browser build runs every task on one thread.
    unsafe impl<T> Send for Mutex<T> {}
    unsafe impl<T> Sync for Mutex<T> {}
    pub struct MutexGuard<'a, T> {
        guard: Option<std::sync::MutexGuard<'a, T>>,
        mutex: &'a Mutex<T>,
    }
    impl<T> Mutex<T> {
        pub const fn new(value: T) -> Self {
            Self(std::sync::Mutex::new(value))
        }
        #[track_caller]
        pub fn lock(&self) -> LockResult<MutexGuard<'_, T>> {
            let mut attempt = 0;
            loop {
                match self.try_lock() {
                    Ok(guard) => return Ok(guard),
                    Err(_) if cooperative::current() == cooperative::HOST => panic!(
                        "the page's own call needs a lock that a waiting task holds, at {}",
                        std::panic::Location::caller()
                    ),
                    Err(_) => super::pause(attempt),
                }
                attempt += 1;
            }
        }
        pub fn try_lock(&self) -> TryLockResult<MutexGuard<'_, T>> {
            let guard = match self.0.try_lock() {
                Ok(guard) => guard,
                Err(TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
                Err(TryLockError::WouldBlock) => return Err(TryLockError::WouldBlock),
            };
            Ok(MutexGuard {
                guard: Some(guard),
                mutex: self,
            })
        }
        pub fn into_inner(self) -> LockResult<T> {
            Ok(self
                .0
                .into_inner()
                .unwrap_or_else(std::sync::PoisonError::into_inner))
        }
        pub fn get_mut(&mut self) -> LockResult<&mut T> {
            Ok(self
                .0
                .get_mut()
                .unwrap_or_else(std::sync::PoisonError::into_inner))
        }
        pub fn is_poisoned(&self) -> bool {
            false
        }
        pub fn clear_poison(&self) {}
    }
    impl<T> From<T> for Mutex<T> {
        fn from(value: T) -> Self {
            Self::new(value)
        }
    }
    impl<T> Deref for MutexGuard<'_, T> {
        type Target = T;
        fn deref(&self) -> &T {
            self.guard.as_ref().unwrap()
        }
    }
    impl<T> DerefMut for MutexGuard<'_, T> {
        fn deref_mut(&mut self) -> &mut T {
            self.guard.as_mut().unwrap()
        }
    }

    pub struct WaitTimeoutResult(bool);
    impl WaitTimeoutResult {
        pub fn timed_out(&self) -> bool {
            self.0
        }
    }

    #[derive(Default)]
    pub struct Condvar {
        waiters: std::sync::Mutex<Vec<u32>>,
    }
    // SAFETY: the browser build runs every task on one thread.
    unsafe impl Send for Condvar {}
    unsafe impl Sync for Condvar {}
    impl Condvar {
        pub const fn new() -> Self {
            Self {
                waiters: std::sync::Mutex::new(Vec::new()),
            }
        }
        fn release_and_wait<'a, T>(
            &self,
            guard: MutexGuard<'a, T>,
            timeout: Option<Duration>,
        ) -> MutexGuard<'a, T> {
            let mutex = guard.mutex;
            drop(guard);
            super::wait_among(&self.waiters, timeout);
            mutex.lock().unwrap()
        }
        pub fn wait<'a, T>(&self, guard: MutexGuard<'a, T>) -> LockResult<MutexGuard<'a, T>> {
            Ok(self.release_and_wait(guard, None))
        }
        pub fn wait_while<'a, T>(
            &self,
            mut guard: MutexGuard<'a, T>,
            mut condition: impl FnMut(&mut T) -> bool,
        ) -> LockResult<MutexGuard<'a, T>> {
            while condition(&mut guard) {
                guard = self.release_and_wait(guard, None);
            }
            Ok(guard)
        }
        pub fn wait_timeout<'a, T>(
            &self,
            guard: MutexGuard<'a, T>,
            timeout: Duration,
        ) -> LockResult<(MutexGuard<'a, T>, WaitTimeoutResult)> {
            let began = web_time::Instant::now();
            let guard = self.release_and_wait(guard, Some(timeout));
            Ok((guard, WaitTimeoutResult(began.elapsed() >= timeout)))
        }
        pub fn wait_timeout_while<'a, T>(
            &self,
            mut guard: MutexGuard<'a, T>,
            timeout: Duration,
            mut condition: impl FnMut(&mut T) -> bool,
        ) -> LockResult<(MutexGuard<'a, T>, WaitTimeoutResult)> {
            let began = web_time::Instant::now();
            while condition(&mut guard) {
                let Some(left) = timeout.checked_sub(began.elapsed()) else {
                    return Ok((guard, WaitTimeoutResult(true)));
                };
                guard = self.release_and_wait(guard, Some(left));
            }
            Ok((guard, WaitTimeoutResult(false)))
        }
        pub fn notify_one(&self) {
            // Waits may wake spuriously, so waking every waiter is allowed.
            super::wake_all(&self.waiters)
        }
        pub fn notify_all(&self) {
            super::wake_all(&self.waiters)
        }
    }

    /// Standard channels whose blocking calls give way. Sends and disconnects
    /// wake waiting receivers.
    pub mod mpsc {
        pub use std::sync::mpsc::{
            RecvError, RecvTimeoutError, SendError, TryRecvError, TrySendError,
        };
        use std::sync::{mpsc, Arc, Mutex};
        use std::time::Duration;

        type Waiters = Arc<Mutex<Vec<u32>>>;
        struct WakeOnDrop(Waiters);
        impl Drop for WakeOnDrop {
            fn drop(&mut self) {
                super::super::wake_all(&self.0)
            }
        }

        pub struct Sender<T>(mpsc::Sender<T>, Arc<WakeOnDrop>);
        pub struct SyncSender<T>(mpsc::SyncSender<T>, Arc<WakeOnDrop>);
        pub struct Receiver<T>(mpsc::Receiver<T>, Waiters);
        // SAFETY: the browser build runs every task on one thread.
        unsafe impl<T> Send for Sender<T> {}
        unsafe impl<T> Sync for Sender<T> {}
        unsafe impl<T> Send for SyncSender<T> {}
        unsafe impl<T> Sync for SyncSender<T> {}
        unsafe impl<T> Send for Receiver<T> {}
        unsafe impl<T> Sync for Receiver<T> {}
        impl<T> Clone for Sender<T> {
            fn clone(&self) -> Self {
                Self(self.0.clone(), self.1.clone())
            }
        }
        impl<T> Clone for SyncSender<T> {
            fn clone(&self) -> Self {
                Self(self.0.clone(), self.1.clone())
            }
        }

        pub fn channel<T>() -> (Sender<T>, Receiver<T>) {
            let (sender, receiver) = mpsc::channel();
            let waiters = Waiters::default();
            (
                Sender(sender, Arc::new(WakeOnDrop(waiters.clone()))),
                Receiver(receiver, waiters),
            )
        }
        pub fn sync_channel<T>(capacity: usize) -> (SyncSender<T>, Receiver<T>) {
            let (sender, receiver) = mpsc::sync_channel(capacity);
            let waiters = Waiters::default();
            (
                SyncSender(sender, Arc::new(WakeOnDrop(waiters.clone()))),
                Receiver(receiver, waiters),
            )
        }
        impl<T> Sender<T> {
            pub fn send(&self, value: T) -> Result<(), SendError<T>> {
                let sent = self.0.send(value);
                super::super::wake_all(&self.1 .0);
                sent
            }
        }
        impl<T> SyncSender<T> {
            pub fn try_send(&self, value: T) -> Result<(), TrySendError<T>> {
                let sent = self.0.try_send(value);
                super::super::wake_all(&self.1 .0);
                sent
            }
            #[track_caller]
            pub fn send(&self, mut value: T) -> Result<(), SendError<T>> {
                let mut attempt = 0;
                loop {
                    match self.try_send(value) {
                        Ok(()) => return Ok(()),
                        Err(TrySendError::Disconnected(value)) => return Err(SendError(value)),
                        Err(TrySendError::Full(returned)) => value = returned,
                    }
                    super::super::pause(attempt);
                    attempt += 1;
                }
            }
        }
        impl<T> Receiver<T> {
            pub fn try_recv(&self) -> Result<T, TryRecvError> {
                self.0.try_recv()
            }
            pub fn try_iter(&self) -> mpsc::TryIter<'_, T> {
                self.0.try_iter()
            }
            pub fn recv(&self) -> Result<T, RecvError> {
                loop {
                    match self.0.try_recv() {
                        Ok(value) => return Ok(value),
                        Err(TryRecvError::Disconnected) => return Err(RecvError),
                        Err(TryRecvError::Empty) => super::super::wait_among(&self.1, None),
                    }
                }
            }
            pub fn recv_timeout(&self, timeout: Duration) -> Result<T, RecvTimeoutError> {
                let began = web_time::Instant::now();
                loop {
                    match self.0.try_recv() {
                        Ok(value) => return Ok(value),
                        Err(TryRecvError::Disconnected) => {
                            return Err(RecvTimeoutError::Disconnected)
                        }
                        Err(TryRecvError::Empty) => {}
                    }
                    let Some(left) = timeout.checked_sub(began.elapsed()) else {
                        return Err(RecvTimeoutError::Timeout);
                    };
                    super::super::wait_among(&self.1, Some(left));
                }
            }
            pub fn iter(&self) -> impl Iterator<Item = T> + '_ {
                std::iter::from_fn(|| self.recv().ok())
            }
        }
    }
}

/// Chosen browser files, addressed by the paths the page registered them under.
/// The page keeps the file handles and serves byte ranges on request.
pub mod files {
    use super::cooperative;
    use std::cell::RefCell;
    use std::collections::BTreeMap;
    use std::io::{Read, Seek, SeekFrom};
    use std::path::{Path, PathBuf};

    #[link(wasm_import_module = "foveonic_event_loop")]
    extern "C" {
        fn read_file(task: u32, file: u32, offset: f64, target: *mut u8, bytes: u32) -> i32;
    }

    #[derive(Clone, Copy)]
    pub struct Entry {
        pub handle: u32,
        pub length: u64,
        pub modified_milliseconds: u64,
    }
    thread_local! {
        static FILES: RefCell<BTreeMap<PathBuf, Entry>> = RefCell::default();
    }
    pub fn register(path: PathBuf, entry: Entry) {
        FILES.with_borrow_mut(|files| files.insert(path, entry));
    }
    fn missing(path: &Path) -> std::io::Error {
        std::io::Error::new(
            std::io::ErrorKind::NotFound,
            format!("{} is not a chosen file", path.display()),
        )
    }
    pub fn entry(path: &Path) -> std::io::Result<Entry> {
        FILES
            .with_borrow(|files| files.get(path).copied())
            .ok_or_else(|| missing(path))
    }
    pub fn is_folder(path: &Path) -> bool {
        FILES.with_borrow(|files| files.keys().any(|file| file.parent() == Some(path)))
    }
    pub fn list(folder: &Path) -> Vec<PathBuf> {
        FILES.with_borrow(|files| {
            files
                .keys()
                .filter(|file| file.parent() == Some(folder))
                .cloned()
                .collect()
        })
    }

    /// Reads byte ranges of a chosen file. Each read suspends the calling task.
    pub struct File {
        entry: Entry,
        position: u64,
    }
    pub fn open(path: &Path) -> std::io::Result<File> {
        Ok(File {
            entry: entry(path)?,
            position: 0,
        })
    }
    pub fn length(file: &File) -> std::io::Result<u64> {
        Ok(file.entry.length)
    }
    impl Read for File {
        fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
            let count = (buffer.len() as u64).min(self.entry.length.saturating_sub(self.position));
            if count == 0 {
                return Ok(0);
            }
            let task = cooperative::suspend();
            // SAFETY: the page writes at most `count` bytes into this buffer.
            let read = unsafe {
                read_file(
                    task,
                    self.entry.handle,
                    self.position as f64,
                    buffer.as_mut_ptr(),
                    count as u32,
                )
            };
            cooperative::resumed(task);
            if read < 0 {
                return Err(std::io::Error::other("the browser could not read the file"));
            }
            self.position += read as u64;
            Ok(read as usize)
        }
    }
    impl Seek for File {
        fn seek(&mut self, to: SeekFrom) -> std::io::Result<u64> {
            let position = match to {
                SeekFrom::Start(offset) => Some(offset),
                SeekFrom::End(offset) => self.entry.length.checked_add_signed(offset),
                SeekFrom::Current(offset) => self.position.checked_add_signed(offset),
            };
            self.position =
                position.ok_or_else(|| std::io::Error::other("seek before file start"))?;
            Ok(self.position)
        }
    }
}

/// Small named records kept by the page between visits.
pub mod storage {
    #[link(wasm_import_module = "foveonic_event_loop")]
    extern "C" {
        // Returns the record's byte length and holds it for `store_read`, or a negative value.
        fn store_length(key: *const u8, key_bytes: u32) -> i32;
        fn store_read(target: *mut u8);
        fn store_write(key: *const u8, key_bytes: u32, value: *const u8, value_bytes: u32) -> i32;
    }
    pub fn get(key: &str) -> Option<Vec<u8>> {
        // SAFETY: the page reads the key and then fills exactly the length it reported.
        unsafe {
            let length = store_length(key.as_ptr(), key.len() as u32);
            if length < 0 {
                return None;
            }
            let mut bytes = vec![0; length as usize];
            store_read(bytes.as_mut_ptr());
            Some(bytes)
        }
    }
    pub fn put(key: &str, value: &[u8]) -> std::io::Result<()> {
        // SAFETY: the page only reads the two byte ranges.
        let stored = unsafe {
            store_write(
                key.as_ptr(),
                key.len() as u32,
                value.as_ptr(),
                value.len() as u32,
            )
        };
        if stored < 0 {
            return Err(std::io::Error::other(
                "the browser refused to store the record",
            ));
        }
        Ok(())
    }
}
