//! Builds typed dependency-ordered graphs and validates connections between operation ports.

use crate::{color_space::ColorSpace, source::Result};
use foveonic_engine::Geometry;
pub(crate) mod contract;
mod operation;
pub(crate) use operation::on_nodes;
mod ports;
pub(crate) use ports::{Ports, RenderNode};
mod reach;
mod regions;
pub use operation::Operation;
pub(crate) use reach::{SupportRule, Window};
#[cfg(test)]
pub(crate) use regions::{input_demand, lcm};
pub(crate) use regions::{Demand, StoredRegion};

/// Outputs with no layout of their own, such as evidence tables, are planned
/// at the widest image layout: RGBA32 float.
const UNDESCRIBED_BYTES_PER_PIXEL: u64 = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DataType {
    /// Six original codes per cell: R, G and four spatial blue phases.
    PhaseCells,
    /// Packed two-bit defect states for later repair operations, not display
    /// samples.
    DefectMap,
    /// A byte mask of graded coverage or recovery flags, not display samples.
    /// Inspection converts it to floats.
    HighlightMask,
    /// Working-cell clipping peaks, native detector coverage and pointwise correction.
    HighlightEvidence,
    SensorRgb,
    SensorBlue,
    CorrectedSensorRgb,
    CorrectedSensorBlue,
    SensorLayers,
    SensorMask,
    ScalarField,
    /// Encoded brightness cells for 2×2 blocks of the logical RGB image domain.
    BrightnessGuide,
    Monochrome,
    LuminanceRatio,
    SignedDetail,
    FilteredTiles,
    ConditionedTiles,
    /// Cumulative native band offsets, indexed by tile, block and support.
    BandEstimates,
    PatternSeedTiles,
    EdgeTiles,
    RatioTiles,
    BlackLevels,
    Histogram,
    RowTable,
    /// Regional Oklab color and luminance used by shadow neutralization.
    ShadowColorGuide,
    /// Estimated haze color and calibrated lower/upper response levels.
    DehazeAnalysis,
    /// Selected, shadow-reference and initial global base responses for one scene.
    AdaptiveToneFit,
    CalibratedLayers,
    /// Linear codes awaiting the reconstruction finalizer's required gain.
    NormalizedCodeRgb,
    /// Linear-light RGB code values. The recipe supplies their nominal white.
    LinearCodeRgb,
    SignedCodeRgb,
    /// Unsigned16 integral RGB codes carried exactly in Float32 storage.
    UnsignedCodeRgb,
    /// Unsigned16 L/a/b component codes carried in three Float32 samples.
    PackedLabCodes,
    LinearRgb(ColorSpace),
    ToneMappedRgb(ColorSpace),
    EncodedRgb16(crate::render::TiffColorSpace),
}

enum Storage {
    Image(crate::image::Space),
    Fixed(u64),
    PerPixel(u64),
    DefectMap,
    HighlightMask,
    LegacyEstimate,
}

impl DataType {
    fn storage(self) -> Storage {
        use crate::{
            image::Space,
            nodes::{finish::adaptive_tone, sensor::calibration},
        };
        use Storage::Image;

        match self {
            Self::CorrectedSensorRgb => Image(Space::CorrectedSensorRgb),
            Self::CorrectedSensorBlue => Image(Space::CorrectedSensorBlue),
            Self::SensorRgb => Image(Space::SensorRgb),
            Self::SensorBlue => Image(Space::SensorBlue),
            Self::SensorLayers => Image(Space::SensorLayers),
            Self::ScalarField => Image(Space::ScalarField),
            Self::SensorMask => Image(Space::SensorMask),
            Self::Monochrome => Image(Space::Monochrome),
            Self::LuminanceRatio => Image(Space::LuminanceRatio),
            Self::SignedDetail => Image(Space::SignedDetail),
            Self::CalibratedLayers => Image(Space::CalibratedLayers),
            Self::NormalizedCodeRgb => Image(Space::NormalizedCodeRgb),
            Self::LinearCodeRgb => Image(Space::LinearCodeRgb),
            Self::SignedCodeRgb => Image(Space::SignedCodeRgb),
            Self::UnsignedCodeRgb => Image(Space::UnsignedCodeRgb),
            Self::LinearRgb(space) => Image(Space::LinearRgb(space)),
            Self::ToneMappedRgb(space) => Image(Space::ToneMappedRgb(space)),
            Self::EncodedRgb16(space) => Image(Space::EncodedRgb16(space)),
            Self::BlackLevels => Storage::Fixed(calibration::BLACK_LEVELS_BYTES),
            Self::Histogram => Storage::Fixed(calibration::HISTOGRAM_BYTES),
            Self::AdaptiveToneFit => Storage::Fixed(adaptive_tone::FIT_BYTES),
            Self::RowTable | Self::ShadowColorGuide => {
                Storage::PerPixel(size_of::<[f32; 4]>() as u64)
            }
            Self::PhaseCells => Storage::PerPixel(size_of::<[f32; 6]>() as u64),
            Self::DefectMap => Storage::DefectMap,
            Self::HighlightMask => Storage::HighlightMask,
            Self::PackedLabCodes | Self::FilteredTiles | Self::ConditionedTiles => {
                Storage::PerPixel(12)
            }
            Self::EdgeTiles | Self::PatternSeedTiles | Self::RatioTiles => Storage::PerPixel(4),
            Self::HighlightEvidence
            | Self::BrightnessGuide
            | Self::DehazeAnalysis
            | Self::BandEstimates => Storage::LegacyEstimate,
        }
    }

