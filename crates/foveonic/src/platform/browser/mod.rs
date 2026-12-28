//! Browser stand-ins for threads, blocking locks, channels, files and records, built on cooperative tasks.
//!
//! The browser build has no worker threads ([`super::Threads::Cooperative`]):
//! every task runs on the page's one thread. That is what makes the `Send` and
//! `Sync` claims below sound, since no value is ever reached from two threads.
//!
//! A task gives way only where it would block, or at a priority checkpoint once
//! its time slice is spent. Every wait parks the task until something wakes it.
//! No task suspends while it holds a lock (see [`cooperative`]), so the page's
//! own calls, such as drawing a frame, never find a lock held.

// The `Send` and `Sync` claims below hold only while memory cannot be shared
// between threads.
#[cfg(target_feature = "atomics")]
compile_error!(
    "the browser stand-ins assume no worker threads; replace them before enabling atomics"
);

mod cooperative;
pub mod page;

use std::time::Duration;

/// Tasks parked until a change they wait for. Wakes can be spurious, so
/// a woken task rechecks its condition.
#[derive(Default, Debug)]
pub struct Waiters(std::sync::Mutex<Vec<u32>>);
impl Waiters {
    pub const fn new() -> Self {
        Self(std::sync::Mutex::new(Vec::new()))
    }
    /// Park the running task until woken or until `timeout` passes.
    #[track_caller]
    pub fn wait(&self, timeout: Option<Duration>) {
        Self::wait_any(&[self], timeout);
    }
    /// Park the running task until any of `lists` wakes it or until `timeout` passes.
    #[track_caller]
    pub fn wait_any(lists: &[&Self], timeout: Option<Duration>) {
        cooperative::assert_task();
        let task = cooperative::current();
        for list in lists {
            list.0.lock().unwrap().push(task);
        }
        cooperative::wait(timeout);
        // Lists that did not wake this task, or a timeout, leave it listed.
        for list in lists {
            list.0.lock().unwrap().retain(|&waiting| waiting != task);
        }
    }
    pub fn wake_all(&self) {
        let waiting = std::mem::take(&mut *self.0.lock().unwrap());
        for task in waiting {
            cooperative::wake(task);
        }
    }
}

/// A page has no process identifier.
pub fn process_id() -> u32 {
    0
}

/// A page cannot see when its machine started.
pub fn boot_id() -> Option<Vec<u8>> {
    None
}

/// Browser futures resolve on the event loop, so the wait gives way each turn.
/// Only a task can wait, since the page's own calls cannot suspend.
#[track_caller]
pub fn block_on<F: std::future::Future>(future: F) -> F::Output {
    cooperative::assert_task();
    let mut future = std::pin::pin!(future);
    let mut context = std::task::Context::from_waker(std::task::Waker::noop());
    loop {
        if let std::task::Poll::Ready(output) = future.as_mut().poll(&mut context) {
            return output;
        }
        cooperative::yield_turn();
    }
}

pub mod thread {
    use super::cooperative;
    pub use cooperative::TaskLocal;
    use std::sync::Arc;
    pub use std::thread::{available_parallelism, current, panicking, Result};

    /// Give way to the page if this task has run for its whole time slice.
    /// Priority checkpoints call this, so long processing keeps the page responsive.
    #[track_caller]
    pub fn yield_if_due() {
        cooperative::yield_if_due();
    }

