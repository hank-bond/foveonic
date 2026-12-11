//! Inventories shared processing owners and trims retained memory back to one caller-set target.

use super::{working_set::Trimmed, Engine, PhotoKey, WorkingSet};
use crate::gpu::{MemoryPool, SpareRelease};
use crate::recipe::RetainedBytes;
use std::sync::Arc;

/// A snapshot of frontend-retained pixels and metadata. Shared handles enter the
/// same inventory as processing owners; constructing this snapshot copies no pixels.
#[derive(Clone, Default)]
pub struct MemoryReservation {
    buffers: Vec<crate::gpu::ReadGuard>,
    metadata: Vec<Arc<crate::source::Metadata>>,
    sources: Vec<Arc<crate::source::Source>>,
    /// Other uniquely counted pools in system memory, such as scope counts.
    pub exclusive_cpu_bytes: u64,
    /// Other uniquely counted pools on the GPU, such as display textures and
    /// browser thumbnails.
    pub exclusive_gpu_bytes: u64,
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
        buffers + metadata + sources + self.exclusive_bytes()
    }
    pub fn exclusive_bytes(&self) -> u64 {
        self.exclusive_cpu_bytes
            .saturating_add(self.exclusive_gpu_bytes)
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
        self.exclusive_cpu_bytes = self
            .exclusive_cpu_bytes
            .saturating_add(other.exclusive_cpu_bytes);
        self.exclusive_gpu_bytes = self
            .exclusive_gpu_bytes
            .saturating_add(other.exclusive_gpu_bytes);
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
    /// System memory, the caller's exclusive CPU pools included.
    pub cpu_bytes: u64,
    /// GPU memory, the caller's exclusive GPU pools included.
    pub gpu_bytes: u64,
    /// The caller's exclusive pools, of both kinds.
    pub reserved_bytes: u64,
    pub total_bytes: u64,
}

/// The unified-memory target when the owner sets none.
pub const DEFAULT_COMBINED_TARGET_BYTES: u64 = 4 << 30;
/// The system-memory target beside a discrete GPU when the owner sets none.
pub const DEFAULT_CPU_TARGET_BYTES: u64 = 4 << 30;

/// What retained memory settles at. One ledger keeps two totals, CPU and
/// GPU. On unified memory they share one target. Beside a discrete GPU
/// each has its own, and a shortfall releases only from its side.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub enum MemoryTarget {
    Combined(u64),
    Split { cpu_bytes: u64, gpu_bytes: u64 },
}

/// Bytes on each side of the ledger: what must be released, or what could be.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SideBytes {
    pub cpu_bytes: u64,
    pub gpu_bytes: u64,
}

impl SideBytes {
    pub fn gpu(gpu_bytes: u64) -> Self {
        Self {
            cpu_bytes: 0,
            gpu_bytes,
        }
    }

    /// The larger side's bytes.
    pub fn bytes(self) -> u64 {
        self.cpu_bytes.max(self.gpu_bytes)
    }
}

/// Which total a trimming step concerns.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Cpu,
    Gpu,
    /// Either: whichever is further over.
    Any,
}

impl From<u64> for MemoryTarget {
    fn from(bytes: u64) -> Self {
        Self::Combined(bytes)
    }
}

impl MemoryTarget {
    /// The target for a memory cache preference on this device: `None` is
    /// the default. On unified memory, or a device that reports no limit,
    /// the preference is one combined target under the GPU limit. Beside a
    /// discrete GPU it is the system-memory target, and it lowers the GPU
    /// limit but never raises it.
    pub fn for_device(preference: Option<u64>, gpu: Option<crate::gpu::GpuMemoryNow>) -> Self {
        Self::for_build(preference, gpu, &crate::platform::CAPABILITIES)
    }

    /// `for_device` for a build: its system-memory target, where it has one,
    /// is Automatic's and caps the preference.
    pub(crate) fn for_build(
        preference: Option<u64>,
        gpu: Option<crate::gpu::GpuMemoryNow>,
        capabilities: &crate::platform::Capabilities,
    ) -> Self {
        let ceiling = capabilities.cpu_memory_bytes;
        let automatic_cpu = ceiling.unwrap_or(DEFAULT_CPU_TARGET_BYTES);
        match gpu {
            Some(gpu) if gpu.pool == MemoryPool::Separate => Self::Split {
                cpu_bytes: preference
                    .unwrap_or(automatic_cpu)
                    .min(ceiling.unwrap_or(u64::MAX)),
                gpu_bytes: gpu_limit(preference, gpu),
            },
            _ => {
                let bytes = preference.unwrap_or(DEFAULT_COMBINED_TARGET_BYTES);
                Self::Combined(gpu.map_or(bytes, |gpu| bytes.min(gpu.limit_bytes)))
            }
        }
    }

    /// The preference Automatic stands for on the device: the combined
    /// target on unified memory, the system-memory target beside a discrete
    /// GPU. Switching Automatic off starts from it.
    pub fn automatic_preference(gpu: Option<crate::gpu::GpuMemoryNow>) -> u64 {
        match Self::for_device(None, gpu) {
            Self::Combined(bytes) => bytes,
            Self::Split { cpu_bytes, .. } => cpu_bytes,
        }
    }

