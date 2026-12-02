//! Groups submitted graph steps into ticks. Each tick waits for the tick before it, so one
//! tick of work stays in flight and the GPU does not idle while the next step is prepared.

use super::Gpu;
use std::cell::Cell;
#[cfg(test)]
use std::sync::{atomic::Ordering, Mutex};

/// What tests read to prove pacing and submission bounds without timing anything.
#[cfg(test)]
#[derive(Default)]
pub(crate) struct Observed {
    /// Paced submissions the GPU has not finished.
    outstanding: std::sync::Arc<std::sync::atomic::AtomicU64>,
    most_outstanding: std::sync::atomic::AtomicU64,
    largest: Mutex<Submission>,
    /// Every kernel dispatched, by label.
    kernels: Mutex<std::collections::BTreeSet<&'static str>>,
    group_sizes: Mutex<std::collections::BTreeMap<usize, u64>>,
}

/// The work one submission gave the GPU.
#[cfg(test)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Submission {
    /// Shader invocations: each dispatch's workgroups times its kernel's group size.
    pub invocations: u64,
    pub dispatches: u32,
    /// The kernel of its largest dispatch.
    pub kernel: &'static str,
    largest_dispatch: u64,
}

#[cfg(test)]
thread_local! {
    /// Dispatches this thread has encoded and not yet submitted.
    static ENCODED: Cell<Submission> = const { Cell::new(Submission {
        invocations: 0,
        dispatches: 0,
        kernel: "",
        largest_dispatch: 0,
    }) };
}

#[cfg(test)]
impl Observed {
    pub(super) fn paced(&self, queue: &wgpu::Queue) {
        let now = self.outstanding.fetch_add(1, Ordering::AcqRel) + 1;
        self.most_outstanding.fetch_max(now, Ordering::AcqRel);
        let outstanding = self.outstanding.clone();
        queue.on_submitted_work_done(move || {
            outstanding.fetch_sub(1, Ordering::AcqRel);
        });
    }

    /// `group_size` parses the kernel's shader and is asked once per kernel.
    pub(super) fn dispatched(
        &self,
        kernel: super::Kernel,
        workgroups: u64,
        group_size: impl FnOnce() -> u64,
    ) {
        let size = *self
            .group_sizes
            .lock()
            .unwrap()
            .entry(kernel as usize)
            .or_insert_with(group_size);
        self.kernels.lock().unwrap().insert(kernel.label());
        let invocations = workgroups * size;
        ENCODED.with(|encoded| {
            let mut submission = encoded.get();
            submission.invocations += invocations;
            submission.dispatches += 1;
            if invocations > submission.largest_dispatch {
                submission.largest_dispatch = invocations;
                submission.kernel = kernel.label();
            }
            encoded.set(submission);
        });
    }

    pub(super) fn submitted(&self) {
        let submission = ENCODED.with(|encoded| encoded.take());
        let mut largest = self.largest.lock().unwrap();
        if submission.invocations > largest.invocations {
            *largest = submission;
        }
    }

    pub(crate) fn most_outstanding(&self) -> u64 {
        self.most_outstanding.load(Ordering::Acquire)
    }

    pub(crate) fn largest_submission(&self) -> Submission {
        *self.largest.lock().unwrap()
    }

    pub(crate) fn kernels(&self) -> std::collections::BTreeSet<&'static str> {
        self.kernels.lock().unwrap().clone()
    }
}

thread_local! {
    static STAGE: Cell<Option<u64>> = const { Cell::new(None) };
}

pub(super) fn stage_controls(gpu: &Gpu) -> bool {
    STAGE.with(|stage| stage.get() == Some(gpu.diagnostics.clock))
}

