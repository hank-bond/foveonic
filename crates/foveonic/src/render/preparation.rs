//! Reuses bounded immutable metadata preparation independently of decoded sensor ownership.

use super::Engine;
use crate::{
    nodes::{
        color::color_mode,
        finish::tone,
        sensor::{
            chroma_clusters, chroma_repair, highlight, hlp_calibration, luma_cluster,
            ordered_blue_repair,
        },
    },
    recipe::{Key, RetainedBytes, Shared},
    source::{Metadata, Result},
};
use std::sync::{Arc, Weak};

const TONES_PER_SOURCE: usize = 2;
// Eight photos can each retain their Adaptive basis and adjusted response.
const TONE_CAPACITY: usize = 16;
const REPAIR_SOURCES: usize = 8;
pub(super) const REPAIR_BYTES: usize = 64 * 1024 * 1024;

struct Tone {
    metadata: Weak<Metadata>,
    key: Key,
    table: Shared<f32>,
}
struct Clipping {
    metadata: Weak<Metadata>,
    grid: Option<super::WorkingGrid>,
    flags: Shared<u32>,
}
/// A preparation that depends only on a photograph's immutable metadata, so one
/// photograph builds it once however many edits follow.
pub(crate) trait Preparation: Send + Sync + 'static {
    fn account(&self, retained: &mut RetainedBytes);
}
impl Preparation for ordered_blue_repair::Prepared {
    fn account(&self, retained: &mut RetainedBytes) {
        self.account(retained);
    }
}
impl Preparation for chroma_repair::Prepared {
    fn account(&self, retained: &mut RetainedBytes) {
        self.account(retained);
    }
}
impl Preparation for chroma_clusters::Prepared {
    fn account(&self, retained: &mut RetainedBytes) {
        self.account(retained);
    }
}
impl Preparation for luma_cluster::Prepared {
    fn account(&self, retained: &mut RetainedBytes) {
        self.account(retained);
    }
}
impl Preparation for hlp_calibration::Prepared {
    fn account(&self, retained: &mut RetainedBytes) {
        self.account(retained);
    }
}

/// A cached preparation of any type, with the accounting for that type.
struct Repair {
    prepared: Arc<dyn std::any::Any + Send + Sync>,
    account: fn(&Arc<dyn std::any::Any + Send + Sync>, &mut RetainedBytes),
}
impl Repair {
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
    fn account(&self, retained: &mut RetainedBytes) {
        (self.account)(&self.prepared, retained);
    }
}
struct RepairEntry {
    metadata: Weak<Metadata>,
    prepared: Repair,
    bytes: usize,
}

fn same_metadata(previous: &Weak<Metadata>, metadata: &Arc<Metadata>) -> bool {
    previous
        .upgrade()
        .is_some_and(|old| Arc::ptr_eq(&old, metadata))
}