    /// How far `resources` exceed the target on `side`. A combined target
    /// has one total, whichever side is asked.
    pub fn over(self, resources: &MemoryResources, side: Side) -> u64 {
        match self {
            Self::Combined(bytes) => resources.total_bytes.saturating_sub(bytes),
            Self::Split {
                cpu_bytes,
                gpu_bytes,
            } => {
                let cpu = resources.cpu_bytes.saturating_sub(cpu_bytes);
                let gpu = resources.gpu_bytes.saturating_sub(gpu_bytes);
                match side {
                    Side::Cpu => cpu,
                    Side::Gpu => gpu,
                    Side::Any => cpu.max(gpu),
                }
            }
        }
    }

    /// What must go from `resources` on each side to meet the target. On
    /// a combined target both sides carry the one total's excess.
    pub fn shortfall(self, resources: &MemoryResources) -> SideBytes {
        SideBytes {
            cpu_bytes: self.over(resources, Side::Cpu),
            gpu_bytes: self.over(resources, Side::Gpu),
        }
    }

    /// The target below `resources` by `shortfall` on each side. A combined
    /// target drops by the larger of the two.
    pub fn lowered(self, resources: &MemoryResources, shortfall: SideBytes) -> Self {
        match self {
            Self::Combined(_) => {
                Self::Combined(resources.total_bytes.saturating_sub(shortfall.bytes()))
            }
            Self::Split { .. } => Self::Split {
                cpu_bytes: resources.cpu_bytes.saturating_sub(shortfall.cpu_bytes),
                gpu_bytes: resources.gpu_bytes.saturating_sub(shortfall.gpu_bytes),
            },
        }
    }

    /// The larger of two targets on each side.
    fn max(self, other: Self) -> Self {
        match (self, other) {
            (
                Self::Split {
                    cpu_bytes,
                    gpu_bytes,
                },
                Self::Split {
                    cpu_bytes: other_cpu,
                    gpu_bytes: other_gpu,
                },
            ) => Self::Split {
                cpu_bytes: cpu_bytes.max(other_cpu),
                gpu_bytes: gpu_bytes.max(other_gpu),
            },
            (Self::Combined(bytes), Self::Combined(other)) => Self::Combined(bytes.max(other)),
            _ => unreachable!("one device has one kind of target"),
        }
    }

    /// GPU memory that fits beside `resources`: the room on the GPU side,
    /// or in the one total.
    fn gpu_room(self, resources: &MemoryResources) -> u64 {
        match self {
            Self::Combined(bytes) => bytes.saturating_sub(resources.total_bytes),
            Self::Split { gpu_bytes, .. } => gpu_bytes.saturating_sub(resources.gpu_bytes),
        }
    }
}

/// The GPU limit for a memory cache preference: the device's own, lowered
/// beside a discrete GPU by a preference below it.
pub fn gpu_limit(preference: Option<u64>, gpu: crate::gpu::GpuMemoryNow) -> u64 {
    match preference {
        Some(bytes) if gpu.pool == MemoryPool::Separate => bytes.min(gpu.limit_bytes),
        _ => gpu.limit_bytes,
    }
}