pub(crate) struct BackgroundStage<'a> {
    gpu: &'a Gpu,
    previous: Option<Option<u64>>,
}
impl Gpu {
    /// Mark a graph step as tick-managed so background submissions use 1-deep
    /// double-buffered pacing (`pace_in_flight`) instead of synchronous per-dispatch drains.
    pub(crate) fn background_stage(&self) -> BackgroundStage<'_> {
        let previous = crate::priority::context()
            .is_some()
            .then(|| STAGE.with(|stage| stage.replace(Some(self.diagnostics.clock))));
        BackgroundStage {
            gpu: self,
            previous,
        }
    }
}
impl BackgroundStage<'_> {
    /// The executor has completed the submitted operation through its usual wait.
    pub(crate) fn complete(&mut self) {
        if let Some(previous) = self.previous.take() {
            STAGE.with(|stage| stage.set(previous));
        }
    }
}
impl Drop for BackgroundStage<'_> {
    fn drop(&mut self) {
        if self.previous.is_some() {
            // An early error must still bound the unfinished background work
            // before the worker can serve a newer foreground request.
            self.gpu.in_flight.lock().unwrap().take();
            let _scope = crate::diagnostics::scope_with(
                crate::diagnostics::Category::Gpu,
                "gpu.wait",
                |fields| {
                    fields
                        .str("reason", "background-stage-unwind")
                        .bool("blocking_poll", false);
                },
            );
            let _ = super::completion::submitted(
                &self.gpu.device,
                &self.gpu.queue,
                Some(&self.gpu.gate),
            );
            self.complete();
        }
    }
}

/// The steps submitted since the tick began. Completing a tick waits for the
/// previous tick's work, which bounds unfinished work and the storage it holds
/// to one tick. Drop waits for everything before its caller can release live jobs.
pub(crate) struct Tick<'a> {
    gpu: &'a Gpu,
    background: BackgroundStage<'a>,
    initial_submissions: u64,
    completed: bool,
}
impl Gpu {
    pub(crate) fn tick(&self) -> Tick<'_> {
        Tick {
            gpu: self,
            background: self.background_stage(),
            initial_submissions: self.activity().submissions,
            completed: false,
        }
    }

    /// Whether a tick left work in flight that nothing has waited for since.
    pub(crate) fn has_work_in_flight(&self) -> bool {
        self.in_flight.lock().unwrap().is_some()
    }

    /// Keep at most one earlier submission in flight on the shared FIFO queue:
    /// record the work just submitted and wait for the previous marker (if any).
    /// Idempotent when no new submission has occurred since the last marker.
    pub(crate) fn pace_in_flight(&self, reason: &'static str) -> crate::source::Result<()> {
        let submissions = self.activity().submissions;
        let previous = {
            let mut slot = self.in_flight.lock().unwrap();
            if slot.as_ref().is_some_and(|(last, _)| *last == submissions) {
                return Ok(());
            }
            slot.replace((submissions, super::completion::marker(&self.queue)))
        };
        if let Some((_, previous)) = previous {
            let _scope = crate::diagnostics::scope_with(
                crate::diagnostics::Category::Gpu,
                "gpu.wait",
                |fields| {
                    fields.str("reason", reason).bool("blocking_poll", false);
                },
            );
            super::completion::wait(&self.device, previous, Some(&self.gate), || Ok(()))?;
        }
        Ok(())
    }

    /// Wait for all submitted work, including the tick left in flight.
    pub(crate) fn settle(&self) -> crate::source::Result<()> {
        self.in_flight.lock().unwrap().take();
        self.wait_for_submitted_work()
    }
}
impl Tick<'_> {
    /// Returns how long the wait took. The `last` tick of a job waits for
    /// everything, so nothing outlives the job.
    pub(crate) fn complete(mut self, last: bool) -> crate::source::Result<std::time::Duration> {
        let started = std::time::Instant::now();
        if last {
            self.gpu.settle()?;
        } else if self.gpu.activity().submissions != self.initial_submissions {
            self.gpu.pace_in_flight("tick-pace")?;
        }
        self.background.complete();
        self.completed = true;
        Ok(started.elapsed())
    }
}
impl Drop for Tick<'_> {
    fn drop(&mut self) {
        if !self.completed {
            // Errors cannot leave unfinished work behind a later request.
            let _ = self.gpu.settle();
            self.background.complete();
        }
    }
}
