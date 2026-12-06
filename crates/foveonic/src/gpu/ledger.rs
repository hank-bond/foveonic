//! Tracks every engine submission on one device from admission to retirement, admits each against its tier's allowance and learns what work costs.

use crate::platform::sync::{Mutex, MutexGuard};
use crate::priority::{Gate, Priority};
use crate::source::Result;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::atomic::AtomicU64;
use std::sync::Arc;
use std::sync::Weak;
use web_time::{Duration, Instant};

/// GPU time Viewport work may keep queued ahead of the next frame. A declared
/// policy: on an M1 Pro at 120 Hz, heavy slider drags missed refreshes with
/// 16 ms queued and none with 8 ms, and 4 to 12 ms cost no throughput. To be
/// checked on a 240 Hz display.
pub(crate) const VIEWPORT_QUEUED_GPU_TIME: Duration = Duration::from_millis(8);
/// Unfinished submissions lower-tier work lets queue ahead of its own: one,
/// so the GPU does not idle while the next is encoded, and at most two are
/// ever unfinished.
const LOWER_TIER_AHEAD: usize = 1;
/// Weight of the newest measurement in an operation's cost.
const LEARNING_RATE: f64 = 0.3;
/// A completion is charged only when the poll before the one that saw it ran
/// after the work could start, and within this of it. The completion then
/// happened between the two polls. One found after a longer gap, such as
/// encoding or a motion hold, would charge the gap.
const PROMPT: Duration = Duration::from_millis(2);
/// Completions seen this close together were found by one poll, so the time
/// between them says nothing about which took longer.
const SAME_POLL: Duration = Duration::from_micros(50);
/// Bytes of a copy or clear counted as one unit, as a workgroup is for a kernel.
const TRANSFER_BYTES_PER_UNIT: u64 = 4096;

/// One engine submission. Later submissions have larger ids.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SubmissionId(u64);

impl SubmissionId {
    pub(super) fn get(self) -> u64 {
        self.0
    }
}

/// One operation in a submission, which costs are learned by.
#[derive(Clone, Copy)]
pub(crate) enum Operation {
    Kernel(super::Kernel),
    Transfer(&'static str),
}

impl Operation {
    fn label(self) -> &'static str {
        match self {
            Self::Kernel(kernel) => kernel.label(),
            Self::Transfer(label) => label,
        }
    }
}

/// What one submission asks of the GPU: each operation and its size, in
/// workgroups for a kernel and in units of bytes for a transfer.
#[derive(Clone, Default)]
pub(crate) struct Work(pub(super) Vec<(Operation, u64)>);

impl Work {
    pub(super) fn kernel(kernel: super::Kernel, workgroups: u64) -> Self {
        Self(vec![(Operation::Kernel(kernel), workgroups)])
    }

    pub(super) fn transfer(label: &'static str, bytes: u64) -> Self {
        Self(vec![(
            Operation::Transfer(label),
            bytes.div_ceil(TRANSFER_BYTES_PER_UNIT),
        )])
    }
}

/// An operation and the power-of-two size class of its dispatch. Small
/// dispatches carry fixed costs that would overstate large ones.
type CostKey = (&'static str, u32);

fn cost_key(operation: Operation, units: u64) -> CostKey {
    (operation.label(), units.max(1).ilog2())
}

fn nanoseconds(duration: Duration) -> f64 {
    duration.as_nanos() as f64
}

struct Entry {
    work: Work,
    /// Predicted GPU time in nanoseconds, if every operation has been measured.
    estimate: Option<f64>,
    submitted: Instant,
    /// Untracked submissions made on the device before this one.
    outside: u64,
}

/// A retired submission's GPU time, from when it could start to when it was seen done.
struct Charge {
    work: Work,
    start: Instant,
    done: Instant,
}

/// The latest completion, which marks when the next submission could start.
#[derive(Clone, Copy)]
struct Seen {
    at: Instant,
    prompt: bool,
    outside: u64,
}

/// Whether a submission has finished.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Status {
    Unfinished,
    /// Finished, or failed: see [`Books::failures`].
    Done,
}

