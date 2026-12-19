//! Prevents a later GPU write from changing an image that still has readers, and
//! recycles released storage within active renders and across consecutive renders.

use super::attribution::{Charge, Owner};
use super::MemoryPool;
use crate::platform::sync::Mutex;
use std::any::Any;
use std::collections::VecDeque;
use std::fmt;
use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::sync::Weak;

#[cfg(test)]
#[path = "storage_test.rs"]
mod tests;

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

/// Creating a large buffer costs more than the work it holds, mostly for fresh
/// memory pages. Smaller requests are not worth keeping spare.
const MIN_RECYCLED_BYTES: u64 = 1 << 20;
/// A cached image keeps its whole buffer resident, so a reused buffer may be at
/// most half again as large as the request.
fn fits(capacity: u64, size: u64) -> bool {
    capacity >= size && capacity * 2 <= size * 3
}
/// Warm spare kept between consecutive renders on unified memory, so repeated
/// interactive edits recycle large output buffers (including Half-scale
/// Merrill and Quattro working buffers) without fresh VM allocation or
/// zero-faulting. Unified memory is shared with the system, so idle spare
/// stays small there. Beside a discrete GPU, trimming memory to the target
/// is the only bound.
const MAX_IDLE_UNIFIED_SPARE_BYTES: u64 = 192 << 20;
/// Bounded cache of small immutable GPU lookup tables (tone curves, code response
/// tables, resize phase weights) reused across consecutive edits. Freed when
/// memory is trimmed.
const MAX_CACHED_UPLOADS: usize = 12;

pub(super) enum UploadKey {
    Shared(Weak<dyn Any + Send + Sync>),
    Keyed(&'static str, [u64; 2]),
}

impl UploadKey {
    fn is_live(&self) -> bool {
        match self {
            Self::Shared(owner) => owner.strong_count() > 0,
            Self::Keyed(_, _) => true,
        }
    }

    fn matches(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Shared(existing), Self::Shared(target)) => {
                existing.strong_count() > 0 && Weak::ptr_eq(existing, target)
            }
            (Self::Keyed(existing_label, existing_key), Self::Keyed(label, key)) => {
                existing_label == label && existing_key == key
            }
            _ => false,
        }
    }
}

struct CachedUpload {
    key: UploadKey,
    buffer: ReadGuard,
}

/// Caches immutable uploaded LUTs across consecutive edits on one device.
/// Shared-table entries hold a `Weak` to the CPU `Shared<T>` owner so dead tables
/// never alias freshly allocated tables at the same address.
#[derive(Default)]
pub(super) struct UploadCache(Mutex<VecDeque<CachedUpload>>);

/// Move the entries `stale` names into `dropped`, which the caller frees
/// after it has released the cache's lock.
fn remove_where(
    entries: &mut VecDeque<CachedUpload>,
    dropped: &mut Vec<CachedUpload>,
    stale: impl Fn(&CachedUpload) -> bool,
) {
    for entry in std::mem::take(entries) {
        if stale(&entry) {
            dropped.push(entry);
        } else {
            entries.push_back(entry);
        }
    }
}