#[derive(Debug, serde::Serialize)]
pub struct MemoryTrim {
    pub resources: MemoryResources,
    pub target: MemoryTarget,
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
            .saturating_add(buffer_owners)
            .saturating_add(reservation.exclusive_cpu_bytes);
        let gpu_bytes = buffers
            .into_iter()
            .map(|buffer| buffer.capacity())
            .sum::<u64>()
            .saturating_add(reservation.exclusive_gpu_bytes);
        MemoryResources {
            cpu_bytes,
            gpu_bytes,
            reserved_bytes: reservation.exclusive_bytes(),
            total_bytes: cpu_bytes.saturating_add(gpu_bytes),
        }
    }

    /// An upper estimate of what `trim_memory` could release from each
    /// side, to within bookkeeping bytes. Storage with several owners is
    /// counted for each.
    pub(super) fn releasable_bytes(&self, working: &WorkingSet) -> SideBytes {
        let working = working.releasable_bytes();
        SideBytes {
            cpu_bytes: working.cpu_bytes + self.cached_preparation_bytes() as u64,
            ..working
        }
    }

    /// Trim optional checkpoints on unprotected photos, then preparation no
    /// retained photo owns, then whatever unprotected item was used longest ago
    /// (one edit's restart inputs or a whole working photo). Optional checkpoints
    /// on eviction-protected photos go only if the target is still exceeded.
    /// Eviction-protected and guarded photos are never evicted. When they alone
    /// exceed the target, the overage is reported instead of rebuilding them
    /// after every render. With a CPU and a GPU target, each step runs only
    /// while the side it frees is over.
    pub fn trim_memory(
        &self,
        working: &mut WorkingSet,
        target: impl Into<MemoryTarget>,
        reservation: &MemoryReservation,
    ) -> MemoryTrim {
        let target = target.into();
        let resources = self.memory_resources(working, reservation);
        self.release_memory(
            working,
            target,
            target,
            reservation,
            resources,
            SpareRelease::Target,
        )
    }

    /// Trim as `trim_memory` does, down to `limit`, which admission sets
    /// below the target to make room for running photos together. An
    /// eviction-protected photo's finishing input goes only to meet the
    /// target: its next finishing edit restarts there, which is worth more
    /// than running wider. `resources` is the caller's walk of `working` and
    /// `reservation` now. `reason` names why for the spare this frees.
    pub(crate) fn release_memory(
        &self,
        working: &mut WorkingSet,
        limit: MemoryTarget,
        target: MemoryTarget,
        reservation: &MemoryReservation,
        mut resources: MemoryResources,
        reason: SpareRelease,
    ) -> MemoryTrim {
        let _scope = crate::diagnostics::scope(crate::diagnostics::Category::Memory, "memory.trim");
        // Spare and cached uploads are resident too. They only make later work
        // cheaper, so whatever of them does not fit the target beside what is
        // retained goes before anything retained. Admission does not count
        // them, because the next render allocates out of them, so releasing
        // for admission, below the target, leaves them.
        self.gpu
            .trim_kept_for_reuse(target.gpu_room(&resources), reason);
        self.trim_while(
            working,
            reservation,
            limit,
            Side::Gpu,
            &mut resources,
            |_, working| working.trim_optional_unprotected(),
        );
        // Preparation is system memory alone. Beside a discrete GPU it goes
        // only for a CPU shortfall.
        if limit.over(&resources, Side::Cpu) > 0 {
            self.trim_while(
                working,
                reservation,
                limit,
                Side::Cpu,
                &mut resources,
                |engine, working| {
                    let (retained, origins): (Vec<_>, Vec<_>) = working.retained_inputs().unzip();
                    // Cold preparation frees at most all the preparation held.
                    let preparation = engine.cached_preparation_bytes() as u64;
                    engine
                        .trim_cold_preparation(&retained, &origins)
                        .then_some(preparation)
                },
            );
        }
        let mut evicted_photos = Vec::new();
        // Restart inputs are GPU stages, so a system-memory shortfall passes
        // them over. On a combined target the GPU pass meets the one total.
        for (side, restart_inputs) in [(Side::Gpu, true), (Side::Cpu, false)] {
            self.trim_while(
                working,
                reservation,
                limit,
                side,
                &mut resources,
                |_, working| {
                    let (trimmed, freed) = working.trim_least_recent(restart_inputs)?;
                    if let Trimmed::Photo(key) = trimmed {
                        crate::diagnostics::event(
                            crate::diagnostics::Category::Cache,
                            "cache.processing.evicted",
                            |fields| {
                                fields.u64("session", key.photo);
                                fields.str("kind", key.resolution.name());
                                fields.str("reason", "memory_target");
                            },
                        );
                        evicted_photos.push(key);
                    }
                    Some(freed)
                },
            );
        }
        self.trim_while(
            working,
            reservation,
            limit,
            Side::Gpu,
            &mut resources,
            |_, working| working.trim_optional_protected(false),
        );
        self.trim_while(
            working,
            reservation,
            limit.max(target),
            Side::Gpu,
            &mut resources,
            |_, working| working.trim_optional_protected(true),
        );
        // Storage released above returns as spare.
        self.gpu
            .trim_kept_for_reuse(target.gpu_room(&resources), reason);
        let over_target_bytes = target.over(&resources, Side::Any);
        use crate::diagnostics::{counter, Category::Memory};
        counter(
            Memory,
            "memory.retained_bytes",
            resources.total_bytes as f64,
        );
        counter(Memory, "memory.gpu_bytes", resources.gpu_bytes as f64);
        counter(Memory, "memory.cpu_bytes", resources.cpu_bytes as f64);
        counter(
            Memory,
            "memory.reserved_bytes",
            resources.reserved_bytes as f64,
        );
        match target {
            MemoryTarget::Combined(bytes) => {
                counter(Memory, "memory.target_bytes", bytes as f64);
            }
            MemoryTarget::Split {
                cpu_bytes,
                gpu_bytes,
            } => {
                counter(Memory, "memory.cpu_target_bytes", cpu_bytes as f64);
                counter(Memory, "memory.gpu_target_bytes", gpu_bytes as f64);
            }
        }
        counter(Memory, "memory.over_target_bytes", over_target_bytes as f64);
        MemoryTrim {
            resources,
            target,
            over_target_bytes,
            evicted_photos,
        }
    }

    /// Trim with `step` while memory exceeds `limit` on `side`, as
    /// [`bounded_trim`] does. `resources` is the last walk, current again on return.
    fn trim_while(
        &self,
        working: &mut WorkingSet,
        reservation: &MemoryReservation,
        limit: MemoryTarget,
        side: Side,
        resources: &mut MemoryResources,
        mut step: impl FnMut(&Self, &mut WorkingSet) -> Option<u64>,
    ) {
        #[cfg(test)]
        let start = resources.total_bytes;
        bounded_trim(
            working,
            resources,
            0,
            |resources| limit.over(resources, side),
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
    /// Memory walks on this thread, for tests that bound their cost.
    pub(super) static WALKS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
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
