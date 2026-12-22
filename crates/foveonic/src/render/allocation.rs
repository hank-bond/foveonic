//! Estimates GPU allocations from resolved node declarations, audited formulas and a generic fallback.

use crate::{
    graph::Operation,
    nodes::{color::texture, sensor::calibration},
};

/// Operations without an audited contract reserve temporaries at three times
/// their output size. Measured Quattro noise, repair and blending operations
/// allocate up to about that much. Overestimating only narrows how many jobs
/// run together.
const GENERIC_TEMPORARY_PER_OUTPUT_BYTE: u64 = 3;

/// Fresh output storage and operation-local buffers that can remain submitted.
/// These bytes exclude existing inputs, CPU preparation, profiling and presentation.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct GpuAllocation {
    pub output_bytes: u64,
    pub temporary_bytes: u64,
}

impl GpuAllocation {
    pub(crate) fn new(output_bytes: u64, temporary_bytes: u64) -> Option<Self> {
        output_bytes.checked_add(temporary_bytes)?;
        Some(Self {
            output_bytes,
            temporary_bytes,
        })
    }
}

/// Where a node's estimate came from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Basis {
    /// A node declaration or audited formula.
    Audited,
    /// The fallback for operations without a contract.
    #[default]
    Generic,
}

/// One node's estimated allocations and the input bytes it releases after its last read.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct NodeCost {
    pub allocation: GpuAllocation,
    pub released_bytes: u64,
    pub basis: Basis,
    /// The input extent the allocation was estimated from. `None` for a node
    /// that does not run.
    pub input_extent: Option<[u32; 2]>,
}

/// Admission's estimate for one graph run, written to the GPU memory log
/// beside what the run allocated.
#[derive(Debug, serde::Serialize)]
pub(crate) struct GraphEstimate {
    /// The graph's estimated peak with tile headroom. Admission adds the
    /// delivered view to it.
    pub peak_bytes: u64,
    pub delivery_bytes: u64,
    /// The largest input extent a node is sized from.
    pub megapixels: f64,
    /// Every node that runs, in graph order.
    pub nodes: Vec<NodeEstimate>,
}

#[derive(Debug, serde::Serialize)]
pub(crate) struct NodeEstimate {
    pub node: usize,
    /// The operation kind, which names the node's GPU memory owner.
    pub kind: &'static str,
    pub basis: Basis,
    pub output_bytes: u64,
    pub temporary_bytes: u64,
    pub released_bytes: u64,
    /// The input extent the estimate was sized from.
    pub megapixels: f64,
}

fn megapixels(extent: [u32; 2]) -> f64 {
    f64::from(extent[0]) * f64::from(extent[1]) / 1e6
}

impl GraphEstimate {
    pub(crate) fn new(
        graph: &crate::graph::Graph,
        costs: &[NodeCost],
        delivery_bytes: u64,
    ) -> Option<Self> {
        let nodes: Vec<NodeEstimate> = costs
            .iter()
            .enumerate()
            .filter_map(|(node, cost)| Some((node, cost, cost.input_extent?)))
            .map(|(node, cost, input_extent)| NodeEstimate {
                node,
                kind: graph.nodes[node].operation.kind(),
                basis: cost.basis,
                output_bytes: cost.allocation.output_bytes,
                temporary_bytes: cost.allocation.temporary_bytes,
                released_bytes: cost.released_bytes,
                megapixels: megapixels(input_extent),
            })
            .collect();
        Some(Self {
            peak_bytes: peak_bytes(costs)?,
            delivery_bytes,
            megapixels: nodes.iter().map(|node| node.megapixels).fold(0., f64::max),
            nodes,
        })
    }
}

/// The most new memory the remaining nodes need beyond what is allocated now.
/// Released inputs can stay allocated as spare, and later outputs reuse them before
/// allocating more. Each node's temporaries add while it runs.
/// Processing tiles pad outputs with overscan the per-node sizes do not model.
/// Measured native Quattro regions exceed the unpadded peak by about 3%.
const TILE_PADDING_HEADROOM_PERCENT: u64 = 10;

pub(super) fn peak_bytes(costs: &[NodeCost]) -> Option<u64> {
    let mut allocated = 0_u64;
    let mut reusable = 0_u64;
    let mut peak = 0_u64;
    for cost in costs {
        let reused = reusable.min(cost.allocation.output_bytes);
        reusable -= reused;
        allocated = allocated.checked_add(cost.allocation.output_bytes - reused)?;
        peak = peak.max(allocated.checked_add(cost.allocation.temporary_bytes)?);
        reusable = reusable.checked_add(cost.released_bytes)?;
    }
    peak.checked_mul(100 + TILE_PADDING_HEADROOM_PERCENT)
        .map(|bytes| bytes / 100)
}

/// BufferInitDescriptor pads uploaded contents to COPY_BUFFER_ALIGNMENT.
/// Reserving the minimum alignment also safely covers an empty upload.
pub(crate) fn uploaded_bytes<T>(count: usize) -> Option<u64> {
    let bytes = u64::try_from(count)
        .ok()?
        .checked_mul(size_of::<T>() as u64)?;
    let alignment = wgpu::COPY_BUFFER_ALIGNMENT;
    bytes
        .max(alignment)
        .checked_add(alignment - 1)
        .map(|n| n / alignment * alignment)
}

