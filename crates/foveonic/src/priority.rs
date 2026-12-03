//! Orders all work in one set of tiers, lets lower tiers yield to higher-tier demand across threads, and holds GPU work below a display motion.

#[cfg(target_os = "linux")]
use std::cell::Cell;

use std::{
    cell::RefCell,
    sync::{
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
        Arc, Condvar, Mutex,
    },
    time::{Duration, Instant},
};

pub(crate) const IO_CHUNK_BYTES: usize = 1024 * 1024;

/// Every tier yields to all tiers above it. This is the only priority order in the app.
/// `Motion` adds entries to it that hold GPU work alone:
///
/// 1. the window is being resized, or the photo view is moving
/// 2. `Viewport`
/// 3. `Auxiliary`
/// 4. the browser is scrolling
/// 5. `Thumbnail`
/// 6. `Summary`
/// 7. `Export`
/// 8. viewport work ran recently
/// 9. `Speculative`
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Priority {
    /// Images shown in the editor's photo viewports.
    Viewport,
    /// Navigator images and scopes.
    Auxiliary,
    /// Browser thumbnails needed to use the app.
    Thumbnail,
    /// Capture summaries the browser lists, sorts and filters by.
    Summary,
    /// User-requested file output.
    Export,
    /// Run-ahead work nobody has asked for yet.
    Speculative,
}
const TIERS: usize = Priority::Speculative as usize + 1;

/// What on screen is moving. A motion is an entry in the priority order:
/// while it lasts, the tiers below it give the GPU no work, so a frame does
/// not queue behind them. CPU work is not held, since it delays no frame.
///
/// A GPU step already running cannot be recalled, so one step can still land
/// in a frame after a motion begins.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Motion {
    /// A pan or zoom of a photo, or a sweep of the loupe. The frame being
    /// drawn is the photo, so it ranks above every tier.
    PhotoView,
    /// A scroll of the browser's grid. The photo beside it keeps rendering:
    /// one that stopped whenever the grid moved read as a fault. A viewport
    /// render in flight can therefore delay a scroll frame by up to one
    /// submission, which the owner accepted and the release smoothness
    /// comparison measures.
    BrowserScroll,
    /// The window being resized. Its surface is reconfigured at every new
    /// size, so the frame waits on the whole queue; it ranks above every tier.
    WindowResize,
    /// Viewport work ran within the last [`VIEWPORT_WORK_REST`]. An edit
    /// renders in rounds with gaps between them; run-ahead work submitted in
    /// a gap delays the next round, so it waits until the edits rest. The
    /// render thread arms it whenever it runs viewport work.
    ViewportWork,
}

/// How long run-ahead GPU work waits after the latest viewport work. A
/// declared policy: long enough to bridge the gaps between an edit's rounds
/// and between slider values.
pub const VIEWPORT_WORK_REST: Duration = Duration::from_millis(300);

impl Motion {
    pub const ALL: [Self; 4] = [
        Self::PhotoView,
        Self::BrowserScroll,
        Self::WindowResize,
        Self::ViewportWork,
    ];

    pub fn index(self) -> usize {
        self as usize
    }

    /// Whether the app arms this motion from what moves on screen. The
    /// render thread arms the others.
    pub fn armed_by_display(self) -> bool {
        self != Self::ViewportWork
    }

    /// The tier this motion ranks just above.
    fn above(self) -> Priority {
        match self {
            Self::PhotoView | Self::WindowResize => Priority::Viewport,
            Self::BrowserScroll => Priority::Thumbnail,
            Self::ViewportWork => Priority::Speculative,
        }
    }

    /// Whether GPU work of this tier waits while this is moving.
    fn holds(self, tier: Priority) -> bool {
        tier >= self.above()
    }
}

/// The tier of the calling thread's work. Work without a context is Viewport work.
pub(crate) fn tier() -> Priority {
    context().map_or(Priority::Viewport, |context| context.priority)
}

impl Priority {
    fn index(self) -> usize {
        self as usize
    }
}

/// Shares demand for each tier across every thread that does prioritized work.
#[derive(Default)]
pub struct Gate {
    demand: [AtomicUsize; TIERS],
    speculative_epoch: AtomicU64,
    attempt_epochs: [AtomicU64; TIERS],
    /// Set while `lock` may hold a motion, so a GPU step takes no lock otherwise.
    moving: AtomicBool,
    /// Threads waiting in `before_gpu_step`, so a test can see work held without timing it.
    gpu_waiting: AtomicUsize,
    /// When each motion in force rests. Every change to demand or motion is
    /// made under this lock. A change to demand wakes `wake`; a change to a
    /// motion wakes it only when held work may proceed sooner.
    lock: Mutex<[Option<Instant>; Motion::ALL.len()]>,
    wake: Condvar,
    /// Threads between the start and end of a queue operation that can create
    /// a GPU submission. Changed under `lock`.
    submitting: AtomicUsize,
    /// Set under `lock` while the display surface is reconfigured; queue
    /// operations wait for it to clear.
    reconfiguring: AtomicBool,
    /// The device's queue order: held while anything puts work on the queue.
    /// It counts the operations the engine's ledger does not track (the app's
    /// frames, uploads and previews, and diagnostic readbacks), so the ledger
    /// knows which of its submissions have such work between them. Learned
    /// GPU costs must not include their time.
    queue_order: Mutex<u64>,
    /// The device was lost: unfinished work will never complete. wgpu keeps
    /// work-done and mapping callbacks pending then, so waits check this
    /// instead of polling forever.
    device_lost: AtomicBool,
    /// The device's count of command buffers that finished without running
    /// to completion. wgpu counts them as complete, so only this tells.
    failed_command_buffers: std::sync::OnceLock<Arc<AtomicU64>>,
}

/// Holds demand for one tier through queued and active work, including supersession.
pub struct Demand {
    gate: Arc<Gate>,
    priority: Priority,
}