/// How far the device's submissions have got.
#[derive(Clone, Copy, Debug)]
pub(super) struct Progress {
    /// The latest submission taken.
    pub(super) latest: u64,
    oldest_unfinished: Option<u64>,
}

impl Progress {
    /// Whether submission `id` and everything before it have finished.
    pub(super) fn retired(self, id: u64) -> bool {
        id <= self.latest && self.oldest_unfinished.is_none_or(|oldest| id < oldest)
    }
}

/// The ledger's books. Every method takes the time it acts at, so a test can
/// drive them with a clock of its own.
#[derive(Default)]
pub(super) struct Books {
    next: u64,
    unfinished: BTreeMap<u64, Entry>,
    /// Submissions whose work did not run to completion: aborted by the
    /// driver, or whose callback wgpu dropped. Rare, so all are kept.
    failed: BTreeSet<u64>,
    /// The device's count of failed command buffers when last seen.
    device_failures: u64,
    /// Nanoseconds per unit of work.
    costs: HashMap<CostKey, f64>,
    charges: Vec<Charge>,
    last_done: Option<Seen>,
    /// When the latest engine poll ended.
    last_poll: Option<Instant>,
    /// Waits for submissions to finish, and admissions that waited for room.
    #[cfg(test)]
    pub(super) waits: u64,
    #[cfg(test)]
    pub(super) admission_waits: u64,
}

impl Books {
    /// Predicted nanoseconds, or `None` while an operation is unmeasured.
    fn estimate(&self, work: &Work) -> Option<f64> {
        work.0
            .iter()
            .map(|&(operation, units)| {
                self.costs
                    .get(&cost_key(operation, units))
                    .map(|cost| cost * units.max(1) as f64)
            })
            .sum()
    }

    /// Predicted GPU time of unfinished work. Unmeasured work counts as the
    /// whole allowance, so it runs only on an otherwise empty queue.
    pub(super) fn queued(&self) -> Duration {
        let allowance = nanoseconds(VIEWPORT_QUEUED_GPU_TIME);
        Duration::from_nanos(
            self.unfinished
                .values()
                .map(|entry| entry.estimate.unwrap_or(allowance))
                .sum::<f64>() as u64,
        )
    }

    #[cfg(test)]
    pub(super) fn unfinished(&self) -> usize {
        self.unfinished.len()
    }

    /// Whether `work` may join the queue now.
    pub(super) fn fits(&self, tier: Priority, work: &Work) -> bool {
        if self.unfinished.is_empty() {
            return true;
        }
        if tier != Priority::Viewport {
            return self.unfinished.len() <= LOWER_TIER_AHEAD;
        }
        let allowance = nanoseconds(VIEWPORT_QUEUED_GPU_TIME);
        let own = self.estimate(work).unwrap_or(allowance);
        nanoseconds(self.queued()) + own <= allowance
    }

    /// Take a place in the queue for `work` if it fits at `tier`.
    pub(super) fn reserve(
        &mut self,
        tier: Priority,
        work: &Work,
        now: Instant,
    ) -> Option<SubmissionId> {
        self.learn();
        self.fits(tier, work).then(|| self.open(work.clone(), now))
    }

    /// Take a place in the queue for `work`, whatever the queue holds.
    pub(super) fn reserve_regardless(&mut self, work: &Work, now: Instant) -> SubmissionId {
        self.learn();
        self.open(work.clone(), now)
    }

    fn open(&mut self, work: Work, now: Instant) -> SubmissionId {
        self.next += 1;
        let estimate = self.estimate(&work);
        self.unfinished.insert(
            self.next,
            Entry {
                work,
                estimate,
                submitted: now,
                outside: 0,
            },
        );
        SubmissionId(self.next)
    }

    /// The work reached the queue at `now`, after `outside` untracked
    /// submissions. Its GPU time can start no sooner.
    pub(super) fn submitted(&mut self, id: SubmissionId, now: Instant, outside: u64) {
        if let Some(entry) = self.unfinished.get_mut(&id.0) {
            entry.submitted = now;
            entry.outside = outside;
        }
    }

    /// A reservation was never submitted.
    pub(super) fn withdrawn(&mut self, id: SubmissionId) {
        self.unfinished.remove(&id.0);
    }

