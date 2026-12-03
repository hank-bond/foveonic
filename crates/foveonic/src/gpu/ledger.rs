//! Tracks every engine submission on one device from admission to retirement, admits each against its tier's allowance and learns what work costs.

use crate::priority::{Gate, Priority};
use crate::source::Result;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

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
/// A completion seen within this of the previous poll is taken to have
/// happened when it was seen. One seen later was found by a poll after a gap,
/// such as encoding or a motion hold, and its time would charge the gap.
const PROMPT: Duration = Duration::from_millis(2);
/// Completions seen this close together were found by one poll, so the time
/// between them says nothing about which took longer.
const SAME_POLL: Duration = Duration::from_micros(50);
/// Bytes of a copy or clear counted as one unit, as a workgroup is for a kernel.
const TRANSFER_BYTES_PER_UNIT: u64 = 4096;

/// One engine submission. Later submissions have larger ids.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SubmissionId(u64);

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

    fn units(&self) -> u64 {
        self.0.iter().map(|&(_, units)| units.max(1)).sum()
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
}

/// A retired submission's GPU time, from when it could start to when it was seen done.
struct Charge {
    work: Work,
    estimate: Option<f64>,
    start: Instant,
    done: Instant,
}

#[derive(Clone, Copy)]
struct Seen {
    at: Instant,
    prompt: bool,
}

/// Whether a submission has finished.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Status {
    Unfinished,
    Retired,
    /// Its completion will never be reported: wgpu dropped the callback.
    Lost,
}

/// The ledger's books. Every method takes the time it acts at, so a test can
/// drive them with a clock of its own.
#[derive(Default)]
pub(super) struct Books {
    next: u64,
    unfinished: BTreeMap<u64, Entry>,
    lost: BTreeSet<u64>,
    /// Nanoseconds per unit of work.
    costs: HashMap<CostKey, f64>,
    charges: Vec<Charge>,
    last_done: Option<Seen>,
    last_poll: Option<Instant>,
    /// When work the ledger does not track was last submitted. Intervals that
    /// may include it are not charged.
    untracked: Option<Instant>,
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