#[derive(Default)]
pub(super) struct Cache {
    tones: Vec<Tone>,
    clipping: Option<Clipping>,
    repairs: Vec<RepairEntry>,
}
impl Cache {
    fn trim_cold(&mut self, retained: &[&Arc<Metadata>]) -> bool {
        let cold = |metadata: &Weak<Metadata>| {
            !retained
                .iter()
                .any(|current| same_metadata(metadata, current))
        };
        if let Some(index) = self.tones.iter().position(|entry| cold(&entry.metadata)) {
            self.tones.remove(index);
            if self.tones.is_empty() {
                self.tones.shrink_to_fit();
            }
            return true;
        }
        if self
            .clipping
            .as_ref()
            .is_some_and(|entry| cold(&entry.metadata))
        {
            self.clipping = None;
            return true;
        }
        if let Some(index) = self.repairs.iter().position(|entry| cold(&entry.metadata)) {
            self.repairs.remove(index);
            if self.repairs.is_empty() {
                self.repairs.shrink_to_fit();
            }
            return true;
        }
        false
    }
    /// Metadata is immutable. `same` tells apart several preparations of one
    /// type, such as the stages of a repair. Neither the cache nor these
    /// preparations retain decoded sensor storage.
    fn prepared<T: Preparation>(
        &mut self,
        metadata: &Arc<Metadata>,
        same: impl Fn(&T) -> bool,
        build: impl FnOnce() -> Result<T>,
    ) -> Result<Arc<T>> {
        self.repairs
            .retain(|entry| entry.metadata.strong_count() > 0);
        let found = self.repairs.iter().enumerate().find_map(|(index, entry)| {
            let prepared = entry.prepared.get::<T>()?;
            (same_metadata(&entry.metadata, metadata) && same(&prepared))
                .then_some((index, prepared))
        });
        if let Some((index, prepared)) = found {
            // The most recently used preparation is the last to be trimmed.
            let entry = self.repairs.remove(index);
            self.repairs.push(entry);
            return Ok(prepared);
        }
        let prepared = Arc::new(build()?);
        self.insert_repair(metadata, Repair::new(prepared.clone()));
        Ok(prepared)
    }
    fn account(&self, retained: &mut RetainedBytes) {
        retained.add_bytes(self.tones.capacity() * size_of::<Tone>());
        for entry in &self.tones {
            entry.key.account(retained);
            entry.table.account(retained);
        }
        if let Some(entry) = &self.clipping {
            entry.flags.account(retained);
        }
        retained.add_bytes(self.repairs.capacity() * std::mem::size_of::<RepairEntry>());
        for entry in &self.repairs {
            entry.prepared.account(retained);
        }
    }
    fn insert_repair(&mut self, metadata: &Arc<Metadata>, prepared: Repair) {
        let mut retained = RetainedBytes::default();
        prepared.account(&mut retained);
        self.repairs.push(RepairEntry {
            metadata: Arc::downgrade(metadata),
            prepared,
            bytes: retained.bytes(),
        });
        // Keep every lazily consumed stage of the current photo together. An
        // unusually large catalogue can exceed the target alone; retaining that
        // explicitly accounted bundle avoids rebuilding it on every edit.
        loop {
            let bytes: usize = self.repairs.iter().map(|entry| entry.bytes).sum();
            let mut sources = Vec::new();
            for entry in &self.repairs {
                if !sources.contains(&entry.metadata.as_ptr()) {
                    sources.push(entry.metadata.as_ptr());
                }
            }
            if bytes <= REPAIR_BYTES && sources.len() <= REPAIR_SOURCES {
                break;
            }
            let Some(index) = self
                .repairs
                .iter()
                .position(|entry| !same_metadata(&entry.metadata, metadata))
            else {
                break;
            };
            self.repairs.remove(index);
        }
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
    /// Build a metadata-only preparation once per photograph. See `Cache::prepared`.
    pub(crate) fn prepare_once<T: Preparation>(
        &self,
        metadata: &Arc<Metadata>,
        same: impl Fn(&T) -> bool,
        build: impl FnOnce() -> Result<T>,
    ) -> Result<Arc<T>> {
        self.preparation
            .lock()
            .map_err(|_| "metadata preparation cache poisoned")?
            .prepared(metadata, same, build)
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

    pub(crate) fn prepare_tone(
        &self,
        metadata: &Arc<Metadata>,
        mode: &color_mode::Settings,
        controls: tone::Controls,
        monochrome: bool,
    ) -> Result<Shared<f32>> {
        self.preparation
            .lock()
            .map_err(|_| "metadata preparation cache poisoned")?
            .tone(metadata, mode, controls, monochrome)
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
    fn tone(
        &mut self,
        metadata: &Arc<Metadata>,
        mode: &color_mode::Settings,
        controls: tone::Controls,
        monochrome: bool,
    ) -> Result<Shared<f32>> {
        let key = Key::pod(&[controls.contrast, controls.shadows, controls.highlights])
            .with(&u32::from(monochrome))
            .with(&if monochrome { 0 } else { mode.tone_index })
            .with(&if monochrome { 0. } else { mode.contrast });
        self.tones
            .retain(|entry| entry.metadata.strong_count() != 0);
        if let Some(index) = self
            .tones
            .iter()
            .position(|entry| same_metadata(&entry.metadata, metadata) && entry.key == key)
        {
            let entry = self.tones.remove(index);
            let value = entry.table.clone();
            self.tones.push(entry);
            return Ok(value);
        }
        let table: Shared<f32> = if monochrome {
            tone::prepare_monochrome(metadata, controls)?
        } else {
            tone::prepare(metadata, mode, controls)?
        }
        .into();
        if self
            .tones
            .iter()
            .filter(|entry| same_metadata(&entry.metadata, metadata))
            .count()
            == TONES_PER_SOURCE
        {
            let index = self
                .tones
                .iter()
                .position(|entry| same_metadata(&entry.metadata, metadata))
                .unwrap();
            self.tones.remove(index);
        }
        if self.tones.len() == TONE_CAPACITY {
            self.tones.remove(0);
        }
        self.tones.push(Tone {
            metadata: Arc::downgrade(metadata),
            key,
            table: table.clone(),
        });
        Ok(table)
    }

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