/// Ends a queue operation counted by [`Gate::submitting`], even if it panics.
struct Submitting<'a>(&'a Gate);
impl Drop for Submitting<'_> {
    fn drop(&mut self) {
        let _motions = self.0.lock.lock().unwrap();
        if self.0.submitting.fetch_sub(1, Ordering::AcqRel) == 1 {
            self.0.wake.notify_all();
        }
    }
}

/// Lets queue operations run again when a reconfiguration ends, even if it panics.
struct Reconfiguring<'a>(&'a Gate);
impl Drop for Reconfiguring<'_> {
    fn drop(&mut self) {
        let _motions = self.0.lock.lock().unwrap();
        self.0.reconfiguring.store(false, Ordering::Release);
        self.0.wake.notify_all();
    }
}

impl Gate {
    /// Runs a queue operation that can create a GPU submission (a submit, or
    /// a work-done callback, which flushes pending writes). It waits while the
    /// display surface is reconfigured: wgpu drops the work-done callbacks it
    /// collects when a submission lands during a reconfiguration's wait.
    pub fn submitting<T>(&self, operation: impl FnOnce() -> T) -> T {
        {
            let mut motions = self.lock.lock().unwrap();
            while self.reconfiguring.load(Ordering::Acquire) {
                motions = self.wake.wait(motions).unwrap();
            }
            self.submitting.fetch_add(1, Ordering::AcqRel);
        }
        let _submitting = Submitting(self);
        operation()
    }

    /// Runs a queue operation the engine does not track: a submission, or an
    /// upload, which joins the queue ahead of the next submission, whoever
    /// makes it. It is counted in queue order, atomically with the operation.
    pub fn outside_engine<T>(&self, operation: impl FnOnce() -> T) -> T {
        self.submitting(|| {
            let mut outside = self.queue_order.lock().unwrap_or_else(|p| p.into_inner());
            *outside += 1;
            operation()
        })
    }

    /// Command buffers on the device that finished without running to
    /// completion so far. Work that was unfinished while this grew may not
    /// have run.
    pub fn failed_command_buffers(&self) -> u64 {
        self.failed_command_buffers
            .get()
            .map_or(0, |count| count.load(Ordering::Acquire))
    }

    /// Where the device counts its failed command buffers.
    pub(crate) fn count_failed_command_buffers(&self, count: Arc<AtomicU64>) {
        let _ = self.failed_command_buffers.set(count);
    }

    /// Whether the device was lost, so unfinished work never completes.
    pub fn device_lost(&self) -> bool {
        self.device_lost.load(Ordering::Acquire)
    }

    /// The device was lost. Its one ledger owns the device-lost callback.
    pub(crate) fn lose_device(&self) {
        self.device_lost.store(true, Ordering::Release);
    }

    /// Runs an engine queue operation in queue order, given how many outside
    /// operations came before it.
    pub(crate) fn in_queue_order<T>(&self, operation: impl FnOnce(u64) -> T) -> T {
        self.submitting(|| {
            let outside = self.queue_order.lock().unwrap_or_else(|p| p.into_inner());
            operation(*outside)
        })
    }

    /// Reconfigures the display surface with no GPU submission in progress or
    /// started until it returns. Queue operations already under way finish first.
    pub fn reconfigure<T>(&self, configure: impl FnOnce() -> T) -> T {
        {
            let mut motions = self.lock.lock().unwrap();
            self.reconfiguring.store(true, Ordering::Release);
            while self.submitting.load(Ordering::Acquire) > 0 {
                motions = self.wake.wait(motions).unwrap();
            }
        }
        let _reconfiguring = Reconfiguring(self);
        configure()
    }

