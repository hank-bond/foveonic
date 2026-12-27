//! Reuses active-edit GPU inputs while preserving earlier images.

use crate::{
    diagnostics::{self, Category},
    graph::{contract::PreparedNode, DataType, Graph},
    recipe::Key,
    render::{RenderRequest, Value},
    source::Source,
};
use std::{
    collections::{hash_map::DefaultHasher, HashMap, HashSet},
    hash::{Hash, Hasher},
    sync::{Arc, Weak},
};

/// Keep the original photo and the inputs recent edits restart from.
/// Retaining every stage would spend memory without helping those edits.
pub struct NativePhoto {
    pub(crate) source: Arc<Source>,
    pub(crate) cache: Cache,
    pub(crate) last_settings: Option<RenderRequest>,
}
impl NativePhoto {
    /// Read-only scalar checkpoint inventory, intended for use outside timed rendering.
    pub fn checkpoints(&self) -> crate::profile::CacheSnapshot {
        let resources = self.resources();
        crate::profile::CacheSnapshot {
            entries: self.cache.checkpoints(),
            versions: self.cache.checkpoint_versions(),
            cache_structure_bytes: resources.cache_structure_bytes,
            parameter_payload_bytes: resources.parameter_payload_bytes,
            preparation_bytes: resources.preparation_bytes,
            output_parameters: resources.output_parameters,
        }
    }
    /// Inspect all retained processing owners outside timed interactions.
    pub fn resources(&self) -> crate::render::PhotoResources {
        let mut retained = crate::recipe::RetainedBytes::default();
        let containers = self.cache.account_keys(&mut retained);
        let payloads = retained.payload_bytes();
        crate::render::PhotoResources {
            source_bytes: self.source.retained_source_bytes(),
            metadata_bytes: self.source.metadata.retained_bytes(),
            owner_bytes: self.owner_bytes(),
            cache_gpu_bytes: self.cached_bytes(),
            cache_structure_bytes: (containers + retained.bytes() - payloads) as u64,
            parameter_payload_bytes: payloads as u64,
            // Native preparation belongs to the engine's store.
            preparation_bytes: 0,
            output_parameters: self.cache.parameter_resources(),
        }
    }
    pub fn retained_cpu_bytes(&self) -> u64 {
        let mut retained = crate::recipe::RetainedBytes::default();
        let containers = self.cache.account_keys(&mut retained);
        self.source.retained_source_bytes()
            + self.source.metadata.retained_bytes()
            + self.owner_bytes()
            + containers as u64
            + retained.bytes() as u64
    }
    fn owner_bytes(&self) -> u64 {
        (std::mem::size_of::<Self>()
            + self.last_settings.as_ref().map_or(0, |settings| {
                settings.recipe.white_balance.capacity() + settings.recipe.color_mode.capacity()
            })) as u64
    }
    pub(crate) fn account_memory(&self, retained: &mut crate::recipe::RetainedBytes) -> u64 {
        retained.owner(
            self.source.clone(),
            self.source.retained_source_bytes() as usize,
        );
        retained.owner(
            self.source.metadata.clone(),
            self.source.metadata.retained_bytes() as usize,
        );
        self.owner_bytes() + self.cache.account_keys(retained) as u64
    }
    pub fn new(source: impl Into<Arc<Source>>) -> Self {
        Self {
            source: source.into(),
            cache: Cache::default(),
            last_settings: None,
        }
    }
    /// Exports need the original samples, not the cached result of a slider edit.
    pub fn source(&self) -> &Source {
        &self.source
    }
    /// Borrow the immutable decoded input without moving the active native session.
    pub fn shared_source(&self) -> Arc<Source> {
        self.source.clone()
    }

    /// Release native editing checkpoints while transferring decoded-source ownership.
    pub fn into_source(self) -> Arc<Source> {
        self.source
    }

    pub fn metadata(&self) -> &Arc<crate::source::Metadata> {
        &self.source.metadata
    }
    pub fn cached_bytes(&self) -> u64 {
        self.cache.bytes()
    }
    /// These identities help replace pending requests. Processing stages still
    /// decide which parameter changes invalidate their own results.
    pub fn changed_parameters(&self, settings: &RenderRequest) -> Vec<&'static str> {
        self.last_settings
            .as_ref()
            .map_or_else(Vec::new, |old| old.changed_parameters(settings))
    }
}
impl RenderRequest {
    pub fn changed_parameters(&self, next: &Self) -> Vec<&'static str> {
        let mut changes = Vec::new();
        macro_rules! changed {
            ($test:expr,$name:expr) => {
                if $test {
                    changes.push($name);
                }
            };
        }
        changed!(
            self.recipe.dehaze.amount != next.recipe.dehaze.amount,
            "dehaze-amount"
        );
        changed!(
            self.recipe.dehaze.shadow != next.recipe.dehaze.shadow,
            "dehaze-shadow"
        );
        changed!(
            self.parameters.working_scale != next.parameters.working_scale,
            "working-scale"
        );
        changed!(
            self.parameters.preview_region != next.parameters.preview_region,
            "preview-region"
        );
        changed!(self.recipe.rendering != next.recipe.rendering, "rendering");
        changed!(
            self.recipe.photographic != next.recipe.photographic,
            "photographic"
        );
        changed!(
            self.parameters.adaptive_tone_tuning != next.parameters.adaptive_tone_tuning,
            "adaptive-tone-limits"
        );
        changed!(
            self.recipe.monochrome.mix != next.recipe.monochrome.mix,
            "mono-mix"
        );
        changed!(
            self.recipe.monochrome.detail_enabled != next.recipe.monochrome.detail_enabled
                || self.recipe.monochrome.texture != next.recipe.monochrome.texture,
            "mono-detail"
        );
        changed!(
            self.recipe.monochrome.noise != next.recipe.monochrome.noise,
            "mono-noise"
        );
        changed!(
            self.recipe.monochrome_smooth_crisp != next.recipe.monochrome_smooth_crisp,
            "mono-smoothness"
        );
        changed!(
            self.recipe.monochrome.banding != next.recipe.monochrome.banding,
            "mono-banding"
        );
        changed!(
            self.recipe.white_balance != next.recipe.white_balance,
            "white-balance"
        );
        changed!(
            self.recipe.white_balance_bias != next.recipe.white_balance_bias,
            "white-balance-bias"
        );
        changed!(
            self.recipe.color_mode != next.recipe.color_mode,
            "color-mode"
        );
        changed!(self.recipe.repair != next.recipe.repair, "repair");
        changed!(
            self.recipe.highlight_restoration != next.recipe.highlight_restoration,
            "highlight-restoration"
        );
        changed!(
            self.recipe.highlight_threshold_ev.map(f32::to_bits)
                != next.recipe.highlight_threshold_ev.map(f32::to_bits),
            "highlight-threshold"
        );
        changed!(
            self.recipe.highlight_mode != next.recipe.highlight_mode,
            "highlight-mode"
        );
        changed!(
            self.recipe.highlight_amount != next.recipe.highlight_amount,
            "highlight-amount"
        );
        changed!(
            self.recipe.color_field != next.recipe.color_field,
            "color-field"
        );
        changed!(self.recipe.despeckle != next.recipe.despeckle, "despeckle");
        changed!(
            self.recipe.merrill_speckles != next.recipe.merrill_speckles,
            "merrill-speckles"
        );
        changed!(
            self.recipe.neutralize_shadows != next.recipe.neutralize_shadows,
            "neutralize-shadows"
        );
        changed!(
            self.recipe.row_correction != next.recipe.row_correction,
            "row-correction"
        );
        changed!(
            self.recipe.merrill_noise_method != next.recipe.merrill_noise_method,
            "merrill-noise-method"
        );
        changed!(
            self.recipe.merrill_banding != next.recipe.merrill_banding,
            "merrill-banding"
        );
        changed!(
            self.recipe.color_dq_gain.map(f32::to_bits)
                != next.recipe.color_dq_gain.map(f32::to_bits),
            "color-dq"
        );
        changed!(
            self.recipe.sharpen_amount.map(f32::to_bits)
                != next.recipe.sharpen_amount.map(f32::to_bits),
            "sharpen"
        );
        changed!(
            self.recipe.exposure.to_bits() != next.recipe.exposure.to_bits()
                || self.recipe.exposure_auto != next.recipe.exposure_auto
                || self.recipe.exposure_auto_compensation != next.recipe.exposure_auto_compensation,
            "exposure"
        );
        changed!(
            self.recipe.saturation.to_bits() != next.recipe.saturation.to_bits(),
            "saturation"
        );
        changed!(
            self.recipe.tone.contrast.to_bits() != next.recipe.tone.contrast.to_bits(),
            "contrast"
        );
        changed!(
            self.recipe.tone.shadows.to_bits() != next.recipe.tone.shadows.to_bits(),
            "shadows"
        );
        changed!(
            self.recipe.tone.highlights.to_bits() != next.recipe.tone.highlights.to_bits(),
            "highlights"
        );
        changed!(
            self.recipe.tonal_ranges.blacks != next.recipe.tonal_ranges.blacks,
            "tonal-blacks"
        );
        changed!(
            self.recipe.tonal_ranges.shadows != next.recipe.tonal_ranges.shadows,
            "tonal-shadows"
        );
        changed!(
            self.recipe.tonal_ranges.highlights != next.recipe.tonal_ranges.highlights,
            "tonal-highlights"
        );
        changed!(
            self.recipe.tonal_ranges.whites != next.recipe.tonal_ranges.whites,
            "tonal-whites"
        );
        changed!(
            self.parameters.output_size != next.parameters.output_size,
            "output-size"
        );
        changed!(self.recipe.rotation != next.recipe.rotation, "rotation");
        changed!(
            self.parameters.tiff_color_space != next.parameters.tiff_color_space,
            "tiff-color-space"
        );
        changed!(
            self.recipe.tone_enabled != next.recipe.tone_enabled,
            "tone-enabled"
        );
        changed!(
            self.recipe.saturation_enabled != next.recipe.saturation_enabled,
            "saturation-enabled"
        );
        changed!(
            self.recipe.color_editor_enabled != next.recipe.color_editor_enabled,
            "color-editor-enabled"
        );
        changed!(
            self.recipe.sharpening_enabled != next.recipe.sharpening_enabled,
            "refinement-enabled"
        );
        match (self.recipe.reconstruction, next.recipe.reconstruction) {
            (Some(a), Some(b)) => {
                changed!(a.noise_enabled != b.noise_enabled, "noise-enabled");
                changed!(a.detail_enabled != b.detail_enabled, "detail-enabled");
                changed!(
                    a.color_smooth_crisp.to_bits() != b.color_smooth_crisp.to_bits(),
                    "detail"
                );
                changed!(
                    a.texture.fine_size.to_bits() != b.texture.fine_size.to_bits(),
                    "fine-size"
                );
                changed!(
                    a.texture.coarse_size.to_bits() != b.texture.coarse_size.to_bits(),
                    "coarse-size"
                );
                changed!(
                    a.texture.fine.to_bits() != b.texture.fine.to_bits(),
                    "fine-detail"
                );
                changed!(
                    a.texture.coarse.to_bits() != b.texture.coarse.to_bits(),
                    "coarse-detail"
                );
                changed!(a.chroma != b.chroma, "chroma-noise");
                changed!(a.luminance != b.luminance, "luma-noise");
                changed!(a.banding != b.banding, "banding-noise");
            }
            (None, None) => {}
            _ => changes.push("reconstruction"),
        }
        changes
    }
}