    /// The engine polled the device for completions, ending at `now`.
    pub(super) fn polled(&mut self, now: Instant) {
        self.last_poll = Some(now);
    }

    /// The submission's work-done callback ran at `now`, when the device had
    /// counted `device_failures` failed command buffers. The device counts a
    /// submission's failures before its fence value advances, and callbacks
    /// run in queue order once it has, so a count that grew since the previous
    /// callback means this submission did not run to completion.
    ///
    /// Callbacks run in queue order, so the previous one marks when this work
    /// could start. It is charged only when a poll that found it unfinished
    /// ran after it could start and shortly before `now`, the start was seen
    /// the same way, and no untracked submission came between it and the
    /// previous one.
    pub(super) fn retired(&mut self, id: SubmissionId, now: Instant, device_failures: u64) {
        if device_failures > self.device_failures {
            self.device_failures = device_failures;
            self.failed(id, now);
            return;
        }
        let Some(entry) = self.unfinished.remove(&id.0) else {
            return;
        };
        let (start, start_seen) = match self.last_done {
            Some(done) if done.at > entry.submitted => (done.at, done.prompt),
            _ => (entry.submitted, true),
        };
        let prompt = self
            .last_poll
            .is_some_and(|poll| poll > start && now.saturating_duration_since(poll) <= PROMPT);
        let alone = self.last_done.map_or(0, |done| done.outside) == entry.outside;
        let outside = entry.outside;
        if prompt && start_seen && alone && !entry.work.0.is_empty() {
            self.charges.push(Charge {
                work: entry.work,
                start,
                done: now,
            });
        }
        self.last_done = Some(Seen {
            at: now,
            prompt,
            outside,
        });
    }

    /// The submission's work did not run to completion. Its time is not
    /// charged, and neither is the next submission's, which it would start.
    pub(super) fn failed(&mut self, id: SubmissionId, now: Instant) {
        self.failed.insert(id.0);
        if let Some(entry) = self.unfinished.remove(&id.0) {
            self.last_done = Some(Seen {
                at: now,
                prompt: false,
                outside: entry.outside,
            });
        }
    }

    /// Whether a submission from `first` to `last` failed.
    pub(super) fn failed_within(&self, first: SubmissionId, last: SubmissionId) -> bool {
        self.failed.range(first.0..=last.0).next().is_some()
    }

    fn progress(&self) -> Progress {
        Progress {
            latest: self.next,
            oldest_unfinished: self.unfinished.keys().next().copied(),
        }
    }

    pub(super) fn status(&self, id: SubmissionId) -> Status {
        if self.unfinished.contains_key(&id.0) {
            Status::Unfinished
        } else {
            Status::Done
        }
    }

    /// Learn costs from charged submissions. A poll can find several done at
    /// once, and a submission can hold several kernels, so only their combined
    /// time is seen. Once every operation is measured, all scale by how far
    /// the prediction was off: kernels that are always submitted together keep
    /// the split between them that they were first measured with. Otherwise
    /// measured operations keep their cost and the rest of the time is shared
    /// by size among the unmeasured ones, or, if the measured ones took all of
    /// it, each operation takes its share by size.
    fn learn(&mut self) {
        let charges = std::mem::take(&mut self.charges);
        for batch in charges.chunk_by(|a, b| b.done.saturating_duration_since(a.done) <= SAME_POLL)
        {
            let elapsed = nanoseconds(
                batch[batch.len() - 1]
                    .done
                    .saturating_duration_since(batch[0].start),
            );
            let operations: Vec<(CostKey, f64)> = batch
                .iter()
                .flat_map(|charge| &charge.work.0)
                .map(|&(operation, units)| (cost_key(operation, units), units.max(1) as f64))
                .collect();
            let predicted: f64 = operations
                .iter()
                .filter_map(|(key, units)| Some(self.costs.get(key)? * units))
                .sum();
            let unmeasured: f64 = operations
                .iter()
                .filter(|(key, _)| !self.costs.contains_key(key))
                .map(|(_, units)| units)
                .sum();
            let learned: Vec<(CostKey, f64)> = if unmeasured == 0. {
                let scale = elapsed / predicted.max(1.);
                operations
                    .iter()
                    .map(|(key, _)| (*key, self.costs[key] * scale))
                    .collect()
            } else {
                // When the measured operations were overpredicted, nothing is
                // left over: the unmeasured then take their share by size, and
                // the measured scale into the rest, so the batch is measured
                // from now on instead of running alone.
                let units: f64 = operations.iter().map(|(_, units)| units).sum();
                let per_unit = if elapsed > predicted {
                    (elapsed - predicted) / unmeasured
                } else {
                    elapsed / units
                };
                let scale = (elapsed - per_unit * unmeasured) / predicted.max(1.);
                operations
                    .iter()
                    .map(|(key, _)| match self.costs.get(key) {
                        Some(cost) if elapsed > predicted => (*key, *cost),
                        Some(cost) => (*key, cost * scale),
                        None => (*key, per_unit),
                    })
                    .collect()
            };
            for (key, per_unit) in learned {
                self.costs
                    .entry(key)
                    .and_modify(|cost| *cost += LEARNING_RATE * (per_unit - *cost))
                    .or_insert(per_unit);
            }
        }
    }
}