impl UploadCache {
    fn entries(&self) -> crate::platform::sync::MutexGuard<'_, VecDeque<CachedUpload>> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub(super) fn get(&self, key: &UploadKey) -> Option<ReadGuard> {
        let mut dropped = Vec::new();
        let found = {
            let mut entries = self.entries();
            remove_where(&mut entries, &mut dropped, |entry| !entry.key.is_live());
            entries
                .iter()
                .position(|entry| entry.key.matches(key))
                .and_then(|index| entries.remove(index))
                .map(|entry| {
                    let buffer = entry.buffer.clone();
                    entries.push_back(entry);
                    buffer
                })
        };
        drop(dropped);
        found
    }

    pub(super) fn insert(&self, key: UploadKey, buffer: ReadGuard) {
        buffer.transfer(Owner::UploadCache);
        let mut dropped = Vec::new();
        {
            let mut entries = self.entries();
            remove_where(&mut entries, &mut dropped, |entry| {
                !entry.key.is_live() || entry.key.matches(&key)
            });
            entries.push_back(CachedUpload { key, buffer });
            while entries.len() > MAX_CACHED_UPLOADS {
                if let Some(evicted) = entries.pop_front() {
                    dropped.push(evicted);
                }
            }
        }
        drop(dropped);
    }

    #[cfg(test)]
    pub(super) fn clear(&self) {
        let drained = std::mem::take(&mut *self.entries());
        drop(drained);
    }

    pub(super) fn bytes(&self) -> u64 {
        self.entries()
            .iter()
            .map(|entry| entry.buffer.capacity())
            .sum()
    }

    /// Drop the uploads used longest ago until at most `keep` bytes remain.
    pub(super) fn trim_to(&self, keep: u64) {
        let mut dropped = Vec::new();
        {
            let mut entries = self.entries();
            let mut bytes: u64 = entries.iter().map(|entry| entry.buffer.capacity()).sum();
            while bytes > keep {
                let Some(oldest) = entries.pop_front() else {
                    break;
                };
                bytes -= oldest.buffer.capacity();
                dropped.push(oldest);
            }
        }
        drop(dropped);
    }
}

/// Why spare storage was freed, which diagnostics record.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SpareRelease {
    /// Larger than idle spare may hold on unified memory: not kept as it was
    /// released, or freed when the last job ended.
    Oversized,
    /// Over the idle limit, or over the running jobs' high-water mark.
    Limit,
    /// Retained memory left it no room under the target.
    Target,
    /// Released to admit a job: what did not fit the target beside released
    /// cache, or every spare buffer before a lone job over the GPU limit.
    Admission,
    /// Everything releasable went after the GPU ran out of memory.
    OutOfMemory,
    /// No photo was open to reuse it.
    Unused,
}

impl SpareRelease {
    fn name(self) -> &'static str {
        match self {
            Self::Oversized => "oversized",
            Self::Limit => "limit",
            Self::Target => "target",
            Self::Admission => "admission",
            Self::OutOfMemory => "out_of_memory",
            Self::Unused => "unused",
        }
    }
}

/// Spare buffers freed together, recorded once the recycler's lock is released.
#[derive(Default)]
struct Freed {
    buffers: u64,
    bytes: u64,
}

impl Freed {
    fn add(&mut self, buffer: &wgpu::Buffer) {
        self.buffers += 1;
        self.bytes += buffer.size();
    }

    fn record(self, reason: SpareRelease) {
        if self.buffers == 0 {
            return;
        }
        crate::diagnostics::event(
            crate::diagnostics::Category::Memory,
            "memory.spare_released",
            |fields| {
                fields
                    .str("reason", reason.name())
                    .u64("buffers", self.buffers)
                    .u64("bytes", self.bytes);
            },
        );
    }
}

/// Storage released by completed or ongoing renders, kept for later requests. One
/// recycler serves every executor of a device, so the spare limits are app-wide.
pub(super) struct Recycler(Mutex<State>);

/// A spare buffer, charged to [`Owner::Spare`] while it waits.
struct Spare {
    buffer: wgpu::Buffer,
    charge: Charge,
}

#[derive(Default)]
struct State {
    /// Oldest first, so sizes no request has wanted leave before fresh ones.
    buffers: VecDeque<Spare>,
    bytes: u64,
    /// Recyclable storage held by guards.
    live: u64,
    /// Peak `live` (plus any warm idle spare carried in) since the first running job began.
    high: u64,
    jobs: usize,
    /// The most spare kept while no job runs.
    idle_limit: u64,
}

/// Active renders keep spare within their high-water mark. When the last
/// scope drops, spare trims to the idle limit. Trimming memory to the target
/// bounds both.
pub(crate) struct ReuseScope(Arc<Recycler>);

impl State {
    fn spare_limit(&self) -> u64 {
        if self.jobs > 0 {
            u64::MAX
        } else {
            self.idle_limit
        }
    }