#[derive(PartialEq, Eq)]
struct OutputIdentity {
    operation: std::mem::Discriminant<crate::graph::Operation>,
    parameters: Key,
    data: DataType,
    role: &'static str,
    view: Option<crate::image::View>,
    inputs: Vec<u64>,
}
impl OutputIdentity {
    fn for_output(graph: &Graph, id: usize, parents: &[Arc<Version>]) -> Self {
        let output = &graph.outputs[id];
        Self {
            operation: std::mem::discriminant(&graph.nodes[output.producer].operation),
            parameters: graph.nodes[output.producer].operation.key(output.name),
            data: output.data,
            role: output.name,
            view: output.view,
            inputs: parents.iter().map(|parent| parent.generation).collect(),
        }
    }
    fn bucket(&self) -> u64 {
        let mut hasher = DefaultHasher::new();
        self.operation.hash(&mut hasher);
        std::mem::discriminant(&self.data).hash(&mut hasher);
        self.role.hash(&mut hasher);
        self.view.hash(&mut hasher);
        self.inputs.hash(&mut hasher);
        hasher.finish()
    }
}
struct Version {
    identity: OutputIdentity,
    generation: u64,
    // A retained result keeps its exact ancestry alive without retaining pixels upstream.
    parents: Vec<Arc<Version>>,
}
struct Entry {
    version: Arc<Version>,
    value: Value,
    used: u64,
}

/// One of the images a working photo produces. Each restarts from its own
/// stages: a detail patch computes its own at full size, and renders
/// that are not edits, such as a Before image, a navigator image or an
/// export, use other settings or outputs. Those share one record, since only
/// one of them is wanted at a time.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Image {
    detail: bool,
    edit: bool,
}

/// What an image's latest completed recipe planned, and the stages it
/// restarts from when that render was an edit.
#[derive(Default)]
struct Produced {
    versions: HashSet<u64>,
    restart: HashSet<u64>,
}

#[cfg(test)]
const WHOLE_EDIT: Image = Image {
    detail: false,
    edit: true,
};

#[derive(Default)]
struct PlannedRecipe {
    versions: HashMap<String, Arc<Version>>,
    selected: Vec<String>,
    primary: Vec<String>,
    sensor_data: HashSet<u64>,
    restart: HashSet<u64>,
}
impl PlannedRecipe {
    fn current_priority(&self, generation: u64) -> Option<(u8, usize)> {
        self.selected.iter().enumerate().find_map(|(rank, name)| {
            self.versions
                .get(name)
                .filter(|version| version.generation == generation)?;
            let priority = if self.restart.contains(&generation) {
                0
            } else if self.primary.contains(name) {
                1
            } else {
                2
            };
            Some((priority, rank))
        })
    }
}