    /// Lower tiers pause at their next checkpoint and current lower-tier attempts are invalidated.
    pub fn demand(self: &Arc<Self>, priority: Priority) -> Demand {
        let _guard = self.lock.lock().unwrap();
        self.demand[priority.index()].fetch_add(1, Ordering::AcqRel);
        for epoch in &self.attempt_epochs[priority.index() + 1..] {
            epoch.fetch_add(1, Ordering::AcqRel);
        }
        if priority == Priority::Viewport {
            self.speculative_epoch.fetch_add(1, Ordering::AcqRel);
        }
        self.wake.notify_all();
        Demand {
            gate: self.clone(),
            priority,
        }
    }
    /// No higher tier has demand.
    pub fn ready(&self, priority: Priority) -> bool {
        self.demand[..priority.index()]
            .iter()
            .all(|count| count.load(Ordering::Acquire) == 0)
    }
    pub fn interrupt_speculative(&self) {
        let _guard = self.lock.lock().unwrap();
        self.speculative_epoch.fetch_add(1, Ordering::AcqRel);
        self.attempt_epochs[Priority::Speculative.index()].fetch_add(1, Ordering::AcqRel);
        self.wake.notify_all();
    }
    /// Viewport work runs without a context: it never pauses, and the GPU and
    /// scheduler treat contextless work as interactive.
    pub(crate) fn context(self: &Arc<Self>, priority: Priority) -> Option<Context> {
        (priority != Priority::Viewport).then(|| Context {
            gate: self.clone(),
            interrupt_epoch: None,
            attempt_epoch: None,
            decoder: None,
            decoding: false,
            priority,
        })
    }
    /// Run `work` now if no higher tier has demand. Its cancel probe turns true when
    /// higher-tier demand arrives, even demand that has already finished.
    pub fn attempt<T>(
        self: &Arc<Self>,
        priority: Priority,
        work: impl FnOnce(&dyn Fn() -> bool) -> T,
    ) -> Option<T> {
        if priority == Priority::Viewport {
            return Some(work(&|| false));
        }
        let epoch = self.attempt_epochs[priority.index()].load(Ordering::Acquire);
        if !self.ready(priority) {
            return None;
        }
        let mut attempt = self.context(priority);
        if let Some(context) = &mut attempt {
            context.attempt_epoch = Some((priority, epoch));
        }
        with_context(attempt, || {
            let scheduling = context().expect("priority attempt context");
            let cancel = || scheduling.interrupted();
            (!cancel()).then(|| work(&cancel))
        })
    }
    /// Wait until no higher tier has demand, then run `work`. The caller holds its own demand.
    pub fn when_ready<T>(
        self: &Arc<Self>,
        priority: Priority,
        cancel: &dyn Fn() -> bool,
        work: impl FnOnce() -> T,
    ) -> Option<T> {
        const RECHECK: std::time::Duration = std::time::Duration::from_millis(10);
        loop {
            if cancel() {
                return None;
            }
            let guard = self.lock.lock().unwrap();
            if self.ready(priority) {
                drop(guard);
                break;
            }
            drop(self.wake.wait_timeout(guard, RECHECK).unwrap());
        }
        if cancel() {
            return None;
        }
        Some(self.run(priority, work))
    }
    /// Run pausable work at a tier. It waits at entry and at checkpoints while a
    /// higher tier has demand. The caller holds its own demand when lower tiers
    /// should wait for it.
    pub fn run<T>(self: &Arc<Self>, priority: Priority, work: impl FnOnce() -> T) -> T {
        with_context(self.context(priority), || {
            checkpoint();
            work()
        })
    }
    /// Run speculative work that viewport or auxiliary demand cancels at its next
    /// checkpoint, even if that demand has already finished. Thumbnail, summary and
    /// export demand only pause it. Decoder children inherit the cancellation. Unlike
    /// `attempt(Speculative)`, demand from those tiers does not cancel it.
    pub fn speculate<T>(self: &Arc<Self>, work: impl FnOnce(&dyn Fn() -> bool) -> T) -> Option<T> {
        if !self.ready(Priority::Speculative) {
            return None;
        }
        interruptible(self.clone(), || {
            let scheduling = context().expect("speculative context");
            let cancel = || scheduling.interrupted();
            (!cancel()).then(|| work(&cancel))
        })
    }
    /// State that `motion` lasts until `until`, or that it has rested. A
    /// motion states when it ends so that it ends even if no later frame
    /// arrives to end it. Returns whether held GPU work may proceed sooner.
    pub fn moving_until(&self, motion: Motion, until: Option<Instant>) -> bool {
        let mut motions = self.lock.lock().unwrap();
        let before = std::mem::replace(&mut motions[motion.index()], until);
        self.moving
            .store(motions.iter().any(Option::is_some), Ordering::Release);
        // A waiter sleeps to the rest it last saw, so only an earlier one
        // needs to wake it. A later one is found when it wakes.
        let sooner = before.is_some_and(|before| until.is_none_or(|until| until < before));
        if sooner {
            self.wake.notify_all();
        }
        sooner
    }

    /// Viewport work is running or just finished: hold run-ahead GPU work
    /// until `VIEWPORT_WORK_REST` from now.
    pub fn viewport_worked(&self) {
        self.moving_until(
            Motion::ViewportWork,
            Some(Instant::now() + VIEWPORT_WORK_REST),
        );
    }

    /// When GPU work of this tier may proceed, if a motion holds it now.
    pub fn gpu_held_until(&self, tier: Priority) -> Option<Instant> {
        if !self.moving.load(Ordering::Acquire) {
            return None;
        }
        self.holding(&mut self.lock.lock().unwrap(), tier)
    }

    /// How many threads wait for a motion to rest before a GPU step.
    pub fn gpu_waiting(&self) -> usize {
        self.gpu_waiting.load(Ordering::Acquire)
    }

    /// Called where the calling work is about to give the GPU a step. Waits
    /// while a motion holds the work's tier. Work that higher demand can
    /// cancel returns as soon as it is interrupted, so a thread serving
    /// several tiers is free for the work that outranks the motion. Returns
    /// whether the caller waited.
    pub fn before_gpu_step(&self) -> bool {
        if !self.moving.load(Ordering::Acquire) {
            return false;
        }
        let context = context();
        let tier = tier();
        let interrupted = || context.as_ref().is_some_and(Context::interrupted);
        let held_by = {
            let mut motions = self.lock.lock().unwrap();
            if self.holding(&mut motions, tier).is_none() || interrupted() {
                return false;
            }
            Motion::ALL
                .into_iter()
                .filter(|motion| motion.holds(tier) && motions[motion.index()].is_some())
                .map(|motion| format!("{motion:?}"))
                .collect::<Vec<_>>()
                .join(",")
        };
        // Demand wakes this wait only through the gate the motion is on.
        debug_assert!(
            context
                .as_ref()
                .is_none_or(|context| std::ptr::eq(Arc::as_ptr(&context.gate), self)),
            "GPU work runs at a tier of another gate than its device's"
        );
        // The trace is written outside the lock that demand and motion take.
        let _scope = crate::diagnostics::scope_with(
            crate::diagnostics::Category::Gpu,
            "gpu.motion_wait",
            |fields| {
                fields.str("held_by", &held_by);
            },
        );
        self.gpu_waiting.fetch_add(1, Ordering::AcqRel);
        let _waiting = GpuWaiting(&self.gpu_waiting);
        let mut motions = self.lock.lock().unwrap();
        while let Some(rest) = self.holding(&mut motions, tier) {
            if interrupted() {
                break;
            }
            let remaining = rest.saturating_duration_since(Instant::now());
            motions = self.wake.wait_timeout(motions, remaining).unwrap().0;
        }
        drop(motions);
        true
    }

    /// The latest rest among the motions in force that hold `tier`. Motions
    /// past their rest are ended here.
    fn holding(
        &self,
        motions: &mut [Option<Instant>; Motion::ALL.len()],
        tier: Priority,
    ) -> Option<Instant> {
        let now = Instant::now();
        let mut ended = false;
        for rest in motions.iter_mut() {
            if rest.is_some_and(|rest| rest <= now) {
                *rest = None;
                ended = true;
            }
        }
        if ended {
            self.moving
                .store(motions.iter().any(Option::is_some), Ordering::Release);
            self.wake.notify_all();
        }
        Motion::ALL
            .into_iter()
            .filter(|motion| motion.holds(tier))
            .filter_map(|motion| motions[motion.index()])
            .max()
    }