/// What a wait needs from the device and the priority order.
pub(super) trait Waiter {
    fn now(&self) -> Instant;
    /// Waits while a motion holds this work. Returns whether it waited.
    fn hold(&mut self) -> bool;
    /// Waits while higher demand pauses this work, if it can pause.
    fn give_way(&mut self);
    /// Whether the device is lost, so unfinished work never completes.
    fn device_lost(&self) -> bool;
    /// Runs completion callbacks. Fails once the device is lost.
    fn poll(&mut self) -> Result<()>;
    /// Sleeps between polls. `waited` is how long this wait has polled.
    fn pause(&mut self, waited: Duration);
}

/// Submissions are admitted, waited for and retired here. One per device,
/// shared by its executors.
pub(crate) struct Ledger {
    books: Mutex<Books>,
    /// Waits pause here between polls, and each retirement ends the pause.
    pause: crate::platform::sync::PollPause,
    device: wgpu::Device,
    queue: wgpu::Queue,
    gate: Arc<Gate>,
}

/// A place in the queue taken by admission. Dropped without being
/// submitted, as by a panic, it gives the place back.
pub(super) struct Reservation<'a> {
    ledger: &'a Ledger,
    id: SubmissionId,
}

impl Drop for Reservation<'_> {
    fn drop(&mut self) {
        self.ledger.books().withdrawn(self.id);
        // The freed room may admit waiting work.
        self.ledger.pause.wake();
    }
}

/// Reports a retirement once, or a loss if wgpu drops the callback unrun,
/// while the ledger lives.
/// The device holds the callback until a poll runs it, and the ledger holds
/// the device, so the callback refers to the ledger weakly. Otherwise a
/// callback no poll ran would keep the device alive after its executors.
struct Retire {
    ledger: Weak<Ledger>,
    id: SubmissionId,
    ran: bool,
}

impl Retire {
    fn run(mut self) {
        self.ran = true;
        if let Some(ledger) = self.ledger.upgrade() {
            let device_failures = ledger.gate.failed_command_buffers();
            ledger
                .books()
                .retired(self.id, Instant::now(), device_failures);
            ledger.pause.wake();
        }
    }
}

impl Drop for Retire {
    fn drop(&mut self) {
        if self.ran {
            return;
        }
        if let Some(ledger) = self.ledger.upgrade() {
            ledger.books().failed(self.id, Instant::now());
            ledger.pause.wake();
        }
    }
}

/// Wait until `work` fits its tier's allowance, then take its place.
fn admit(
    books: &Mutex<Books>,
    tier: Priority,
    work: &Work,
    waiter: &mut impl Waiter,
) -> SubmissionId {
    let mut since = waiter.now();
    let mut waited = None;
    loop {
        if waiter.hold() {
            since = waiter.now();
        }
        waiter.give_way();
        if let Some(id) = lock(books).reserve(tier, work, waiter.now()) {
            return id;
        }
        if waiter.device_lost() {
            // Its submission fails, and the next wait reports the loss.
            return lock(books).reserve_regardless(work, waiter.now());
        }
        if waited.is_none() {
            #[cfg(test)]
            {
                lock(books).admission_waits += 1;
            }
            waited = Some(crate::diagnostics::scope_with(
                crate::diagnostics::Category::Gpu,
                "gpu.wait",
                |fields| {
                    fields
                        .str("reason", "admission")
                        .u64("tier", tier as u64)
                        .bool("blocking_poll", false);
                },
            ));
        } else {
            waiter.pause(waiter.now().saturating_duration_since(since));
        }
        // A failed poll is reported by the next wait for this work.
        let _ = poll(books, waiter);
    }
}