    use crate::platform::Urgency;
    /// Tasks share the page's thread, which the page schedules.
    pub fn set_urgency(_urgency: Urgency) {}
    pub fn lower_priority() {}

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
        joiners: super::Waiters,
    }
    pub struct JoinHandle<T>(Arc<Outcome<T>>);
    // SAFETY: the browser build has no worker threads; see the module notes.
    unsafe impl<T> Send for JoinHandle<T> {}
    unsafe impl<T> Sync for JoinHandle<T> {}
    impl<T> JoinHandle<T> {
        pub fn is_finished(&self) -> bool {
            self.0.value.lock().unwrap().is_some()
        }
        #[track_caller]
        pub fn join(self) -> Result<T> {
            loop {
                if let Some(value) = self.0.value.lock().unwrap().take() {
                    return Ok(value);
                }
                self.0.joiners.wait(None);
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
                joiners: super::Waiters::new(),
            });
            let finished = outcome.clone();
            cooperative::start(self.stack_bytes, move || {
                let value = body();
                *finished.value.lock().unwrap() = Some(value);
                finished.joiners.wake_all();
            });
            Ok(JoinHandle(outcome))
        }
    }
    pub fn spawn<F: FnOnce() -> T + 'static, T: 'static>(body: F) -> JoinHandle<T> {
        Builder::new().spawn(body).unwrap()
    }
    /// Only a task can sleep, since the page's own calls cannot suspend.
    #[track_caller]
    pub fn sleep(duration: std::time::Duration) {
        cooperative::assert_task();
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
    pub use super::Waiters;
    use std::ops::{Deref, DerefMut};
    use std::sync::{LockResult, TryLockError, TryLockResult};
    use std::time::Duration;

    /// A pause between polls for GPU completions. Completion callbacks run
    /// only between the page's turns, and a timer cannot wake sooner than
    /// about a millisecond, or 4 ms once timers nest, so the pause parks until
    /// a completion wakes it, with the interval as a fallback.
    #[derive(Debug, Default)]
    pub struct PollPause(Waiters);
    impl PollPause {
        #[track_caller]
        pub fn wait(&self, interval: Duration) {
            self.0.wait(Some(interval));
        }
        pub fn wake(&self) {
            self.0.wake_all();
        }
    }

    /// Take a lock through `attempt`, parking on `waiters` while another task holds it.
    #[track_caller]
    fn acquire<G>(waiters: &Waiters, mut attempt: impl FnMut() -> Option<G>) -> G {
        loop {
            if let Some(guard) = attempt() {
                return guard;
            }
            // No task suspends while it holds a lock, so the page's own calls
            // can only meet one they hold themselves.
            assert_ne!(
                cooperative::current(),
                cooperative::HOST,
                "the page's own call met a lock it already holds, at {}",
                std::panic::Location::caller()
            );
            waiters.wait(None);
        }
    }

    /// The guard `try_lock` gives, or `None` when the lock is held. Poisoning is ignored.
    fn taken<G>(attempt: Result<G, TryLockError<G>>) -> Option<G> {
        match attempt {
            Ok(guard) => Some(guard),
            Err(TryLockError::Poisoned(poisoned)) => Some(poisoned.into_inner()),
            Err(TryLockError::WouldBlock) => None,
        }
    }

    /// A lock whose contended waiters park until it is released.
    #[derive(Default, Debug)]
    pub struct Mutex<T> {
        value: std::sync::Mutex<T>,
        waiters: super::Waiters,
    }
    // SAFETY: the browser build has no worker threads; see the module notes.
    unsafe impl<T> Send for Mutex<T> {}
    unsafe impl<T> Sync for Mutex<T> {}
    pub struct MutexGuard<'a, T> {
        guard: Option<std::sync::MutexGuard<'a, T>>,
        mutex: &'a Mutex<T>,
    }
    impl<T> Mutex<T> {
        pub const fn new(value: T) -> Self {
            Self {
                value: std::sync::Mutex::new(value),
                waiters: super::Waiters::new(),
            }
        }
        #[track_caller]
        pub fn lock(&self) -> LockResult<MutexGuard<'_, T>> {
            Ok(acquire(&self.waiters, || self.try_lock().ok()))
        }
        pub fn try_lock(&self) -> TryLockResult<MutexGuard<'_, T>> {
            let guard = taken(self.value.try_lock()).ok_or(TryLockError::WouldBlock)?;
            cooperative::lock_acquired();
            Ok(MutexGuard {
                guard: Some(guard),
                mutex: self,
            })
        }
        pub fn into_inner(self) -> LockResult<T> {
            Ok(self
                .value
                .into_inner()
                .unwrap_or_else(std::sync::PoisonError::into_inner))
        }
        pub fn get_mut(&mut self) -> LockResult<&mut T> {
            Ok(self
                .value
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
    impl<T> Drop for MutexGuard<'_, T> {
        fn drop(&mut self) {
            drop(self.guard.take());
            cooperative::lock_released();
            self.mutex.waiters.wake_all();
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

    /// A reader-writer lock whose contended callers park until it is released.
    #[derive(Default, Debug)]
    pub struct RwLock<T> {
        value: std::sync::RwLock<T>,
        waiters: super::Waiters,
    }
    // SAFETY: the browser build has no worker threads; see the module notes.
    unsafe impl<T> Send for RwLock<T> {}
    unsafe impl<T> Sync for RwLock<T> {}
    /// Holds a read or write guard and wakes the lock's waiters when dropped.
    pub struct RwLockGuard<'a, G> {
        guard: Option<G>,
        waiters: &'a super::Waiters,
    }
    pub type RwLockReadGuard<'a, T> = RwLockGuard<'a, std::sync::RwLockReadGuard<'a, T>>;
    pub type RwLockWriteGuard<'a, T> = RwLockGuard<'a, std::sync::RwLockWriteGuard<'a, T>>;
    impl<T> RwLock<T> {
        pub const fn new(value: T) -> Self {
            Self {
                value: std::sync::RwLock::new(value),
                waiters: super::Waiters::new(),
            }
        }
        fn guard<G>(
            &self,
            attempt: Result<G, TryLockError<G>>,
        ) -> TryLockResult<RwLockGuard<'_, G>> {
            let guard = taken(attempt).ok_or(TryLockError::WouldBlock)?;
            cooperative::lock_acquired();
            Ok(RwLockGuard {
                guard: Some(guard),
                waiters: &self.waiters,
            })
        }
        pub fn try_read(&self) -> TryLockResult<RwLockReadGuard<'_, T>> {
            self.guard(self.value.try_read())
        }
        pub fn try_write(&self) -> TryLockResult<RwLockWriteGuard<'_, T>> {
            self.guard(self.value.try_write())
        }
        #[track_caller]
        pub fn read(&self) -> LockResult<RwLockReadGuard<'_, T>> {
            Ok(acquire(&self.waiters, || self.try_read().ok()))
        }
        #[track_caller]
        pub fn write(&self) -> LockResult<RwLockWriteGuard<'_, T>> {
            Ok(acquire(&self.waiters, || self.try_write().ok()))
        }
    }
    impl<G> Drop for RwLockGuard<'_, G> {
        fn drop(&mut self) {
            drop(self.guard.take());
            cooperative::lock_released();
            self.waiters.wake_all();
        }
    }
    impl<G: Deref> Deref for RwLockGuard<'_, G> {
        type Target = G::Target;
        fn deref(&self) -> &G::Target {
            self.guard.as_ref().unwrap()
        }
    }
    impl<G: DerefMut> DerefMut for RwLockGuard<'_, G> {
        fn deref_mut(&mut self) -> &mut G::Target {
            self.guard.as_mut().unwrap()
        }
    }

    /// A cell set once, whose initializer may suspend. A task that finds
    /// another's initializer running parks until the value is set, where the
    /// standard cell would panic because the build has no threads to block.
    pub struct OnceLock<T> {
        value: std::sync::OnceLock<T>,
        initializing: std::cell::Cell<bool>,
        waiters: super::Waiters,
    }
    // SAFETY: the browser build has no worker threads; see the module notes.
    unsafe impl<T> Send for OnceLock<T> {}
    unsafe impl<T> Sync for OnceLock<T> {}
    impl<T> Default for OnceLock<T> {
        fn default() -> Self {
            Self::new()
        }
    }
    impl<T: Clone> Clone for OnceLock<T> {
        fn clone(&self) -> Self {
            Self {
                value: self.value.clone(),
                ..Self::new()
            }
        }
    }
    /// Lets the next caller initialize, even if this initializer panicked.
    struct Initializing<'a, T>(&'a OnceLock<T>);
    impl<T> Drop for Initializing<'_, T> {
        fn drop(&mut self) {
            self.0.initializing.set(false);
            self.0.waiters.wake_all();
        }
    }
    impl<T> OnceLock<T> {
        pub const fn new() -> Self {
            Self {
                value: std::sync::OnceLock::new(),
                initializing: std::cell::Cell::new(false),
                waiters: super::Waiters::new(),
            }
        }
        pub fn get(&self) -> Option<&T> {
            self.value.get()
        }
        pub fn set(&self, value: T) -> Result<(), T> {
            if self.initializing.get() {
                return Err(value);
            }
            self.value.set(value)
        }
        #[track_caller]
        pub fn get_or_init(&self, init: impl FnOnce() -> T) -> &T {
            loop {
                if let Some(value) = self.value.get() {
                    return value;
                }
                if !self.initializing.replace(true) {
                    let _initializing = Initializing(self);
                    let _ = self.value.set(init());
                    return self.value.get().unwrap();
                }
                assert_ne!(
                    cooperative::current(),
                    cooperative::HOST,
                    "the page's own call met a value another task is initializing, at {}",
                    std::panic::Location::caller()
                );
                self.waiters.wait(None);
            }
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
        waiters: super::Waiters,
    }
    // SAFETY: the browser build has no worker threads; see the module notes.
    unsafe impl Send for Condvar {}
    unsafe impl Sync for Condvar {}
    impl Condvar {
        pub const fn new() -> Self {
            Self {
                waiters: super::Waiters::new(),
            }
        }
        #[track_caller]
        fn release_and_wait<'a, T>(
            &self,
            guard: MutexGuard<'a, T>,
            timeout: Option<Duration>,
        ) -> MutexGuard<'a, T> {
            let mutex = guard.mutex;
            drop(guard);
            self.waiters.wait(timeout);
            mutex.lock().unwrap()
        }
        #[track_caller]
        pub fn wait<'a, T>(&self, guard: MutexGuard<'a, T>) -> LockResult<MutexGuard<'a, T>> {
            Ok(self.release_and_wait(guard, None))
        }
        #[track_caller]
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
        #[track_caller]
        pub fn wait_timeout<'a, T>(
            &self,
            guard: MutexGuard<'a, T>,
            timeout: Duration,
        ) -> LockResult<(MutexGuard<'a, T>, WaitTimeoutResult)> {
            let began = web_time::Instant::now();
            let guard = self.release_and_wait(guard, Some(timeout));
            Ok((guard, WaitTimeoutResult(began.elapsed() >= timeout)))
        }
        #[track_caller]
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
            self.waiters.wake_all()
        }
        pub fn notify_all(&self) {
            self.waiters.wake_all()
        }
    }

    /// Standard channels whose blocking calls park the task. Sends, receives
    /// and disconnects wake the channel's waiters, which recheck.
    pub mod mpsc {
        pub use std::sync::mpsc::{
            RecvError, RecvTimeoutError, SendError, TryRecvError, TrySendError,
        };
        use std::sync::{mpsc, Arc};
        use std::time::Duration;

        type Waiters = Arc<super::super::Waiters>;
        struct WakeOnDrop(Waiters);
        impl Drop for WakeOnDrop {
            fn drop(&mut self) {
                self.0.wake_all()
            }
        }

        pub struct Sender<T>(mpsc::Sender<T>, Arc<WakeOnDrop>);
        pub struct SyncSender<T>(mpsc::SyncSender<T>, Arc<WakeOnDrop>);
        pub struct Receiver<T>(mpsc::Receiver<T>, Waiters);
        // SAFETY: the browser build has no worker threads; see the module notes.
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

        /// Park for up to `interval`, or until `receiver`'s channel changes.
        #[track_caller]
        pub fn pause_for<T>(receiver: &Receiver<T>, interval: Duration) {
            receiver.1.wait(Some(interval));
        }

        impl<T> Sender<T> {
            pub fn send(&self, value: T) -> Result<(), SendError<T>> {
                let sent = self.0.send(value);
                self.1 .0.wake_all();
                sent
            }
        }
        impl<T> SyncSender<T> {
            pub fn try_send(&self, value: T) -> Result<(), TrySendError<T>> {
                let sent = self.0.try_send(value);
                // Only a send changes what waiters see. Waking on a full channel
                // would let two blocked senders wake each other without end.
                if sent.is_ok() {
                    self.1 .0.wake_all();
                }
                sent
            }
            #[track_caller]
            pub fn send(&self, mut value: T) -> Result<(), SendError<T>> {
                loop {
                    match self.try_send(value) {
                        Ok(()) => return Ok(()),
                        Err(TrySendError::Disconnected(value)) => return Err(SendError(value)),
                        Err(TrySendError::Full(returned)) => value = returned,
                    }
                    self.1 .0.wait(None);
                }
            }
        }
        /// A sender waiting on a full channel learns of the disconnect. It runs
        /// only after this task gives way, by which time the receiver is gone.
        impl<T> Drop for Receiver<T> {
            fn drop(&mut self) {
                self.1.wake_all();
            }
        }
        impl<T> Receiver<T> {
            /// A full bounded channel's sender waits for this receive.
            fn received(&self, value: T) -> T {
                self.1.wake_all();
                value
            }
            pub fn try_recv(&self) -> Result<T, TryRecvError> {
                self.0.try_recv().map(|value| self.received(value))
            }
            pub fn try_iter(&self) -> impl Iterator<Item = T> + '_ {
                std::iter::from_fn(|| self.try_recv().ok())
            }
            #[track_caller]
            pub fn recv(&self) -> Result<T, RecvError> {
                loop {
                    match self.try_recv() {
                        Ok(value) => return Ok(value),
                        Err(TryRecvError::Disconnected) => return Err(RecvError),
                        Err(TryRecvError::Empty) => self.1.wait(None),
                    }
                }
            }
            #[track_caller]
            pub fn recv_timeout(&self, timeout: Duration) -> Result<T, RecvTimeoutError> {
                let began = web_time::Instant::now();
                loop {
                    match self.try_recv() {
                        Ok(value) => return Ok(value),
                        Err(TryRecvError::Disconnected) => {
                            return Err(RecvTimeoutError::Disconnected)
                        }
                        Err(TryRecvError::Empty) => {}
                    }
                    let Some(left) = timeout.checked_sub(began.elapsed()) else {
                        return Err(RecvTimeoutError::Timeout);
                    };
                    self.1.wait(Some(left));
                }
            }
            pub fn iter(&self) -> impl Iterator<Item = T> + '_ {
                std::iter::from_fn(|| self.recv().ok())
            }
        }
    }
}