    fn wait(&self, context: &Context) {
        if self.ready(context.priority) || context.interrupted() {
            return;
        }
        let _scope = crate::diagnostics::scope_with(
            crate::diagnostics::Category::Cpu,
            "priority.wait",
            |fields| {
                fields.u64("priority", context.priority as u64);
            },
        );
        if rayon::current_thread_index().is_some() {
            // A paused CPU task must not occupy the last worker needed by the
            // higher-tier task that will release its gate. Help with pool work,
            // and sleep briefly only when none is ready. New pool jobs do not
            // notify the gate, so this is a sleep, which uses a high-resolution
            // timer. A timed condvar wait rounds up to the 15.6 ms timer tick on
            // Windows. Released demand is noticed within one sleep.
            const IDLE_SLEEP: std::time::Duration = std::time::Duration::from_millis(1);
            while !self.ready(context.priority) && !context.interrupted() {
                if rayon::yield_now() != Some(rayon::Yield::Executed) {
                    std::thread::sleep(IDLE_SLEEP);
                }
            }
            return;
        }
        let mut guard = self.lock.lock().unwrap();
        while !self.ready(context.priority) && !context.interrupted() {
            guard = self.wake.wait(guard).unwrap();
        }
    }
}
struct GpuWaiting<'a>(&'a AtomicUsize);
impl Drop for GpuWaiting<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}
impl Drop for Demand {
    fn drop(&mut self) {
        let _guard = self.gate.lock.lock().unwrap();
        self.gate.demand[self.priority.index()].fetch_sub(1, Ordering::AcqRel);
        self.gate.wake.notify_all();
    }
}
#[derive(Clone)]
pub(crate) struct Context {
    gate: Arc<Gate>,
    interrupt_epoch: Option<u64>,
    attempt_epoch: Option<(Priority, u64)>,
    decoder: Option<crate::decode_pool::Task>,
    /// Decoding children of export and speculative work run at utility QoS.
    decoding: bool,
    priority: Priority,
}
impl Context {
    pub(crate) fn priority(&self) -> Priority {
        self.priority
    }

    pub(crate) fn interrupted(&self) -> bool {
        self.interrupt_epoch.is_some_and(|epoch| {
            !self.gate.ready(Priority::Thumbnail)
                || self.gate.speculative_epoch.load(Ordering::Acquire) != epoch
        }) || self.attempt_epoch.is_some_and(|(priority, epoch)| {
            !self.gate.ready(priority)
                || self.gate.attempt_epochs[priority.index()].load(Ordering::Acquire) != epoch
        })
    }
}

#[derive(Debug)]
pub(crate) struct Interrupted;
impl std::fmt::Display for Interrupted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("lower-priority work interrupted")
    }
}
impl std::error::Error for Interrupted {}

thread_local! {
    static CONTEXT: RefCell<Option<Context>> = const { RefCell::new(None) };
    #[cfg(target_os = "linux")]
    static PRIORITY_APPLIED: Cell<bool> = const { Cell::new(false) };
}
pub(crate) fn context() -> Option<Context> {
    CONTEXT.with(|c| c.borrow().clone())
}

/// Viewport demand invalidates the whole speculative attempt, even if it finishes
/// before the next checkpoint. Decoder children inherit the same epoch.
pub(crate) fn interruptible<T>(gate: Arc<Gate>, work: impl FnOnce() -> T) -> T {
    let epoch = gate.speculative_epoch.load(Ordering::Acquire);
    with_context(
        Some(Context {
            gate,
            interrupt_epoch: Some(epoch),
            attempt_epoch: None,
            decoder: None,
            decoding: false,
            priority: Priority::Speculative,
        }),
        work,
    )
}
pub(crate) fn with_context<T>(context: Option<Context>, work: impl FnOnce() -> T) -> T {
    struct Restore(Option<Context>);
    impl Drop for Restore {
        fn drop(&mut self) {
            CONTEXT.with(|c| *c.borrow_mut() = self.0.take());
            decode_priority();
        }
    }
    let _restore = Restore(CONTEXT.with(|c| c.replace(context)));
    decode_priority();
    work()
}
pub(crate) fn checkpoint() {
    if let Some(context) = context() {
        context.gate.wait(&context);
    }
}

/// Pausable jobs retain progress. Viewport or auxiliary demand still cancels speculative
/// work immediately, including workers waiting behind thumbnail demand.
pub(crate) fn checkpoint_or_cancel() -> crate::source::Result<()> {
    if let Some(context) = context() {
        context.gate.wait(&context);
        if context.interrupted() {
            return Err(Box::new(Interrupted) as Box<dyn std::error::Error + Send + Sync>);
        }
    }
    Ok(())
}

/// Decoder children keep the tier of the work that requested them.
pub(crate) fn decoding<T>(inherited: Option<Context>, work: impl FnOnce() -> T) -> T {
    let context = inherited.map(|context| Context {
        decoding: true,
        ..context
    });
    with_context(context, work)
}
pub(crate) fn decoder_context() -> Option<crate::decode_pool::Task> {
    context().and_then(|c| c.decoder)
}
pub(crate) fn decoder<T>(
    task: crate::decode_pool::Task,
    work: impl FnOnce() -> crate::source::Result<T>,
) -> crate::source::Result<T> {
    let turn = task.turn.clone();
    let mut scheduling = context().ok_or("missing speculative context")?;
    scheduling.decoder = Some(task);
    with_context(Some(scheduling), || {
        turn.wait()?;
        work()
    })
}