/// Wait until the submission and everything before it have finished.
fn wait_until(
    books: &Mutex<Books>,
    id: SubmissionId,
    reason: &'static str,
    waiter: &mut impl Waiter,
) -> Result<()> {
    let mut since = waiter.now();
    let mut waited = None;
    loop {
        if lock(books).status(id) == Status::Done {
            return Ok(());
        }
        if waited.is_none() {
            #[cfg(test)]
            {
                lock(books).waits += 1;
            }
            waited = Some(crate::diagnostics::scope_with(
                crate::diagnostics::Category::Gpu,
                "gpu.wait",
                |fields| {
                    fields.str("reason", reason).bool("blocking_poll", false);
                },
            ));
        } else {
            waiter.pause(waiter.now().saturating_duration_since(since));
        }
        if waiter.hold() {
            // Time held for a display motion does not count toward backoff.
            since = waiter.now();
        }
        poll(books, waiter)?;
    }
}

fn poll(books: &Mutex<Books>, waiter: &mut impl Waiter) -> Result<()> {
    let polled = waiter.poll();
    lock(books).polled(waiter.now());
    polled
}

fn lock(books: &Mutex<Books>) -> MutexGuard<'_, Books> {
    books
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Devices with a ledger that wgpu has not yet dropped.
#[cfg(feature = "test-support")]
static LIVE_DEVICES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Counts its device as live. wgpu drops the device-lost callback, which owns
/// this, only with the device.
#[cfg(feature = "test-support")]
struct LiveDevice;
#[cfg(feature = "test-support")]
impl LiveDevice {
    fn new() -> Self {
        LIVE_DEVICES.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
        Self
    }
}
#[cfg(feature = "test-support")]
impl Drop for LiveDevice {
    fn drop(&mut self) {
        LIVE_DEVICES.fetch_sub(1, std::sync::atomic::Ordering::AcqRel);
    }
}

/// How many engine devices are alive in this process, for tests that check
/// a device is released with its last owner.
#[cfg(feature = "test-support")]
pub fn live_devices() -> usize {
    LIVE_DEVICES.load(std::sync::atomic::Ordering::Acquire)
}

impl Ledger {
    /// The device's one ledger. It owns the device-lost callback, and wgpu
    /// keeps one per device, so a second ledger would silence the first.
    pub(super) fn new(device: wgpu::Device, queue: wgpu::Queue, gate: Arc<Gate>) -> Self {
        let lost = gate.clone();
        #[cfg(feature = "test-support")]
        let live = LiveDevice::new();
        device.set_device_lost_callback(move |reason, message| {
            #[cfg(feature = "test-support")]
            let _ = &live;
            if reason != wgpu::DeviceLostReason::Destroyed {
                lost.lose_device();
                let _ = super::failure(
                    "device-lost-callback",
                    message.into(),
                    serde_json::json!({
                        "reason": format!("{reason:?}"),
                        "recent_stages": super::recent_stages(),
                    }),
                );
            }
        });
        gate.count_failed_command_buffers(device_failures(&queue));
        Self {
            books: Default::default(),
            pause: Default::default(),
            device,
            queue,
            gate,
        }
    }

    /// The id the next submission will get.
    pub(super) fn next_submission(&self) -> SubmissionId {
        SubmissionId(self.books().next + 1)
    }

