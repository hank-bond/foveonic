//! Runs spawned threads as cooperative tasks on a browser's single thread.
//!
//! Each task is a separate suspendable call into the module with its own stack
//! region. A task gives way where it would block, and at a priority checkpoint
//! once it has run for a whole time slice. A task must not suspend while it
//! holds a lock: the page's own calls cannot wait, so they would find it held.
//! Time-slice yields are skipped while a lock is held, and a blocking wait under
//! a lock is reported to the page's console with its location.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

/// Matches the default stack of a spawned native thread.
pub const DEFAULT_STACK_BYTES: usize = 2 * 1024 * 1024;
const STACK_ALIGNMENT: usize = 16;
/// The page's own calls, such as drawing a frame, are not a task and cannot wait.
pub const HOST: u32 = 0;
/// How long a task runs before a checkpoint gives the page a turn. Half a
/// 60 Hz frame leaves the page time to draw.
const TIME_SLICE: Duration = Duration::from_millis(8);

#[link(wasm_import_module = "foveonic_event_loop")]
extern "C" {
    fn turn(task: u32);
    fn park(task: u32, timeout_milliseconds: f64);
    fn unpark(task: u32);
    fn restore_stack(task: u32);
    fn spawn(task: u32, stack_bytes: u32);
}

static CURRENT: AtomicU32 = AtomicU32::new(HOST);
static NEXT: AtomicU32 = AtomicU32::new(1);
/// Locks held now. Only the running task can hold one, since none suspends holding it.
static HELD_LOCKS: AtomicU32 = AtomicU32::new(0);
thread_local! {
    static BODIES: RefCell<HashMap<u32, Box<dyn FnOnce()>>> = RefCell::default();
    /// When a task last returned control to the page. Wakes resume tasks as
    /// microtasks, which give the page no turn, so only `yield_turn` restarts it.
    static SLICE_BEGAN: Cell<Option<web_time::Instant>> = const { Cell::new(None) };
    /// Every task-local in use, so a finished task's values can be dropped.
    static TASK_LOCALS: RefCell<Vec<&'static dyn Forget>> = RefCell::default();
}

/// The running task, or `HOST` outside any task.
pub fn current() -> u32 {
    CURRENT.load(Ordering::Relaxed)
}

pub(super) fn lock_acquired() {
    HELD_LOCKS.fetch_add(1, Ordering::Relaxed);
}
pub(super) fn lock_released() {
    HELD_LOCKS.fetch_sub(1, Ordering::Relaxed);
}

/// Mark the running task as about to wait in a suspending import. Pass the
/// result to that import and then to `resumed`.
#[track_caller]
pub(super) fn suspend() -> u32 {
    assert_task();
    let held = HELD_LOCKS.load(Ordering::Relaxed);
    if held > 0 {
        super::page::report_error(&format!(
            "a task waits while holding {held} lock(s), at {}",
            std::panic::Location::caller()
        ));
    }
    CURRENT.swap(HOST, Ordering::Relaxed)
}

/// Restores this task's stack pointer and identity. Call it directly after the
/// suspending import returns, before any other call can allocate stack.
/// Inlined so that it has no frame of its own on the host stack it starts on.
#[inline(always)]
pub(super) fn resumed(task: u32) {
    // SAFETY: the import only assigns the stack pointer saved for this task.
    unsafe { restore_stack(task) };
    CURRENT.store(task, Ordering::Relaxed);
}

/// The page's own calls cannot suspend, so only a task can wait.
#[track_caller]
pub fn assert_task() {
    assert_ne!(
        current(),
        HOST,
        "the page's own call would block; only a task can wait"
    );
}

/// Let the browser run one event-loop turn, then continue.
#[track_caller]
pub fn yield_turn() {
    let task = suspend();
    // SAFETY: the import suspends this call stack and returns on a later turn.
    unsafe { turn(task) };
    resumed(task);
    SLICE_BEGAN.set(Some(web_time::Instant::now()));
}

/// Give the page a turn if this task has run for a whole time slice and holds no lock.
#[track_caller]
pub fn yield_if_due() {
    if current() == HOST || HELD_LOCKS.load(Ordering::Relaxed) > 0 {
        return;
    }
    if SLICE_BEGAN
        .get()
        .is_none_or(|began| began.elapsed() >= TIME_SLICE)
    {
        yield_turn();
    }
}

