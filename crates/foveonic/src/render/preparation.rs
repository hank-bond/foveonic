//! Reuses bounded preparation per photograph, keyed by its other inputs, independently of decoded sensor ownership.

use super::Engine;
use crate::{
    nodes::{
        color::{log_reconstruction, weighted_white_balance},
        finish::{code_crop, code_response, signed_response},
        sensor::{
            chroma_clusters, chroma_repair, column_gain, fppd, highlight, hlp_calibration,
            luma_cluster, ordered_blue_repair, phase_gain,
        },
    },
    recipe::{Key, RetainedBytes, Shared},
    source::{Metadata, Result},
};
use std::sync::{Arc, Weak};

// The current and previous value while a control is dragged. A Merrill tone
// table is 256 KiB and a Quattro response 768 KiB.
const RECENT_PER_PHOTO: usize = 2;
const PREPARED_SOURCES: usize = 8;
pub(super) const PREPARED_BYTES: usize = 64 * 1024 * 1024;

/// How long the cache keeps a preparation for its photograph.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Keep {
    /// Depends only on the photograph. Kept while the photograph is recent.
    ForPhoto,
    /// Depends on settings too, so edits keep making new ones. Each
    /// photograph keeps its `RECENT_PER_PHOTO` most recently used of each type.
    Recent,
}
struct Clipping {
    metadata: Weak<Metadata>,
    grid: Option<super::WorkingGrid>,
    flags: Shared<u32>,
}
/// A preparation built from a photograph's immutable metadata and the inputs
/// its key names, so repeated edits share it.
pub(crate) trait Preparation: Send + Sync + 'static {
    /// Adds payloads held beyond the value itself. Fixed-size values have none.
    fn account(&self, _retained: &mut RetainedBytes) {}
}
/// A preparation some photographs do not have.
impl<T: Preparation> Preparation for Option<T> {
    fn account(&self, retained: &mut RetainedBytes) {
        if let Some(prepared) = self {
            prepared.account(retained);
        }
    }
}
impl Preparation for code_response::Prepared {
    fn account(&self, retained: &mut RetainedBytes) {
        code_response::Prepared::account(self, retained);
    }
}
impl Preparation for Shared<f32> {
    fn account(&self, retained: &mut RetainedBytes) {
        Shared::account(self, retained);
    }
}
impl Preparation for ordered_blue_repair::Prepared {
    fn account(&self, retained: &mut RetainedBytes) {
        ordered_blue_repair::Prepared::account(self, retained);
    }
}
impl Preparation for chroma_repair::Prepared {
    fn account(&self, retained: &mut RetainedBytes) {
        chroma_repair::Prepared::account(self, retained);
    }
}
impl Preparation for chroma_clusters::Prepared {
    fn account(&self, retained: &mut RetainedBytes) {
        chroma_clusters::Prepared::account(self, retained);
    }
}
impl Preparation for luma_cluster::Prepared {
    fn account(&self, retained: &mut RetainedBytes) {
        luma_cluster::Prepared::account(self, retained);
    }
}
impl Preparation for hlp_calibration::Prepared {
    fn account(&self, retained: &mut RetainedBytes) {
        hlp_calibration::Prepared::account(self, retained);
    }
}
impl Preparation for signed_response::Prepared {
    fn account(&self, retained: &mut RetainedBytes) {
        signed_response::Prepared::account(self, retained);
    }
}
impl Preparation for log_reconstruction::Prepared {
    fn account(&self, retained: &mut RetainedBytes) {
        log_reconstruction::Prepared::account(self, retained);
    }
}
impl Preparation for weighted_white_balance::Prepared {}
impl Preparation for column_gain::Prepared {
    fn account(&self, retained: &mut RetainedBytes) {
        column_gain::Prepared::account(self, retained);
    }
}
impl Preparation for phase_gain::Prepared {
    fn account(&self, retained: &mut RetainedBytes) {
        phase_gain::Prepared::account(self, retained);
    }
}
impl Preparation for code_crop::Prepared {
    fn account(&self, retained: &mut RetainedBytes) {
        code_crop::Prepared::account(self, retained);
    }
}
impl Preparation for fppd::Prepared {
    fn account(&self, retained: &mut RetainedBytes) {
        fppd::Prepared::account(self, retained);
    }
}

/// A cached preparation of any type, with the accounting for that type.
struct Stored {
    prepared: Arc<dyn std::any::Any + Send + Sync>,
    account: fn(&Arc<dyn std::any::Any + Send + Sync>, &mut RetainedBytes),
}
impl Stored {
    fn new<T: Preparation>(prepared: Arc<T>) -> Self {
        Self {
            prepared,
            account: |prepared, retained| {
                let prepared = prepared.clone().downcast::<T>().expect("stored type");
                if retained.owner(prepared.clone(), std::mem::size_of::<T>()) {
                    prepared.account(retained);
                }
            },
        }
    }
    fn get<T: Preparation>(&self) -> Option<Arc<T>> {
        self.prepared.clone().downcast().ok()
    }
    fn holds<T: Preparation>(&self) -> bool {
        self.prepared.is::<T>()
    }
    fn account(&self, retained: &mut RetainedBytes) {
        (self.account)(&self.prepared, retained);
    }
}
struct Entry {
    metadata: Weak<Metadata>,
    key: Key,
    keep: Keep,
    prepared: Stored,
    bytes: usize,
}