    pub(super) fn books(&self) -> MutexGuard<'_, Books> {
        lock(&self.books)
    }

    pub(super) fn progress(&self) -> Progress {
        self.books().progress()
    }

    /// Wait until `work` fits its tier's allowance, then take its place.
    pub(super) fn admit(
        &self,
        tier: Priority,
        work: &Work,
        waiter: &mut impl Waiter,
    ) -> Reservation<'_> {
        Reservation {
            ledger: self,
            id: admit(&self.books, tier, work, waiter),
        }
    }

    /// Wait until the submission and everything before it have finished.
    pub(super) fn wait_until(
        &self,
        id: SubmissionId,
        reason: &'static str,
        waiter: &mut impl Waiter,
    ) -> Result<()> {
        wait_until(&self.books, id, reason, waiter)
    }

    /// Put admitted work on the queue.
    pub(super) fn submit(
        self: &Arc<Self>,
        reservation: Reservation<'_>,
        command: wgpu::CommandBuffer,
    ) -> SubmissionId {
        let id = reservation.id;
        // In queue order from the submit through registering its callback,
        // so callbacks follow the queue and each covers only its own work.
        self.gate.in_queue_order(|outside| {
            self.queue.submit(Some(command));
            // Submitted: from now on its callback settles the place.
            std::mem::forget(reservation);
            self.books().submitted(id, Instant::now(), outside);
            self.register(id);
        });
        id
    }

    /// Engine work the ledger does not track, such as diagnostic readbacks.
    pub(super) fn submit_untracked(&self, command: wgpu::CommandBuffer) {
        self.gate
            .outside_engine(|| self.queue.submit(Some(command)));
    }

    /// A submission that finishes once everything on the queue now has,
    /// including work from outside the engine.
    pub(super) fn mark(self: &Arc<Self>) -> SubmissionId {
        let id = self
            .books()
            .reserve_regardless(&Work::default(), Instant::now());
        // Registering can flush pending writes as a submission.
        self.gate.in_queue_order(|outside| {
            self.books().submitted(id, Instant::now(), outside);
            self.register(id);
        });
        id
    }

    fn register(self: &Arc<Self>, id: SubmissionId) {
        let retire = Retire {
            ledger: Arc::downgrade(self),
            id,
            ran: false,
        };
        self.queue.on_submitted_work_done(move || retire.run());
    }

    /// A waiter for work admitted at `tier`, which motions hold by that tier.
    pub(super) fn waiter(&self, tier: Priority) -> DeviceWaiter<'_> {
        DeviceWaiter {
            device: &self.device,
            pause: &self.pause,
            gate: &self.gate,
            tier,
        }
    }
}

/// The device's count of failed command buffers. Metal is the only backend
/// that finishes a submission it could not run: on Vulkan and DX12 the device
/// is lost, which fails every wait.
fn device_failures(queue: &wgpu::Queue) -> Arc<AtomicU64> {
    #[cfg(target_os = "macos")]
    // SAFETY: the raw queue is only read, never destroyed.
    if let Some(queue) = unsafe { queue.as_hal::<wgpu::hal::api::Metal>() } {
        return queue.failed_command_buffers();
    }
    let _ = queue;
    Default::default()
}

/// Waits on the real device and the priority gate.
pub(super) struct DeviceWaiter<'a> {
    device: &'a wgpu::Device,
    pause: &'a crate::platform::sync::PollPause,
    gate: &'a Gate,
    tier: Priority,
}

impl Waiter for DeviceWaiter<'_> {
    fn now(&self) -> Instant {
        Instant::now()
    }

    fn hold(&mut self) -> bool {
        self.gate.before_gpu_step(self.tier)
    }

    fn give_way(&mut self) {
        crate::priority::checkpoint();
    }

    fn device_lost(&self) -> bool {
        self.gate.device_lost()
    }

    fn poll(&mut self) -> Result<()> {
        if self.device_lost() {
            return Err(super::failure(
                "device-lost",
                "the GPU device was lost".into(),
                serde_json::Value::Null,
            ));
        }
        self.device
            .poll(wgpu::PollType::Poll)
            .map(drop)
            .map_err(|error| {
                super::failure("poll-completion", error.into(), serde_json::Value::Null)
            })
    }

    fn pause(&mut self, waited: Duration) {
        self.pause.wait(super::completion::poll_interval(waited));
    }
}

#[cfg(test)]
#[path = "ledger_test.rs"]
mod tests;
