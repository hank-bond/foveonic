//! Groups submitted graph steps into ticks. Each tick waits for the tick before it, so one
//! tick of work stays in flight and the GPU does not idle while the next step is prepared.

use super::{Gpu, SubmissionId};
#[cfg(test)]
use crate::platform::sync::Mutex;

/// What tests read to prove submission bounds without timing anything.
#[cfg(test)]
#[derive(Default)]
pub(crate) struct Observed {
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
impl Observed {
    /// `group_size` parses a kernel's shader and is asked once per kernel.
    pub(super) fn submitted(&self, work: &super::Work, group_size: impl Fn(super::Kernel) -> u64) {
        let mut submission = Submission::default();
        for &(operation, workgroups) in &work.0 {
            let super::Operation::Kernel(kernel) = operation else {
                continue;
            };
            let size = *self
                .group_sizes
                .lock()
                .unwrap()
                .entry(kernel as usize)
                .or_insert_with(|| group_size(kernel));
            self.kernels.lock().unwrap().insert(kernel.label());
            let invocations = workgroups.max(1) * size;
            submission.invocations += invocations;
            submission.dispatches += 1;
            if invocations > submission.largest_dispatch {
                submission.largest_dispatch = invocations;
                submission.kernel = kernel.label();
            }
        }
        let mut largest = self.largest.lock().unwrap();
        if submission.invocations > largest.invocations {
            *largest = submission;
        }
    }

    pub(crate) fn largest_submission(&self) -> Submission {
        *self.largest.lock().unwrap()
    }

    pub(crate) fn kernels(&self) -> std::collections::BTreeSet<&'static str> {
        self.kernels.lock().unwrap().clone()
    }
}

/// The steps submitted since the tick began. Completing a tick waits for the
/// previous tick's work, which bounds unfinished work and the storage it holds
/// to one tick. Dropping it unfinished, after an error, waits for everything.
pub(crate) struct Tick<'a> {
    gpu: &'a Gpu,
    /// The executor's last submission before the tick: the end of the previous tick's work.
    before: Option<SubmissionId>,
    completed: bool,
}

impl Gpu {
    pub(crate) fn tick(&self) -> Tick<'_> {
        Tick {
            gpu: self,
            before: self.last_submission(),
            completed: false,
        }
    }
}

impl Tick<'_> {
    /// Wait once: for the previous tick's work if this tick submitted any,
    /// and for `finished`, the last submission of jobs that finished in this
    /// tick, so their results are complete before delivery. Returns how long
    /// the wait took.
    pub(crate) fn complete(
        mut self,
        finished: Option<SubmissionId>,
    ) -> crate::source::Result<std::time::Duration> {
        let started = web_time::Instant::now();
        let stepped = self.gpu.last_submission() != self.before;
        let until = finished.max(self.before.filter(|_| stepped));
        self.completed = true;
        if let Some(id) = until {
            self.gpu.wait_until(id, "tick")?;
        }
        Ok(started.elapsed())
    }
}

impl Drop for Tick<'_> {
    fn drop(&mut self) {
        if !self.completed {
            // Errors cannot leave unfinished work behind a later request.
            let _ = self.gpu.wait_for_submitted_work();
        }
    }
}