    /// Image outputs carry physical dimensions and a canonical buffer layout.
    /// Tables, packed cells and reconstruction tiles are not displayable images.
    pub(crate) fn image_description(self, extent: [u32; 2]) -> Option<crate::image::Description> {
        let Storage::Image(space) = self.storage() else {
            return None;
        };
        Some(crate::image::Description::new(extent, space))
    }

    /// Logical storage at this extent. Only planning may use an estimate.
    /// Returns None on overflow.
    pub(crate) fn byte_len(self, extent: [u32; 2]) -> Option<OutputBytes> {
        use crate::nodes::sensor::{byte_mask, defect_set};

        let pixels = u64::from(extent[0]) * u64::from(extent[1]);
        let bytes = match self.storage() {
            Storage::Image(space) => {
                crate::image::Description::new(extent, space).checked_byte_len()?
            }
            Storage::Fixed(bytes) => bytes,
            Storage::PerPixel(bytes) => pixels.checked_mul(bytes)?,
            Storage::DefectMap => defect_set::map_bytes(extent),
            Storage::HighlightMask => byte_mask::bytes(extent),
            Storage::LegacyEstimate => {
                return Some(OutputBytes::Estimated(
                    pixels.checked_mul(UNDESCRIBED_BYTES_PER_PIXEL)?,
                ))
            }
        };
        Some(OutputBytes::Exact(bytes))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OutputBytes {
    Exact(u64),
    Estimated(u64),
}

impl OutputBytes {
    pub(crate) fn planned(self) -> u64 {
        match self {
            Self::Exact(bytes) | Self::Estimated(bytes) => bytes,
        }
    }

    pub(crate) fn exact(self) -> Option<u64> {
        match self {
            Self::Exact(bytes) => Some(bytes),
            Self::Estimated(_) => None,
        }
    }
}

impl From<crate::image::Space> for DataType {
    fn from(space: crate::image::Space) -> Self {
        use crate::image::Space;
        match space {
            Space::SensorLayers => Self::SensorLayers,
            Space::SensorRgb => Self::SensorRgb,
            Space::SensorBlue => Self::SensorBlue,
            Space::CorrectedSensorRgb => Self::CorrectedSensorRgb,
            Space::CorrectedSensorBlue => Self::CorrectedSensorBlue,
            Space::ScalarField => Self::ScalarField,
            Space::SensorMask => Self::SensorMask,
            Space::Monochrome => Self::Monochrome,
            Space::LuminanceRatio => Self::LuminanceRatio,
            Space::SignedDetail => Self::SignedDetail,
            Space::CalibratedLayers => Self::CalibratedLayers,
            Space::NormalizedCodeRgb => Self::NormalizedCodeRgb,
            Space::LinearCodeRgb => Self::LinearCodeRgb,
            Space::SignedCodeRgb => Self::SignedCodeRgb,
            Space::UnsignedCodeRgb => Self::UnsignedCodeRgb,
            Space::LinearRgb(space) => Self::LinearRgb(space),
            Space::ToneMappedRgb(space) => Self::ToneMappedRgb(space),
            Space::EncodedRgb16(space) => Self::EncodedRgb16(space),
        }
    }
}

pub type Node = foveonic_engine::Node<Operation>;

pub struct Output {
    pub producer: usize,
    pub data: DataType,
    pub name: &'static str,
    // Inherited here means the source grid, even through a chain of inputs.
    geometry: Geometry,
    cache_scope: String,
    pub(crate) view: Option<crate::image::View>,
}

impl Output {
    pub(crate) fn cache_name(&self) -> String {
        if self.cache_scope.is_empty() {
            self.name.to_owned()
        } else {
            format!("{}/{}", self.cache_scope, self.name)
        }
    }
}

#[derive(Default)]
pub struct Graph {
    pub nodes: Vec<Node>,
    pub outputs: Vec<Output>,
    pub(crate) session_outputs: Vec<usize>,
    pub(crate) sensor_data_outputs: Vec<usize>,
    /// Outputs where a patch's own storage begins: the first images on the
    /// patch's rectangle rather than on the whole sensor.
    pub(crate) patch_inputs: Vec<usize>,
}

impl Graph {
    /// Accounts every authored node, including branches whose outputs are cached.
    /// The graph's inline storage belongs to its parent. Unsupported parameter
    /// owners leave this inventory incomplete and must prevent extra admission.
    pub(crate) fn account(&self, retained: &mut crate::recipe::RetainedBytes) -> Option<()> {
        retained.add_bytes(self.nodes.capacity() * std::mem::size_of::<Node>());
        retained.add_bytes(self.outputs.capacity() * std::mem::size_of::<Output>());
        retained.add_bytes(self.session_outputs.capacity() * std::mem::size_of::<usize>());
        retained.add_bytes(self.sensor_data_outputs.capacity() * std::mem::size_of::<usize>());
        retained.add_bytes(self.patch_inputs.capacity() * std::mem::size_of::<usize>());
        let mut complete = true;
        for node in &self.nodes {
            retained.add_bytes(node.inputs.capacity() * std::mem::size_of::<usize>());
            retained.add_bytes(node.outputs.capacity() * std::mem::size_of::<usize>());
            complete &= node.operation.account(retained).is_some();
        }
        for output in &self.outputs {
            retained.add_bytes(output.cache_scope.capacity());
        }
        complete.then_some(())
    }

    /// Camera framing belongs to this output's grid, independently of other
    /// requested outputs and of the eventual photographic frame.
    pub(crate) fn set_view(&mut self, output: usize, view: crate::image::View) {
        self.outputs[output].view = Some(view);
    }
    /// Recipe-owned restart boundaries supplement the generic editing frontier.
    /// The session's normal byte budget and input-version checks still apply.
    pub(crate) fn retain_for_session(&mut self, output: usize) {
        assert!(output < self.outputs.len());
        if !self.session_outputs.contains(&output) {
            self.session_outputs.push(output);
        }
    }

    /// Immutable camera dependencies needed after decoded samples are released.
    /// Their exact operation ancestry determines whether a retained value is reusable.
    pub(crate) fn retain_as_sensor_data(&mut self, output: usize) {
        assert!(output < self.outputs.len());
        if !self.sensor_data_outputs.contains(&output) {
            self.sensor_data_outputs.push(output);
        }
    }

    /// Mark an output where a patch's own storage begins.
    pub(crate) fn mark_patch_input(&mut self, output: usize) {
        assert!(output < self.outputs.len());
        if !self.patch_inputs.contains(&output) {
            self.patch_inputs.push(output);
        }
    }

    /// Prefer an expensive editing boundary when the session cannot retain every stage.
    pub(crate) fn prioritize_for_session(&mut self, output: usize) {
        self.session_outputs.retain(|id| *id != output);
        self.retain_for_session(output);
    }

    pub(crate) fn dependencies(&self, id: usize) -> &[usize] {
        &self.nodes[self.outputs[id].producer].inputs
    }

    fn input_geometry(&self, inputs: &[usize]) -> Geometry {
        inputs
            .first()
            .map_or(Geometry::Inherited, |&id| self.outputs[id].geometry)
    }

    /// Requiring existing inputs prevents cycles and keeps execution order clear.
    pub fn add(&mut self, operation: Operation, inputs: &[usize]) -> Result<usize> {
        let validation = (|| -> Result<_> {
            if matches!(operation, Operation::LinearCodeRgb { white: 0, .. }) {
                return Err("linear RGB requires a nonzero nominal white".into());
            }
            if matches!(operation, Operation::TransferLinearGain { data, .. } | Operation::LinearBasis { data, .. } if !matches!(data, DataType::LinearRgb(_) | DataType::LinearCodeRgb))
            {
                return Err("linear edit baking requires a linear sample base".into());
            }
            let ports = operation.ports();
            foveonic_engine::validate(inputs, &ports, operation.region_requirements(), |id| {
                self.outputs.get(id).map(|o| o.data)
            })?;
            Ok(ports.outputs)
        })();
        let declared = validation.map_err(|error| crate::support::reported_error("graph.add", error, crate::support::OperationContext {
            component: Some("graph".into()), phase: Some("validate-node-inputs".into()),
            settings: Some(serde_json::json!({"operation":operation.kind(),"label":operation.label(),
                "inputs":inputs,"input_types":inputs.iter().map(|&id|self.outputs.get(id).map(|output|format!("{:?}",output.data))).collect::<Vec<_>>()})),
            ..Default::default()
        }))?;
        let id = self.outputs.len();
        let producer = self.nodes.len();
        let mut outputs = Vec::with_capacity(declared.len());
        let inherited = self.input_geometry(inputs);
        for output in declared {
            outputs.push(self.outputs.len());
            self.outputs.push(Output {
                producer,
                data: output.data,
                name: output.name,
                geometry: output.geometry.relative_to(inherited),
                cache_scope: String::new(),
                view: None,
            });
        }
        self.nodes.push(Node {
            operation,
            inputs: inputs.to_vec(),
            outputs,
        });
        Ok(id)
    }

    /// Distinguish repeated numerical operations at different recipe boundaries.
    /// Public inspection names stay independent of their stable cache scope.
    pub(crate) fn add_scoped(
        &mut self,
        operation: Operation,
        inputs: &[usize],
        scope: &str,
    ) -> Result<usize> {
        let id = self.add(operation, inputs)?;
        let producer = self.outputs[id].producer;
        for output in &self.nodes[producer].outputs {
            self.outputs[*output].cache_scope = scope.to_owned();
        }
        Ok(id)
    }

    /// Append an independently authored branch with separate cache identities.
    /// Its public inspection names remain local to the original recipe.
    pub(crate) fn append(&mut self, branch: Graph, scope: &str) -> Vec<usize> {
        let mut mapping = vec![0; branch.outputs.len()];
        for node in branch.nodes {
            let inputs: Vec<_> = node.inputs.iter().map(|id| mapping[*id]).collect();
            // Reuse identical technical prefixes, including the original upload.
            // Different parameters or inputs retain independently scoped outputs.
            let same = self.nodes.iter().find(|candidate| {
                std::mem::discriminant(&candidate.operation)
                    == std::mem::discriminant(&node.operation)
                    && candidate.inputs == inputs
                    && candidate.outputs.len() == node.outputs.len()
                    && candidate.outputs.iter().zip(&node.outputs).all(|(a, b)| {
                        let a = &self.outputs[*a];
                        let b = &branch.outputs[*b];
                        a.data == b.data
                            && a.name == b.name
                            && a.view == b.view
                            && candidate.operation.key(a.name) == node.operation.key(b.name)
                    })
            });
            if let Some(same) = same {
                for (old, new) in node.outputs.iter().zip(&same.outputs) {
                    mapping[*old] = *new;
                }
                continue;
            }
            let producer = self.nodes.len();
            let mut outputs = Vec::new();
            for old in node.outputs {
                let output = &branch.outputs[old];
                let id = self.outputs.len();
                mapping[old] = id;
                outputs.push(id);
                self.outputs.push(Output {
                    producer,
                    data: output.data,
                    name: output.name,
                    geometry: output.geometry,
                    cache_scope: if output.cache_scope.is_empty() {
                        scope.to_owned()
                    } else {
                        format!("{scope}/{}", output.cache_scope)
                    },
                    view: output.view,
                });
            }
            self.nodes.push(Node {
                operation: node.operation,
                inputs,
                outputs,
            });
        }
        for id in branch.session_outputs {
            self.retain_for_session(mapping[id]);
        }
        for id in branch.sensor_data_outputs {
            self.retain_as_sensor_data(mapping[id]);
        }
        for id in branch.patch_inputs {
            self.mark_patch_input(mapping[id]);
        }
        mapping
    }

    /// Finds a named output of the node that produced `output`.
    /// Names are local to that producer, so repeated operation names stay unambiguous.
    pub fn named_output(&self, output: usize, name: &str) -> Result<usize> {
        let producer = self
            .outputs
            .get(output)
            .ok_or("node output does not exist")?
            .producer;
        self.nodes[producer]
            .outputs
            .iter()
            .copied()
            .find(|&id| self.outputs[id].name == name)
            .ok_or_else(|| format!("node output {name:?} does not exist").into())
    }

    /// Resolve identities before planning. Recipes transfer every external
    /// output ID here so a removed stage leaves no separate cache identity.
    pub(crate) fn resolve_identities<'a>(
        &mut self,
        input_extent: [u32; 2],
        roots: impl Iterator<Item = &'a mut usize>,
    ) {
        if !self
            .nodes
            .iter()
            .any(|node| node.operation.passes_through())
        {
            return;
        }
        let mut source: Vec<_> = (0..self.outputs.len()).collect();
        for node in &mut self.nodes {
            if !node.operation.passes_through() {
                continue;
            }
            let [output] = node.outputs[..] else {
                unreachable!("identity has a single output")
            };
            let input = source[node.inputs[0]];
            // A malformed repair must still run its input validation.
            if self.outputs[input].geometry.resolve(input_extent)
                != self.outputs[output].geometry.resolve(input_extent)
            {
                continue;
            }
            let view = self.outputs[input].view;
            let out = &mut self.outputs[output];
            if out.view.is_none() || out.view == view {
                source[output] = input;
            } else {
                // The recipe assigned a new frame here. Preserve that metadata
                // without keeping the other inputs of the neutral operation.
                node.operation = Operation::ImageAlias {
                    data: out.data,
                    output: out.name,
                    dehaze_basis: None,
                };
                node.inputs.truncate(1);
            }
        }

        let roots: Vec<_> = roots.collect();
        let mut live = vec![false; self.outputs.len()];
        for id in &roots {
            live[source[**id]] = true;
        }
        // Keep complete port lists on surviving nodes. Per-output demand is
        // resolved later, when the graph knows which values are cached.
        for node in self.nodes.iter().rev() {
            if node.outputs.iter().any(|&id| live[id]) {
                for &id in &node.inputs {
                    live[source[id]] = true;
                }
                for &id in &node.outputs {
                    live[id] = true;
                }
            }
        }

        self.compact(&source, &live, roots);
    }

    fn compact(&mut self, source: &[usize], live: &[bool], roots: Vec<&mut usize>) {
        let mut compact = vec![None; live.len()];
        for (new, old) in (0..live.len()).filter(|&id| live[id]).enumerate() {
            compact[old] = Some(new);
        }
        let map = |id: usize| compact[source[id]];
        let mut keep = live.iter();
        self.outputs.retain(|_| *keep.next().unwrap());
        let mut producer = 0;
        self.nodes.retain_mut(|node| {
            if compact[node.outputs[0]].is_none() {
                return false;
            }
            for id in &mut node.inputs {
                *id = map(*id).unwrap();
            }
            for id in &mut node.outputs {
                *id = map(*id).unwrap();
                self.outputs[*id].producer = producer;
            }
            producer += 1;
            true
        });
        for group in [
            &mut self.session_outputs,
            &mut self.sensor_data_outputs,
            &mut self.patch_inputs,
        ] {
            for id in std::mem::take(group).into_iter().filter_map(map) {
                if !group.contains(&id) {
                    group.push(id);
                }
            }
        }
        for id in roots {
            *id = map(*id).unwrap();
        }
    }

    /// A cached result does not satisfy requests for other outputs of its node.
    pub fn required(&self, roots: &[usize]) -> Result<Vec<bool>> {
        self.required_until(roots, &vec![false; self.outputs.len()])
    }
    /// A retained result already has its inputs baked in, so traversal can stop
    /// there without changing the stage's type or depending on graph positions.
    pub(crate) fn required_until(&self, roots: &[usize], cached: &[bool]) -> Result<Vec<bool>> {
        let mut required = vec![false; self.outputs.len()];
        let mut pending = roots.to_vec();
        while let Some(id) = pending.pop() {
            let output = self
                .outputs
                .get(id)
                .ok_or("requested output does not exist")?;
            if !required[id] {
                required[id] = true;
                if !cached[id] {
                    pending.extend_from_slice(&self.nodes[output.producer].inputs);
                }
            }
        }
        Ok(required)
    }
}

#[cfg(test)]
#[path = "graph/tests.rs"]
mod tests;
