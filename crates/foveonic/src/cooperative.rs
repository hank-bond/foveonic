//! Spike: runs spawned threads as cooperative tasks on a browser's single thread.
//!
//! Each task is a separate suspendable call into the module with its own stack
//! region. A task gives way only where it would block, so shared state needs no
//! atomic access, but a lock held across a wait stays held while others run.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};

/// Matches the default stack of a spawned native thread.
pub const DEFAULT_STACK_BYTES: usize = 2 * 1024 * 1024;
const STACK_ALIGNMENT: usize = 16;
/// The page's own calls, such as drawing a frame, are not a task and cannot wait.
pub const HOST: u32 = 0;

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
thread_local! {
    static BODIES: RefCell<HashMap<u32, Box<dyn FnOnce()>>> = RefCell::default();
}

/// The running task, or `HOST` outside any task.
pub fn current() -> u32 {
    CURRENT.load(Ordering::Relaxed)
}

/// Mark the running task as about to wait in a suspending import. Pass the
/// result to that import and then to `resumed`.
pub(crate) fn suspend() -> u32 {
    CURRENT.swap(HOST, Ordering::Relaxed)
}

/// The host page restores this task's stack pointer and identity before any
/// other call can allocate stack, so call this directly after the import returns.
pub(crate) fn resumed(task: u32) {
    // SAFETY: the import only assigns the stack pointer saved for this task.
    unsafe { restore_stack(task) };
    CURRENT.store(task, Ordering::Relaxed);
}

/// Let the browser run one event-loop turn, then continue.
pub fn yield_turn() {
    let task = CURRENT.swap(HOST, Ordering::Relaxed);
    // SAFETY: the import suspends this call stack and returns on a later turn.
    unsafe { turn(task) };
    resumed(task);
}

/// Wait until another task wakes this one or the timeout passes. Wakes can be
/// spurious, so callers recheck their condition.
pub fn wait(timeout: Option<std::time::Duration>) {
    let task = CURRENT.swap(HOST, Ordering::Relaxed);
    assert_ne!(
        task, HOST,
        "the page's own call would block; only a task can wait"
    );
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
    CURRENT.store(HOST, Ordering::Relaxed);
}

/// A value each task sees its own copy of, standing in for a thread-local.
pub struct TaskLocal<T>(RefCell<HashMap<u32, T>>);
// SAFETY: the browser build runs every task on one thread.
unsafe impl<T> Sync for TaskLocal<T> {}
unsafe impl<T> Send for TaskLocal<T> {}
impl<T: Clone + Default> TaskLocal<T> {
    pub fn new() -> Self {
        Self(RefCell::default())
    }
    pub fn get(&self) -> T {
        self.0.borrow().get(&current()).cloned().unwrap_or_default()
    }
    /// Store a value and return the one it replaces.
    pub fn replace(&self, value: T) -> T {
        self.0
            .borrow_mut()
            .insert(current(), value)
            .unwrap_or_default()
    }
}
impl<T: Clone + Default> Default for TaskLocal<T> {
    fn default() -> Self {
        Self::new()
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