    /// Active jobs never lift held storage above their own high-water mark.
    /// Between jobs, spare stays within the idle limit.
    fn trim(&mut self) -> Trimmed {
        let limit = self.spare_limit();
        let mut trimmed = Trimmed::default();
        // Drop buffers that individually exceed the current limit before FIFO
        // eviction so an oversized native buffer at the tail does not wipe out
        // smaller warm buffers ahead of it when transitioning to idle.
        self.buffers.retain(|spare| {
            if spare.buffer.size() <= limit {
                true
            } else {
                self.bytes -= spare.buffer.size();
                trimmed.oversized.add(&spare.buffer);
                false
            }
        });
        while self.bytes > limit || (self.jobs > 0 && self.live + self.bytes > self.high) {
            let Some(oldest) = self.buffers.pop_front() else {
                break;
            };
            self.bytes -= oldest.buffer.size();
            trimmed.over_limit.add(&oldest.buffer);
        }
        trimmed
    }
}

/// What a trim of spare freed, for being too large and for the limit or the
/// high-water mark.
#[derive(Default)]
struct Trimmed {
    oversized: Freed,
    over_limit: Freed,
}

impl Trimmed {
    /// Call once the recycler's lock is released.
    fn record(self) {
        self.oversized.record(SpareRelease::Oversized);
        self.over_limit.record(SpareRelease::Limit);
    }
}

/// The most spare kept while no job runs on a device of this kind.
fn idle_limit(pool: MemoryPool) -> u64 {
    match pool {
        MemoryPool::Shared => MAX_IDLE_UNIFIED_SPARE_BYTES,
        MemoryPool::Separate => u64::MAX,
    }
}

impl Recycler {
    pub(super) fn new(pool: MemoryPool) -> Self {
        Self(Mutex::new(State {
            idle_limit: idle_limit(pool),
            ..State::default()
        }))
    }

    // Guards release storage while unwinding, so a poisoned lock must not panic again.
    fn state(&self) -> crate::platform::sync::MutexGuard<'_, State> {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn recycles(size: u64) -> bool {
        size >= MIN_RECYCLED_BYTES
    }

    /// The smallest spare buffer that holds `size` within the fit limit, and
    /// its charge, which the caller moves to the new owner. Its previous
    /// contents remain; `Context::storage` clears `0..size`, while
    /// `Context::output_storage` requires callers to overwrite `0..size` before reading.
    pub(super) fn take(&self, size: u64) -> Option<(wgpu::Buffer, Charge)> {
        // Clearing a range needs the copy alignment.
        if !Self::recycles(size) || !size.is_multiple_of(wgpu::COPY_BUFFER_ALIGNMENT) {
            return None;
        }
        let mut spare = self.state();
        let index = spare
            .buffers
            .iter()
            .enumerate()
            .filter(|(_, spare)| fits(spare.buffer.size(), size))
            .min_by_key(|(_, spare)| spare.buffer.size())
            .map(|(index, _)| index)?;
        let taken = spare.buffers.remove(index)?;
        let capacity = taken.buffer.size();
        spare.bytes -= capacity;
        spare.live += capacity;
        spare.high = spare.high.max(spare.live);
        Some((taken.buffer, taken.charge))
    }

    /// Allocate a new buffer of `capacity` that `ReadGuard::recyclable` will
    /// hold. Spare is released first: the capacity counts as held before the
    /// device is asked for it, so spare the running jobs' high-water mark no
    /// longer leaves room for is freed before the new buffer exists. A failed
    /// allocation leaves the high-water mark raised, as a retry asks for the
    /// same size.
    pub(super) fn hold_new<T, E>(
        &self,
        capacity: u64,
        allocate: impl FnOnce() -> Result<T, E>,
    ) -> Result<T, E> {
        if !Self::recycles(capacity) {
            return allocate();
        }
        let freed = {
            let mut spare = self.state();
            spare.live += capacity;
            spare.high = spare.high.max(spare.live);
            spare.trim()
        };
        freed.record();
        allocate().inspect_err(|_| self.state().live -= capacity)
    }

    fn release(&self, buffer: wgpu::Buffer, charge: Charge) {
        let mut spare = self.state();
        spare.live -= buffer.size();
        // Work already submitted may still use it. Trimming frees it at once
        // when it is larger than spare may hold.
        charge.hand_over(Owner::Spare);
        spare.bytes += buffer.size();
        spare.buffers.push_back(Spare { buffer, charge });
        let freed = spare.trim();
        drop(spare);
        freed.record();
    }

    pub(super) fn scope(self: &Arc<Self>) -> ReuseScope {
        let mut spare = self.state();
        if spare.jobs == 0 {
            // Preserve warm idle buffers inside the new job's high-water mark.
            spare.high = spare.live + spare.bytes;
        }
        spare.jobs += 1;
        ReuseScope(self.clone())
    }

    #[cfg(test)]
    pub(super) fn drop_spare(&self) {
        let mut spare = self.state();
        spare.buffers.clear();
        spare.bytes = 0;
    }

    /// Free the spare released longest ago until at most `keep` bytes remain.
    pub(super) fn trim_to(&self, keep: u64, reason: SpareRelease) {
        let mut freed = Freed::default();
        {
            let mut spare = self.state();
            while spare.bytes > keep {
                let Some(oldest) = spare.buffers.pop_front() else {
                    break;
                };
                spare.bytes -= oldest.buffer.size();
                freed.add(&oldest.buffer);
            }
        }
        freed.record(reason);
    }

    pub(super) fn spare_bytes(&self) -> u64 {
        self.state().bytes
    }
}

