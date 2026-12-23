//! Orders submitted jobs by priority tier, then by rank, then by when each target joined the line.

use super::scheduler::{Job, Retry};
use crate::priority::Priority;

pub(super) struct Queued<J> {
    pub job: J,
    /// When the target joined the line. Replacing a queued job keeps it.
    pub order: u64,
    /// A retry runs alone and may not retry again. A replacement starts fresh.
    pub retry: Option<Retry>,
    /// Waiting for an input the host is acquiring.
    pub waiting: bool,
    /// Did not fit or could not start. It retries after a job finishes or retires,
    /// memory is freed, or the limit changes.
    pub deferred: bool,
    /// Deferred because it did not fit beside the admitted jobs. Until it
    /// retries, jobs of its tier that wait behind it do not start, so a whole
    /// image never takes the room a patch is waiting for.
    pub short_of_room: bool,
    /// When admission first put it back for lack of memory, for measuring
    /// how long jobs wait. Replacing a queued job keeps it.
    pub short_of_memory_since: Option<web_time::Instant>,
}

impl<J> Queued<J> {
    pub fn new(job: J, order: u64, retry: Option<Retry>) -> Self {
        Self {
            job,
            order,
            retry,
            waiting: false,
            deferred: false,
            short_of_room: false,
            short_of_memory_since: None,
        }
    }
}

pub(super) struct Queue<J> {
    entries: Vec<Queued<J>>,
    next_order: u64,
}

impl<J: Job> Queue<J> {
    pub fn new() -> Self {
        Self {
            entries: Vec::new(),
            next_order: 0,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn jobs(&self) -> impl Iterator<Item = &J> {
        self.entries.iter().map(|queued| &queued.job)
    }

    /// A newer job for a queued target replaces it and keeps its place in line.
    /// A deferred target stays deferred: what it waits for is memory, which a
    /// newer value does not change. A new tier is admitted by its own rules,
    /// so it tries again. Any other job joins the back, including one for a
    /// target that is running, so targets still waiting are served before
    /// that target runs again.
    pub fn submit(&mut self, job: J) {
        if let Some(queued) = self
            .entries
            .iter_mut()
            .find(|queued| queued.job.target() == job.target())
        {
            if queued.job.purpose().priority() != job.purpose().priority() {
                queued.deferred = false;
                queued.short_of_room = false;
            }
            queued.job = job;
            queued.retry = None;
            queued.waiting = false;
            return;
        }
        self.next_order += 1;
        self.entries.push(Queued::new(job, self.next_order, None));
    }

    /// Return a started job to its place, unless a newer job already replaced it.
    pub fn put_back(&mut self, queued: Queued<J>) {
        if !self.contains(queued.job.target()) {
            self.entries.push(queued);
        }
    }

    pub fn contains(&self, target: &J::Target) -> bool {
        self.entries
            .iter()
            .any(|queued| queued.job.target() == target)
    }

    pub fn update(&mut self, mut update: impl FnMut(&mut J)) {
        for queued in &mut self.entries {
            update(&mut queued.job);
        }
    }

    pub fn retain(&mut self, mut keep: impl FnMut(&J) -> bool) {
        self.entries.retain(|queued| keep(&queued.job));
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }

    /// The highest tier with queued work. A job waiting for its input still
    /// holds back lower tiers.
    pub fn best_tier(&self) -> Option<Priority> {
        self.entries
            .iter()
            .filter(|queued| !queued.deferred)
            .map(|queued| queued.job.purpose().priority())
            .min()
    }

    /// The first job of this tier, by rank then submission order, that can start
    /// now. A job that waits behind one short of room does not start.
    pub fn next(
        &self,
        tier: Priority,
        can_start: impl Fn(&Queued<J>) -> bool,
    ) -> Option<&Queued<J>> {
        let in_tier = || {
            self.entries
                .iter()
                .filter(move |queued| queued.job.purpose().priority() == tier)
        };
        in_tier()
            .filter(|queued| {
                !queued.deferred
                    && !in_tier()
                        .any(|ahead| ahead.short_of_room && queued.job.waits_behind(&ahead.job))
                    && can_start(queued)
            })
            .min_by_key(|queued| (queued.job.rank(), queued.order))
    }

    pub fn take(&mut self, target: &J::Target) -> Option<Queued<J>> {
        let index = self
            .entries
            .iter()
            .position(|queued| queued.job.target() == target)?;
        Some(self.entries.remove(index))
    }

    pub fn memory_changed(&mut self) {
        for queued in &mut self.entries {
            queued.deferred = false;
            queued.short_of_room = false;
        }
    }
}

#[cfg(test)]
#[path = "queue_test.rs"]
mod tests;