fn same_metadata(previous: &Weak<Metadata>, metadata: &Arc<Metadata>) -> bool {
    previous
        .upgrade()
        .is_some_and(|old| Arc::ptr_eq(&old, metadata))
}

#[derive(Default)]
pub(super) struct Cache {
    clipping: Option<Clipping>,
    prepared: Vec<Entry>,
}
impl Cache {
    fn trim_cold(&mut self, retained: &[&Arc<Metadata>]) -> bool {
        let cold = |metadata: &Weak<Metadata>| {
            !retained
                .iter()
                .any(|current| same_metadata(metadata, current))
        };
        if self
            .clipping
            .as_ref()
            .is_some_and(|entry| cold(&entry.metadata))
        {
            self.clipping = None;
            return true;
        }
        if let Some(index) = self.prepared.iter().position(|entry| cold(&entry.metadata)) {
            self.prepared.remove(index);
            if self.prepared.is_empty() {
                self.prepared.shrink_to_fit();
            }
            return true;
        }
        false
    }
    /// The stored preparation of this type and key for the photograph, marked
    /// most recently used. A photo constant can first be stored by an edit
    /// that happened to ask for the same inputs, so asking with
    /// `Keep::ForPhoto` promotes it.
    fn find<T: Preparation>(
        &mut self,
        metadata: &Arc<Metadata>,
        key: &Key,
        keep: Keep,
    ) -> Option<Arc<T>> {
        self.prepared
            .retain(|entry| entry.metadata.strong_count() > 0);
        let (index, prepared) = self
            .prepared
            .iter()
            .enumerate()
            .find_map(|(index, entry)| {
                (same_metadata(&entry.metadata, metadata) && entry.key == *key)
                    .then(|| entry.prepared.get::<T>())
                    .flatten()
                    .map(|prepared| (index, prepared))
            })?;
        // The most recently used preparation is the last to be trimmed.
        let mut entry = self.prepared.remove(index);
        if keep == Keep::ForPhoto {
            entry.keep = Keep::ForPhoto;
        }
        self.prepared.push(entry);
        Some(prepared)
    }
    fn account(&self, retained: &mut RetainedBytes) {
        if let Some(entry) = &self.clipping {
            entry.flags.account(retained);
        }
        retained.add_bytes(self.prepared.capacity() * std::mem::size_of::<Entry>());
        for entry in &self.prepared {
            entry.key.account(retained);
            entry.prepared.account(retained);
        }
    }
    /// Stores a built preparation, or returns the one another render stored
    /// for the same inputs while this one was building.
    fn insert<T: Preparation>(
        &mut self,
        metadata: &Arc<Metadata>,
        key: Key,
        keep: Keep,
        prepared: T,
    ) -> Arc<T> {
        if let Some(stored) = self.find(metadata, &key, keep) {
            return stored;
        }
        let prepared = Arc::new(prepared);
        if keep == Keep::Recent {
            let recent = |entry: &Entry| {
                entry.keep == Keep::Recent
                    && entry.prepared.holds::<T>()
                    && same_metadata(&entry.metadata, metadata)
            };
            if self.prepared.iter().filter(|entry| recent(entry)).count() == RECENT_PER_PHOTO {
                // Entries are in order of last use.
                let oldest = self.prepared.iter().position(recent).expect("counted");
                self.prepared.remove(oldest);
            }
        }
        let stored = Stored::new(prepared.clone());
        let mut retained = RetainedBytes::default();
        key.account(&mut retained);
        stored.account(&mut retained);
        self.prepared.push(Entry {
            metadata: Arc::downgrade(metadata),
            key,
            keep,
            prepared: stored,
            bytes: retained.bytes(),
        });
        // Keep every preparation of the current photo together. An unusually
        // large catalogue can exceed the target alone. Retaining that explicitly
        // accounted bundle avoids rebuilding it on every edit.
        // Photographs from the most to the least recently used.
        let mut sources = Vec::new();
        for entry in self.prepared.iter().rev() {
            if !sources.contains(&entry.metadata.as_ptr()) {
                sources.push(entry.metadata.as_ptr());
            }
        }
        // A photograph leaves whole. Its entries need not be the oldest ones.
        for cold in sources.drain(PREPARED_SOURCES.min(sources.len())..) {
            self.prepared
                .retain(|entry| entry.metadata.as_ptr() != cold);
        }
        loop {
            let bytes: usize = self.prepared.iter().map(|entry| entry.bytes).sum();
            if bytes <= PREPARED_BYTES {
                break;
            }
            let Some(index) = self
                .prepared
                .iter()
                .position(|entry| !same_metadata(&entry.metadata, metadata))
            else {
                break;
            };
            self.prepared.remove(index);
        }
        prepared
    }
    #[cfg(test)]
    fn bytes(&self) -> usize {
        let mut retained = RetainedBytes::default();
        self.account(&mut retained);
        retained.bytes()
    }
}