impl Drop for ReuseScope {
    fn drop(&mut self) {
        let mut spare = self.0.state();
        spare.jobs -= 1;
        if spare.jobs == 0 {
            let freed = spare.trim();
            drop(spare);
            freed.record();
        }
    }
}

struct Allocation {
    buffer: wgpu::Buffer,
    /// The bytes requested. A recycled buffer can be larger.
    size: u64,
    recycler: Option<Arc<Recycler>>,
    /// Taken when the buffer returns as spare.
    charge: Option<Charge>,
    id: u64,
    generation: u64,
    label: String,
    last_writer: &'static str,
}
impl fmt::Debug for Allocation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Allocation")
            .field("id", &self.id)
            .field("generation", &self.generation)
            .field("label", &self.label)
            .field("last_writer", &self.last_writer)
            .field("bytes", &self.size)
            .field("capacity", &self.buffer.size())
            .finish()
    }
}
impl Drop for Allocation {
    fn drop(&mut self) {
        trace_buffers!("RELEASE {}.{}", self.id, self.generation);
        // Every GPU method submits its commands before its guards drop, so a
        // later user's commands follow this buffer's last use in queue order.
        if let (Some(recycler), Some(charge)) = (&self.recycler, self.charge.take()) {
            recycler.release(self.buffer.clone(), charge);
        }
    }
}

/// Keep the current contents alive while a caller reads them. Clones keep
/// the same read claim, so none of them can be bypassed by a later write.
#[derive(Clone, Debug)]
pub(crate) struct ReadGuard(Arc<Allocation>);

/// A write needs sole access so retained images cannot change underneath readers.
/// This guard cannot be cloned or outlive the mutable borrow. Dispatch submits
/// its commands while the borrow is still held.
pub(crate) struct WriteGuard<'a>(&'a mut Allocation);