/// Apply explicit QoS to active loads and every inherited decoder context.
pub(crate) fn decode_priority() {
    #[cfg(target_os = "macos")]
    set_qos(match context() {
        Some(context)
            if context.decoder.is_some()
                || context.priority == Priority::Export
                || (context.decoding && context.priority == Priority::Speculative) =>
        {
            QOS_UTILITY
        }
        Some(context) if matches!(context.priority, Priority::Auxiliary) => QOS_USER_INITIATED,
        Some(context) if matches!(context.priority, Priority::Thumbnail | Priority::Summary) => {
            QOS_UTILITY
        }
        Some(_) => QOS_BACKGROUND,
        None => QOS_USER_INITIATED,
    });
}
#[cfg(target_os = "macos")]
const QOS_BACKGROUND: u32 = 0x09;
#[cfg(target_os = "macos")]
const QOS_UTILITY: u32 = 0x11;
#[cfg(target_os = "macos")]
const QOS_USER_INITIATED: u32 = 0x19;
#[cfg(target_os = "macos")]
fn set_qos(class: u32) {
    unsafe extern "C" {
        fn pthread_set_qos_class_self_np(class: u32, relative_priority: i32) -> i32;
    }
    unsafe {
        pthread_set_qos_class_self_np(class, 0);
    }
}