/// Files the page chose, addressed by the paths it registered them under, and
/// exports the page offers as downloads.
pub mod files {
    use super::page;
    use std::io::{self, Read, Seek, SeekFrom, Write};
    use std::path::{Path, PathBuf};
    use std::time::Duration;

    /// Where exports go. The page offers each one as a download named after its file.
    pub const DOWNLOADS: &str = "/downloads";

    pub use crate::platform::Metadata;

    pub fn metadata(path: &Path) -> io::Result<Metadata> {
        if let Some(file) = page::chosen(path) {
            return Ok(Metadata {
                is_file: true,
                is_folder: false,
                length: file.length,
                modified: Some(Duration::from_millis(file.modified_milliseconds)),
            });
        }
        if path == Path::new(DOWNLOADS) || page::is_folder(path) {
            return Ok(Metadata {
                is_file: false,
                is_folder: true,
                length: 0,
                modified: None,
            });
        }
        Err(page::missing(path))
    }
    /// A chosen file's registered path is its only location.
    pub fn canonicalize(path: &Path) -> io::Result<PathBuf> {
        metadata(path).map(|_| path.to_owned())
    }
    pub use crate::platform::Kind;
    /// Entries directly inside `folder`, in no particular order: chosen files
    /// and the folders that hold them.
    pub fn list(folder: &Path) -> io::Result<Vec<(PathBuf, Kind)>> {
        Ok(page::listed(folder))
    }
    /// The page has no files shared with other processes to lock.
    pub fn try_lock_exclusive(_file: &std::fs::File) -> io::Result<()> {
        Err(io::ErrorKind::Unsupported.into())
    }
    pub fn lock_contended(error: &io::Error) -> bool {
        error.kind() == io::ErrorKind::WouldBlock
    }
    /// Folders exist only as chosen folders, the folders that hold chosen files, and downloads.
    pub fn create_dir(_path: &Path) -> io::Result<()> {
        Ok(())
    }
    pub fn create_dir_all(_path: &Path) -> io::Result<()> {
        Ok(())
    }