impl Engine {
    pub(super) fn trim_cold_preparation(
        &self,
        retained: &[&Arc<Metadata>],
        origins: &[&crate::source::SourceOrigin],
    ) -> bool {
        if self
            .preparation
            .lock()
            .expect("metadata preparation cache")
            .trim_cold(retained)
        {
            return true;
        }
        self.trim_cold_source_preparation(origins)
    }
    /// The preparation of this type and key for the photograph, built when
    /// absent. Metadata is immutable, so the key names every other input.
    /// Neither the cache nor a preparation retains decoded sensor storage.
    pub(crate) fn prepared<T: Preparation>(
        &self,
        metadata: &Arc<Metadata>,
        key: Key,
        keep: Keep,
        build: impl FnOnce() -> Result<T>,
    ) -> Result<Arc<T>> {
        let cache = || {
            self.preparation
                .lock()
                .map_err(|_| "metadata preparation cache poisoned")
        };
        if let Some(prepared) = cache()?.find(metadata, &key, keep) {
            return Ok(prepared);
        }
        // Builds run unlocked so one photograph's preparation does not hold up
        // another's. Two renders may rarely build the same thing, and the
        // first to finish is kept.
        let prepared = build()?;
        Ok(cache()?.insert(metadata, key, keep, prepared))
    }
    /// Adds cached payloads to a shared inventory of engine and session ownership.
    pub(crate) fn account_preparation(&self, retained: &mut RetainedBytes) {
        self.preparation
            .lock()
            .expect("metadata preparation cache")
            .account(retained);
        self.account_source_preparation(retained);
    }

    /// Logical retained payloads and key-part storage, excluding allocator/Arc
    /// overhead and preparations owned only by sessions or rendered artifacts.
    pub fn cached_preparation_bytes(&self) -> usize {
        let mut retained = RetainedBytes::default();
        self.account_preparation(&mut retained);
        retained.bytes()
    }

    /// Drops engine-owned preparation when the working-set budget needs space.
    /// Existing graph keys remain immutable readers until their owners release them.
    pub fn clear_preparation(&self) {
        *self.preparation.lock().expect("metadata preparation cache") = Cache::default();
        *self
            .calibration_statistics
            .lock()
            .expect("calibration statistics cache") = Vec::new();
    }

    /// Reduced sensor data does not need the full sensor's clipping map.
    /// The caller must also release upstream graph keys to release their readers.
    pub fn release_native_preparation(&self, metadata: &Arc<Metadata>) {
        let mut cache = self.preparation.lock().expect("metadata preparation cache");
        if cache
            .clipping
            .as_ref()
            .is_some_and(|entry| same_metadata(&entry.metadata, metadata) && entry.grid.is_none())
        {
            cache.clipping = None;
        }
    }

    pub(crate) fn clipping_flags(
        &self,
        metadata: &Arc<Metadata>,
        grid: Option<super::WorkingGrid>,
    ) -> Result<Shared<u32>> {
        self.preparation
            .lock()
            .map_err(|_| "metadata preparation cache poisoned")?
            .clipping_flags(metadata, grid)
    }

    pub(crate) fn materialize_highlights(
        &self,
        metadata: &Arc<Metadata>,
        description: &highlight::Prepared,
    ) -> Result<Arc<highlight::Prepared>> {
        self.preparation
            .lock()
            .map_err(|_| "metadata preparation cache poisoned")?
            .materialize_highlights(metadata, description)
    }
}

impl Cache {
    #[cfg(test)]
    fn highlights(
        &mut self,
        metadata: &Arc<Metadata>,
        threshold: Option<f32>,
    ) -> Result<Arc<highlight::Prepared>> {
        self.materialize_highlights(metadata, &highlight::deferred(metadata, threshold)?)
    }

    fn clipping_flags(
        &mut self,
        metadata: &Arc<Metadata>,
        grid: Option<super::WorkingGrid>,
    ) -> Result<Shared<u32>> {
        if let Some(entry) = self.clipping.as_ref().filter(|entry| {
            same_metadata(&entry.metadata, metadata)
                && highlight::clipping_key(entry.grid) == highlight::clipping_key(grid)
        }) {
            return Ok(entry.flags.clone());
        }
        let flags: Shared<u32> = highlight::clipping(metadata, grid)?.into();
        self.clipping = Some(Clipping {
            metadata: Arc::downgrade(metadata),
            grid,
            flags: flags.clone(),
        });
        Ok(flags)
    }
    fn materialize_highlights(
        &mut self,
        metadata: &Arc<Metadata>,
        description: &highlight::Prepared,
    ) -> Result<Arc<highlight::Prepared>> {
        let flags = self.clipping_flags(metadata, description.grid)?;
        Ok(Arc::new(highlight::materialize(
            metadata,
            description,
            Some(flags),
        )?))
    }
}

#[cfg(test)]
#[path = "preparation_test.rs"]
mod tests;