    /// Take a place in the queue for `work` if it fits, or whatever the queue
    /// holds when `regardless`.
    pub(super) fn reserve(
        &mut self,
        tier: Priority,
        work: &Work,
        regardless: bool,
        now: Instant,
    ) -> Option<SubmissionId> {
        self.learn();
        (regardless || self.fits(tier, work)).then(|| self.open(work.clone(), now))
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
            },
        );
        SubmissionId(self.next)
    }

    /// The work reached the queue at `now`; its GPU time can start no sooner.
    pub(super) fn submitted(&mut self, id: SubmissionId, now: Instant) {
        if let Some(entry) = self.unfinished.get_mut(&id.0) {
            entry.submitted = now;
        }
    }

    /// Engine work the ledger does not track reached the queue.
    pub(super) fn untracked(&mut self, now: Instant) {
        self.untracked = Some(now);
    }

    /// The engine polled the device for completions, ending at `now`.
    pub(super) fn polled(&mut self, now: Instant) {
        self.last_poll = Some(now);
    }

    /// The submission's work-done callback ran at `now`. Callbacks run in
    /// queue order, so the previous one marks when this work could start. It
    /// is charged only when both ends were seen promptly.
    pub(super) fn retired(&mut self, id: SubmissionId, now: Instant) {
        let Some(entry) = self.unfinished.remove(&id.0) else {
            return;
        };
        let prompt = self
            .last_poll
            .is_some_and(|poll| now.saturating_duration_since(poll) <= PROMPT);
        let (start, start_seen) = match self.last_done {
            Some(done) if done.at > entry.submitted => (done.at, done.prompt),
            _ => (entry.submitted, true),
        };
        let untracked = self.untracked.is_some_and(|at| at >= start);
        if prompt && start_seen && !untracked && !entry.work.0.is_empty() {
            self.charges.push(Charge {
                work: entry.work,
                estimate: entry.estimate,
                start,
                done: now,
            });
        }
        self.last_done = Some(Seen { at: now, prompt });
    }

    pub(super) fn lost(&mut self, id: SubmissionId) {
        if self.unfinished.remove(&id.0).is_some() {
            self.lost.insert(id.0);
        }
    }

    pub(super) fn status(&self, id: SubmissionId) -> Status {
        if self.unfinished.contains_key(&id.0) {
            Status::Unfinished
        } else if self.lost.contains(&id.0) {
            Status::Lost
        } else {
            Status::Retired
        }
    }

    /// Learn costs from charged submissions. A poll can find several done at
    /// once; their combined time is split by prediction, or by size while any
    /// part is unmeasured.
    fn learn(&mut self) {
        let charges = std::mem::take(&mut self.charges);
        for batch in charges.chunk_by(|a, b| b.done.saturating_duration_since(a.done) <= SAME_POLL)
        {
            let elapsed = nanoseconds(
                batch[batch.len() - 1]
                    .done
                    .saturating_duration_since(batch[0].start),
            );
            let weight = |charge: &Charge| match batch.iter().all(|c| c.estimate.is_some()) {
                true => charge.estimate.unwrap_or_default().max(1.),
                false => charge.work.units() as f64,
            };
            let total: f64 = batch.iter().map(weight).sum();
            for charge in batch {
                let per_unit = elapsed * weight(charge) / total / charge.work.units() as f64;
                for &(operation, units) in &charge.work.0 {
                    self.costs
                        .entry(cost_key(operation, units))
                        .and_modify(|cost| *cost += LEARNING_RATE * (per_unit - *cost))
                        .or_insert(per_unit);
                }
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
    /// Higher demand or cancellation has made the work stale, so it no longer
    /// waits for room: a submission already encoded cannot be withdrawn, and
    /// waiting would only delay the work that superseded it.
    fn stale(&self) -> bool;
    /// Runs completion callbacks.
    fn poll(&mut self) -> Result<()>;
    /// Sleeps between polls. `waited` is how long this wait has polled.
    fn pause(&mut self, waited: Duration);
}

/// Submissions are admitted, waited for and retired here. One per device,
/// shared by its executors.
pub(crate) struct Ledger {
    books: Mutex<Books>,
    /// Held from a submit through registering its callback, so callbacks
    /// follow the queue's order and each covers only its own submission.
    order: Mutex<()>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    gate: Arc<Gate>,
}

/// Reports a retirement once, or a loss if wgpu drops the callback unrun.
struct Retire {
    ledger: Arc<Ledger>,
    id: SubmissionId,
    ran: bool,
}

impl Retire {
    fn run(mut self) {
        self.ran = true;
        self.ledger.books().retired(self.id, Instant::now());
    }
}

impl Drop for Retire {
    fn drop(&mut self) {
        if !self.ran {
            self.ledger.books().lost(self.id);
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
        let stale = waiter.stale();
        if let Some(id) = lock(books).reserve(tier, work, stale, waiter.now()) {
            return id;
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
        match lock(books).status(id) {
            Status::Retired => return Ok(()),
            Status::Lost => {
                return Err(super::failure(
                    "completion-callback-lost",
                    "the device dropped a work-done callback".into(),
                    serde_json::Value::Null,
                ))
            }
            Status::Unfinished => {}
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

impl Ledger {
    pub(super) fn new(device: wgpu::Device, queue: wgpu::Queue, gate: Arc<Gate>) -> Self {
        Self {
            books: Default::default(),
            order: Mutex::new(()),
            device,
            queue,
            gate,
        }
    }

    pub(super) fn books(&self) -> MutexGuard<'_, Books> {
        lock(&self.books)
    }

    /// Wait until `work` fits its tier's allowance, then take its place.
    pub(super) fn admit(
        &self,
        tier: Priority,
        work: &Work,
        waiter: &mut impl Waiter,
    ) -> SubmissionId {
        admit(&self.books, tier, work, waiter)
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
    pub(super) fn submit(self: &Arc<Self>, id: SubmissionId, command: wgpu::CommandBuffer) {
        self.gate.submitting(|| {
            let _order = self.order.lock().unwrap_or_else(|p| p.into_inner());
            self.queue.submit(Some(command));
            self.books().submitted(id, Instant::now());
            self.register(id);
        });
    }

    /// Engine work the ledger does not track, such as diagnostic readbacks.
    pub(super) fn submit_untracked(&self, command: wgpu::CommandBuffer) {
        self.gate.submitting(|| {
            let _order = self.order.lock().unwrap_or_else(|p| p.into_inner());
            self.queue.submit(Some(command));
            self.books().untracked(Instant::now());
        });
    }

    /// A submission that finishes once everything on the queue now has,
    /// including work from outside the engine.
    pub(super) fn mark(self: &Arc<Self>) -> SubmissionId {
        let id = self
            .books()
            .reserve(Priority::Viewport, &Work::default(), true, Instant::now())
            .expect("a reservation made regardless");
        // Registering can flush pending writes as a submission.
        self.gate.submitting(|| {
            let _order = self.order.lock().unwrap_or_else(|p| p.into_inner());
            self.register(id);
        });
        id
    }

    fn register(self: &Arc<Self>, id: SubmissionId) {
        let retire = Retire {
            ledger: self.clone(),
            id,
            ran: false,
        };
        self.queue.on_submitted_work_done(move || retire.run());
    }

    pub(super) fn waiter(&self, tier: Priority) -> DeviceWaiter<'_> {
        DeviceWaiter {
            device: &self.device,
            gate: &self.gate,
            tier,
            context: crate::priority::context(),
        }
    }
}

/// Waits on the real device and the priority gate.
pub(super) struct DeviceWaiter<'a> {
    device: &'a wgpu::Device,
    gate: &'a Gate,
    tier: Priority,
    context: Option<crate::priority::Context>,
}

impl Waiter for DeviceWaiter<'_> {
    fn now(&self) -> Instant {
        Instant::now()
    }

    fn hold(&mut self) -> bool {
        self.gate.before_gpu_step()
    }

    fn give_way(&mut self) {
        crate::priority::checkpoint();
    }

    fn stale(&self) -> bool {
        !self.gate.ready(self.tier)
            || self
                .context
                .as_ref()
                .is_some_and(crate::priority::Context::interrupted)
    }

    fn poll(&mut self) -> Result<()> {
        self.device
            .poll(wgpu::PollType::Poll)
            .map(drop)
            .map_err(|error| {
                super::failure("poll-completion", error.into(), serde_json::Value::Null)
            })
    }

    fn pause(&mut self, waited: Duration) {
        std::thread::sleep(super::completion::poll_interval(waited));
    }
}

#[cfg(test)]
#[path = "ledger_test.rs"]
mod tests;
