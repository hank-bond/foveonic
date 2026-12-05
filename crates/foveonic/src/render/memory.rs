//! Inventories shared processing owners and trims retained memory back to one caller-set target.

use super::{working_set::Trimmed, Engine, PhotoKey, WorkingSet};
use crate::recipe::RetainedBytes;
use std::sync::Arc;

/// A snapshot of frontend-retained pixels and metadata. Shared handles enter the
/// same inventory as processing owners; constructing this snapshot copies no pixels.
#[derive(Clone, Default)]
pub struct MemoryReservation {
    buffers: Vec<crate::gpu::ReadGuard>,
    metadata: Vec<Arc<crate::source::Metadata>>,
    sources: Vec<Arc<crate::source::Source>>,
    /// Other uniquely counted pools, such as display textures and browser thumbnails.
    pub exclusive_bytes: u64,
}
impl MemoryReservation {
    pub(super) fn add_buffer(&mut self, buffer: &crate::gpu::ReadGuard) {
        if !self
            .buffers
            .iter()
            .any(|prior| prior.shares_storage(buffer))
        {
            self.buffers.push(buffer.clone());
        }
    }
    /// An upper estimate of the memory described: storage shared with other
    /// owners is counted in full.
    pub(super) fn bytes(&self) -> u64 {
        let buffers: u64 = self
            .buffers
            .iter()
            .map(|buffer| buffer.capacity() + buffer.owned_cpu_bytes() as u64)
            .sum();
        let metadata: u64 = self
            .metadata
            .iter()
            .map(|metadata| metadata.retained_bytes())
            .sum();
        let sources: u64 = self
            .sources
            .iter()
            .map(|source| source.retained_source_bytes() + source.metadata.retained_bytes())
            .sum();
        buffers + metadata + sources + self.exclusive_bytes
    }
    /// Merge shared owners from another current snapshot. Exclusive pools need
    /// their caller's own identity-based inventory and are deliberately omitted.
    pub fn extend_shared(&mut self, other: &Self) {
        for buffer in &other.buffers {
            self.add_buffer(buffer);
        }
        for metadata in &other.metadata {
            self.add_metadata(metadata);
        }
        for source in &other.sources {
            self.add_source(source);
        }
    }
    /// Add a separate owner's memory: shared storage counts once and its
    /// exclusive bytes add.
    pub fn merge(&mut self, other: &Self) {
        self.extend_shared(other);
        self.exclusive_bytes = self.exclusive_bytes.saturating_add(other.exclusive_bytes);
    }
    pub fn add_image(&mut self, image: &(impl crate::image::Shown + ?Sized)) {
        let image = crate::image::rendered(image);
        self.add_buffer(&image.buffer);
        self.add_metadata(&image.metadata);
    }
    pub fn add_metadata(&mut self, metadata: &Arc<crate::source::Metadata>) {
        if !self
            .metadata
            .iter()
            .any(|prior| Arc::ptr_eq(prior, metadata))
        {
            self.metadata.push(metadata.clone());
        }
    }
    /// Reserve shared decoded samples once, including their independently shared metadata.
    pub fn add_source(&mut self, source: &Arc<crate::source::Source>) {
        if !self.sources.iter().any(|prior| Arc::ptr_eq(prior, source)) {
            self.sources.push(source.clone());
        }
        self.add_metadata(&source.metadata);
    }
}

/// Logical retained processing allocations plus the caller's other retained pools.
/// Driver, allocator and temporary rendering overhead need separate headroom.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct MemoryResources {
    pub cpu_bytes: u64,
    pub gpu_bytes: u64,
    /// Exclusive caller-owned pools; shared reserved images are included in CPU/GPU totals.
    pub reserved_bytes: u64,
    pub total_bytes: u64,
}

#[derive(Debug, serde::Serialize)]
pub struct MemoryTrim {
    pub resources: MemoryResources,
    /// Visible photos, sensor data and reserved pools may exceed the target.
    pub over_target_bytes: u64,
    pub evicted_photos: Vec<PhotoKey>,
}

impl Engine {
    pub fn memory_resources(
        &self,
        working: &WorkingSet,
        reservation: &MemoryReservation,
    ) -> MemoryResources {
        self.memory_resources_with(working, reservation, |_| {})
    }