#[derive(Default)]
pub(crate) struct Cache {
    diagnostic_id: crate::platform::sync::OnceLock<u64>,
    owner: Option<Arc<()>>,
    source: Option<crate::source::SourceOrigin>,
    planned: PlannedRecipe,
    identities: HashMap<u64, Vec<Weak<Version>>>,
    counter: u64,
    frame: u64,
    entries: Vec<Entry>,
    sensor_data: HashSet<u64>,
    /// The latest recipe of each image this photo produces.
    produced: HashMap<Image, Produced>,
    /// The latest edit's use, which is comparable across photos and is the
    /// age of every stage an edit restarts from.
    restart_use: u64,
}
impl Cache {
    pub(crate) fn diagnostic_id(&self) -> u64 {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        *self
            .diagnostic_id
            .get_or_init(|| NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
    }

    pub(crate) fn diagnostic_version(&self, name: &str) -> Option<u64> {
        self.planned
            .versions
            .get(name)
            .map(|version| version.generation)
    }

    fn trace_checkpoints(&self, graph_id: u64, cached: &[bool], needed: &[bool]) {
        diagnostics::event(Category::Cache, "cache.checkpoint.snapshot", |fields| {
            self.diagnostic_source(fields);
            fields
                .u64("graph_id", graph_id)
                .u64(
                    "cached_outputs",
                    cached.iter().filter(|cached| **cached).count() as u64,
                )
                .u64(
                    "reused_outputs",
                    needed
                        .iter()
                        .zip(cached)
                        .filter(|(needed, cached)| **needed && **cached)
                        .count() as u64,
                )
                .str(
                    "entries",
                    &serde_json::to_string(&self.checkpoints())
                        .expect("scalar checkpoint inventory"),
                );
        });
    }

    fn checkpoint_versions(&self) -> Vec<crate::profile::CheckpointVersion> {
        self.retained_versions()
            .into_iter()
            .map(|version| {
                let mut names: Vec<_> = self
                    .planned
                    .versions
                    .iter()
                    .filter(|(_, known)| known.generation == version.generation)
                    .map(|(name, _)| name.clone())
                    .collect();
                names.sort();
                crate::profile::CheckpointVersion {
                    version: version.generation,
                    role: version.identity.role,
                    names,
                    parents: version
                        .parents
                        .iter()
                        .map(|parent| parent.generation)
                        .collect(),
                }
            })
            .collect()
    }

    fn checkpoints(&self) -> Vec<crate::profile::CheckpointEntry> {
        self.entries
            .iter()
            .map(|entry| {
                let generation = entry.version.generation;
                let mut names: Vec<_> = self
                    .planned
                    .versions
                    .iter()
                    .filter(|(_, version)| version.generation == generation)
                    .map(|(name, _)| name.clone())
                    .collect();
                names.sort();
                let selected = names
                    .iter()
                    .any(|name| self.planned.selected.contains(name));
                let primary = names.iter().any(|name| self.planned.primary.contains(name));
                let (allocation_id, buffer_generation) = entry.value.buffer.identity();
                crate::profile::CheckpointEntry {
                    names,
                    role: entry.version.identity.role,
                    version: generation,
                    parents: entry
                        .version
                        .parents
                        .iter()
                        .map(|parent| parent.generation)
                        .collect(),
                    allocation_id,
                    generation: buffer_generation,
                    byte_len: entry.value.buffer.size(),
                    working_scale: entry.value.working_scale.divisor(),
                    selected,
                    primary,
                    restart: self.is_restart_input(generation)
                        || self.planned.restart.contains(&generation),
                    sensor_data: self.sensor_data.contains(&generation)
                        || self.planned.sensor_data.contains(&generation),
                    priority: self.planned.current_priority(generation),
                    used_frame: entry.used,
                }
            })
            .collect()
    }
    pub(crate) fn bind(&mut self, owner: &Arc<()>) {
        if self
            .owner
            .as_ref()
            .is_none_or(|old| !Arc::ptr_eq(old, owner))
        {
            self.observe_invalidation("engine-owner");
            *self = Self {
                owner: Some(owner.clone()),
                ..Default::default()
            };
        }
    }
    /// Source provenance stays alive independently of decoded samples and reload metadata.
    pub(crate) fn bind_source(&mut self, source: &crate::source::SourceOrigin) {
        if self.source.as_ref().is_none_or(|old| old != source) {
            self.observe_invalidation("source-origin");
            let owner = self.owner.clone();
            *self = Self {
                owner,
                ..Default::default()
            };
        }
        self.source = Some(source.clone());
    }
    pub(crate) fn bytes(&self) -> u64 {
        self.entries
            .iter()
            .enumerate()
            .filter(|(i, entry)| {
                !self.entries[..*i]
                    .iter()
                    .any(|prior| prior.value.buffer.shares_storage(&entry.value.buffer))
            })
            .map(|(_, entry)| entry.value.buffer.capacity())
            .sum()
    }
    fn diagnostic_source(&self, fields: &mut diagnostics::Fields<'_>) {
        fields.u64("cache_id", self.diagnostic_id());
        match &self.source {
            Some(crate::source::SourceOrigin::File(identity)) => {
                fields.str("cache_source", &String::from_utf8_lossy(&identity.location));
            }
            Some(crate::source::SourceOrigin::Memory(_)) => {
                fields.str("cache_source_kind", "memory");
            }
            None => {
                fields.str("cache_source_kind", "unbound");
            }
        }
        fields.u64("cache_frame", self.frame);
    }
    fn observe_invalidation(&self, reason: &'static str) {
        if self.entries.is_empty() && self.planned.versions.is_empty() {
            return;
        }
        diagnostics::event(Category::Cache, "cache.checkpoint.invalidated", |fields| {
            self.diagnostic_source(fields);
            fields
                .str("reason", reason)
                .u64("entries", self.entries.len() as u64)
                .u64("cache_gpu_reference_bytes", self.bytes());
        });
    }
    fn observe_checkpoint(
        &self,
        event: &'static str,
        reason: &'static str,
        version: &Version,
        bytes: u64,
        allocation: (u64, u64),
    ) {
        diagnostics::event(Category::Cache, event, |fields| {
            self.diagnostic_source(fields);
            fields
                .str("reason", reason)
                .str("role", version.identity.role)
                .u64("generation", version.generation)
                .u64("buffer_reference_bytes", bytes)
                .u64("allocation_id", allocation.0)
                .u64("allocation_generation", allocation.1)
                .bool(
                    "selected",
                    self.planned.current_priority(version.generation).is_some(),
                )
                .bool(
                    "sensor_dependency",
                    self.sensor_data.contains(&version.generation)
                        || self.planned.sensor_data.contains(&version.generation),
                )
                .bool("restart_input", self.is_restart_input(version.generation));
        });
    }
    /// Referenced bytes identify the entry, not memory freed: display frames or
    /// another checkpoint may still share the same immutable buffer allocation.
    fn remove_entry(&mut self, index: usize, reason: &'static str) {
        let entry = self.entries.remove(index);
        self.observe_checkpoint(
            "cache.checkpoint.evicted",
            reason,
            &entry.version,
            entry.value.buffer.capacity(),
            entry.value.buffer.identity(),
        );
    }
    pub(crate) fn account_keys(&self, retained: &mut crate::recipe::RetainedBytes) -> usize {
        let mut bytes = self.entries.capacity() * std::mem::size_of::<Entry>()
            + self.produced.capacity() * std::mem::size_of::<(Image, Produced)>()
            + (self.sensor_data.capacity()
                + self
                    .produced
                    .values()
                    .map(|image| image.versions.capacity() + image.restart.capacity())
                    .sum::<usize>()
                + self.planned.sensor_data.capacity()
                + self.planned.restart.capacity())
                * std::mem::size_of::<u64>()
            + self.planned.selected.capacity() * std::mem::size_of::<String>()
            + self.planned.primary.capacity() * std::mem::size_of::<String>();
        bytes += self
            .planned
            .selected
            .iter()
            .chain(&self.planned.primary)
            .map(String::capacity)
            .sum::<usize>();
        bytes += match &self.source {
            Some(crate::source::SourceOrigin::File(identity)) => identity.location.capacity(),
            Some(crate::source::SourceOrigin::Memory(_)) => 2 * std::mem::size_of::<usize>(),
            None => 0,
        };
        bytes += self.planned.versions.capacity() * std::mem::size_of::<(String, Arc<Version>)>()
            + self
                .planned
                .versions
                .keys()
                .map(String::capacity)
                .sum::<usize>();
        bytes += self.identities.capacity() * std::mem::size_of::<(u64, Vec<Weak<Version>>)>()
            + self
                .identities
                .values()
                .map(|bucket| bucket.capacity() * std::mem::size_of::<Weak<Version>>())
                .sum::<usize>();
        for version in self.retained_versions() {
            bytes += std::mem::size_of::<Version>()
                + 2 * std::mem::size_of::<usize>()
                + version.parents.capacity() * std::mem::size_of::<Arc<Version>>()
                + version.identity.inputs.capacity() * std::mem::size_of::<u64>();
            version.identity.parameters.account(retained);
        }
        bytes
    }
    fn retained_versions(&self) -> Vec<Arc<Version>> {
        let mut seen = HashSet::new();
        let mut pending: Vec<_> = self
            .planned
            .versions
            .values()
            .cloned()
            .chain(self.entries.iter().map(|entry| entry.version.clone()))
            .collect();
        let mut versions = Vec::new();
        while let Some(version) = pending.pop() {
            if seen.insert(Arc::as_ptr(&version)) {
                pending.extend(version.parents.iter().cloned());
                versions.push(version);
            }
        }
        versions.sort_by_key(|version| version.generation);
        versions
    }
    pub(crate) fn parameter_resources(&self) -> Vec<crate::render::ParameterResources> {
        let mut retained = crate::recipe::RetainedBytes::default();
        let mut roles = std::collections::BTreeMap::new();
        for version in self.retained_versions() {
            let before = retained.payload_bytes();
            version.identity.parameters.account(&mut retained);
            let role =
                roles
                    .entry(version.identity.role)
                    .or_insert(crate::render::ParameterResources {
                        output: version.identity.role,
                        versions: 0,
                        payload_bytes: 0,
                    });
            role.versions += 1;
            role.payload_bytes += (retained.payload_bytes() - before) as u64;
        }
        roles.into_values().collect()
    }
    pub(crate) fn buffers(&self) -> impl Iterator<Item = &crate::gpu::ReadGuard> {
        self.entries.iter().map(|entry| &entry.value.buffer)
    }
    #[cfg(test)]
    pub(crate) fn sensor_data_buffers(&self) -> impl Iterator<Item = &crate::gpu::ReadGuard> {
        self.entries
            .iter()
            .filter(|entry| self.sensor_data.contains(&entry.version.generation))
            .map(|entry| &entry.value.buffer)
    }
    fn intern(&mut self, identity: OutputIdentity, parents: Vec<Arc<Version>>) -> Arc<Version> {
        let bucket = self.identities.entry(identity.bucket()).or_default();
        bucket.retain(|identity| identity.strong_count() != 0);
        if let Some(existing) = bucket
            .iter()
            .filter_map(Weak::upgrade)
            .find(|existing| existing.identity == identity)
        {
            return existing;
        }
        self.counter += 1;
        let version = Arc::new(Version {
            identity,
            generation: self.counter,
            parents,
        });
        bucket.push(Arc::downgrade(&version));
        version
    }
    fn resolve(&mut self, graph: &Graph) -> Vec<bool> {
        let previous = std::mem::take(&mut self.planned.versions);
        let mut dirty = vec![false; graph.outputs.len()];
        for (id, output) in graph.outputs.iter().enumerate() {
            let parents: Vec<_> = graph
                .dependencies(id)
                .iter()
                .map(|input| self.planned.versions[&graph.outputs[*input].cache_name()].clone())
                .collect();
            let identity = OutputIdentity::for_output(graph, id, &parents);
            dirty[id] = previous
                .get(&output.cache_name())
                .is_none_or(|old| old.identity != identity);
            let version = self.intern(identity, parents);
            self.planned.versions.insert(output.cache_name(), version);
        }
        dirty
    }
    /// Probe an exact retained output without changing planning state or use order.
    fn contains_output(&self, graph: &Graph, target: usize) -> bool {
        let mut versions: Vec<Option<Arc<Version>>> = Vec::with_capacity(target + 1);
        for id in 0..=target {
            let parents: Option<Vec<_>> = graph
                .dependencies(id)
                .iter()
                .map(|&input| versions[input].clone())
                .collect();
            let version = parents.and_then(|parents| {
                let identity = OutputIdentity::for_output(graph, id, &parents);
                self.identities
                    .get(&identity.bucket())?
                    .iter()
                    .filter_map(Weak::upgrade)
                    .find(|known| known.identity == identity)
            });
            versions.push(version);
        }
        versions[target].as_ref().is_some_and(|version| {
            self.entries
                .iter()
                .any(|entry| entry.version.generation == version.generation)
        })
    }

    /// Build frontiers from exact changed dependencies. Retained results from another
    /// root, scale or scope may satisfy them only when their complete identity matches.
    fn plan_for(
        &mut self,
        graph: &Graph,
        targets: &[usize],
        preparing: bool,
    ) -> crate::source::Result<()> {
        self.frame += 1;
        let required = graph.required(targets)?;
        let initial = self.planned.versions.is_empty();
        let mut dirty = self.resolve(graph);
        let changed = required
            .iter()
            .zip(&dirty)
            .any(|(required, dirty)| *required && *dirty);
        if initial {
            let pivot = graph
                .nodes
                .iter()
                .position(|node| match &node.operation {
                    crate::graph::Operation::Texture(p) => {
                        required[node.outputs[p.handles().layers.slot()]]
                    }
                    crate::graph::Operation::BlueGuidedReconstruct(p) => {
                        required[node.outputs[p.handles().rgb.slot()]]
                    }
                    _ => false,
                })
                .unwrap_or(graph.outputs[targets[0]].producer);
            for (id, output) in graph.outputs.iter().enumerate() {
                dirty[id] = output.producer == pivot
                    || graph.nodes[output.producer]
                        .inputs
                        .iter()
                        .any(|input| dirty[*input]);
            }
        }
        let finishing: Vec<_> = graph
            .nodes
            .iter()
            .filter(|node| {
                matches!(
                    node.operation,
                    crate::graph::Operation::Tone(_)
                        | crate::graph::Operation::TonalRanges(_)
                        | crate::graph::Operation::SignedPhotographic(_)
                        | crate::graph::Operation::LinearSignedResponse(_)
                        | crate::graph::Operation::LinearCodeResponse(_)
                        | crate::graph::Operation::CodeResponse(_)
                ) && required[node.outputs[0]]
            })
            .flat_map(|node| {
                node.inputs
                    .iter()
                    .map(|&input| graph.outputs[input].cache_name())
            })
            .collect();
        if initial || changed {
            let mut frontier = Vec::new();
            for (_, output) in graph
                .outputs
                .iter()
                .enumerate()
                .filter(|(id, _)| required[*id] && dirty[*id])
            {
                for &input in &graph.nodes[output.producer].inputs {
                    let name = graph.outputs[input].cache_name();
                    if !dirty[input] && required[input] && !frontier.contains(&name) {
                        frontier.push(name);
                    }
                }
            }
            // The dependency cut restarts this edit. Finishing shortcuts and
            // recipe hints added below are useful alternatives, not that cut.
            self.planned.restart = frontier
                .iter()
                .map(|name| self.planned.versions[name].generation)
                .collect();
            // Any new finishing identity can feed the next exposure edit. Its
            // geometry and dependencies decide reuse, including after a grid switch.
            for name in &finishing {
                if self.get(name).is_none() && !frontier.contains(name) {
                    frontier.push(name.clone());
                }
            }
            self.planned.selected = frontier;
        }
        self.planned.primary = finishing
            .into_iter()
            .filter(|name| self.planned.selected.contains(name))
            .collect();
        self.planned.sensor_data.clear();
        if preparing {
            self.planned.selected.clear();
            self.planned.primary.clear();
            self.planned.restart.clear();
        }
        for &id in graph
            .session_outputs
            .iter()
            .chain(&graph.sensor_data_outputs)
        {
            if preparing && !graph.sensor_data_outputs.contains(&id) {
                continue;
            }
            if !required[id] {
                continue;
            }
            let name = graph.outputs[id].cache_name();
            if graph.sensor_data_outputs.contains(&id) {
                self.planned
                    .sensor_data
                    .insert(self.planned.versions[&name].generation);
            }
            if !self.planned.primary.contains(&name) {
                self.planned.primary.push(name.clone());
            }
            if !self.planned.selected.contains(&name) {
                self.planned.selected.push(name);
            }
        }
        self.planned.selected.sort_by_key(|name| {
            graph
                .session_outputs
                .iter()
                .rev()
                .position(|id| graph.outputs[*id].cache_name() == *name)
                .unwrap_or(usize::MAX)
        });
        diagnostics::event(Category::Cache, "cache.checkpoint.plan", |fields| {
            self.diagnostic_source(fields);
            fields
                .bool("initial", initial)
                .bool("changed", changed)
                .bool("preparing", preparing)
                .u64("outputs", graph.outputs.len() as u64)
                .u64("targets", targets.len() as u64)
                .u64("selected_inputs", self.planned.selected.len() as u64)
                .u64(
                    "missing_selected_inputs",
                    self.planned
                        .selected
                        .iter()
                        .filter(|name| {
                            self.planned.versions.get(*name).is_some_and(|version| {
                                !self
                                    .entries
                                    .iter()
                                    .any(|entry| entry.version.generation == version.generation)
                            })
                        })
                        .count() as u64,
                )
                .u64(
                    "missing_restart_inputs",
                    self.planned
                        .restart
                        .iter()
                        .filter(|generation| {
                            !self
                                .entries
                                .iter()
                                .any(|entry| entry.version.generation == **generation)
                        })
                        .count() as u64,
                );
        });
        Ok(())
    }

    fn entry_index(&self, name: &str) -> Option<usize> {
        let generation = self.planned.versions.get(name)?.generation;
        self.entries
            .iter()
            .position(|entry| entry.version.generation == generation)
    }

    fn get(&self, name: &str) -> Option<&Value> {
        Some(&self.entries[self.entry_index(name)?].value)
    }

    /// Store a selected output. The working set trims retained outputs against the
    /// memory target after the render, through one ordering for every photo.
    fn put(&mut self, name: &str, value: Value) {
        let version = self.planned.versions[name].clone();
        if let Some(entry) = self
            .entries
            .iter_mut()
            .find(|entry| entry.version.generation == version.generation)
        {
            entry.used = self.frame;
            let allocation = entry.value.buffer.identity();
            let bytes = entry.value.buffer.capacity();
            self.observe_checkpoint(
                "cache.checkpoint.admitted",
                "existing-version",
                &version,
                bytes,
                allocation,
            );
            return;
        }
        self.entries.push(Entry {
            version,
            value,
            used: self.frame,
        });
        let entry = self.entries.last().unwrap();
        self.observe_checkpoint(
            "cache.checkpoint.admitted",
            "new-version",
            &entry.version,
            entry.value.buffer.capacity(),
            entry.value.buffer.identity(),
        );
    }

    pub(crate) fn retain_outputs(&mut self, siblings: impl Iterator<Item = (String, Value)>) {
        let first = self.entries.len();
        for (name, value) in siblings {
            self.put(&name, value);
        }
        // Eviction breaks ties by insertion order. Keep siblings in plan order.
        self.entries[first..]
            .sort_unstable_by_key(|entry| self.planned.current_priority(entry.version.generation));
    }

    fn prune_identities(&mut self) {
        self.identities.retain(|_, bucket| {
            bucket.retain(|identity| identity.strong_count() != 0);
            !bucket.is_empty()
        });
    }
    pub(crate) fn finish_render<T>(
        &mut self,
        result: &crate::source::Result<T>,
        detail: bool,
        edit_use: Option<u64>,
    ) {
        if result.is_ok() {
            self.commit(detail, edit_use);
        }
        self.prune_identities();
    }

    /// Commit the immutable inputs of a completed recipe. An unsuccessful
    /// request must not make the previous valid recipe's inputs expendable.
    /// `detail` is whether the recipe rendered a detail patch. Every version
    /// that no image's latest recipe planned is released, so each image holds
    /// a stage in one version and earlier values of a control are never kept.
    /// Only a render that counts as an edit records the stages its image
    /// restarts from, so a Before image cannot displace the current edit's.
    fn commit(&mut self, detail: bool, edit_use: Option<u64>) {
        self.sensor_data.clone_from(&self.planned.sensor_data);
        let planned = self.planned.versions.values();
        let mut produced = Produced {
            versions: planned.map(|version| version.generation).collect(),
            restart: HashSet::new(),
        };
        if let Some(edit_use) = edit_use {
            produced.restart.clone_from(&self.planned.restart);
            self.restart_use = edit_use;
        }
        let image = Image {
            detail,
            edit: edit_use.is_some(),
        };
        self.produced.insert(image, produced);
        self.release_unproduced();
    }
    /// Release every version no image produced and no sensor data holds.
    fn release_unproduced(&mut self) {
        for index in (0..self.entries.len()).rev() {
            let generation = self.entries[index].version.generation;
            if !self.sensor_data.contains(&generation)
                && !self
                    .produced
                    .values()
                    .any(|image| image.versions.contains(&generation))
            {
                self.remove_entry(index, "superseded-version");
            }
        }
    }
    /// Discard idle results after a device refusal. Reduced photos need
    /// their sensor data to render without reopening the source.
    pub(crate) fn release_intermediates(&mut self) {
        self.produced.clear();
        self.release_unproduced();
        self.prune_identities();
    }
    fn optional(&self) -> impl Iterator<Item = (usize, &Entry)> {
        self.entries.iter().enumerate().filter(|(_, entry)| {
            let generation = entry.version.generation;
            !self.sensor_data.contains(&generation) && !self.is_restart_input(generation)
        })
    }
    /// What the optional versions hold, counting shared storage more than once.
    #[cfg(test)]
    pub(crate) fn optional_bytes(&self) -> u64 {
        self.optional()
            .map(|(_, entry)| entry.value.buffer.capacity())
            .sum()
    }
    #[cfg(test)]
    /// What the optional versions other than the finishing input hold.
    pub(crate) fn optional_bytes_besides_finishing_input(&self) -> u64 {
        self.optional()
            .filter(|(_, entry)| !self.is_finishing_input(entry.version.generation))
            .map(|(_, entry)| entry.value.buffer.capacity())
            .sum()
    }
    /// Whether this version is the current recipe's finishing input: where
    /// camera stages end and every finishing edit restarts.
    fn is_finishing_input(&self, generation: u64) -> bool {
        self.planned.primary.iter().any(|name| {
            self.planned
                .versions
                .get(name)
                .is_some_and(|version| version.generation == generation)
        })
    }
    fn is_restart_input(&self, generation: u64) -> bool {
        self.produced
            .values()
            .any(|image| image.restart.contains(&generation))
    }
    /// Drop one optional version: one that is neither sensor data nor a restart
    /// input. Versions the current recipe does not use go first, then its least
    /// useful and least recently used. Sensor data is never removed, so
    /// pressure cannot silently turn a photo into a source miss.
    /// The finishing input goes only when `finishing_input` allows it.
    /// Returns None if no matching version remains.
    pub(crate) fn trim_optional(&mut self, finishing_input: bool) -> Option<()> {
        let candidate = self
            .optional()
            .filter(|(_, entry)| {
                finishing_input || !self.is_finishing_input(entry.version.generation)
            })
            .max_by_key(|(_, entry)| {
                (
                    self.planned
                        .current_priority(entry.version.generation)
                        .unwrap_or((u8::MAX, usize::MAX)),
                    std::cmp::Reverse(entry.used),
                )
            })
            .map(|(index, _)| index);
        let index = candidate?;
        self.remove_entry(index, "optional-version");
        self.prune_identities();
        Some(())
    }
    fn restart_input(&self) -> Option<usize> {
        self.entries.iter().position(|entry| {
            let generation = entry.version.generation;
            !self.sensor_data.contains(&generation) && self.is_restart_input(generation)
        })
    }
    /// The use of the edit whose restart inputs this photo holds, if it holds any.
    pub(crate) fn restart_use(&self) -> Option<u64> {
        self.restart_input().map(|_| self.restart_use)
    }
    /// Returns None if no restart input remains.
    pub(crate) fn drop_restart_input(&mut self) -> Option<()> {
        let index = self.restart_input()?;
        let generation = self.entries[index].version.generation;
        self.remove_entry(index, "shared-restart-recency");
        for image in self.produced.values_mut() {
            image.restart.remove(&generation);
        }
        self.prune_identities();
        Some(())
    }
    /// Sensor preparation has its own plan. Until it succeeds, the last
    /// edit still determines which inputs ordinary trimming may evict.
    pub(crate) fn prepare_sensor_data(
        &mut self,
        prepare: impl FnOnce(&mut Self) -> crate::source::Result<()>,
    ) -> crate::source::Result<bool> {
        let previous = std::mem::take(&mut self.planned);
        let result = prepare(self);
        let required = std::mem::take(&mut self.planned).sensor_data;
        let retained = result.is_ok()
            && required.iter().all(|generation| {
                self.entries
                    .iter()
                    .any(|entry| entry.version.generation == *generation)
            });
        if retained {
            self.sensor_data = required;
            self.produced.clear();
            drop(previous);
        } else {
            self.planned = previous;
        }
        self.prune_identities();
        result.map(|()| retained)
    }
}

#[derive(Debug)]
pub(crate) struct Superseded;
impl std::fmt::Display for Superseded {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("render superseded")
    }
}
impl std::error::Error for Superseded {}
#[cfg(test)]
impl Cache {
    fn plan(&mut self, graph: &Graph, targets: &[usize]) -> crate::source::Result<Vec<usize>> {
        Ok(self.plan_inputs(graph, targets)?.checkpoints)
    }