/// Wait until another task wakes this one or the timeout passes. Wakes can be
/// spurious, so callers recheck their condition.
#[track_caller]
pub fn wait(timeout: Option<Duration>) {
    let task = suspend();
    let milliseconds = timeout.map_or(-1., |timeout| timeout.as_secs_f64() * 1000.);
    // SAFETY: the import suspends this call stack until woken or timed out.
    unsafe { park(task, milliseconds) };
    resumed(task);
}

/// Wake a task waiting in `wait`. Waking the host or a running task does nothing.
pub fn wake(task: u32) {
    // SAFETY: the import resolves a pending wait if one exists.
    unsafe { unpark(task) }
}

/// Start a task. It first runs after the caller next gives way or returns to the page.
pub fn start(stack_bytes: usize, body: impl FnOnce() + 'static) -> u32 {
    let task = NEXT.fetch_add(1, Ordering::Relaxed);
    BODIES.with_borrow_mut(|bodies| bodies.insert(task, Box::new(body)));
    // SAFETY: the import schedules `foveonic_task_run` on a fresh stack.
    unsafe { spawn(task, stack_bytes as u32) };
    task
}

/// The page enters a task here through a suspendable call on the task's own stack.
#[no_mangle]
pub extern "C" fn foveonic_task_run(task: u32) {
    CURRENT.store(task, Ordering::Relaxed);
    let body = BODIES.with_borrow_mut(|bodies| bodies.remove(&task));
    if let Some(body) = body {
        body();
    }
    let locals = TASK_LOCALS.with_borrow(Vec::clone);
    for local in locals {
        local.forget(task);
    }
    CURRENT.store(HOST, Ordering::Relaxed);
}

/// A task-local that drops a finished task's value.
trait Forget {
    fn forget(&self, task: u32);
}

/// A value each task sees its own copy of, standing in for a thread-local.
/// A task's value is dropped when the task finishes.
pub struct TaskLocal<T> {
    values: RefCell<HashMap<u32, T>>,
    registered: Cell<bool>,
}
// SAFETY: the browser build has no worker threads; see the module notes in `browser`.
unsafe impl<T> Sync for TaskLocal<T> {}
unsafe impl<T> Send for TaskLocal<T> {}
impl<T: Clone + Default + 'static> TaskLocal<T> {
    pub fn get(&self) -> T {
        self.values
            .borrow()
            .get(&current())
            .cloned()
            .unwrap_or_default()
    }
    /// Store a value and return the one it replaces.
    pub fn replace(&'static self, value: T) -> T {
        if !self.registered.replace(true) {
            TASK_LOCALS.with_borrow_mut(|locals| locals.push(self));
        }
        self.values
            .borrow_mut()
            .insert(current(), value)
            .unwrap_or_default()
    }
}
impl<T> Forget for TaskLocal<T> {
    fn forget(&self, task: u32) {
        // Dropped after the borrow ends, in case the value's drop reads a task-local.
        let value = self.values.borrow_mut().remove(&task);
        drop(value);
    }
}
impl<T> Default for TaskLocal<T> {
    fn default() -> Self {
        Self {
            values: RefCell::default(),
            registered: Cell::new(false),
        }
    }
}

/// Returns the top of a new stack region, since stacks grow downward.
#[no_mangle]
pub extern "C" fn foveonic_stack_alloc(bytes: u32) -> u32 {
    let layout = std::alloc::Layout::from_size_align(bytes as usize, STACK_ALIGNMENT).unwrap();
    // SAFETY: the layout has a nonzero size.
    let base = unsafe { std::alloc::alloc(layout) };
    assert!(!base.is_null(), "no memory for a task stack");
    base as u32 + bytes
}

#[no_mangle]
pub extern "C" fn foveonic_stack_free(top: u32, bytes: u32) {
    let layout = std::alloc::Layout::from_size_align(bytes as usize, STACK_ALIGNMENT).unwrap();
    // SAFETY: `foveonic_stack_alloc` returned this region with the same layout.
    unsafe { std::alloc::dealloc((top - bytes) as *mut u8, layout) }
}