    pub(super) fn memory_resources_with(
        &self,
        working: &WorkingSet,
        reservation: &MemoryReservation,
        account: impl FnOnce(&mut RetainedBytes),
    ) -> MemoryResources {
        #[cfg(test)]
        WALKS.with(|walks| walks.set(walks.get() + 1));
        let mut retained = RetainedBytes::default();
        let containers = working.account_memory(&mut retained);
        self.account_preparation(&mut retained);
        if let Some(calibration) = &self.noise_calibration {
            retained.owner(calibration.clone(), calibration.retained_bytes());
        }
        account(&mut retained);
        for metadata in &reservation.metadata {
            retained.owner(metadata.clone(), metadata.retained_bytes() as usize);
        }
        for source in &reservation.sources {
            retained.owner(source.clone(), source.retained_source_bytes() as usize);
        }
        let mut buffers = Vec::new();
        for buffer in working.memory_buffers().chain(reservation.buffers.iter()) {
            if !buffers
                .iter()
                .any(|prior: &&crate::gpu::ReadGuard| prior.shares_storage(buffer))
            {
                buffers.push(buffer);
            }
        }
        let buffer_owners: u64 = buffers
            .iter()
            .map(|buffer| buffer.owned_cpu_bytes() as u64)
            .sum();
        let cpu_bytes = containers
            .saturating_add(retained.bytes() as u64)
            .saturating_add(buffer_owners);
        let gpu_bytes = buffers.into_iter().map(|buffer| buffer.capacity()).sum();
        MemoryResources {
            cpu_bytes,
            gpu_bytes,
            reserved_bytes: reservation.exclusive_bytes,
            total_bytes: cpu_bytes
                .saturating_add(gpu_bytes)
                .saturating_add(reservation.exclusive_bytes),
        }
    }

    /// An upper estimate of what `trim_memory` could release, to within
    /// bookkeeping bytes. Storage with several owners is counted for each.
    pub(super) fn releasable_bytes(&self, working: &WorkingSet) -> u64 {
        working.releasable_bytes() + self.cached_preparation_bytes() as u64
    }

    /// Trim optional checkpoints on unprotected photos, then preparation no
    /// retained photo owns, then whatever unprotected item was used longest ago
    /// (one edit's restart inputs or a whole working photo). Optional checkpoints
    /// on eviction-protected photos go only if the target is still exceeded.
    /// Eviction-protected and guarded photos are never evicted. When they alone
    /// exceed the target, the overage is reported instead of rebuilding them
    /// after every render.
    pub fn trim_memory(
        &self,
        working: &mut WorkingSet,
        target_bytes: u64,
        reservation: &MemoryReservation,
    ) -> MemoryTrim {
        self.release_memory(working, target_bytes, target_bytes, reservation)
    }

    /// Trim as `trim_memory` does, down to `limit`, which admission sets
    /// below the target to make room for running photos together. An
    /// eviction-protected photo's finishing input goes only to meet the
    /// target: its next finishing edit restarts there, which is worth more
    /// than running wider.
    pub fn release_memory(
        &self,
        working: &mut WorkingSet,
        limit: u64,
        target_bytes: u64,
        reservation: &MemoryReservation,
    ) -> MemoryTrim {
        let _scope = crate::diagnostics::scope(crate::diagnostics::Category::Memory, "memory.trim");
        let mut resources = self.memory_resources(working, reservation);
        // Spare and cached uploads are resident too. They only make later work
        // cheaper, so whatever of them does not fit beside what is retained
        // goes before anything retained. Admission does not count them,
        // because the next render allocates out of them.
        self.gpu
            .trim_kept_for_reuse(limit.saturating_sub(resources.total_bytes));
        self.trim_while(working, reservation, limit, &mut resources, |_, working| {
            working.trim_optional_unprotected()
        });
        let mut evicted_photos = Vec::new();
        self.trim_while(
            working,
            reservation,
            limit,
            &mut resources,
            |engine, working| {
                let (retained, origins): (Vec<_>, Vec<_>) = working.retained_inputs().unzip();
                // Cold preparation frees at most all the preparation held.
                let preparation = engine.cached_preparation_bytes() as u64;
                if engine.trim_cold_preparation(&retained, &origins) {
                    return Some(preparation);
                }
                let (trimmed, freed) = working.trim_least_recent()?;
                if let Trimmed::Photo(key) = trimmed {
                    crate::diagnostics::event(
                        crate::diagnostics::Category::Cache,
                        "cache.processing.evicted",
                        |fields| {
                            fields.u64("session", key.photo);
                            fields.str(
                                "kind",
                                match key.resolution {
                                    super::Resolution::Native => "native",
                                    super::Resolution::Reduced => "reduced",
                                },
                            );
                            fields.str("reason", "memory_target");
                            fields.u64("target_bytes", target_bytes);
                        },
                    );
                    evicted_photos.push(key);
                }
                Some(freed)
            },
        );
        self.trim_while(working, reservation, limit, &mut resources, |_, working| {
            working.trim_optional_protected(false)
        });
        self.trim_while(
            working,
            reservation,
            limit.max(target_bytes),
            &mut resources,
            |_, working| working.trim_optional_protected(true),
        );
        // Storage released above returns as spare.
        self.gpu
            .trim_kept_for_reuse(limit.saturating_sub(resources.total_bytes));
        crate::diagnostics::counter(
            crate::diagnostics::Category::Memory,
            "memory.retained_bytes",
            resources.total_bytes as f64,
        );
        crate::diagnostics::counter(
            crate::diagnostics::Category::Memory,
            "memory.gpu_bytes",
            resources.gpu_bytes as f64,
        );
        crate::diagnostics::counter(
            crate::diagnostics::Category::Memory,
            "memory.cpu_bytes",
            resources.cpu_bytes as f64,
        );
        crate::diagnostics::counter(
            crate::diagnostics::Category::Memory,
            "memory.reserved_bytes",
            resources.reserved_bytes as f64,
        );
        crate::diagnostics::counter(
            crate::diagnostics::Category::Memory,
            "memory.target_bytes",
            target_bytes as f64,
        );
        crate::diagnostics::counter(
            crate::diagnostics::Category::Memory,
            "memory.over_target_bytes",
            resources.total_bytes.saturating_sub(target_bytes) as f64,
        );
        MemoryTrim {
            resources,
            over_target_bytes: resources.total_bytes.saturating_sub(target_bytes),
            evicted_photos,
        }
    }