    fn plan_inputs(
        &mut self,
        graph: &Graph,
        targets: &[usize],
    ) -> crate::source::Result<GraphInputs> {
        let mut execution = Execution {
            cache: Some(self),
            ..Default::default()
        };
        execution.plan(graph, targets)?;
        execution.bind(graph, targets, None)
    }

    /// A cache that holds `values` for these outputs of `graph`, so a test can
    /// run an operation on inputs it chose.
    pub(crate) fn holding(graph: &Graph, values: Vec<(usize, Value)>) -> Self {
        let mut cache = Self::default();
        for (id, value) in values {
            cache.counter += 1;
            let version = Arc::new(Version {
                identity: OutputIdentity::for_output(graph, id, &[]),
                generation: cache.counter,
                parents: Vec::new(),
            });
            cache
                .planned
                .versions
                .insert(graph.outputs[id].cache_name(), version.clone());
            cache.entries.push(Entry {
                version,
                value,
                used: 0,
            });
        }
        cache
    }
}

/// One traversal's dependency cut. Only demanded hits own a buffer handle.
pub(crate) struct GraphInputs {
    pub values: Vec<Option<Value>>,
    pub cached: Vec<bool>,
    pub needed: Vec<bool>,
    pub checkpoints: Vec<usize>,
}

