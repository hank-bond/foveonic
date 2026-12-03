//! Tracks every engine submission on one device from admission to retirement.

use crate::priority::{Gate, Priority};
use crate::source::Result;
use std::collections::BTreeSet;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// Unfinished submissions lower-tier work lets queue ahead of its own: one,
/// so the GPU does not idle while the next is encoded, and at most two are
/// ever unfinished.
const LOWER_TIER_AHEAD: usize = 1;
/// Bytes of a copy or clear counted as one unit, as a workgroup is for a kernel.
const TRANSFER_BYTES_PER_UNIT: u64 = 4096;

/// One engine submission. Later submissions have larger ids.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SubmissionId(u64);

/// One operation in a submission.
// Only the test observer reads work until costs are learned from it.
#[allow(dead_code)]
#[derive(Clone, Copy)]
pub(crate) enum Operation {
    Kernel(super::Kernel),
    Transfer(&'static str),
}

/// What one submission asks of the GPU: each operation and its size, in
/// workgroups for a kernel and in units of bytes for a transfer.
#[cfg_attr(not(test), allow(dead_code))]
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

/// Whether a submission has finished.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Status {
    Unfinished,
    Retired,
    /// Its completion will never be reported: wgpu dropped the callback.
    Lost,
}

/// The ledger's books, apart from the device, so a test can drive them.
#[derive(Default)]
pub(super) struct Books {
    next: u64,
    unfinished: BTreeSet<u64>,
    lost: BTreeSet<u64>,
    /// Waits for submissions to finish, and admissions that waited for room.
    #[cfg(test)]
    pub(super) waits: u64,
    #[cfg(test)]
    pub(super) admission_waits: u64,
}

impl Books {
    #[cfg(test)]
    pub(super) fn unfinished(&self) -> usize {
        self.unfinished.len()
    }

    /// Whether work of this tier may join the queue now. Viewport work is
    /// bounded by the tick alone.
    pub(super) fn fits(&self, tier: Priority) -> bool {
        tier == Priority::Viewport || self.unfinished.len() <= LOWER_TIER_AHEAD
    }

    /// Take a place in the queue if the tier's work fits, or regardless.
    pub(super) fn reserve(&mut self, tier: Priority, regardless: bool) -> Option<SubmissionId> {
        (regardless || self.fits(tier)).then(|| {
            self.next += 1;
            self.unfinished.insert(self.next);
            SubmissionId(self.next)
        })
    }

    /// The submission's work-done callback ran.
    pub(super) fn retired(&mut self, id: SubmissionId) {
        self.unfinished.remove(&id.0);
    }

    pub(super) fn lost(&mut self, id: SubmissionId) {
        if self.unfinished.remove(&id.0) {
            self.lost.insert(id.0);
        }
    }

    pub(super) fn status(&self, id: SubmissionId) -> Status {
        if self.unfinished.contains(&id.0) {
            Status::Unfinished
        } else if self.lost.contains(&id.0) {
            Status::Lost
        } else {
            Status::Retired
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
        self.ledger.books().retired(self.id);
    }
}

impl Drop for Retire {
    fn drop(&mut self) {
        if !self.ran {
            self.ledger.books().lost(self.id);
        }
    }
}

/// Wait until work of this tier fits, then take its place.
fn admit(books: &Mutex<Books>, tier: Priority, waiter: &mut impl Waiter) -> SubmissionId {
    let mut since = waiter.now();
    let mut waited = None;
    loop {
        if waiter.hold() {
            since = waiter.now();
        }
        waiter.give_way();
        if let Some(id) = lock(books).reserve(tier, false) {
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
        let _ = waiter.poll();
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
        waiter.poll()?;
    }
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

    /// Wait until work of this tier fits, then take its place.
    pub(super) fn admit(&self, tier: Priority, waiter: &mut impl Waiter) -> SubmissionId {
        admit(&self.books, tier, waiter)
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
            self.register(id);
        });
    }

    /// Engine work the ledger does not track, such as diagnostic readbacks.
    pub(super) fn submit_untracked(&self, command: wgpu::CommandBuffer) {
        self.gate.submitting(|| self.queue.submit(Some(command)));
    }

    /// A submission that finishes once everything on the queue now has,
    /// including work from outside the engine.
    pub(super) fn mark(self: &Arc<Self>) -> SubmissionId {
        let id = self
            .books()
            .reserve(Priority::Viewport, true)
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

    pub(super) fn waiter(&self) -> DeviceWaiter<'_> {
        DeviceWaiter {
            device: &self.device,
            gate: &self.gate,
        }
    }
}

/// Waits on the real device and the priority gate.
pub(super) struct DeviceWaiter<'a> {
    device: &'a wgpu::Device,
    gate: &'a Gate,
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