pub(crate) enum Binding<'a> {
    Read(&'a ReadGuard),
    Write(WriteGuard<'a>),
}

impl ReadGuard {
    pub(super) fn new(buffer: wgpu::Buffer, charge: Charge, label: &str) -> Self {
        let size = buffer.size();
        Self::with_size(buffer, size, None, charge, label)
    }
    /// Storage that returns to `recycler` when its last owner drops it. The
    /// recycler already counts it as held: it came from `Recycler::take` or
    /// `Recycler::hold_new`.
    pub(super) fn recyclable(
        buffer: wgpu::Buffer,
        size: u64,
        recycler: &Arc<Recycler>,
        charge: Charge,
        label: &str,
    ) -> Self {
        let recycler = Recycler::recycles(buffer.size()).then(|| recycler.clone());
        Self::with_size(buffer, size, recycler, charge, label)
    }
    fn with_size(
        buffer: wgpu::Buffer,
        size: u64,
        recycler: Option<Arc<Recycler>>,
        charge: Charge,
        label: &str,
    ) -> Self {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        trace_buffers!("ALLOC {id}.0 {size} {} {label}", buffer.size());
        Self(Arc::new(Allocation {
            buffer,
            size,
            recycler,
            charge: Some(charge),
            id,
            generation: 0,
            label: label.into(),
            last_writer: "allocation/upload",
        }))
    }
    /// The bytes requested, which is what shaders see bound.
    pub fn size(&self) -> u64 {
        self.0.size
    }
    /// The memory held, for accounting. A recycled buffer can exceed `size`.
    pub(crate) fn capacity(&self) -> u64 {
        self.0.buffer.size()
    }
    pub(super) fn binding(&self) -> wgpu::BindingResource<'_> {
        self.0.binding()
    }
    pub(crate) fn owned_cpu_bytes(&self) -> usize {
        size_of::<Allocation>() + self.0.label.capacity()
    }
    pub(crate) fn identity(&self) -> (u64, u64) {
        (self.0.id, self.0.generation)
    }
    /// Who holds the buffer.
    pub(crate) fn owner(&self) -> Owner {
        self.charge().owner()
    }
    /// Move the buffer to another owner.
    pub(crate) fn transfer(&self, to: Owner) {
        self.charge().transfer(to);
    }
    fn charge(&self) -> &Charge {
        self.0
            .charge
            .as_ref()
            .expect("a live allocation is charged")
    }
    /// Aliases retain one allocation and consume the cache budget only once.
    pub(crate) fn shares_storage(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
    pub fn readers(&self) -> usize {
        Arc::strong_count(&self.0)
    }
    pub fn exclusive(&self) -> bool {
        self.readers() == 1
    }

    /// Check both borrowed readers and separately retained images or cache entries.
    /// A failed check means an invalid write was attempted. Allocating another
    /// buffer here would hide the ownership bug rather than fix it.
    pub fn write(&mut self) -> WriteGuard<'_> {
        assert!(
            self.exclusive(),
            "GPU write with retained readers: {:?}; owners={}",
            self.0,
            self.readers()
        );
        let allocation = Arc::get_mut(&mut self.0).expect("exclusive GPU allocation");
        allocation.generation = allocation
            .generation
            .checked_add(1)
            .expect("GPU generation overflow");
        WriteGuard(allocation)
    }
    // Raw handles would let processing code bypass these ownership checks.
    // Keep access inside the GPU module rather than exposing Deref or AsRef.
    pub(super) fn raw(&self) -> &wgpu::Buffer {
        &self.0.buffer
    }
}
impl Allocation {
    fn binding(&self) -> wgpu::BindingResource<'_> {
        wgpu::BindingResource::Buffer(wgpu::BufferBinding {
            buffer: &self.buffer,
            offset: 0,
            size: std::num::NonZeroU64::new(self.size),
        })
    }
}
impl WriteGuard<'_> {
    #[cfg(test)]
    pub(super) fn trace_copy(&self, source: &ReadGuard, bytes: u64) {
        let (id, generation) = source.identity();
        trace_buffers!(
            "COPY {id}.{generation} {}.{} {bytes}",
            self.0.id,
            self.0.generation
        );
    }

    pub(super) fn raw(&self) -> &wgpu::Buffer {
        &self.0.buffer
    }
    pub(super) fn submitted(&mut self, stage: &'static str) {
        self.0.last_writer = stage;
    }
}
#[cfg(test)]
impl fmt::Debug for Binding<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Read(g) => write!(f, "r{}.{}", g.0.id, g.0.generation),
            Self::Write(g) => write!(f, "w{}.{}", g.0.id, g.0.generation),
        }
    }
}

impl Binding<'_> {
    pub(super) fn binding(&self) -> wgpu::BindingResource<'_> {
        match self {
            Self::Read(guard) => guard.binding(),
            Self::Write(guard) => guard.0.binding(),
        }
    }
    pub(super) fn submitted(&mut self, stage: &'static str) {
        if let Self::Write(guard) = self {
            guard.submitted(stage);
        }
    }
}