#[derive(Default)]
pub(crate) struct Execution<'a> {
    pub cache: Option<&'a mut Cache>,
    pub cancel: Option<&'a dyn Fn() -> bool>,
    pub progress: Option<&'a dyn Fn(crate::render::RenderProgress)>,
}
impl Execution<'_> {
    pub fn check(&self) -> crate::source::Result<()> {
        if self.cancel.is_some_and(|cancel| cancel()) {
            Err(Box::new(Superseded))
        } else {
            Ok(())
        }
    }
    pub fn plan(&mut self, graph: &Graph, targets: &[usize]) -> crate::source::Result<()> {
        if let Some(cache) = &mut self.cache {
            cache.plan_for(graph, targets, false)?;
        }
        Ok(())
    }
    pub(crate) fn plan_sensor_data(
        &mut self,
        graph: &Graph,
        targets: &[usize],
    ) -> crate::source::Result<()> {
        if let Some(cache) = &mut self.cache {
            cache.plan_for(graph, targets, true)?;
        }
        Ok(())
    }
    pub fn can_reuse(&self, graph: &Graph, output: usize) -> bool {
        self.cache
            .as_ref()
            .is_some_and(|cache| cache.contains_output(graph, output))
    }
    pub fn cached(&self, name: &str) -> Option<&Value> {
        self.cache.as_ref()?.get(name)
    }

    pub fn bind(
        &mut self,
        graph: &Graph,
        targets: &[usize],
        graph_id: Option<u64>,
    ) -> crate::source::Result<GraphInputs> {
        let mut cached = vec![false; graph.outputs.len()];
        let mut hits = Vec::new();
        let mut checkpoints = Vec::new();
        if let Some(cache) = self.cache.as_deref() {
            for (id, output) in graph.outputs.iter().enumerate() {
                let name = output.cache_name();
                if cache.planned.selected.contains(&name) {
                    checkpoints.push(id);
                }
                if let Some(index) = cache.entry_index(&name) {
                    cached[id] = true;
                    hits.push((id, index));
                }
            }
        }
        let needed = graph.required_until(targets, &cached)?;
        // A preference must never cause work behind an already cached result.
        checkpoints.retain(|&id| needed[id]);
        let mut values = vec![None; graph.outputs.len()];
        if let Some(cache) = self.cache.as_deref_mut() {
            for (id, index) in hits {
                if needed[id] {
                    let entry = &mut cache.entries[index];
                    entry.used = cache.frame;
                    values[id] = Some(entry.value.clone());
                }
            }
            if let Some(id) = graph_id {
                cache.trace_checkpoints(id, &cached, &needed);
            }
        }
        Ok(GraphInputs {
            values,
            cached,
            needed,
            checkpoints,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        graph::contract::FilteredTiles,
        nodes::color::reconstruction::{Column, NoiseBase, Ratio, Stitch},
    };
    #[test]
    fn diagnostic_identity_is_lazy_and_follows_cache_replacement() {
        let mut first = Cache::default();
        let second = Cache::default();
        assert!(first.diagnostic_id.get().is_none());
        let id = first.diagnostic_id();
        assert_eq!(first.diagnostic_id(), id);
        assert_ne!(second.diagnostic_id(), id);
        first.bind(&Arc::new(()));
        assert!(first.diagnostic_id.get().is_none());
        assert_ne!(first.diagnostic_id(), id);
    }
    #[test]
    #[ignore = "gpu"]
    fn exact_output_probe_preserves_planning_and_rejects_missing_or_changed_ancestry() {
        let gpu = crate::gpu::Gpu::test_executor();
        let (graph, root) = graph_for_detail(1.);
        let mut cache = Cache::default();
        cache.bind_source(&crate::source::SourceOrigin::default());
        cache.plan(&graph, &[root]).unwrap();
        assert!(
            !cache.contains_output(&graph, root),
            "identity alone is not a cached result"
        );
        let name = graph.outputs[root].cache_name();
        cache.entries.push(Entry {
            version: cache.planned.versions[&name].clone(),
            value: Value {
                working_scale: crate::render::Scale::NATIVE,
                view: None,
                view_baked: false,
                buffer: gpu
                    .test_context()
                    .upload("Cache probe fixture", &[1_f32; 3])
                    .unwrap(),
                description: None,
            },
            used: 17,
        });
        let state = (
            cache.frame,
            cache.counter,
            cache.entries[0].used,
            cache.entries[0].value.buffer.readers(),
        );
        let versions: Vec<_> = cache
            .planned
            .versions
            .iter()
            .map(|(k, v)| (k.clone(), v.generation))
            .collect();
        assert!(cache.contains_output(&graph, root));
        assert_eq!(
            state,
            (
                cache.frame,
                cache.counter,
                cache.entries[0].used,
                cache.entries[0].value.buffer.readers()
            )
        );
        for (name, generation) in versions {
            assert_eq!(cache.planned.versions[&name].generation, generation);
        }
        let (changed, changed_root) = graph_for_detail(0.5);
        assert!(!cache.contains_output(&changed, changed_root));
        cache.plan(&changed, &[changed_root]).unwrap();
        assert!(
            cache.contains_output(&graph, root),
            "historical entries remain discoverable"
        );
        let (mut changed_view, view_root) = graph_for_detail(1.);
        assert!(cache.contains_output(&changed_view, view_root));
        changed_view.set_view(
            view_root,
            crate::image::View {
                sampling: None,
                crop: [1, 0, 64, 64],
                rotation: 0,
                extent: [63, 64],
            },
        );
        assert!(!cache.contains_output(&changed_view, view_root));
        let (mut changed_parent, root) = graph_for_detail(1.);
        let crate::graph::Operation::NoiseBase(ref mut params) = changed_parent.nodes[1].operation
        else {
            panic!("base node")
        };
        params.0.filtering[0] += 0.1;
        assert!(!cache.contains_output(&changed_parent, root));
        cache.bind_source(&crate::source::SourceOrigin::default());
        assert!(
            !cache.contains_output(&graph, root),
            "another source cannot reuse the entry"
        );
    }

    #[test]
    fn framing_metadata_is_part_of_the_exact_output_identity() {
        let mut cache = Cache::default();
        let build = |left| {
            let mut graph = Graph::default();
            let root = graph
                .add(crate::graph::boundary::Source.into(), &[])
                .unwrap();
            graph.set_view(
                root,
                crate::image::View {
                    sampling: None,
                    crop: [left, 0, 64, 64],
                    rotation: 0,
                    extent: [64 - left, 64],
                },
            );
            (graph, root)
        };
        let (first, root) = build(0);
        cache.plan(&first, &[root]).unwrap();
        let original = cache.planned.versions["sensor.layers"].generation;
        let (same, root) = build(0);
        cache.plan(&same, &[root]).unwrap();
        assert_eq!(cache.planned.versions["sensor.layers"].generation, original);
        let (changed, root) = build(1);
        cache.plan(&changed, &[root]).unwrap();
        assert_ne!(cache.planned.versions["sensor.layers"].generation, original);
    }
    fn graph_for_detail(amount: f32) -> (Graph, usize) {
        use crate::{graph::Operation as O, noise::Parameters};
        use bytemuck::Zeroable;
        let mut p = Parameters::zeroed();
        p.source = [64, 64, 1, 1];
        p.tile = [64, 64, 0, 3];
        p.reduction[0] = 1.;
        p = p.full_frame();
        let mut graph = Graph::default();
        let input = graph
            .add(
                crate::graph::boundary::RenderedInput {
                    data: DataType::CalibratedLayers,
                }
                .into(),
                &[],
            )
            .unwrap();
        let noise = graph
            .connect(NoiseBase(p), "", |ports| Ok([ports.input.from(input)]))
            .unwrap();
        let base = noise.id(&noise.ports.tiles).unwrap();
        let seed = noise.id(&noise.ports.seed).unwrap();
        let column = graph
            .connect(
                Column {
                    params: p,
                    enabled: true,
                },
                "",
                |ports| Ok([ports.input.from(input)]),
            )
            .unwrap();
        let raw = column.id(&column.ports.tiles).unwrap();
        let ratio = graph
            .connect(Ratio(p), "", |ports| {
                Ok([ports.conditioned.bind(raw), ports.base.bind(base)])
            })
            .unwrap();
        let ratio = ratio.id(&ratio.ports.tiles).unwrap();
        let prepared = crate::nodes::color::pattern::Prepared::new(p, 0, [0.; 4]).unwrap();
        let pattern = graph
            .connect(prepared, "", |ports| {
                Ok([ports.original.bind(ratio), ports.seed.bind(seed)])
            })
            .unwrap();
        let pattern = pattern.id(&pattern.ports.tiles).unwrap().index();
        let detail = graph
            .add(
                O::Texture(crate::nodes::color::texture::Restore {
                    params: p,
                    prepared: crate::nodes::color::texture::Prepared::new(
                        crate::noise::Controls {
                            texture: crate::noise::TextureControls {
                                fine: amount,
                                ..Default::default()
                            },
                            ..Default::default()
                        },
                        1.,
                        Default::default(),
                    )
                    .unwrap(),
                }),
                &[raw.index(), base.index(), pattern],
            )
            .unwrap();
        (graph, detail)
    }
    #[test]
    fn recipe_restart_boundaries_supplement_the_adjustable_frontier() {
        let (mut graph, root) = graph_for_detail(1.);
        let original = graph.nodes[0].outputs[0];
        let mut cache = Cache::default();
        assert!(!cache.plan(&graph, &[root]).unwrap().contains(&original));
        graph.retain_for_session(original);
        let frontier = cache.plan(&graph, &[root]).unwrap();
        assert!(frontier.contains(&original));
        assert!(
            frontier.len() > 1,
            "recipe hints must retain the editing frontier too"
        );
    }
    #[test]
    fn only_successful_dependency_frontiers_become_committed_restart_inputs() {
        let (mut graph, root) = graph_for_detail(1.);
        let original = graph.nodes[0].outputs[0];
        graph.retain_for_session(original);
        let space = crate::color_space::ColorSpace::Srgb;
        let finishing_input = graph
            .add_scoped(
                crate::graph::boundary::RenderedInput {
                    data: DataType::LinearRgb(space),
                }
                .into(),
                &[],
                "finishing",
            )
            .unwrap();
        let finishing = graph
            .add(
                crate::graph::Operation::Tone(crate::nodes::finish::tone::Tone {
                    curve: vec![0., 1.].into(),
                    exposure: 1.,
                    space,
                }),
                &[finishing_input],
            )
            .unwrap();
        let mut cache = Cache::default();
        cache.plan(&graph, &[root, finishing]).unwrap();
        assert_eq!(cache.planned.restart.len(), 3);
        assert!(!cache
            .planned
            .restart
            .contains(&cache.planned.versions[&graph.outputs[original].cache_name()].generation));
        let finishing_name = graph.outputs[finishing_input].cache_name();
        assert!(cache.planned.selected.contains(&finishing_name));
        assert!(!cache
            .planned
            .restart
            .contains(&cache.planned.versions[&finishing_name].generation));
        let restart = *cache.planned.restart.iter().next().unwrap();
        assert!(
            cache.planned.current_priority(restart).unwrap()
                < cache
                    .planned
                    .current_priority(cache.planned.versions[&finishing_name].generation)
                    .unwrap()
        );
        assert!(cache.produced.is_empty());
        cache.commit(false, Some(1));
        let completed = cache.produced[&WHOLE_EDIT].restart.clone();
        // Planning another root does not commit an interrupted request's cut.
        let mut other = Graph::default();
        let other_root = other
            .add(crate::graph::boundary::Source.into(), &[])
            .unwrap();
        cache.plan(&other, &[other_root]).unwrap();
        assert!(cache.planned.restart.is_empty());
        assert_eq!(cache.produced[&WHOLE_EDIT].restart, completed);
    }
    #[test]
    #[ignore = "gpu"]
    fn pressure_keeps_restart_inputs_and_the_complete_graph_identity() {
        let gpu = crate::gpu::Gpu::test_executor();
        let (mut graph, root) = graph_for_detail(1.);
        let original = graph.nodes[0].outputs[0];
        graph.retain_for_session(original);
        let mut cache = Cache::default();
        let checkpoints = cache.plan(&graph, &[root]).unwrap();
        let value = Value {
            view_baked: false,
            buffer: gpu
                .test_context()
                .upload("restart input", &[1_f32; 3])
                .unwrap(),
            description: None,
            working_scale: crate::render::Scale::NATIVE,
            view: None,
        };
        for id in checkpoints {
            cache.put(&graph.outputs[id].cache_name(), value.clone());
        }
        cache.commit(false, Some(1));
        let identities = cache.planned.versions.len();
        let restart = cache.planned.restart.clone();
        assert_eq!(cache.entries.len(), 4);
        assert!(
            cache.trim_optional(true).is_some(),
            "the session hint is optional"
        );
        assert_eq!(cache.entries.len(), 3);
        assert!(
            !cache.trim_optional(true).is_some(),
            "restart inputs leave only through the recency pass"
        );
        assert_eq!(cache.planned.versions.len(), identities);
        let (next, root) = graph_for_detail(1.2);
        cache.plan(&next, &[root]).unwrap();
        assert_eq!(cache.planned.restart, restart);
    }
    #[test]
    fn detail_changes_only_its_own_recipe_and_keeps_three_input_versions() {
        let mut cache = Cache::default();
        let (first, root) = graph_for_detail(1.);
        let frontier = cache.plan(&first, &[root]).unwrap();
        assert_eq!(frontier.len(), 3);
        let inputs: Vec<_> = frontier
            .iter()
            .map(|id| {
                (
                    first.outputs[*id].name,
                    cache.planned.versions[first.outputs[*id].name].generation,
                )
            })
            .collect();
        let previous = cache.planned.versions["texture.layers-tiles"].generation;
        let (second, root) = graph_for_detail(1.2);
        cache.plan(&second, &[root]).unwrap();
        for (name, version) in inputs {
            assert_eq!(cache.planned.versions[name].generation, version);
        }
        assert_ne!(
            cache.planned.versions["texture.layers-tiles"].generation,
            previous
        );
    }
    #[test]
    fn distinct_roots_share_matching_inputs_and_recover_retained_versions() {
        let mut cache = Cache::default();
        let (full, root) = graph_for_detail(1.);
        cache.plan(&full, &[root]).unwrap();
        let input = cache.planned.versions["noise.tiles"].generation;
        let retained_full = cache.planned.versions["texture.layers-tiles"].clone();
        let full_result = retained_full.generation;
        let (preview, root) = graph_for_detail(1.2);
        cache.plan(&preview, &[root]).unwrap();
        assert_eq!(cache.planned.versions["noise.tiles"].generation, input);
        assert_ne!(
            cache.planned.versions["texture.layers-tiles"].generation,
            full_result
        );
        cache.plan(&full, &[root]).unwrap();
        assert_eq!(
            cache.planned.versions["texture.layers-tiles"].generation,
            full_result
        );
        // Invalidating an upstream recipe in Full must also invalidate preview
        // when it next runs, without falsely adopting an unrelated generation.
        let (mut changed, root) = graph_for_detail(1.);
        let crate::graph::Operation::NoiseBase(params) = &mut changed.nodes[1].operation else {
            panic!("expected noise base");
        };
        params.0.reduction[0] = 0.25;
        cache.plan(&changed, &[root]).unwrap();
        let new_input = cache.planned.versions["noise.tiles"].generation;
        assert_ne!(new_input, input);
        cache.plan(&changed, &[root]).unwrap();
        assert_eq!(cache.planned.versions["noise.tiles"].generation, new_input);
        assert_ne!(
            cache.planned.versions["texture.layers-tiles"].generation,
            full_result
        );
    }
    #[test]
    fn texture_edits_invalidate_color_and_sharpening_but_reuse_filtering() {
        use crate::{graph::Operation as O, image::ColorSpace as C};
        use bytemuck::Zeroable;
        let (mut graph, detail) = graph_for_detail(1.);
        let detail_node = graph.outputs[detail].producer;
        let O::Texture(crate::nodes::color::texture::Restore { params, .. }) =
            graph.nodes[detail_node].operation
        else {
            unreachable!()
        };
        let layers = graph
            .add(
                O::StitchLayers(Stitch::new(params, FilteredTiles, "reconstruction.layers")),
                &[detail],
            )
            .unwrap();
        let rgb = graph
            .add(
                O::Color(crate::nodes::color::matrix::Prepared {
                    params: crate::nodes::sensor::calibration::ColorParams::zeroed(),
                    rectangle: None,
                    space: C::Srgb,
                }),
                &[layers],
            )
            .unwrap();
        let signal = graph
            .add(
                O::SharpSignal(crate::nodes::finish::sharpen::SharpSignal {
                    space: C::Srgb,
                    scale: 1.,
                }),
                &[rgb],
            )
            .unwrap();
        let sharpened = graph
            .add(
                O::Sharpen(crate::nodes::finish::sharpen::Color {
                    amount: 0.75,
                    space: C::Srgb,
                }),
                &[rgb, signal],
            )
            .unwrap();
        let final_id = graph
            .add(
                O::Tone(crate::nodes::finish::tone::Tone {
                    curve: vec![0., 1.].into(),
                    exposure: 0.,
                    space: C::Srgb,
                }),
                &[sharpened],
            )
            .unwrap();
        let mut cache = Cache::default();
        let inputs = graph.nodes[detail_node].inputs.clone();
        let frontier = cache.plan(&graph, &[final_id]).unwrap();
        assert!(inputs.iter().all(|id| frontier.contains(id)));
        let old_signal = cache.planned.versions["detail.signal"].generation;
        graph.nodes[detail_node].operation = O::Texture(crate::nodes::color::texture::Restore {
            params,
            prepared: crate::nodes::color::texture::Prepared::new(
                crate::noise::Controls {
                    texture: crate::noise::TextureControls {
                        fine: 1.4,
                        ..Default::default()
                    },
                    ..Default::default()
                },
                1.,
                Default::default(),
            )
            .unwrap(),
        });
        let frontier = cache.plan(&graph, &[final_id]).unwrap();
        assert!(inputs.iter().all(|id| frontier.contains(id)));
        assert_ne!(
            old_signal,
            cache.planned.versions["detail.signal"].generation
        );
        graph.nodes[graph.outputs[final_id].producer].operation =
            O::Tone(crate::nodes::finish::tone::Tone {
                curve: vec![0., 1.].into(),
                exposure: 0.5,
                space: C::Srgb,
            });
        assert_eq!(cache.plan(&graph, &[final_id]).unwrap(), vec![sharpened]);
    }
    #[test]
    fn guided_reconstruction_keeps_both_planes_and_the_mask_branch() {
        use crate::{
            graph::Operation as O,
            nodes::color::{blue_guided_reconstruct, residual_finish},
        };
        let mut graph = Graph::default();
        let rgb = graph
            .add(
                crate::graph::boundary::RenderedInput {
                    data: DataType::CorrectedSensorRgb,
                }
                .into(),
                &[],
            )
            .unwrap();
        graph.outputs[rgb].name = "test.rgb";
        let blue = graph
            .add(
                crate::graph::boundary::RenderedInput {
                    data: DataType::CorrectedSensorBlue,
                }
                .into(),
                &[],
            )
            .unwrap();
        graph.outputs[blue].name = "test.blue";
        let mask = graph
            .add(
                crate::graph::boundary::RenderedInput {
                    data: DataType::HighlightMask,
                }
                .into(),
                &[],
            )
            .unwrap();
        graph.outputs[mask].name = "test.mask";
        let prepare = |suppression| {
            Arc::new(
                blue_guided_reconstruct::Prepared::new([8, 8], suppression, [0.; 3], None).unwrap(),
            )
        };
        let node = graph
            .connect(prepare(0.), "", |p| {
                Ok([
                    p.guide.from(rgb),
                    p.preprocessed.from(rgb),
                    p.color.from(rgb),
                    p.blue.from(blue),
                ])
            })
            .unwrap();
        let reconstructed = node.id(&node.ports.rgb).unwrap().index();
        let residual = node.id(&node.ports.residual).unwrap().index();
        let params = |scale| residual_finish::Params::new([16, 16], scale, 0., 0, 0., 0.).unwrap();
        let detail = |scale| O::ResidualDetail(params(scale).with_half_size_mask());
        let root = graph
            .add(detail(1.), &[reconstructed, residual, mask])
            .unwrap();
        let finished = graph
            .add(
                O::ResidualRgb(residual_finish::Rgb {
                    params: params(1.),
                    wait_for_reconstruction: false,
                }),
                &[reconstructed, residual],
            )
            .unwrap();
        let rgb_only = graph.required(&[finished]).unwrap();
        assert!(rgb_only[reconstructed] && rgb_only[residual]);
        assert!(!rgb_only[mask] && !rgb_only[root]);
        let inspection = graph.required(&[root]).unwrap();
        assert!(inspection[mask] && !inspection[finished]);
        let mut cache = Cache::default();
        let frontier = cache.plan(&graph, &[root]).unwrap();
        assert_eq!(frontier, vec![rgb, blue, mask]);
        let previous = cache.planned.versions["reconstruction.detail"].generation;
        graph.nodes[graph.outputs[root].producer].operation = detail(1.2);
        // A detail edit can use the initial checkpoints before reconstruction.
        assert_eq!(
            cache.plan(&graph, &[root]).unwrap(),
            vec![mask, reconstructed, residual]
        );
        assert_ne!(
            cache.planned.versions["reconstruction.detail"].generation,
            previous
        );
        graph.nodes[graph.outputs[reconstructed].producer].operation =
            O::BlueGuidedReconstruct(prepare(0.5));
        assert_eq!(cache.plan(&graph, &[root]).unwrap(), frontier);
    }

    #[test]
    fn shared_uniform_fields_have_stage_specific_keys() {
        use crate::noise::{Parameters, RecipeStage as S};
        use bytemuck::Zeroable;
        let a = Parameters::zeroed();
        let mut b = a;
        b.filtering[3] = 0.9;
        assert!(a.key(S::Base) != b.key(S::Base));
        assert!(a.key(S::Column) == b.key(S::Column));
        b = a;
        b.mono[0] = 2.;
        assert!(a.key(S::Ratio) != b.key(S::Ratio));
        assert!(a.key(S::Base) == b.key(S::Base));
    }

    #[test]
    fn regional_keys_separate_global_context_tiles_and_projected_views() {
        use crate::{
            graph::Operation as O, nodes::color::reconstruction::NoiseContext, noise::Parameters,
        };
        use bytemuck::Zeroable;
        let mut p = Parameters::zeroed();
        p.source = [256, 256, 4, 4];
        p.tile = [192, 192, 64, 11];
        p.reduction[0] = 0.5;
        p = p.full_frame();
        let a = p.for_region([10, 10, 20, 20]).unwrap();
        let b = p.for_region([20, 20, 30, 30]).unwrap();
        let distant = p.for_region([200, 200, 210, 210]).unwrap();
        assert!(
            O::NoiseContext(NoiseContext::new(a).unwrap()).key("noise.global-context")
                == O::NoiseContext(NoiseContext::new(distant).unwrap()).key("noise.global-context")
        );
        assert!(
            O::NoiseBase(NoiseBase(a)).key("noise.tiles")
                == O::NoiseBase(NoiseBase(b)).key("noise.tiles")
        );
        let stitch = |params| O::StitchLayers(Stitch::new(params, FilteredTiles, "noise.layers"));
        assert!(stitch(a).key("noise.layers") != stitch(b).key("noise.layers"));
        assert!(
            O::NoiseBase(NoiseBase(a)).key("noise.tiles")
                != O::NoiseBase(NoiseBase(distant)).key("noise.tiles")
        );
        let prepared =
            crate::nodes::color::texture::Prepared::new(Default::default(), 1., Default::default())
                .unwrap();
        assert!(
            O::Texture(crate::nodes::color::texture::Restore {
                params: a,
                prepared
            })
            .key("texture.layers-tiles")
                == O::Texture(crate::nodes::color::texture::Restore {
                    params: b,
                    prepared
                })
                .key("texture.layers-tiles")
        );
        assert!(
            O::Texture(crate::nodes::color::texture::Restore {
                params: a,
                prepared
            })
            .key("texture.change")
                != O::Texture(crate::nodes::color::texture::Restore {
                    params: b,
                    prepared
                })
                .key("texture.change")
        );
    }
    #[test]
    fn coalescing_tracks_parameter_identity_not_recipe_invalidation() {
        let a = RenderRequest::new("Sunlight", "Standard");
        let mut b = a.clone();
        b.recipe.exposure = 0.1;
        assert_eq!(a.changed_parameters(&b), vec!["exposure"]);
        b = a.clone();
        b.recipe.reconstruction = Some(Default::default());
        assert_eq!(a.changed_parameters(&b), vec!["reconstruction"]);
        let mut c = b.clone();
        c.recipe.reconstruction.as_mut().unwrap().color_smooth_crisp = 1.1;
        assert_eq!(b.changed_parameters(&c), vec!["detail"]);
        b = a.clone();
        b.recipe.merrill_speckles.threshold = 0.25;
        assert_eq!(a.changed_parameters(&b), vec!["merrill-speckles"]);
        c = b.clone();
        c.recipe.neutralize_shadows.strength = 0.8;
        assert_eq!(b.changed_parameters(&c), vec!["neutralize-shadows"]);
    }
    #[test]
    #[ignore = "gpu"]
    fn cached_aliases_count_one_allocation() {
        let gpu = crate::gpu::Gpu::test_executor();
        let buffer = gpu
            .test_context()
            .upload("cache alias", &[0_f32; 16])
            .unwrap();
        let value = Value {
            view_baked: false,
            buffer,
            description: None,
            working_scale: crate::render::Scale::NATIVE,
            view: None,
        };
        let (graph, root) = graph_for_detail(1.);
        let mut cache = Cache::default();
        cache.plan(&graph, &[root]).unwrap();
        let version = cache.planned.versions["noise.tiles"].clone();
        cache.entries = vec![
            Entry {
                version: version.clone(),
                value: value.clone(),
                used: 0,
            },
            Entry {
                version,
                value: value.clone(),
                used: 0,
            },
        ];
        assert_eq!(cache.bytes(), value.buffer.capacity());
    }

    #[test]
    #[ignore = "gpu"]
    fn cached_edit_boundary_does_not_refill_evicted_upstream_checkpoints() {
        use crate::{color_space::ColorSpace, nodes::finish::photographic::tone::Contrast};
        let gpu = crate::gpu::Gpu::test_executor();
        let recipe = |amount| {
            let mut graph = Graph::default();
            let input = graph
                .add(
                    crate::graph::boundary::RenderedInput {
                        data: DataType::ToneMappedRgb(ColorSpace::Srgb),
                    }
                    .into(),
                    &[],
                )
                .unwrap();
            let base = graph
                .add(
                    crate::graph::boundary::ImageAlias {
                        dehaze_basis: None,
                        data: DataType::ToneMappedRgb(ColorSpace::Srgb),
                        output: "finish.base",
                    }
                    .into(),
                    &[input],
                )
                .unwrap();
            let target = graph
                .add(Contrast::new(ColorSpace::Srgb, amount).into(), &[base])
                .unwrap();
            graph.retain_for_session(input);
            graph.retain_for_session(base);
            (graph, input, base, target)
        };
        let mut cache = Cache::default();
        let (graph, input, base, target) = recipe(0.4);
        assert!(cache.plan(&graph, &[target]).unwrap().contains(&input));
        cache.put(
            "finish.base",
            Value {
                view_baked: false,
                buffer: gpu
                    .test_context()
                    .upload("retained edit input", &[0.3_f32; 3])
                    .unwrap(),
                description: None,
                working_scale: crate::render::Scale::NATIVE,
                view: None,
            },
        );
        let (graph, _, _, target) = recipe(0.5);
        let checkpoints = cache.plan(&graph, &[target]).unwrap();
        assert!(checkpoints.contains(&base));
        assert!(!checkpoints.contains(&input), "an uncached input behind the retained boundary should not become another execution root");
        // Switching roots can need that upstream work again.
        assert!(cache.plan(&graph, &[input]).unwrap().contains(&input));
    }
}

#[cfg(test)]
#[path = "interactive_scale_test.rs"]
mod scale_tests;

#[cfg(test)]
#[path = "interactive_cache_test.rs"]
pub(crate) mod cache_tests;