/// Lower dedicated background threads. Linux children inherit their parent's niceness.
pub(crate) fn lower_priority() {
    #[cfg(target_os = "macos")]
    set_qos(QOS_BACKGROUND);
    #[cfg(target_os = "linux")]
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::{sync::mpsc, time::Duration};
    #[test]
    fn execution_tiers_cancel_on_transient_higher_demand_but_not_their_own() {
        let gate = Arc::new(Gate::default());
        let _auxiliary = gate.demand(Priority::Auxiliary);
        gate.attempt(Priority::Auxiliary, |cancel| {
            let same_tier = gate.demand(Priority::Auxiliary);
            let lower_tier = gate.demand(Priority::Thumbnail);
            assert!(!cancel());
            drop((same_tier, lower_tier));
            let viewport = gate.demand(Priority::Viewport);
            drop(viewport);
            assert!(cancel());
            assert!(checkpoint_or_cancel().is_err());
        })
        .unwrap();
        drop(_auxiliary);
        let _thumbnails = gate.demand(Priority::Thumbnail);
        gate.attempt(Priority::Thumbnail, |cancel| {
            assert!(!cancel());
            let auxiliary = gate.demand(Priority::Auxiliary);
            drop(auxiliary);
            assert!(cancel());
            decoding(context(), || {
                assert!(
                    checkpoint_or_cancel().is_err(),
                    "decoded children retain the attempt's priority"
                );
            });
        })
        .unwrap();
    }

    #[test]
    fn viewport_attempt_runs_as_interactive_work_without_a_context() {
        let gate = Arc::new(Gate::default());
        let _auxiliary = gate.demand(Priority::Auxiliary);
        assert_eq!(
            gate.attempt(Priority::Viewport, |cancel| !cancel()
                && context().is_none()),
            Some(true)
        );
    }

    #[test]
    fn denied_execution_never_runs_or_waits_for_its_own_demand() {
        let gate = Arc::new(Gate::default());
        let viewport = gate.demand(Priority::Viewport);
        assert!(gate
            .attempt(Priority::Auxiliary, |_| panic!("blocked auxiliary ran"))
            .is_none());
        assert!(gate
            .attempt(Priority::Thumbnail, |_| panic!("blocked thumbnail ran"))
            .is_none());
        drop(viewport);
        let auxiliary = gate.demand(Priority::Auxiliary);
        assert!(gate
            .attempt(Priority::Auxiliary, |cancel| assert!(!cancel()))
            .is_some());
        assert!(!gate.ready(Priority::Thumbnail));
        assert!(gate
            .attempt(Priority::Thumbnail, |_| panic!(
                "thumbnail overtook auxiliary"
            ))
            .is_none());
        drop(auxiliary);
        let _thumbnail = gate.demand(Priority::Thumbnail);
        assert!(gate.ready(Priority::Thumbnail));
        assert!(gate
            .attempt(Priority::Thumbnail, |cancel| assert!(!cancel()))
            .is_some());
    }

    #[test]
    fn auxiliary_runs_below_viewport_above_thumbnails_without_waiting_on_itself() {
        let gate = Arc::new(Gate::default());
        let viewport = gate.demand(Priority::Viewport);
        let demand = gate.demand(Priority::Auxiliary);
        assert!(!gate.ready(Priority::Auxiliary));
        let (started_tx, started_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let worker_gate = gate.clone();
        let worker = std::thread::spawn(move || {
            worker_gate
                .when_ready(Priority::Auxiliary, &|| false, || {
                    started_tx.send(()).unwrap();
                    release_rx.recv().unwrap();
                })
                .unwrap();
            drop(demand);
        });
        assert!(started_rx.recv_timeout(Duration::from_millis(20)).is_err());
        drop(viewport);
        assert!(gate.ready(Priority::Auxiliary));
        started_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(!gate.ready(Priority::Thumbnail));
        assert!(!gate.ready(Priority::Speculative));
        release_tx.send(()).unwrap();
        worker.join().unwrap();
        assert!(gate.ready(Priority::Thumbnail));
        assert!(gate.ready(Priority::Speculative));
    }

    #[test]
    fn cancelled_auxiliary_wait_retires_while_viewport_is_still_active() {
        let gate = Arc::new(Gate::default());
        let viewport = gate.demand(Priority::Viewport);
        let demand = gate.demand(Priority::Auxiliary);
        let cancelled = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let worker_cancelled = cancelled.clone();
        let worker_gate = gate.clone();
        let (done_tx, done_rx) = mpsc::channel();
        let (checked_tx, checked_rx) = mpsc::channel();
        let worker = std::thread::spawn(move || {
            let checked = std::cell::Cell::new(false);
            assert!(worker_gate
                .when_ready(
                    Priority::Auxiliary,
                    &|| {
                        let cancelled = worker_cancelled.load(Ordering::Acquire);
                        if !checked.replace(true) {
                            checked_tx.send(()).unwrap();
                        }
                        cancelled
                    },
                    || panic!("cancelled job ran")
                )
                .is_none());
            drop(demand);
            done_tx.send(()).unwrap();
        });
        checked_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        cancelled.store(true, Ordering::Release);
        done_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        worker.join().unwrap();
        drop(viewport);
        assert!(gate.ready(Priority::Speculative));
    }

    #[test]
    fn speculative_attempt_rejects_and_remembers_every_higher_tier() {
        let gate = Arc::new(Gate::default());
        for priority in [
            Priority::Viewport,
            Priority::Auxiliary,
            Priority::Thumbnail,
            Priority::Export,
        ] {
            let demand = gate.demand(priority);
            assert!(gate
                .attempt(Priority::Speculative, |_| panic!(
                    "busy gate admitted speculative work"
                ))
                .is_none());
            drop(demand);
            assert_eq!(
                gate.attempt(Priority::Speculative, |cancel| {
                    assert!(!cancel());
                    drop(gate.demand(priority));
                    assert!(
                        cancel(),
                        "completed higher-priority work must invalidate the attempt"
                    );
                    assert!(checkpoint_or_cancel().unwrap_err().is::<Interrupted>());
                }),
                Some(())
            );
            assert!(context().is_none());
        }
        assert_eq!(
            gate.attempt(Priority::Speculative, |cancel| !cancel()),
            Some(true)
        );
    }

    #[test]
    fn thumbnails_pause_and_auxiliary_cancels_speculative_decoding() {
        let gate = Arc::new(Gate::default());
        interruptible(gate.clone(), || {
            let thumbnails = gate.demand(Priority::Thumbnail);
            assert!(!gate.ready(Priority::Speculative));
            assert!(!context().unwrap().interrupted());
            drop(thumbnails);
            let auxiliary = gate.demand(Priority::Auxiliary);
            assert!(decoding(context(), checkpoint_or_cancel).is_err());
            drop(auxiliary);
            checkpoint_or_cancel().unwrap();
        });
    }

    #[test]
    fn ui_decoders_pass_their_own_demand_and_cancel_for_higher_tiers() {
        for priority in [Priority::Auxiliary, Priority::Thumbnail] {
            let gate = Arc::new(Gate::default());
            let own = gate.demand(priority);
            let (started_tx, started_rx) = mpsc::channel();
            let (resume_tx, resume_rx) = mpsc::channel();
            let worker_gate = gate.clone();
            let worker = std::thread::spawn(move || {
                worker_gate
                    .attempt(priority, |_| {
                        decoding(context(), || {
                            checkpoint_or_cancel().unwrap();
                            started_tx.send(()).unwrap();
                            resume_rx.recv().unwrap();
                            assert!(checkpoint_or_cancel().is_err());
                        });
                    })
                    .unwrap();
            });
            let admitted = started_rx.recv_timeout(Duration::from_secs(2));
            let higher = match priority {
                Priority::Auxiliary => gate.demand(Priority::Viewport),
                Priority::Thumbnail => gate.demand(Priority::Auxiliary),
                _ => unreachable!(),
            };
            // Cancellation remembers even a higher-tier task that already ended.
            drop(higher);
            drop(own);
            resume_tx.send(()).unwrap();
            worker.join().unwrap();
            admitted.expect("UI decode waited behind its own demand");
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn contextless_decode_and_inherited_contexts_set_native_qos() {
        unsafe extern "C" {
            fn pthread_self() -> *mut std::ffi::c_void;
            fn pthread_get_qos_class_np(
                thread: *mut std::ffi::c_void,
                class: *mut u32,
                priority: *mut i32,
            ) -> i32;
        }
        fn qos() -> u32 {
            let mut class = 0;
            let mut priority = 0;
            unsafe {
                assert_eq!(
                    pthread_get_qos_class_np(pthread_self(), &mut class, &mut priority),
                    0
                );
            }
            class
        }
        std::thread::spawn(|| {
            decode_priority();
            assert_eq!(qos(), QOS_USER_INITIATED);
            crate::decode_pool::plane_parts(0..3, |_| {
                assert_eq!(qos(), QOS_USER_INITIATED);
                Ok(())
            })
            .unwrap();
            let mut active_rows = [0; 12];
            crate::decode_pool::rows(&mut active_rows, 1, |_, _| {
                assert_eq!(qos(), QOS_USER_INITIATED);
                Ok(())
            })
            .unwrap();
            Arc::new(Gate::default()).run(Priority::Speculative, || {
                assert_eq!(qos(), QOS_BACKGROUND);
                let inherited = context();
                std::thread::spawn(move || {
                    with_context(inherited, || assert_eq!(qos(), QOS_BACKGROUND))
                })
                .join()
                .unwrap();
            });
            assert_eq!(qos(), QOS_USER_INITIATED);
            Arc::new(Gate::default()).run(Priority::Thumbnail, || {
                assert_eq!(qos(), QOS_UTILITY);
            });
            assert_eq!(qos(), QOS_USER_INITIATED);
            Arc::new(Gate::default()).run(Priority::Export, || {
                assert_eq!(qos(), QOS_UTILITY);
                crate::decode_pool::plane_parts(0..3, |_| {
                    assert_eq!(qos(), QOS_UTILITY);
                    Ok(())
                })
                .unwrap();
                crate::decode_pool::rows(&mut active_rows, 1, |_, _| {
                    assert_eq!(qos(), QOS_UTILITY);
                    Ok(())
                })
                .unwrap();
                Arc::new(Gate::default())
                    .run(Priority::Speculative, || assert_eq!(qos(), QOS_BACKGROUND));
                assert_eq!(
                    qos(),
                    QOS_UTILITY,
                    "nested speculative work must restore export priority"
                );
                let inherited = context();
                std::thread::spawn(move || {
                    with_context(inherited, || assert_eq!(qos(), QOS_UTILITY))
                })
                .join()
                .unwrap();
            });
            assert_eq!(qos(), QOS_USER_INITIATED);
            let pool = Arc::new(crate::decode_pool::Pool::new(3).unwrap());
            let order = Arc::new(crate::decode_pool::Order::default());
            interruptible(Arc::new(Gate::default()), || {
                decoder(
                    crate::decode_pool::Task {
                        pool,
                        turn: order.issue(),
                    },
                    || {
                        assert_eq!(qos(), QOS_UTILITY);
                        let task = decoder_context().unwrap();
                        task.pool.parts(0..3, Some(&task.turn), |_| {
                            assert_eq!(qos(), QOS_UTILITY);
                            Ok(())
                        })?;
                        Ok(())
                    },
                )
                .unwrap();
            });
            decode_priority();
            assert_eq!(qos(), QOS_USER_INITIATED);
        })
        .join()
        .unwrap();
    }

    #[test]
    fn summaries_wait_for_thumbnails_and_hold_back_exports_and_speculative_work() {
        let gate = Arc::new(Gate::default());
        let thumbnails = gate.demand(Priority::Thumbnail);
        assert!(!gate.ready(Priority::Summary));
        drop(thumbnails);
        let _summaries = gate.demand(Priority::Summary);
        assert!(gate.ready(Priority::Summary) && gate.ready(Priority::Thumbnail));
        assert!(!gate.ready(Priority::Export) && !gate.ready(Priority::Speculative));
    }

    #[test]
    fn viewport_precedes_thumbnails_then_exports_then_speculative_work() {
        let gate = Arc::new(Gate::default());
        let viewport = gate.demand(Priority::Viewport);
        let thumbnails = gate.demand(Priority::Thumbnail);
        let queued_batch = gate.demand(Priority::Export);
        let (thumb_tx, thumb_rx) = mpsc::channel();
        let (batch_tx, batch_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel();
        let (background_tx, background_rx) = mpsc::channel();
        let small_gate = gate.clone();
        let small = std::thread::spawn(move || {
            small_gate.run(Priority::Thumbnail, || thumb_tx.send(()).unwrap())
        });
        let batch_gate = gate.clone();
        let batch = std::thread::spawn(move || {
            let _demand = batch_gate.demand(Priority::Export);
            batch_gate.run(Priority::Export, || {
                batch_tx.send(()).unwrap();
                release_rx.recv().unwrap();
            })
        });
        let background = std::thread::spawn(move || {
            gate.run(Priority::Speculative, || {
                checkpoint();
                background_tx.send(()).unwrap();
            })
        });
        assert!(thumb_rx.recv_timeout(Duration::from_millis(20)).is_err());
        drop(viewport);
        thumb_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(batch_rx.recv_timeout(Duration::from_millis(20)).is_err());
        assert!(background_rx.try_recv().is_err());
        drop(thumbnails);
        batch_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        drop(queued_batch);
        assert!(background_rx
            .recv_timeout(Duration::from_millis(20))
            .is_err());
        release_tx.send(()).unwrap();
        background_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        small.join().unwrap();
        batch.join().unwrap();
        background.join().unwrap();
    }

    /// Paused pool workers keep taking higher-tier pool jobs. Their idle wait
    /// must not round up to the Windows timer tick (15.6 ms).
    #[test]
    fn paused_pool_workers_pick_up_new_jobs_within_milliseconds() {
        const WORKERS: usize = 2;
        const JOBS: usize = 9;
        // Lets both workers reach their idle loop. A late worker only makes
        // pickup faster, so this cannot cause a false failure.
        const SETTLE: Duration = Duration::from_millis(20);
        // Below the 15.6 ms Windows timer tick this guards against. macOS stretches
        // a 1 ms sleep to 9 ms in a throttled process such as an SSH session.
        const MAX_MEDIAN_DELAY: Duration = Duration::from_millis(12);
        let gate = Arc::new(Gate::default());
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(WORKERS)
            .build()
            .unwrap();
        let viewport = gate.demand(Priority::Viewport);
        let (paused_tx, paused_rx) = mpsc::channel();
        // A paused worker could otherwise run the second task nested on its own
        // stack. The other worker would stay in rayon's sleep, which a new spawn
        // wakes on its own, so the test would not measure the gate's idle loop.
        let distinct_workers = Arc::new(std::sync::Barrier::new(WORKERS));
        for _ in 0..WORKERS {
            let (gate, paused) = (gate.clone(), paused_tx.clone());
            let distinct_workers = distinct_workers.clone();
            pool.spawn(move || {
                distinct_workers.wait();
                paused.send(()).unwrap();
                gate.run(Priority::Thumbnail, || {});
            });
        }
        for _ in 0..WORKERS {
            paused_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        }
        std::thread::sleep(SETTLE);
        let mut delays: Vec<_> = (0..JOBS)
            .map(|_| {
                let (done_tx, done_rx) = mpsc::channel();
                let start = std::time::Instant::now();
                pool.spawn(move || done_tx.send(start.elapsed()).unwrap());
                done_rx.recv_timeout(Duration::from_secs(2)).unwrap()
            })
            .collect();
        drop(viewport);
        delays.sort();
        let median = delays[JOBS / 2];
        assert!(
            median < MAX_MEDIAN_DELAY,
            "{median:?} median pickup, {delays:?}"
        );
    }

    #[test]
    fn an_active_thumbnail_yields_when_viewport_demand_arrives() {
        let gate = Arc::new(Gate::default());
        let (ready_tx, ready_rx) = mpsc::channel();
        let (advance_tx, advance_rx) = mpsc::channel();
        let (done_tx, done_rx) = mpsc::channel();
        let thumbnail_gate = gate.clone();
        let worker = std::thread::spawn(move || {
            thumbnail_gate.run(Priority::Thumbnail, || {
                ready_tx.send(()).unwrap();
                advance_rx.recv().unwrap();
                checkpoint_or_cancel().unwrap();
                done_tx.send(()).unwrap();
            })
        });
        ready_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        let viewport = gate.demand(Priority::Viewport);
        advance_tx.send(()).unwrap();
        assert!(done_rx.recv_timeout(Duration::from_millis(20)).is_err());
        drop(viewport);
        done_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        worker.join().unwrap();
    }

    #[test]
    fn interrupted_speculative_work_unwinds_inherited_workers_before_viewport_finishes() {
        let gate = Arc::new(Gate::default());
        let (ready_tx, ready_rx) = mpsc::channel();
        let (advance_tx, advance_rx) = mpsc::channel();
        let (done_tx, done_rx) = mpsc::channel();
        let background = gate.clone();
        let thread = std::thread::spawn(move || {
            interruptible(background, || {
                let inherited = context();
                std::thread::scope(|scope| {
                    scope.spawn(move || {
                        with_context(inherited, || {
                            checkpoint_or_cancel().unwrap();
                            ready_tx.send(()).unwrap();
                            advance_rx.recv().unwrap();
                            let error = checkpoint_or_cancel().unwrap_err();
                            done_tx.send(error.is::<Interrupted>()).unwrap();
                        })
                    });
                });
            });
            assert!(context().is_none());
        });
        ready_rx.recv_timeout(Duration::from_secs(2)).unwrap();
        let viewport = gate.demand(Priority::Viewport);
        advance_tx.send(()).unwrap();
        assert!(done_rx.recv_timeout(Duration::from_secs(2)).unwrap());
        thread.join().unwrap();
        // Cancellation completes while this guard still holds viewport demand.
        assert!(!gate.ready(Priority::Speculative));
        drop(viewport);
        interruptible(gate.clone(), checkpoint_or_cancel).unwrap();
        interruptible(gate.clone(), || {
            drop(gate.demand(Priority::Viewport));
            assert!(checkpoint_or_cancel().unwrap_err().is::<Interrupted>());
        });
    }

    #[test]
    fn speculative_work_waits_for_all_queued_and_running_viewport_work() {
        for requested in [false, true] {
            let gate = Arc::new(Gate::default());
            let queued = gate.demand(Priority::Viewport);
            let running = gate.demand(Priority::Viewport);
            let (tx, rx) = mpsc::channel();
            std::thread::spawn(move || {
                let work = || {
                    checkpoint();
                    tx.send(()).unwrap();
                };
                if requested {
                    gate.run(Priority::Export, work)
                } else {
                    gate.run(Priority::Speculative, work)
                }
            });
            assert!(rx.recv_timeout(Duration::from_millis(20)).is_err());
            drop(queued);
            assert!(rx.recv_timeout(Duration::from_millis(20)).is_err());
            drop(running);
            rx.recv_timeout(Duration::from_secs(2)).unwrap();
            checkpoint(); // Contextless decode callers never wait on the gate.
        }
    }

    #[test]
    fn a_reconfiguration_waits_for_submissions_under_way_and_holds_new_ones() {
        let gate = Arc::new(Gate::default());
        let events = Arc::new(Mutex::new(Vec::new()));
        let (entered, release) = (mpsc::channel::<()>(), mpsc::channel::<()>());
        let first = {
            let (gate, events) = (gate.clone(), events.clone());
            let (entered, release) = (entered.0, release.1);
            std::thread::spawn(move || {
                gate.submitting(|| {
                    entered.send(()).unwrap();
                    release.recv().unwrap();
                    events.lock().unwrap().push("first submission ends");
                })
            })
        };
        entered.1.recv().unwrap();
        let configuring = {
            let (gate, events) = (gate.clone(), events.clone());
            std::thread::spawn(move || {
                gate.reconfigure(|| {
                    events.lock().unwrap().push("configure starts");
                    let second = {
                        let (gate, events) = (gate.clone(), events.clone());
                        std::thread::spawn(move || {
                            gate.submitting(|| events.lock().unwrap().push("second submission"))
                        })
                    };
                    // Give a wrongly admitted submission every chance to run first.
                    for _ in 0..10_000 {
                        std::thread::yield_now();
                    }
                    events.lock().unwrap().push("configure ends");
                    second
                })
            })
        };
        while !gate.reconfiguring.load(Ordering::Acquire) {
            std::thread::yield_now();
        }
        assert!(
            events.lock().unwrap().is_empty(),
            "configured during a submission"
        );
        release.0.send(()).unwrap();
        first.join().unwrap();
        configuring.join().unwrap().join().unwrap();
        assert_eq!(
            *events.lock().unwrap(),
            [
                "first submission ends",
                "configure starts",
                "configure ends",
                "second submission"
            ]
        );
    }

    /// An outside queue operation is counted atomically with itself, in the
    /// queue order the engine's submissions share. One that starts while an
    /// engine submission is in order runs after it, and the next engine
    /// submission sees it counted; one that ran before is counted already.
    #[test]
    fn outside_queue_operations_are_counted_in_queue_order() {
        let gate = Arc::new(Gate::default());
        let events = Arc::new(Mutex::new(Vec::new()));
        let (entered, release) = (mpsc::channel::<()>(), mpsc::channel::<()>());
        let engine = {
            let (gate, events) = (gate.clone(), events.clone());
            let (entered, release) = (entered.0, release.1);
            std::thread::spawn(move || {
                gate.in_queue_order(|outside| {
                    entered.send(()).unwrap();
                    release.recv().unwrap();
                    events.lock().unwrap().push(("engine", outside));
                })
            })
        };
        entered.1.recv().unwrap();
        let app = {
            let (gate, events) = (gate.clone(), events.clone());
            std::thread::spawn(move || {
                gate.outside_engine(|| events.lock().unwrap().push(("app", 0)))
            })
        };
        // Give a wrongly ordered operation every chance to run first.
        for _ in 0..10_000 {
            std::thread::yield_now();
        }
        release.0.send(()).unwrap();
        engine.join().unwrap();
        app.join().unwrap();
        gate.in_queue_order(|outside| events.lock().unwrap().push(("engine", outside)));
        assert_eq!(
            *events.lock().unwrap(),
            [("engine", 0), ("app", 0), ("engine", 1)]
        );
    }
}