    /// Trim with `step` while memory exceeds `limit`, as [`bounded_trim`]
    /// does. `resources` is the last walk, current again on return.
    fn trim_while(
        &self,
        working: &mut WorkingSet,
        reservation: &MemoryReservation,
        limit: u64,
        resources: &mut MemoryResources,
        mut step: impl FnMut(&Self, &mut WorkingSet) -> Option<u64>,
    ) {
        #[cfg(test)]
        let start = resources.total_bytes;
        bounded_trim(
            working,
            resources,
            limit,
            |resources| resources.total_bytes,
            |working| self.memory_resources(working, reservation),
            |working| {
                let freed = step(self, working)?;
                #[cfg(test)]
                PER_STEP.with(|steps| {
                    if let Some(steps) = steps.borrow_mut().as_mut() {
                        let before = steps.last().map_or(start, |step| step.after);
                        let after = self.memory_resources(working, reservation).total_bytes;
                        steps.push(Step {
                            bound: freed,
                            freed: before.saturating_sub(after),
                            after,
                        });
                    }
                });
                Some(freed)
            },
        );
    }
}

/// Take `step` while what `state` retains exceeds `limit`. A walk over
/// everything retained costs far more than one step, so each step states an
/// upper bound of what it freed and memory is walked again only once that
/// bound could have met the limit, and when the steps run out. The trim stops
/// where walking after every step would. `walked` is the last walk, whose
/// total `total` reads; it is current again on return.
pub(super) fn bounded_trim<S, W>(
    state: &mut S,
    walked: &mut W,
    limit: u64,
    total: impl Fn(&W) -> u64,
    walk: impl Fn(&S) -> W,
    mut step: impl FnMut(&mut S) -> Option<u64>,
) {
    // The least that can still be retained after the steps since the last walk.
    let mut at_least = total(walked);
    let mut stale = false;
    while at_least > limit {
        let Some(freed) = step(state) else {
            break;
        };
        at_least = at_least.saturating_sub(freed);
        stale = true;
        if at_least <= limit {
            *walked = walk(state);
            at_least = total(walked);
            stale = false;
        }
    }
    if stale {
        *walked = walk(state);
    }
}

#[cfg(test)]
thread_local! {
    /// Memory walks on this thread, for tests that bound trimming's cost.
    static WALKS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    /// When set, trimming also walks after every step to record it, without
    /// changing what it decides, so tests can check bounds and the stop point.
    static PER_STEP: std::cell::RefCell<Option<Vec<Step>>> = const { std::cell::RefCell::new(None) };
}

/// One trimming step: the bound it stated, what a walk shows it freed, and
/// the total retained after it.
#[cfg(test)]
#[derive(Clone, Copy, Debug)]
struct Step {
    bound: u64,
    freed: u64,
    after: u64,
}

#[cfg(test)]
#[path = "memory_test.rs"]
mod tests;