pub(crate) fn image_bytes(extent: [u32; 2], components: u32) -> Option<u64> {
    if extent.contains(&0) || components == 0 {
        return None;
    }
    u64::from(extent[0])
        .checked_mul(u64::from(extent[1]))?
        .checked_mul(u64::from(components))?
        .checked_mul(size_of::<f32>() as u64)
}

/// Size the outputs still required after cache hits and the scratch used to produce them.
pub(super) fn node_allocation(
    operation: &Operation,
    required_outputs: &[bool],
    input_extent: [u32; 2],
    output_bytes: u64,
    outputs: &[crate::gpu::DeclaredOutput],
) -> Option<(GpuAllocation, Basis)> {
    use crate::graph::contract::PreparedNode;
    fn declares_scratch<N: PreparedNode>(_: &N) -> bool {
        N::DECLARES_SCRATCH
    }

    crate::graph::on_nodes!(operation, |node, _kind| {
        if declares_scratch(node) {
            let scratch = node.declared_scratch_bytes(input_extent, required_outputs, outputs)?;
            return Some((GpuAllocation::new(output_bytes, scratch)?, Basis::Audited));
        }
    });
    match operation {
        // Fitting the rows still processes the image when only the offsets are returned.
        Operation::Banding(node) if !required_outputs[node.image_slot()] => {
            let image_bytes = outputs[node.image_slot()].bytes;
            let allocation =
                GpuAllocation::new(output_bytes, generic(image_bytes)?.temporary_bytes)?;
            Some((allocation, Basis::Generic))
        }
        _ => match estimate(operation, required_outputs, output_bytes) {
            Some(audited) => Some((audited, Basis::Audited)),
            None => Some((generic(output_bytes)?, Basis::Generic)),
        },
    }
}

/// The fallback for operations without an audited contract.
pub(super) fn generic(output_bytes: u64) -> Option<GpuAllocation> {
    GpuAllocation::new(
        output_bytes,
        output_bytes.checked_mul(GENERIC_TEMPORARY_PER_OUTPUT_BYTE)?,
    )
}

/// Audited contracts for specific operations. `required_outputs` follows this
/// node's output order, after cache cuts and region resolution. The caller
/// supplies the bytes of the required outputs at their resolved extents.
fn estimate(
    operation: &Operation,
    required_outputs: &[bool],
    output_bytes: u64,
) -> Option<GpuAllocation> {
    use crate::graph::contract::PreparedNode as _;
    use crate::nodes::color::directional_banding::Stage;
    match (operation, required_outputs) {
        (Operation::HighlightEvidence(evidence), [true]) => {
            GpuAllocation::new(output_bytes, evidence.scratch_bytes())
        }
        (Operation::AdaptiveToneGuide(p), [true]) => {
            GpuAllocation::new(output_bytes, p.guide.scratch_bytes())
        }
        (Operation::ToneMask(p), [true]) => {
            GpuAllocation::new(output_bytes, p.guide.scratch_bytes())
        }
        (Operation::DehazeEstimate(p), [true]) => {
            GpuAllocation::new(output_bytes, p.params.scratch_bytes()?)
        }
        (
            Operation::DirectionalBanding(crate::nodes::color::directional_banding::Pass {
                stage: Stage::Measure(kind, axis),
                prepared,
            }),
            [true],
        ) => GpuAllocation::new(
            output_bytes,
            prepared.measurement_scratch(*kind, *axis, output_bytes)?,
        ),
        (operation, [true]) if operation.storage_alias().is_some() => {
            Some(GpuAllocation::default())
        }
        (Operation::Black(p), outputs) if outputs.contains(&true) => {
            calibration::black_allocation(output_bytes, *outputs.get(p.handles().histogram.slot())?)
        }
        (Operation::Texture(p), outputs) => {
            let ports = p.handles();
            if !*outputs.get(ports.layers.slot())? {
                return None;
            }
            p.prepared.allocation(
                p.params,
                texture::Requested {
                    layers: true,
                    change: *outputs.get(ports.change.slot())?,
                },
            )
        }
        (Operation::Color(_), [true]) => GpuAllocation::new(
            output_bytes,
            uploaded_bytes::<crate::nodes::color::matrix::Params>(1)?,
        ),
        (Operation::ColorDq(node), [true]) => node.allocation(output_bytes),
        (Operation::StitchLayers(stitch), [true]) => stitch.allocation(output_bytes),
        (Operation::StitchEdges(stitch), [true]) => stitch.allocation(output_bytes),
        (Operation::AdaptiveToneFit(p), [true]) => p.allocation(output_bytes),
        (Operation::Tone(tone), [true]) => tone.allocation(output_bytes),
        // It allocates every output whichever are required.
        (Operation::HighlightRestoration(prepared), _) => prepared.allocation(),
        _ => None,
    }
}

#[cfg(test)]
#[path = "allocation_test.rs"]
mod tests;