    /// Reads byte ranges of a chosen file. Each read suspends the calling task.
    pub struct File {
        file: page::Chosen,
        position: u64,
    }
    pub fn open(path: &Path) -> io::Result<File> {
        Ok(File {
            file: page::chosen(path).ok_or_else(|| page::missing(path))?,
            position: 0,
        })
    }
    pub fn length(file: &File) -> io::Result<u64> {
        Ok(file.file.length)
    }
    impl Read for File {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            let read = page::read(&self.file, self.position, buffer)?;
            self.position += read as u64;
            Ok(read)
        }
    }
    impl Seek for File {
        fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
            let position = match to {
                SeekFrom::Start(offset) => Some(offset),
                SeekFrom::End(offset) => self.file.length.checked_add_signed(offset),
                SeekFrom::Current(offset) => self.position.checked_add_signed(offset),
            };
            self.position = position.ok_or_else(|| io::Error::other("seek before file start"))?;
            Ok(self.position)
        }
    }

    /// An export held in memory until `finish` hands it to the page as a download.
    pub struct NewFile {
        path: PathBuf,
        bytes: io::Cursor<Vec<u8>>,
    }
    pub fn create_new(path: &Path) -> io::Result<NewFile> {
        Ok(NewFile {
            path: path.to_owned(),
            bytes: io::Cursor::new(Vec::new()),
        })
    }
    pub fn finish(file: NewFile) -> io::Result<()> {
        page::download_file(&file.path, file.bytes.get_ref())
    }

    /// The page has no file system for a disk cache.
    pub fn temporary_directory() -> Option<PathBuf> {
        None
    }

    /// A download arrives whole, so an output is written at its destination
    /// and needs no staging.
    pub struct Staged {
        path: PathBuf,
    }
    pub fn stage(destination: &Path) -> io::Result<Staged> {
        Ok(Staged {
            path: destination.to_owned(),
        })
    }
    impl Staged {
        pub fn path(&self) -> &Path {
            &self.path
        }
        pub fn sync(&self) -> io::Result<()> {
            Ok(())
        }
        pub fn keep_permissions(&self, _destination: &Path) -> io::Result<()> {
            Ok(())
        }
        /// The download was offered when the file was finished.
        pub fn publish(self, _destination: &Path, _replace: bool) -> io::Result<()> {
            Ok(())
        }
    }
    impl Write for NewFile {
        fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
            self.bytes.write(buffer)
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    impl Seek for NewFile {
        fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
            self.bytes.seek(to)
        }
    }
}

/// Small records, such as settings and editing recipes, under their native
/// paths. The page keeps each in page storage or in the chosen folder.
pub mod storage {
    use super::page;
    use std::io;
    use std::path::Path;

    pub fn exists(path: &Path) -> io::Result<bool> {
        Ok(page::stored(&path.to_string_lossy())?.is_some())
    }

    pub fn read(path: &Path, limit: u64) -> io::Result<Option<Vec<u8>>> {
        let Some(bytes) = page::stored(&path.to_string_lossy())? else {
            return Ok(None);
        };
        if bytes.len() as u64 > limit {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("{} exceeds {limit} bytes", path.display()),
            ));
        }
        Ok(Some(bytes))
    }
    // The page owns the chosen records and updates them without suspending.
    pub fn create(path: &Path, bytes: &[u8]) -> io::Result<()> {
        if exists(path)? {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        replace(path, bytes)
    }
    pub fn replace(path: &Path, bytes: &[u8]) -> io::Result<()> {
        page::store(&path.to_string_lossy(), bytes)
    }
    pub fn remove(path: &Path) -> io::Result<()> {
        page::forget(&path.to_string_lossy())
    }
}
