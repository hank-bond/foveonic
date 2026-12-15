//! Executes typed graph operations with selective outputs and guarded GPU storage.

use super::Engine;
use crate::nodes::{
    color::{pattern, reconstruction},
    sensor::{banding, camera_repair, color_field, despeckle, highlight},
};
use crate::{
    gpu::{
        Binding::{Read, Write},
        Kernel,
    },
    source::Metadata,
};
use crate::{
    graph::{Graph, Operation},
    image::{Description, RenderedImage},
    interactive::Execution,
    profile::Profile,
    source::{Result, Source},
};
use web_time::Instant;

fn resource_observation(value: &Value) -> crate::profile::ResourceObservation {
    let (allocation_id, generation) = value.buffer.identity();
    crate::profile::ResourceObservation {
        allocation_id,
        generation,
        byte_len: value.buffer.size(),
        working_scale: value.working_scale.divisor(),
        description: value.description.map(|d| crate::profile::ImageDescription {
            extent: d.extent,
            layout: format!("{:?}", d.layout),
            space: format!("{:?}", d.space),
            view_baked: d.view_baked,
        }),
        view: value.view.map(|v| crate::profile::ImageView {
            crop: v.crop,
            rotation: v.rotation,
            extent: v.extent,
        }),
    }
}

fn boundary_memory(
    values: &[Option<Value>],
    execution: &Execution<'_>,
) -> crate::profile::BoundaryMemory {
    fn total<'a>(buffers: impl Iterator<Item = &'a crate::gpu::ReadGuard>) -> u64 {
        let mut seen = std::collections::HashSet::new();
        buffers
            .filter_map(|buffer| {
                seen.insert(buffer.identity().0)
                    .then_some(buffer.capacity())
            })
            .sum()
    }
    let graph = || values.iter().flatten().map(|value| &value.buffer);
    let cache = || {
        execution
            .cache
            .as_deref()
            .into_iter()
            .flat_map(|cache| cache.buffers())
    };
    crate::profile::BoundaryMemory {
        graph_bytes: total(graph()),
        cache_bytes: total(cache()),
        union_bytes: total(graph().chain(cache())),
    }
}

#[allow(clippy::too_many_arguments)]
fn trace_graph_outputs(
    graph_id: Option<u64>,
    graph: &Graph,
    ids: &[usize],
    values: &[Option<Value>],
    cached: &[bool],
    reachable: Option<&[bool]>,
    execution: &Execution<'_>,
) {
    if !crate::diagnostics::enabled() {
        return;
    }
    for &id in ids {
        crate::diagnostics::event(
            crate::diagnostics::Category::Graph,
            "graph.output",
            |fields| {
                if let Some(graph_id) = graph_id {
                    fields.u64("graph_id", graph_id);
                }
                fields
                    .u64("output_id", id as u64)
                    .str("name", &graph.outputs[id].cache_name())
                    .str("data_type", &format!("{:?}", graph.outputs[id].data))
                    .bool("seeded", cached[id])
                    .bool("present", values[id].is_some());
                fields
                    .u64("producer", graph.outputs[id].producer as u64)
                    .str(
                        "dependencies",
                        &serde_json::to_string(&graph.outputs[id].dependencies)
                            .expect("graph output dependencies"),
                    );
                if let Some(reachable) = reachable {
                    fields
                        .bool("required", reachable[id])
                        .bool("requested_for_execution", reachable[id] && !cached[id])
                        .bool("published", !cached[id] && values[id].is_some());
                }
                if let Some(cache) = execution.cache.as_deref() {
                    fields.u64("cache_id", cache.diagnostic_id());
                    if let Some(version) = cache.diagnostic_version(&graph.outputs[id].cache_name())
                    {
                        fields.u64("cache_version", version);
                    }
                }
                if let Some(value) = &values[id] {
                    let (allocation_id, generation) = value.buffer.identity();
                    fields
                        .u64("allocation_id", allocation_id)
                        .u64("allocation_generation", generation)
                        .u64("byte_len", value.buffer.size())
                        .u64("working_scale", u64::from(value.working_scale.divisor()));
                }
            },
        );
    }
}

/// Image outputs the executor allocates for single-pass nodes.
const IMAGE_LABEL: &str = "Image output";
pub(crate) const TICK_WAIT_STAGE: &str = "complete graph tick";

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct ScalarParams {
    source: [u32; 4],
    value: [f32; 4],
}

/// Tone may get recycled storage, but admission reserves a fresh RGB output.
pub(super) fn tone_allocation(
    output_bytes: u64,
    curve_len: usize,
) -> Option<super::allocation::GpuAllocation> {
    use super::allocation::{uploaded_bytes, GpuAllocation};
    GpuAllocation::new(
        output_bytes,
        uploaded_bytes::<f32>(curve_len)?.checked_add(uploaded_bytes::<ScalarParams>(1)?)?,
    )
}

struct PlannedOutput {
    bytes: u64,
    declaration: crate::gpu::DeclaredOutput,
}

fn planned_output(output: &crate::graph::Output, extent: [u32; 2]) -> Option<PlannedOutput> {
    let size = output.data.byte_len(extent)?;
    Some(PlannedOutput {
        bytes: size.planned(),
        declaration: crate::gpu::DeclaredOutput {
            name: output.name,
            bytes: size.exact(),
        },
    })
}

#[derive(Clone, Copy)]
pub(super) enum Input<'a> {
    Source(&'a Source),
    Metadata(&'a std::sync::Arc<Metadata>),
    Rendered(&'a RenderedImage),
}

impl Input<'_> {
    /// Storage extent of the graph's root input.
    pub(super) fn extent(&self) -> [u32; 2] {
        match self {
            Input::Source(source) => source.storage_extent().map(|v| v as u32),
            Input::Metadata(metadata) => metadata.record.extent.stored,
            Input::Rendered(image) => image.description.extent,
        }
    }
}

impl Input<'_> {
    pub(super) fn metadata(&self) -> &std::sync::Arc<Metadata> {
        match self {
            Self::Source(source) => &source.metadata,
            Self::Metadata(metadata) => metadata,
            Self::Rendered(image) => &image.metadata,
        }
    }
}

#[derive(Debug)]
pub(crate) struct SourceRequired;
impl std::fmt::Display for SourceRequired {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("a required camera dependency needs original sensor samples")
    }
}
impl std::error::Error for SourceRequired {}

fn check_residual_extents(
    params: &crate::nodes::color::residual_finish::Params,
    inherited: [u32; 2],
    gain: &Value,
) -> Result<()> {
    if inherited != params.extent() || gain.description.map(|d| d.extent) != Some(inherited) {
        return Err("residual finishing requires matching RGB and gain extents".into());
    }
    Ok(())
}

/// Runs a node that rewrites its input. The last graph reader takes the value,
/// so the node rewrites the buffer when nothing else holds it. When the node
/// copied instead, the profile records who held the input.
#[allow(clippy::too_many_arguments)]
fn rewrite_input(
    values: &mut [Option<Value>],
    consumers: &[usize],
    targets: &[usize],
    execution: &Execution<'_>,
    profile: &mut Profile,
    stage: &'static str,
    id: usize,
    apply: impl FnOnce(crate::gpu::ReadGuard, &mut Profile) -> Result<crate::gpu::ReadGuard>,
) -> Result<crate::gpu::ReadGuard> {
    use crate::profile::CopyReason;
    let input = last_read_or_share(values, consumers, id);
    let (allocation, bytes) = (input.identity().0, input.size());
    let reason = profile.mode.enabled().then(|| {
        let target = targets.contains(&id);
        let shares = |held: &crate::gpu::ReadGuard| held.shares_storage(&input);
        if consumers[id] > 1 + usize::from(target) {
            CopyReason::LaterReader
        } else if execution.checkpoints.contains(&id) {
            CopyReason::Checkpoint
        } else if target {
            CopyReason::Requested
        } else if execution
            .cache
            .as_deref()
            .is_some_and(|cache| cache.buffers().any(shares))
        {
            CopyReason::Cached
        } else if values.iter().flatten().any(|value| shares(&value.buffer)) {
            // Another live value of this graph is an alias of the input.
            CopyReason::LaterReader
        } else {
            CopyReason::Unexplained
        }
    });
    let output = apply(input, profile)?;
    // A node with nothing to repair returns its input, and a sole owner rewrites it.
    if let (Some(reason), true) = (reason, output.identity().0 != allocation) {
        profile.copies.push(crate::profile::ForcedCopy {
            stage,
            bytes,
            reason,
        });
    }
    Ok(output)
}

/// The graph's last reader takes the value, so its node can reuse the buffer
/// when no cache or inspector also holds it. Other readers share it.
fn last_read_or_share(
    values: &mut [Option<Value>],
    consumers: &[usize],
    id: usize,
) -> crate::gpu::ReadGuard {
    if consumers[id] == 1 {
        values[id].take().expect("validated input is live").buffer
    } else {
        values[id]
            .as_ref()
            .expect("validated input is live")
            .buffer
            .clone()
    }
}

#[derive(Clone)]
pub(crate) struct Value {
    pub(crate) working_scale: super::Scale,
    pub(crate) view: Option<crate::image::View>,
    // Framing also crosses opaque numerical guides. Image descriptions snapshot it.
    pub(crate) view_baked: bool,
    pub(crate) buffer: crate::gpu::ReadGuard,
    pub(crate) description: Option<Description>,
}

pub(super) fn report_failure(
    error: Box<dyn std::error::Error + Send + Sync>,
    phase: &str,
    metadata: &Metadata,
    details: serde_json::Value,
) -> Box<dyn std::error::Error + Send + Sync> {
    // These typed results drive scheduling and must remain directly downcastable.
    if error.is::<SourceRequired>()
        || error.is::<crate::interactive::Superseded>()
        || error.is::<crate::priority::Interrupted>()
        || error.is::<crate::gpu::OutOfGpuMemory>()
    {
        return error;
    }
    crate::support::reported_error(
        "render.core",
        error,
        crate::support::OperationContext {
            component: Some("renderer".into()),
            phase: Some(phase.into()),
            settings: Some(
                serde_json::json!({"camera":metadata.record.properties.get("CAMMODEL"),
            "extent":[metadata.width(),metadata.height()],"operation":details}),
            ),
            ..Default::default()
        },
    )
}

pub(super) fn report_graph_failure(
    error: Box<dyn std::error::Error + Send + Sync>,
    metadata: &Metadata,
    graph: &Graph,
    targets: &[usize],
) -> Box<dyn std::error::Error + Send + Sync> {
    report_failure(
        error,
        "execute-graph",
        metadata,
        serde_json::json!({
            "target_ids": targets,
            "target_names": targets.iter().map(|&id| graph.outputs.get(id).map(|output| output.name)).collect::<Vec<_>>(),
            "node_count": graph.nodes.len(),
        }),
    )
}

/// Walks one graph's uncached nodes and owns live storage between steps. Each step
/// borrows the same graph, input, execution cache and profile. An error is terminal.
pub(super) struct Traversal {
    extents: Vec<[u32; 2]>,
    next_node: usize,
    graph_id: Option<u64>,
    trace: crate::gpu::GpuTrace,
    values: Vec<Option<Value>>,
    cached: Vec<bool>,
    required: Vec<bool>,
    reachable: Option<Vec<bool>>,
    reads: Vec<Vec<usize>>,
    consumers: Vec<usize>,
    targets: Vec<usize>,
    stage_total: usize,
    stage_completed: usize,
    pending_stages: usize,
    /// Profile index of the node observation from the latest step, completed at its tick.
    pending_observation: Option<usize>,
    shared_ranges: Option<Vec<(usize, usize, usize)>>,
    /// GPU memory by owner while the graph runs, when a profile or the
    /// memory log asks for it.
    memory: Option<(crate::gpu_memory::MemoryWindow, Vec<&'static str>)>,
    /// What only the memory log keeps, when it is on.
    log: Option<MemoryLogEntry>,
}

/// When a graph run started, admission's estimate for it and what each of
/// its node runs took.
struct MemoryLogEntry {
    started_unix_ms: u128,
    estimate: Option<super::allocation::GraphEstimate>,
    runs: Vec<LoggedRun>,
}

#[derive(serde::Serialize)]
struct LoggedRun {
    node: usize,
    kind: &'static str,
    #[serde(flatten)]
    bytes: crate::gpu::RunBytes,
}

fn unix_ms() -> u128 {
    web_time::SystemTime::now()
        .duration_since(web_time::UNIX_EPOCH)
        .map_or(0, |since| since.as_millis())
}

/// Appends one JSON line per graph with its GPU memory by owner.
const GPU_MEMORY_LOG: &str = "FOVEONIC_GPU_MEMORY_LOG";

fn gpu_memory_log() -> Option<&'static std::path::Path> {
    static PATH: crate::platform::sync::OnceLock<Option<std::path::PathBuf>> =
        crate::platform::sync::OnceLock::new();
    PATH.get_or_init(|| std::env::var_os(GPU_MEMORY_LOG).map(Into::into))
        .as_deref()
}

// A developer log named by an environment variable, which only native builds read.
#[allow(clippy::disallowed_methods)]
fn log_gpu_memory(
    path: &std::path::Path,
    graph_id: Option<u64>,
    targets: &[&'static str],
    report: &crate::gpu_memory::MemoryReport,
    entry: &MemoryLogEntry,
) -> Result<()> {
    use std::io::Write;
    static LOG: crate::platform::sync::Mutex<()> = crate::platform::sync::Mutex::new(());
    let mut line = serde_json::to_vec(&serde_json::json!({
        "started_unix_ms": entry.started_unix_ms,
        "unix_ms": unix_ms(),
        "graph_id": graph_id,
        "targets": targets,
        "report": report,
        "estimate": entry.estimate,
        "runs": entry.runs,
    }))?;
    line.push(b'\n');
    let _log = LOG
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?
        .write_all(&line)?;
    Ok(())
}

impl Engine {
    pub(super) fn start_graph(
        &self,
        context: Input<'_>,
        graph: &Graph,
        targets: &[usize],
        profile: &mut Profile,
        execution: &mut Execution<'_>,
        graph_id: Option<u64>,
    ) -> Result<Traversal> {
        let preparation =
            (profile.mode.enabled() || crate::diagnostics::enabled()).then(Instant::now);
        let gpu = &self.gpu;
        let trace = gpu.trace(profile.mode.gpu(), graph.nodes.len() as u32 * 2);
        let values: Vec<Option<Value>> = graph
            .outputs
            .iter()
            .map(|output| execution.seed(&output.cache_name()))
            .collect();
        let cached: Vec<bool> = values.iter().map(Option::is_some).collect();
        if profile.mode.enabled() {
            profile.graphs.push(crate::profile::GraphObservation {
                id: graph_id.expect("enabled graph has an identity"),
                requested_roots: targets.to_vec(),
                boundary_memory_scope: "Logical unique buffer bytes at node boundaries; excludes node-internal temporaries, driver and frontend allocations, and decoded CPU memory",
                outputs: graph
                    .outputs
                    .iter()
                    .enumerate()
                    .map(|(id, output)| crate::profile::GraphOutput {
                        id,
                        name: output.cache_name(),
                        producer: output.producer,
                        dependencies: output.dependencies.clone(),
                        data_type: format!("{:?}", output.data),
                        session_hint: graph.session_outputs.contains(&id),
                        sensor_data: graph.sensor_data_outputs.contains(&id),
                    })
                    .collect(),
            });
        }
        let required = if cached.iter().any(|cached| *cached) {
            graph.required_until(targets, &cached)?
        } else {
            graph.required(targets)?
        };
        if let (Some(graph_id), Some(cache)) = (graph_id, execution.cache.as_deref()) {
            cache.trace_checkpoints(graph_id);
        }
        if matches!(context, Input::Metadata(_))
            && graph.outputs.iter().enumerate().any(|(id, output)| {
                required[id]
                    && !cached[id]
                    && matches!(
                        graph.nodes[output.producer].operation,
                        Operation::Source | Operation::SourcePhaseCells { .. }
                    )
            })
        {
            return Err(Box::new(SourceRequired));
        }
        // A cached main output does not guarantee that a side output is cached.
        // Request only what is missing so a partial run cannot replace retained values.
        let reachable =
            (profile.mode.enabled() || crate::diagnostics::enabled()).then(|| required.clone());
        let required: Vec<bool> = required
            .iter()
            .zip(&cached)
            .map(|(needed, cached)| *needed && !*cached)
            .collect();
        let mut reads = vec![Vec::new(); graph.nodes.len()];
        for (id, output) in graph.outputs.iter().enumerate() {
            if required[id] && !cached[id] {
                for &input in &output.dependencies {
                    if !reads[output.producer].contains(&input) {
                        reads[output.producer].push(input);
                    }
                }
            }
        }
        let mut consumers = vec![0; graph.outputs.len()];
        for inputs in &reads {
            for &input in inputs {
                consumers[input] += 1;
            }
        }
        for &target in targets {
            consumers[target] += 1;
        }
        let stage_total = graph
            .nodes
            .iter()
            .filter(|node| node.outputs.iter().any(|id| required[*id] && !cached[*id]))
            .count();
        let stage_completed = 0;
        if stage_total == 0 {
            if let Some(progress) = execution.progress {
                progress(super::RenderProgress::Stage {
                    completed: 0,
                    total: 0,
                });
            }
        }
        let extents = graph.extents(context.extent());
        if let Some(start) = preparation {
            profile.record("prepare graph execution", start);
        }
        let shared_ranges = profile.mode.gpu().then(Vec::new);
        let memory = (profile.mode.enabled() || gpu_memory_log().is_some()).then(|| {
            let targets = targets.iter().map(|&id| graph.outputs[id].name).collect();
            (gpu.memory_window(), targets)
        });
        Ok(Traversal {
            extents,
            next_node: 0,
            graph_id,
            trace,
            values,
            cached,
            required,
            reachable,
            reads,
            consumers,
            targets: targets.to_vec(),
            stage_total,
            stage_completed,
            pending_stages: 0,
            pending_observation: None,
            shared_ranges,
            memory,
            log: gpu_memory_log().map(|_| MemoryLogEntry {
                started_unix_ms: unix_ms(),
                estimate: None,
                runs: Vec::new(),
            }),
        })
    }
}

impl Traversal {
    pub(super) fn graph_id(&self) -> Option<u64> {
        self.graph_id
    }

    pub(super) fn next_node(&self) -> usize {
        self.next_node
    }

    /// Keep admission's estimate to log beside what the run allocates.
    pub(super) fn log_estimate(
        &mut self,
        estimate: impl FnOnce() -> Option<super::allocation::GraphEstimate>,
    ) {
        if let Some(log) = &mut self.log {
            log.estimate = estimate();
        }
    }

    /// Estimated GPU allocations for every remaining node, from what its kind
    /// took on this device once it has run and from its seed before, with the
    /// bytes each node releases once it has read its inputs for the last time.
    /// Profiling and diagnostics do not change it.
    pub(super) fn allocation_plan(
        &self,
        gpu: &crate::gpu::Gpu,
        graph: &Graph,
        context: Input<'_>,
    ) -> Option<Vec<super::allocation::NodeCost>> {
        let mut sizes: Vec<u64> = self
            .values
            .iter()
            .map(|value| value.as_ref().map_or(0, |value| value.buffer.capacity()))
            .collect();
        let mut consumers = self.consumers.clone();
        let mut costs = vec![super::allocation::NodeCost::default(); graph.nodes.len()];
        for (index, node) in graph.nodes.iter().enumerate().skip(self.next_node) {
            let outputs: Vec<_> = node.outputs.iter().map(|id| self.required[*id]).collect();
            if !outputs.iter().any(|required| *required) {
                continue;
            }
            let input_extent = node.input_extent(&self.extents, context.extent());
            let mut output_bytes = 0_u64;
            for (&id, required) in node.outputs.iter().zip(&outputs) {
                if *required {
                    let output = planned_output(&graph.outputs[id], self.extents[id])?;
                    sizes[id] = output.bytes;
                    output_bytes = output_bytes.checked_add(output.bytes)?;
                }
            }
            let (allocation, basis) = super::allocation::node_allocation(
                gpu.learned(node.operation.kind()),
                &node.operation,
                &outputs,
                input_extent,
                output_bytes,
            )?;
            let mut released_bytes = 0_u64;
            for &id in &self.reads[index] {
                consumers[id] -= 1;
                if consumers[id] == 0 && !graph.session_outputs.contains(&id) {
                    released_bytes = released_bytes.checked_add(sizes[id])?;
                }
            }
            costs[index] = super::allocation::NodeCost {
                allocation,
                released_bytes,
                basis,
                input_extent: Some(input_extent),
            };
        }
        Some(costs)
    }

    pub(super) fn account(&self, retained: &mut crate::recipe::RetainedBytes) -> Option<()> {
        retained.add_bytes(self.extents.capacity() * size_of::<[u32; 2]>());
        retained.add_bytes(self.values.capacity() * size_of::<Option<Value>>());
        retained.add_bytes(self.cached.capacity() * size_of::<bool>());
        retained.add_bytes(self.required.capacity() * size_of::<bool>());
        if let Some(reachable) = &self.reachable {
            retained.add_bytes(reachable.capacity() * size_of::<bool>());
        }
        retained.add_bytes(self.reads.capacity() * size_of::<Vec<usize>>());
        for reads in &self.reads {
            retained.add_bytes(reads.capacity() * size_of::<usize>());
        }
        retained
            .add_bytes((self.consumers.capacity() + self.targets.capacity()) * size_of::<usize>());
        if let Some(ranges) = &self.shared_ranges {
            retained.add_bytes(ranges.capacity() * size_of::<(usize, usize, usize)>());
        }
        if let Some(log) = &self.log {
            retained.add_bytes(log.runs.capacity() * size_of::<LoggedRun>());
            if let Some(estimate) = &log.estimate {
                retained.add_bytes(
                    estimate.nodes.capacity() * size_of::<super::allocation::NodeEstimate>(),
                );
            }
        }
        self.trace.account(retained)
    }

    pub(super) fn buffers(&self) -> impl Iterator<Item = &crate::gpu::ReadGuard> {
        self.values.iter().flatten().map(|value| &value.buffer)
    }

    /// Run skipped nodes and at most one required node in the current GPU tick.
    /// Trailing skipped nodes are consumed too, so the last step reports completion.
    /// The caller completes the step's tick before the next step.
    pub(super) fn step(
        &mut self,
        engine: &Engine,
        context: Input<'_>,
        graph: &Graph,
        profile: &mut Profile,
        execution: &mut Execution<'_>,
    ) -> Result<bool> {
        let gpu = &engine.gpu;
        let Self {
            extents,
            next_node,
            graph_id,
            trace,
            values,
            cached,
            required,
            reachable,
            reads,
            consumers,
            targets,
            stage_total,
            stage_completed,
            pending_stages,
            pending_observation,
            shared_ranges,
            memory: _,
            log,
        } = self;
        let graph_id = *graph_id;
        while *next_node < graph.nodes.len() {
            let node_index = *next_node;
            *next_node += 1;
            let node = &graph.nodes[node_index];
            execution.check()?;
            let _node_context = crate::diagnostics::current_context().map(|mut context| {
                context.node = Some(node_index as u64);
                crate::diagnostics::enter(context)
            });
            let run = node.outputs.iter().any(|id| required[*id] && !cached[*id]);
            let _node_scope = crate::diagnostics::scope_with(
                crate::diagnostics::Category::Graph,
                node.operation.label(),
                |fields| {
                    fields.u64("node", node_index as u64);
                    if let Some(id) = graph_id {
                        fields.u64("graph_id", id);
                    }
                    fields.str("operation", node.operation.kind());
                    fields.bool("executed", run);
                    fields.u64("outputs", node.outputs.len() as u64);
                    fields.u64(
                        "seed_hits",
                        node.outputs.iter().filter(|id| cached[**id]).count() as u64,
                    );
                    for (slot, id) in node.inputs.iter().enumerate() {
                        fields.u64(&format!("input_{slot}"), *id as u64);
                    }
                    for (slot, id) in node.outputs.iter().enumerate() {
                        fields.u64(&format!("output_{slot}"), *id as u64);
                    }
                },
            );
            let diagnostic = if profile.mode.enabled() {
                let reachable = reachable.as_ref().expect("profiled output reachability");
                let diagnostic_started = Instant::now();
                let mut observation = crate::profile::NodeObservation {
                    graph_id: graph_id.expect("profiled graph has an identity"),
                    ordinal: node_index,
                    operation: node.operation.kind(),
                    outputs: node
                        .outputs
                        .iter()
                        .map(|&id| crate::profile::NodeOutput {
                            id,
                            name: graph.outputs[id].cache_name(),
                            required: reachable[id],
                            cached_available: cached[id],
                            requested_for_execution: run && required[id],
                            published: false,
                            resource: values[id].as_ref().map(resource_observation),
                        })
                        .collect(),
                    executed: run,
                    host_milliseconds: None,
                    started_ms: 0.,
                    publication_ms: None,
                    completion_wait_ms: None,
                    retirement_ms: None,
                    total_ms: None,
                    activity: None,
                    nested_gpu_start: profile.gpu.len(),
                    nested_gpu_end: profile.gpu.len(),
                    shared_gpu_start: None,
                    shared_gpu_end: None,
                    memory_before: boundary_memory(values, execution),
                    memory_after_publication: Default::default(),
                    memory_after_retirement: Default::default(),
                    diagnostic_overhead_ms: 0.,
                };
                observation.diagnostic_overhead_ms =
                    diagnostic_started.elapsed().as_secs_f64() * 1000.;
                observation.started_ms = profile.elapsed_ms();
                Some((
                    observation,
                    Instant::now(),
                    gpu.activity(),
                    profile.mode.gpu().then(|| trace.len()),
                ))
            } else {
                None
            };
            if !run {
                trace_graph_outputs(
                    graph_id,
                    graph,
                    &node.outputs,
                    values,
                    cached,
                    reachable.as_deref(),
                    execution,
                );
                if let Some((mut observation, _, _, _)) = diagnostic {
                    observation.memory_after_publication = observation.memory_before;
                    observation.memory_after_retirement = observation.memory_before;
                    profile.nodes.push(observation);
                }
                continue;
            }
            let index = node.outputs[0];
            let start = Instant::now();
            let input = |slot: usize| {
                values[node.inputs[slot]].as_ref().unwrap_or_else(|| {
                    panic!(
                        "validated input {} for {} is not live",
                        graph.outputs[node.inputs[slot]].name,
                        node.operation.label()
                    )
                })
            };
            let inherited = node.input_extent(extents, context.extent());
            let inherited_scale = reads[node_index]
                .iter()
                .find_map(|id| values[*id].as_ref().map(|value| value.working_scale))
                .unwrap_or(super::Scale::NATIVE);
            let coarser = || -> Result<super::Scale> {
                super::Scale::new(
                    inherited_scale
                        .divisor()
                        .checked_mul(2)
                        .ok_or("working scale overflow")?,
                )
            };
            let working_scale = match &node.operation {
                Operation::HighlightEvidence(prepared) => {
                    prepared.grid().working_scale().map_or_else(coarser, Ok)?
                }
                Operation::Source | Operation::SourcePhaseCells { .. } => super::Scale::NATIVE,
                Operation::RenderedInput { .. } => match &context {
                    Input::Rendered(image) => image.settings.parameters.working_scale,
                    _ => super::Scale::NATIVE,
                },
                Operation::PoolSignal(prepared) | Operation::ReduceLayers { prepared, .. } => {
                    prepared.working_scale().map_or_else(coarser, Ok)?
                }
                _ => inherited_scale,
            };
            let extent = extents[index];
            let output_description =
                |id: usize| graph.outputs[id].data.image_description(extents[id]);
            let inherited_view = reads[node_index]
                .iter()
                .find_map(|id| values[*id].as_ref().and_then(|value| value.view));
            crate::diagnostics::event(
                crate::diagnostics::Category::Graph,
                "graph.geometry",
                |fields| {
                    fields.u64("node", node_index as u64);
                    fields.str("operation", node.operation.kind());
                    fields.u64("scale", working_scale.divisor() as u64);
                    fields.u64("width", extent[0] as u64);
                    fields.u64("height", extent[1] as u64);
                    fields.u64("input_scale", inherited_scale.divisor() as u64);
                    fields.u64("input_width", inherited[0] as u64);
                    fields.u64("input_height", inherited[1] as u64);
                },
            );
            let view = match &node.operation {
                Operation::Banding(p)
                    if p.output_bounds() != [0, 0, inherited[0], inherited[1]] =>
                {
                    None
                }
                Operation::AdaptiveTone { window, .. } | Operation::TonalRanges { window, .. } => {
                    if let Some(prepared) = window.crop(inherited)? {
                        inherited_view.map(|view| {
                            crate::nodes::finish::image_region::map_view(
                                view,
                                prepared
                                    .input_bounds(None)
                                    .expect("validated regional crop"),
                            )
                        })
                    } else {
                        inherited_view
                    }
                }
                Operation::HighlightEvidence(prepared) => {
                    inherited_view.map(|view| prepared.grid().map_view(view))
                }
                Operation::ReduceLayers { prepared, .. } => {
                    inherited_view.map(|view| prepared.map_view(view))
                }
                Operation::PoolSignal(prepared) => {
                    inherited_view.map(|view| prepared.map_view(view))
                }
                Operation::CodeCrop(_) | Operation::Encode { .. } | Operation::NoiseContext(_) => {
                    Some(crate::image::View {
                        sampling: None,
                        crop: [0, 0, extent[0], extent[1]],
                        rotation: 0,
                        extent,
                    })
                }
                Operation::RenderedInput { .. } => match &context {
                    Input::Rendered(image) => Some(image.uncropped_view()),
                    _ => None,
                },
                _ => inherited_view,
            };
            let view_baked = matches!(
                node.operation,
                Operation::CodeCrop(_) | Operation::Encode { .. }
            ) || reads[node_index]
                .iter()
                .any(|id| values[*id].as_ref().is_some_and(|v| v.view_baked))
                || matches!((&node.operation, &context), (Operation::RenderedInput { .. }, Input::Rendered(image)) if image.description.view_baked);
            let desc = output_description(index).map(|mut d| {
                d.view_baked = view_baked;
                if matches!(d.space, crate::image::Space::LinearRgb(_)) {
                    d.linear_white = match node.operation {
                        Operation::LinearCodeRgb { white, .. } => white,
                        Operation::RenderedInput { .. } => match &context {
                            Input::Rendered(image) => image.description.linear_white,
                            _ => 4095,
                        },
                        _ => reads[node_index]
                            .first()
                            .and_then(|id| values[*id].as_ref())
                            .and_then(|v| v.description)
                            .map_or(4095, |d| d.linear_white),
                    };
                }
                d
            });
            let groups = [inherited[0].div_ceil(8), inherited[1].div_ceil(8)];
            let dimensions = [inherited[0], inherited[1], 0, 0];
            let bytes = u64::from(inherited[0]) * u64::from(inherited[1]) * 12;
            let mut declared = Vec::with_capacity(node.outputs.len());
            let mut planned_bytes = 0_u64;
            for &id in &node.outputs {
                let output = planned_output(&graph.outputs[id], extents[id])
                    .ok_or("output size overflow")?;
                declared.push(output.declaration);
                if required[id] {
                    planned_bytes = planned_bytes
                        .checked_add(output.bytes)
                        .ok_or("output size overflow")?;
                }
            }
            let node_gpu =
                engine
                    .gpu
                    .node_context(node.operation.kind(), &declared, planned_bytes, inherited);
            let gpu = &node_gpu;
            let mut dispatch = |kernel, buffers: &mut [(u32, crate::gpu::Binding<'_>)], groups| {
                gpu.dispatch(kernel, buffers, groups, trace)
            };
            let output = match &node.operation {
                Operation::CodeCrop(prepared) => {
                    if inherited != prepared.input_extent() {
                        return Err("code crop input extent mismatch".into());
                    }
                    Some(crate::nodes::finish::code_crop::apply(
                        gpu,
                        &input(0).buffer,
                        prepared,
                        profile,
                    )?)
                }
                Operation::ResampleRgb { params, .. } => Some(
                    crate::nodes::finish::resize::apply(gpu, &input(0).buffer, params, profile)?.0,
                ),
                Operation::HighlightEvidence(prepared) => {
                    Some(prepared.apply(gpu, &input(0).buffer, profile)?)
                }
                Operation::PoolSignal(prepared) | Operation::ReduceLayers { prepared, .. } => {
                    if prepared.extent() != inherited {
                        return Err("pool input extent mismatch".into());
                    }
                    Some(crate::nodes::sensor::pool::apply(
                        gpu,
                        &input(0).buffer,
                        prepared,
                        profile,
                    )?)
                }
                Operation::ImageRegion { prepared, .. } => Some(
                    crate::nodes::finish::image_region::apply(gpu, &input(0).buffer, prepared)?,
                ),
                Operation::Source | Operation::SourcePhaseCells { .. } => {
                    let Input::Source(source) = &context else {
                        return Err("sensor input context required".into());
                    };
                    let expected = if matches!(node.operation, Operation::SourcePhaseCells { .. }) {
                        crate::source::SourceStorage::PackedRgbBluePhases
                    } else {
                        crate::source::SourceStorage::InterleavedRgb
                    };
                    if source.storage() != expected || extent != context.extent() {
                        return Err("source storage does not match graph input".into());
                    }
                    Some(gpu.upload_sensor("Original sensor layers", &source.pixels)?)
                }
                Operation::BlueRefresh(prepared) => {
                    if inherited != prepared.extent()
                        || input(1).description.map(|d| d.extent) != Some(inherited.map(|v| v * 2))
                    {
                        return Err(
                            "blue refresh requires RGB cells and a doubled blue plane".into()
                        );
                    }
                    Some(crate::nodes::sensor::blue_refresh::apply(
                        gpu,
                        &input(0).buffer,
                        &input(1).buffer,
                        prepared,
                        profile,
                    )?)
                }
                Operation::DirectionalBlueRepair(prepared) => {
                    if inherited != prepared.extent() {
                        return Err("ordered blue repair extent does not match its input".into());
                    }
                    let output = crate::nodes::sensor::ordered_blue_repair::directional(
                        gpu,
                        &input(0).buffer,
                        prepared,
                        profile,
                    )?;
                    if let Some(&side) = node.outputs.get(1) {
                        if required[side] {
                            values[side] = Some(Value {
                                working_scale,
                                view_baked,
                                view,
                                buffer: output.map,
                                description: output_description(side),
                            });
                        }
                    }
                    required[index].then_some(output.blue)
                }
                Operation::DarkOffsetBlueRepair(prepared) => {
                    if inherited != prepared.extent() {
                        return Err("ordered blue repair extent does not match its input".into());
                    }
                    Some(crate::nodes::sensor::ordered_blue_repair::dark_offsets(
                        gpu,
                        &input(0).buffer,
                        prepared,
                        profile,
                    )?)
                }
                Operation::GeneralBlueRepair(prepared) => {
                    if inherited != prepared.extent() {
                        return Err("ordered blue repair extent does not match its input".into());
                    }
                    let map = last_read_or_share(values, consumers, node.inputs[1]);
                    let blue = &values[node.inputs[0]]
                        .as_ref()
                        .expect("validated input is live")
                        .buffer;
                    Some(crate::nodes::sensor::ordered_blue_repair::general(
                        gpu, blue, map, prepared, profile,
                    )?)
                }
                Operation::BlueDespeckle(prepared) => {
                    if inherited != prepared.extent() {
                        return Err("blue despeckle extent does not match its input".into());
                    }
                    Some(crate::nodes::sensor::blue_despeckle::apply(
                        gpu,
                        &input(0).buffer,
                        prepared,
                        profile,
                    )?)
                }
                Operation::PackedLab(prepared) => {
                    let source = last_read_or_share(values, consumers, node.inputs[0]);
                    Some(crate::nodes::color::packed_lab::apply(
                        gpu, source, prepared, profile,
                    )?)
                }
                Operation::WaveletContrast(prepared) => {
                    Some(crate::nodes::finish::wavelet_contrast::apply(
                        gpu,
                        &input(0).buffer,
                        prepared,
                        profile,
                    )?)
                }
                Operation::CodeChannelMap(p) => {
                    Some(crate::nodes::finish::code_channel_map::apply(
                        gpu,
                        &input(0).buffer,
                        p,
                        profile,
                    )?)
                }
                Operation::ColorSharpen(params) => {
                    Some(crate::nodes::finish::color_sharpen::apply(
                        gpu,
                        &input(0).buffer,
                        params,
                        profile,
                    )?)
                }
                Operation::ProportionalSharpen(prepared) => {
                    Some(crate::nodes::finish::proportional_sharpen::apply(
                        gpu,
                        &input(0).buffer,
                        &input(1).buffer,
                        prepared,
                        profile,
                    )?)
                }
                Operation::BlueMismatch(prepared) => {
                    if inherited != prepared.extent() {
                        return Err("blue mismatch extent does not match its input".into());
                    }
                    Some(crate::nodes::sensor::blue_mismatch::apply(
                        gpu,
                        &input(0).buffer,
                        prepared,
                        profile,
                    )?)
                }
                Operation::CellGain(prepared) => {
                    if inherited != prepared.extent() {
                        return Err("phase-cell gain extent mismatch".into());
                    }
                    Some(crate::nodes::color::cell_gain::apply(
                        gpu,
                        &input(0).buffer,
                        prepared,
                        profile,
                    )?)
                }
                Operation::SpatialColorGain { prepared, .. } => {
                    if inherited != prepared.extent() {
                        return Err("spatial color-gain extent mismatch".into());
                    }
                    Some(crate::nodes::color::spatial_color_gain::apply(
                        gpu,
                        &input(0).buffer,
                        prepared,
                        profile,
                    )?)
                }
                Operation::BoxContrast(prepared) => {
                    if inherited != prepared.extent() {
                        return Err("box contrast extent mismatch".into());
                    }
                    Some(crate::nodes::finish::box_contrast::apply(
                        gpu,
                        &input(0).buffer,
                        prepared,
                        profile,
                    )?)
                }
                Operation::ColumnGain(prepared) => {
                    if inherited != prepared.extent() {
                        return Err("column-gain extent mismatch".into());
                    }
                    Some(crate::nodes::sensor::column_gain::apply(
                        gpu,
                        &input(0).buffer,
                        prepared,
                        profile,
                    )?)
                }
                Operation::BluePattern(prepared) => {
                    if inherited != prepared.extent() {
                        return Err("blue-pattern extent mismatch".into());
                    }
                    Some(crate::nodes::sensor::blue_pattern::apply(
                        gpu,
                        &input(0).buffer,
                        prepared,
                        profile,
                    )?)
                }
                Operation::CalibratedDefects(prepared) => {
                    if inherited != prepared.extent() {
                        return Err("calibrated defect extent mismatch".into());
                    }
                    Some(crate::nodes::sensor::calibrated_defects::apply(
                        gpu,
                        &input(0).buffer,
                        prepared,
                    )?)
                }
                Operation::Multiscale(prepared) => {
                    if inherited != prepared.extent() {
                        return Err("multiscale sensor filter extent mismatch".into());
                    }
                    use crate::nodes::sensor::multiscale::Evidence;
                    let flags = prepared
                        .grid()
                        .map(|grid| engine.clipping_flags(context.metadata(), Some(grid)))
                        .transpose()?;
                    let clipping = flags
                        .as_ref()
                        .map(|flags| gpu.upload("Multiscale clipping evidence", flags))
                        .transpose()?;
                    let evidence = if let Some(clipping) = &clipping {
                        Evidence::Calibrated { clipping }
                    } else {
                        if input(1).description.map(|d| d.extent) != Some(inherited) {
                            return Err("multiscale original extent mismatch".into());
                        }
                        Evidence::Native {
                            original: &input(1).buffer,
                            black: &input(2).buffer,
                        }
                    };
                    Some(crate::nodes::sensor::multiscale::apply(
                        gpu,
                        &input(0).buffer,
                        evidence,
                        prepared,
                        profile,
                    )?)
                }
                Operation::RowGuard(prepared) => {
                    if inherited != prepared.extent()
                        || input(1).description.map(|d| d.extent) != Some(inherited)
                    {
                        return Err("guarded row extent mismatch".into());
                    }
                    use crate::nodes::sensor::row_guard::Inputs;
                    let flags = prepared
                        .grid()
                        .map(|grid| engine.clipping_flags(context.metadata(), Some(grid)))
                        .transpose()?;
                    let clipping = flags
                        .as_ref()
                        .map(|flags| gpu.upload("Row guard clipping evidence", flags))
                        .transpose()?;
                    let inputs = if let Some(clipping) = &clipping {
                        if input(2).description.map(|d| d.extent) != Some(inherited) {
                            return Err("guarded row shield evidence extent mismatch".into());
                        }
                        Inputs::Calibrated {
                            input: &input(0).buffer,
                            original: &input(1).buffer,
                            shield_corrected: &input(2).buffer,
                            black: &input(3).buffer,
                            clipping,
                        }
                    } else {
                        Inputs::Native {
                            original: &input(0).buffer,
                            shield_corrected: &input(1).buffer,
                            black: &input(2).buffer,
                        }
                    };
                    Some(crate::nodes::sensor::row_guard::apply(
                        gpu, inputs, prepared, profile,
                    )?)
                }
                Operation::ShieldNoise(prepared) => {
                    if inherited != prepared.extent()
                        || input(1).description.map(|d| d.extent) != Some(inherited)
                    {
                        return Err("shield-noise extent mismatch".into());
                    }
                    Some(crate::nodes::sensor::shield_noise::apply(
                        gpu,
                        &input(0).buffer,
                        &input(1).buffer,
                        &input(2).buffer,
                        prepared,
                        profile,
                    )?)
                }
                Operation::FppdMono(prepared) | Operation::FppdColor(prepared) => {
                    if inherited != prepared.extent() {
                        return Err("phase-detection extent mismatch".into());
                    }
                    Some(crate::nodes::sensor::fppd::apply(
                        gpu,
                        &input(0).buffer,
                        prepared,
                        profile,
                    )?)
                }
                Operation::PurpleFringe(prepared) => {
                    if inherited != prepared.extent() {
                        return Err("purple-fringe extent mismatch".into());
                    }
                    Some(crate::nodes::color::purple_fringe::apply(
                        gpu,
                        &input(0).buffer,
                        prepared,
                        profile,
                    )?)
                }
                Operation::SectorColor(prepared) => {
                    if inherited != prepared.extent() {
                        return Err("chroma-sector extent mismatch".into());
                    }
                    Some(crate::nodes::color::sector_color::apply(
                        gpu,
                        &input(0).buffer,
                        prepared,
                        profile,
                    )?)
                }
                Operation::RawColorBlend(prepared) => {
                    if inherited != prepared.extent() {
                        return Err("raw-color extent mismatch".into());
                    }
                    let output = crate::nodes::color::raw_color_blend::apply(
                        gpu,
                        &input(0).buffer,
                        prepared.requires_highlight_mask().then(|| &input(1).buffer),
                        prepared,
                        profile,
                    )?;
                    for (slot, buffer) in [(1, output.neutralized), (2, output.raw_color)] {
                        if let Some(&side) = node.outputs.get(slot) {
                            if required[side] {
                                values[side] = Some(Value {
                                    working_scale,
                                    view_baked,
                                    view,
                                    buffer,
                                    description: output_description(side),
                                });
                            }
                        }
                    }
                    Some(output.rgb)
                }
                Operation::ChannelNoise(prepared) => {
                    if inherited != prepared.extent() {
                        return Err("channel noise filter extent mismatch".into());
                    }
                    let output = crate::nodes::color::channel_noise::apply(
                        gpu,
                        &input(0).buffer,
                        prepared,
                        profile,
                    )?;
                    if let Some(&side) = node.outputs.get(1) {
                        if required[side] {
                            values[side] = Some(Value {
                                working_scale,
                                view_baked,
                                view,
                                buffer: output.source_after,
                                description: output_description(side),
                            });
                        }
                    }
                    Some(output.rgb)
                }
                Operation::TwoScaleNoise(prepared) => {
                    if inherited != prepared.extent() {
                        return Err("two-scale RGB filter extent mismatch".into());
                    }
                    let output = crate::nodes::color::two_scale_noise::apply(
                        gpu,
                        &input(0).buffer,
                        prepared,
                        profile,
                    )?;
                    if let Some(&side) = node.outputs.get(1) {
                        if required[side] {
                            values[side] = Some(Value {
                                working_scale,
                                view_baked,
                                view,
                                buffer: output.source_after,
                                description: output_description(side),
                            });
                        }
                    }
                    Some(output.rgb)
                }
                Operation::HighlightRestoration(prepared) => {
                    if inherited != prepared.extent() {
                        return Err("highlight restoration extent does not match its input".into());
                    }
                    let output = crate::nodes::sensor::highlight_restoration::apply(
                        gpu,
                        &input(0).buffer,
                        prepared.requires_evidence().then(|| {
                            crate::nodes::sensor::highlight_restoration::EvidenceInput {
                                controls: &input(1).buffer,
                                unfiltered: &input(2).buffer,
                            }
                        }),
                        prepared,
                        profile,
                    )?;
                    if let Some(&side) = node.outputs.get(1) {
                        if required[side] {
                            values[side] = Some(Value {
                                working_scale,
                                view_baked,
                                view,
                                buffer: output.mask,
                                description: output_description(side),
                            });
                        }
                    }
                    if let Some(&side) = node.outputs.get(2) {
                        if required[side] {
                            values[side] = Some(Value {
                                working_scale,
                                view_baked,
                                view,
                                buffer: output
                                    .recovery_mask
                                    .ok_or("missing highlight recovery mask")?,
                                description: output_description(side),
                            });
                        }
                    }
                    Some(output.rgb)
                }
                Operation::LumaClusters(prepared) => {
                    if inherited != prepared.extent() {
                        return Err("blue cluster extent does not match its input".into());
                    }
                    Some(rewrite_input(
                        values,
                        consumers,
                        targets,
                        execution,
                        profile,
                        node.operation.label(),
                        node.inputs[0],
                        |source, profile| {
                            crate::nodes::sensor::luma_cluster::apply(
                                gpu, source, prepared, profile,
                            )
                        },
                    )?)
                }
                Operation::MaskImage { params, .. } => {
                    if inherited != params.extent() {
                        return Err("mask inspection extent mismatch".into());
                    }
                    Some(crate::nodes::finish::mask_image::apply(
                        gpu,
                        &input(0).buffer,
                        params,
                        profile,
                    )?)
                }
                Operation::BlueGuidedReconstruct(prepared) => {
                    if inherited != prepared.extent()
                        || input(1).description.map(|d| d.extent) != Some(inherited)
                        || input(2).description.map(|d| d.extent) != Some(inherited)
                        || input(3).description.map(|d| d.extent) != Some(prepared.blue_extent())
                    {
                        return Err("blue-guided reconstruction input extents do not match its sampling grid".into());
                    }
                    let output = crate::nodes::color::blue_guided_reconstruct::apply(
                        gpu,
                        &input(0).buffer,
                        &input(1).buffer,
                        &input(2).buffer,
                        &input(3).buffer,
                        prepared,
                        profile,
                    )?;
                    if required[node.outputs[1]] {
                        values[node.outputs[1]] = Some(Value {
                            working_scale,
                            view_baked,
                            view,
                            buffer: output.residual,
                            description: output_description(node.outputs[1]),
                        });
                    }
                    required[index].then_some(output.rgb)
                }
                Operation::ResidualRgb {
                    params,
                    wait_for_reconstruction,
                } => {
                    check_residual_extents(params, inherited, input(1))?;
                    // The native lookahead can leave reconstruction scratch in flight.
                    if *wait_for_reconstruction && node.inputs.iter().any(|&id| !cached[id]) {
                        if let Some(last) = engine.gpu.last_submission() {
                            engine.gpu.wait_until(last, "reconstruction-scratch")?;
                        }
                        execution.check()?;
                    }
                    let source = last_read_or_share(values, consumers, node.inputs[0]);
                    let gain = &values[node.inputs[1]].as_ref().unwrap().buffer;
                    Some(crate::nodes::color::residual_finish::rgb(
                        gpu, source, gain, params, profile,
                    )?)
                }
                Operation::ResidualDetail(params) => {
                    check_residual_extents(params, inherited, input(1))?;
                    Some(crate::nodes::color::residual_finish::detail(
                        gpu,
                        &input(0).buffer,
                        &input(1).buffer,
                        &input(2).buffer,
                        params,
                        profile,
                    )?)
                }
                Operation::RgbDespeckle(prepared) => {
                    if inherited != prepared.extent() {
                        return Err("RGB despeckle extent does not match its input".into());
                    }
                    Some(crate::nodes::sensor::rgb_despeckle::apply(
                        gpu,
                        &input(0).buffer,
                        prepared,
                        profile,
                    )?)
                }
                Operation::ChromaClusters(prepared) => {
                    if inherited != prepared.extent() {
                        return Err("RGB cluster extent does not match its input".into());
                    }
                    Some(rewrite_input(
                        values,
                        consumers,
                        targets,
                        execution,
                        profile,
                        node.operation.label(),
                        node.inputs[0],
                        |source, profile| {
                            crate::nodes::sensor::chroma_clusters::apply(
                                gpu, source, prepared, profile,
                            )
                        },
                    )?)
                }
                Operation::ChromaRepair { prepared, stage } => {
                    if inherited != prepared.extent() {
                        return Err("chroma repair extent does not match its input".into());
                    }
                    Some(rewrite_input(
                        values,
                        consumers,
                        targets,
                        execution,
                        profile,
                        node.operation.label(),
                        node.inputs[0],
                        |source, profile| {
                            crate::nodes::sensor::chroma_repair::apply(
                                gpu, source, prepared, *stage, profile,
                            )
                        },
                    )?)
                }
                Operation::SparseRepair(prepared) => {
                    if inherited != prepared.extent()
                        || input(1).description.map(|d| d.extent) != Some(prepared.blue_extent())
                    {
                        return Err(
                            "sparse repair input extents do not match its sampling grid".into()
                        );
                    }
                    let side = node.outputs[1];
                    let output = crate::nodes::sensor::sparse_repair::apply(
                        gpu,
                        &input(0).buffer,
                        &input(1).buffer,
                        prepared,
                        required[side],
                        profile,
                    )?;
                    if let Some(blue) = output.blue {
                        values[side] = Some(Value {
                            working_scale,
                            view_baked,
                            view,
                            buffer: blue,
                            description: output_description(side),
                        });
                    }
                    required[index].then_some(output.rgb)
                }
                Operation::HlpCalibration(prepared) => {
                    if inherited != prepared.extent()
                        || input(1).description.map(|d| d.extent) != Some(prepared.blue_extent())
                    {
                        return Err(
                            "sparse calibration input extents do not match its sampling grid"
                                .into(),
                        );
                    }
                    let output = crate::nodes::sensor::hlp_calibration::apply(
                        gpu,
                        &input(0).buffer,
                        &input(1).buffer,
                        prepared,
                        profile,
                    )?;
                    for (slot, buffer) in [(1, output.blue), (2, output.scratch)] {
                        let side = node.outputs[slot];
                        if required[side] {
                            values[side] = Some(Value {
                                working_scale,
                                view_baked,
                                view,
                                buffer,
                                description: output_description(side),
                            });
                        }
                    }
                    required[index].then_some(output.rgb)
                }
                Operation::PhaseGain(prepared) => {
                    if inherited != prepared.extent() {
                        return Err("phase gain extent does not match its input".into());
                    }
                    Some(crate::nodes::sensor::phase_gain::apply(
                        gpu,
                        &input(0).buffer,
                        prepared,
                        profile,
                    )?)
                }
                Operation::PhaseExtraction(prepared) => {
                    if inherited != prepared.extent() {
                        return Err("phase extraction extent does not match source cells".into());
                    }
                    let (rgb, blue) = crate::nodes::sensor::phase_extraction::apply(
                        gpu,
                        &input(0).buffer,
                        prepared,
                        profile,
                    )?;
                    let side = node.outputs[1];
                    if required[side] {
                        values[side] = Some(Value {
                            working_scale,
                            view_baked,
                            view,
                            buffer: blue,
                            description: output_description(side),
                        });
                    }
                    required[index].then_some(rgb)
                }
                Operation::ExtractBlue(extent) => {
                    if inherited != *extent {
                        return Err("blue-channel extraction extent mismatch".into());
                    }
                    Some(crate::nodes::color::extract_blue::apply(
                        gpu,
                        &input(0).buffer,
                        *extent,
                        profile,
                    )?)
                }
                Operation::RenderedInput { data } => {
                    let Input::Rendered(image) = &context else {
                        return Err("rendered input context required".into());
                    };
                    if data
                        .image_description(image.description.extent)
                        .map(|mut d| {
                            d.view_baked = image.description.view_baked;
                            d.linear_white = image.description.linear_white;
                            d
                        })
                        != Some(image.description)
                        || image.buffer.size() < image.description.byte_len()
                    {
                        return Err(
                            "imported image representation does not match graph input".into()
                        );
                    }
                    Some(image.buffer.clone())
                }
                Operation::FixedPointCalibration(prepared) => {
                    Some(crate::nodes::sensor::fixed_point::apply_correction(
                        gpu,
                        &input(0).buffer,
                        prepared,
                        profile,
                    )?)
                }
                Operation::FixedPointColor(prepared) => {
                    let (rgb, layers) = crate::nodes::sensor::fixed_point::apply_transform(
                        gpu,
                        &input(0).buffer,
                        prepared,
                        profile,
                    )?;
                    let layer_id = node.outputs[1];
                    if required[layer_id] {
                        values[layer_id] = Some(Value {
                            working_scale,
                            view_baked,
                            view,
                            buffer: layers,
                            description: output_description(layer_id),
                        });
                    }
                    required[index].then_some(rgb)
                }
                Operation::ChromaSmooth(prepared) | Operation::CodeChromaSmooth(prepared) => Some(
                    crate::nodes::color::chroma::apply(gpu, &input(0).buffer, prepared, profile)?,
                ),
                Operation::SignedRepair(prepared) => {
                    Some(prepared.apply(gpu, &input(0).buffer, profile)?)
                }
                Operation::SignedDespeckle(prepared) => {
                    Some(prepared.apply(gpu, &input(0).buffer, profile)?)
                }
                Operation::RedDetail(prepared) => Some(crate::nodes::sensor::red_detail::apply(
                    gpu,
                    &input(0).buffer,
                    prepared,
                    profile,
                )?),
                Operation::HighlightStream(prepared) => {
                    Some(crate::nodes::color::highlight_stream::apply(
                        gpu,
                        &input(0).buffer,
                        prepared,
                        profile,
                    )?)
                }
                Operation::CodeGain(prepared) => Some(crate::nodes::color::code_gain::apply(
                    gpu,
                    &input(0).buffer,
                    prepared,
                    profile,
                )?),
                Operation::LogReconstruct(prepared) => {
                    Some(crate::nodes::color::log_reconstruction::apply(
                        gpu,
                        &input(0).buffer,
                        &input(1).buffer,
                        prepared,
                        profile,
                    )?)
                }
                Operation::RangeReconstruct(prepared) => {
                    Some(crate::nodes::color::range_reconstruction::apply(
                        gpu,
                        &input(0).buffer,
                        prepared,
                        profile,
                    )?)
                }
                Operation::RootDetail(prepared) => {
                    let result = crate::nodes::finish::root_detail::apply(
                        gpu,
                        &input(0).buffer,
                        prepared,
                        profile,
                    )?;
                    let detail_id = node.outputs[1];
                    if required[detail_id] {
                        values[detail_id] = Some(Value {
                            working_scale,
                            view_baked,
                            view,
                            buffer: result.detail,
                            description: output_description(detail_id),
                        });
                    }
                    required[index].then_some(result.rgb)
                }
                Operation::SignedLinearDetail(prepared) => {
                    Some(crate::nodes::finish::signed_response::apply_linear_detail(
                        gpu,
                        &input(0).buffer,
                        &input(1).buffer,
                        inherited,
                        prepared,
                        profile,
                    )?)
                }
                Operation::LinearCodeBase | Operation::LinearCodeRgb { .. } => {
                    Some(input(0).buffer.clone())
                }
                Operation::LinearSignedResponse(prepared) => {
                    Some(crate::nodes::finish::signed_response::apply_linear(
                        gpu,
                        &input(0).buffer,
                        inherited,
                        prepared,
                        profile,
                    )?)
                }
                Operation::CodeResponse { prepared, .. }
                | Operation::LinearCodeResponse { prepared, .. } => {
                    Some(crate::nodes::finish::code_response::apply(
                        gpu,
                        &input(0).buffer,
                        inherited,
                        prepared,
                        profile,
                    )?)
                }
                Operation::SignedPhotographic(prepared) => {
                    Some(crate::nodes::finish::signed_response::apply(
                        gpu,
                        &input(0).buffer,
                        &input(1).buffer,
                        inherited,
                        prepared,
                        profile,
                    )?)
                }
                Operation::Black(params) => {
                    let mut histogram = gpu.storage("Dark-shield histogram", 3 * 4096 * 4)?;
                    let uniform = gpu.uniform(params)?;
                    dispatch(
                        Kernel::Histogram,
                        &mut [
                            (0, Read(&input(0).buffer)),
                            (1, Write(histogram.write())),
                            (2, Read(&uniform)),
                        ],
                        [params.source[2].div_ceil(64), 1],
                    );
                    let black = if required[index] {
                        let mut black = gpu.storage("Black levels", 12)?;
                        dispatch(
                            Kernel::BlackMean,
                            &mut [
                                (1, Read(&histogram)),
                                (2, Read(&uniform)),
                                (3, Write(black.write())),
                            ],
                            [3, 1],
                        );
                        Some(black)
                    } else {
                        None
                    };
                    let side = node.outputs[1];
                    if required[side] {
                        values[side] = Some(Value {
                            working_scale,
                            view_baked,
                            view,
                            buffer: histogram,
                            description: output_description(side),
                        });
                    }
                    black
                }
                Operation::Calibrate(calibration) => {
                    let metadata = context.metadata();
                    if inherited != metadata.record.extent.stored {
                        return Err("calibration requires original sensor coordinates".into());
                    }
                    let mut output = gpu.storage(IMAGE_LABEL, bytes)?;
                    let grid = gpu.upload("Spatial gain grids", &calibration.grid_values)?;
                    let uniform = gpu.uniform(&calibration.params)?;
                    dispatch(
                        Kernel::Calibration,
                        &mut [
                            (0, Read(&input(0).buffer)),
                            (1, Read(&input(1).buffer)),
                            (2, Read(&grid)),
                            (3, Read(&uniform)),
                            (4, Write(output.write())),
                        ],
                        groups,
                    );
                    Some(output)
                }
                Operation::Monochrome {
                    stage, prepared, ..
                } => {
                    let inputs: Vec<_> = (0..node.inputs.len()).map(|i| &input(i).buffer).collect();
                    Some(crate::nodes::monochrome::apply(
                        gpu, *stage, &inputs, prepared, profile,
                    )?)
                }
                Operation::NoiseContext(params) => {
                    let context =
                        reconstruction::global_context(gpu, &input(0).buffer, *params, profile)?;
                    let edge_id = node.outputs[1];
                    if required[edge_id] {
                        values[edge_id] = Some(Value {
                            working_scale,
                            view_baked,
                            view,
                            buffer: context.edges,
                            description: output_description(edge_id),
                        });
                    }
                    Some(context.layers)
                }
                Operation::NoiseBase(params) => {
                    let projected = node.outputs[1];
                    let edge_id = node.outputs[2];
                    let base = if params.uses_global_context() {
                        reconstruction::base_from_context(
                            gpu,
                            &input(0).buffer,
                            &input(1).buffer,
                            *params,
                            required[edge_id],
                            required[index] || required[projected],
                            required[node.outputs[3]],
                            profile,
                        )?
                    } else {
                        reconstruction::base(
                            gpu,
                            &input(0).buffer,
                            *params,
                            required[edge_id],
                            required[index] || required[projected],
                            required[node.outputs[3]],
                            profile,
                        )?
                    };
                    if required[projected] {
                        values[projected] = Some(Value {
                            working_scale,
                            view_baked,
                            view,
                            buffer: reconstruction::project(
                                gpu,
                                base.tiles.as_ref().unwrap(),
                                *params,
                                3,
                                profile,
                            )?,
                            description: output_description(projected),
                        });
                    }
                    if required[edge_id] {
                        values[edge_id] = Some(Value {
                            working_scale,
                            view_baked,
                            view,
                            buffer: reconstruction::project(
                                gpu,
                                base.edges.as_ref().unwrap(),
                                *params,
                                1,
                                profile,
                            )?,
                            description: output_description(edge_id),
                        });
                    }
                    if required[node.outputs[3]] {
                        values[node.outputs[3]] = Some(Value {
                            working_scale,
                            view_baked,
                            view,
                            buffer: base.seed.unwrap(),
                            description: output_description(node.outputs[3]),
                        });
                    }
                    if required[index] {
                        base.tiles
                    } else {
                        None
                    }
                }
                Operation::DirectionalBanding { stage, prepared } => {
                    let params = prepared.params();
                    let estimates = node.inputs.get(1).map(|_| &input(1).buffer);
                    let tiles = crate::nodes::color::directional_banding::apply_stage(
                        gpu,
                        &input(0).buffer,
                        estimates,
                        prepared,
                        *stage,
                        profile,
                    )?;
                    if let Some(&projected) = node.outputs.get(1).filter(|id| required[**id]) {
                        values[projected] = Some(Value {
                            working_scale,
                            view_baked,
                            view,
                            buffer: reconstruction::project(gpu, &tiles, params, 3, profile)?,
                            description: output_description(projected),
                        });
                    }
                    required[index].then_some(tiles)
                }
                Operation::Column { params, enabled } => {
                    let tiles = if *enabled {
                        reconstruction::column(gpu, &input(0).buffer, *params, profile)?
                    } else {
                        reconstruction::raw_tiles(gpu, &input(0).buffer, *params, profile)?
                    };
                    let projected = node.outputs[1];
                    if required[projected] {
                        values[projected] = Some(Value {
                            working_scale,
                            view_baked,
                            view,
                            buffer: reconstruction::project(gpu, &tiles, *params, 3, profile)?,
                            description: output_description(projected),
                        });
                    }
                    required[index].then_some(tiles)
                }
                Operation::Ratio(params) => {
                    let ratio = reconstruction::ratio(
                        gpu,
                        &input(0).buffer,
                        &input(1).buffer,
                        *params,
                        profile,
                    )?;
                    let projected = node.outputs[1];
                    if required[projected] {
                        values[projected] = Some(Value {
                            working_scale,
                            view_baked,
                            view,
                            buffer: reconstruction::project(gpu, &ratio, *params, 1, profile)?,
                            description: output_description(projected),
                        });
                    }
                    required[index].then_some(ratio)
                }
                Operation::Pattern { params, prepared } => {
                    let projected = node.outputs[1];
                    let mask = node.outputs[2];
                    let result = pattern::apply(
                        gpu,
                        &input(0).buffer,
                        &input(1).buffer,
                        prepared,
                        required[index] || required[projected],
                        required[mask],
                        profile,
                    )?;
                    if required[projected] {
                        values[projected] = Some(Value {
                            working_scale,
                            view_baked,
                            view,
                            buffer: reconstruction::project(
                                gpu,
                                result.ratio.as_ref().unwrap(),
                                *params,
                                1,
                                profile,
                            )?,
                            description: output_description(projected),
                        });
                    }
                    if required[mask] {
                        values[mask] = Some(Value {
                            working_scale,
                            view_baked,
                            view,
                            buffer: reconstruction::project(
                                gpu,
                                result.mask.as_ref().unwrap(),
                                *params,
                                1,
                                profile,
                            )?,
                            description: output_description(mask),
                        });
                    }
                    if required[index] {
                        result.ratio
                    } else {
                        None
                    }
                }
                Operation::StitchLayers { params } => Some(reconstruction::project(
                    gpu,
                    &input(0).buffer,
                    *params,
                    3,
                    profile,
                )?),
                Operation::Texture { params, prepared } => {
                    use crate::nodes::color::texture;
                    let result = texture::apply(
                        gpu,
                        texture::Inputs {
                            raw: &input(0).buffer,
                            base: (node.inputs.len() > 1).then(|| &input(1).buffer),
                            ratio: (node.inputs.len() > 2).then(|| &input(2).buffer),
                        },
                        *params,
                        *prepared,
                        texture::Requested {
                            layers: required[index],
                            change: required[node.outputs[1]],
                        },
                        profile,
                    )?;
                    if let Some(buffer) = result.change {
                        values[node.outputs[1]] = Some(Value {
                            working_scale,
                            view_baked,
                            view,
                            buffer,
                            description: output_description(node.outputs[1]),
                        });
                    }
                    result.layers
                }
                Operation::Banding(description) => {
                    let prepared = profile
                        .measure("materialize row correction", || description.materialize())?;
                    let result =
                        banding::apply(gpu, &input(0).buffer, &prepared, required[index], profile)?;
                    let rows = node.outputs[1];
                    if required[rows] {
                        values[rows] = Some(Value {
                            working_scale,
                            view_baked,
                            view,
                            buffer: result.rows,
                            description: output_description(rows),
                        });
                    }
                    result.image
                }
                Operation::Highlights(prepared) => {
                    let materialized;
                    let prepared = if prepared.flags.is_none() {
                        materialized =
                            engine.materialize_highlights(context.metadata(), prepared)?;
                        &materialized
                    } else {
                        prepared
                    };
                    highlight::apply(gpu, Some(&input(0).buffer), prepared, false, profile)?.pixels
                }
                Operation::ColorField(prepared) => {
                    let clipping = prepared
                        .grid
                        .map(|grid| engine.clipping_flags(context.metadata(), Some(grid)))
                        .transpose()?;
                    Some(color_field::apply(
                        gpu,
                        color_field::Inputs {
                            input: &input(0).buffer,
                            original: &input(1).buffer,
                            black: &input(2).buffer,
                            unrepaired: &input(3).buffer,
                            repaired: &input(4).buffer,
                            clipping: clipping.as_ref(),
                        },
                        prepared,
                        profile,
                        execution,
                    )?)
                }
                Operation::HighlightDensity(prepared) => {
                    let materialized;
                    let prepared = if prepared.flags.is_none() {
                        materialized =
                            engine.materialize_highlights(context.metadata(), prepared)?;
                        &materialized
                    } else {
                        prepared
                    };
                    highlight::apply(gpu, None, prepared, true, profile)?.density
                }
                Operation::Despeckle(prepared) => Some(despeckle::apply(
                    gpu,
                    &input(0).buffer,
                    prepared.needs_sensor_codes().then(|| &input(1).buffer),
                    prepared,
                    profile,
                )?),
                Operation::Repair(prepared) => {
                    let original = input(1).buffer.clone();
                    Some(rewrite_input(
                        values,
                        consumers,
                        targets,
                        execution,
                        profile,
                        node.operation.label(),
                        node.inputs[0],
                        |source, profile| {
                            camera_repair::apply(gpu, &original, source, prepared, profile)
                        },
                    )?)
                }
                Operation::Color {
                    params, rectangle, ..
                } => {
                    let [left, top, right, bottom] =
                        rectangle.unwrap_or([0, 0, inherited[0], inherited[1]]);
                    if left >= right
                        || top >= bottom
                        || right > inherited[0]
                        || bottom > inherited[1]
                    {
                        return Err("color conversion rectangle lies outside its input".into());
                    }
                    let extent = [right - left, bottom - top];
                    let mut output = gpu.output_storage(
                        IMAGE_LABEL,
                        u64::from(extent[0]) * u64::from(extent[1]) * 12,
                    )?;
                    let uniform =
                        gpu.uniform(&crate::nodes::sensor::calibration::ColorUniform {
                            source: [extent[0], extent[1], inherited[0], 0],
                            origin: [left, top, 0, 0],
                            matrix: params.matrix,
                        })?;
                    dispatch(
                        Kernel::Color,
                        &mut [
                            (0, Read(&input(0).buffer)),
                            (1, Read(&uniform)),
                            (2, Write(output.write())),
                        ],
                        [extent[0].div_ceil(8), extent[1].div_ceil(8)],
                    );
                    Some(output)
                }
                Operation::Saturation { params, .. } => {
                    let mut output = gpu.output(0)?;
                    let mut params = *params;
                    params.source[..2].copy_from_slice(&inherited);
                    let uniform = gpu.uniform(&params)?;
                    dispatch(
                        Kernel::ReferenceSaturation,
                        &mut [
                            (0, Read(&input(0).buffer)),
                            (1, Read(&uniform)),
                            (2, Write(output.write())),
                        ],
                        groups,
                    );
                    Some(output)
                }
                Operation::ColorDq { table, .. } => {
                    let mut output = gpu.output(0)?;
                    let lookup = gpu.upload("ColorDQ lookup", &table.values)?;
                    let uniform = gpu.uniform(&[inherited[0], inherited[1], table.period, 0])?;
                    dispatch(
                        Kernel::ColorDq,
                        &mut [
                            (0, Read(&input(0).buffer)),
                            (1, Read(&lookup)),
                            (2, Read(&uniform)),
                            (3, Write(output.write())),
                        ],
                        groups,
                    );
                    Some(output)
                }
                Operation::ShadowNeutralGuide { params, .. } => {
                    Some(crate::nodes::finish::shadow_neutralize::prepare_guide(
                        gpu,
                        &input(0).buffer,
                        *params,
                        inherited,
                        profile,
                    )?)
                }
                Operation::ShadowNeutralize { params, .. } => {
                    Some(crate::nodes::finish::shadow_neutralize::apply(
                        gpu,
                        &input(0).buffer,
                        &input(1).buffer,
                        *params,
                        inherited,
                        profile,
                    )?)
                }
                Operation::LinearColorEditor { params, .. } => {
                    Some(crate::nodes::finish::color_editor::apply(
                        gpu,
                        &input(0).buffer,
                        &input(1).buffer,
                        *params,
                        inherited,
                        profile,
                    )?)
                }
                Operation::PerceptualGrade { params, .. } => {
                    Some(crate::nodes::finish::perceptual_grade::apply(
                        gpu,
                        &input(0).buffer,
                        *params,
                        inherited,
                        profile,
                    )?)
                }
                Operation::AdvancedColor { params, .. } => {
                    Some(crate::nodes::finish::advanced_color::apply(
                        gpu,
                        &input(0).buffer,
                        &input(1).buffer,
                        **params,
                        inherited,
                        profile,
                    )?)
                }
                Operation::DehazeEstimate { params, .. } => {
                    Some(crate::nodes::finish::dehaze::estimate(
                        gpu,
                        &input(0).buffer,
                        *params,
                        profile,
                    )?)
                }
                Operation::Dehaze { params, .. } => Some(crate::nodes::finish::dehaze::apply(
                    gpu,
                    &input(0).buffer,
                    &input(1).buffer,
                    *params,
                    inherited,
                    profile,
                )?),
                Operation::MonoTexture { controls, scale } => {
                    Some(crate::nodes::monochrome::texture::apply(
                        gpu,
                        &input(0).buffer,
                        *controls,
                        *scale,
                        inherited,
                        profile,
                    )?)
                }
                Operation::LinearBasis { rows, .. } => {
                    Some(crate::nodes::finish::linear_basis::apply(
                        gpu,
                        &input(0).buffer,
                        *rows,
                        inherited,
                        input(0).description.unwrap().linear_white,
                        profile,
                    )?)
                }
                Operation::LinearWhiteBalance { rows, .. } => {
                    Some(crate::nodes::finish::linear_basis::apply(
                        gpu,
                        &input(0).buffer,
                        *rows,
                        inherited,
                        1,
                        profile,
                    )?)
                }
                Operation::TransferLinearGain { .. } => {
                    Some(crate::nodes::finish::linear_gain::apply(
                        gpu,
                        &input(0).buffer,
                        &input(1).buffer,
                        &input(2).buffer,
                        inherited,
                        profile,
                    )?)
                }
                Operation::ImageAlias { .. } => Some(input(0).buffer.clone()),
                Operation::PhotographicTone { params, .. } => {
                    Some(crate::nodes::finish::photographic::tone::apply(
                        gpu,
                        &input(0).buffer,
                        *params,
                        inherited,
                        profile,
                    )?)
                }
                Operation::LinearUniversalSharpen { params, .. } => {
                    Some(crate::nodes::finish::photographic::sharpen::apply(
                        gpu,
                        &input(0).buffer,
                        *params,
                        inherited,
                        profile,
                    )?)
                }
                Operation::LinearBrightness { params, .. } => {
                    Some(crate::nodes::finish::photographic::tone::brightness(
                        gpu,
                        &input(0).buffer,
                        *params,
                        inherited,
                        profile,
                    )?)
                }
                Operation::LinearLocalContrast { params, .. } => {
                    Some(crate::nodes::finish::photographic::local_contrast::apply(
                        gpu,
                        &input(0).buffer,
                        *params,
                        inherited,
                        profile,
                    )?)
                }
                Operation::ToneMask { guide, .. } | Operation::AdaptiveToneGuide { guide, .. } => {
                    Some(crate::nodes::finish::tone_equalizer::build_guide(
                        gpu,
                        &input(0).buffer,
                        *guide,
                        profile,
                    )?)
                }
                Operation::ExpandBrightnessGuide { guide, .. } => {
                    Some(crate::nodes::finish::tone_equalizer::expand_mask(
                        gpu,
                        &input(0).buffer,
                        *guide,
                        profile,
                    )?)
                }
                Operation::AdaptiveToneFit {
                    analysis, curve, ..
                } => {
                    use crate::nodes::finish::adaptive_tone::{fit_scene, Samples};
                    Some(fit_scene(
                        gpu,
                        Samples {
                            rgb: &input(0).buffer,
                            mask: &input(1).buffer,
                        },
                        curve,
                        *analysis,
                        profile,
                    )?)
                }
                Operation::AdaptiveTone {
                    window,
                    params,
                    curve,
                    ..
                } => {
                    use crate::nodes::finish::adaptive_tone::{apply_response, Samples};
                    let result = apply_response(
                        gpu,
                        Samples {
                            rgb: &input(0).buffer,
                            mask: &input(1).buffer,
                        },
                        &input(2).buffer,
                        curve,
                        *params,
                        profile,
                    )?;
                    Some(if let Some(prepared) = window.crop(inherited)? {
                        crate::nodes::finish::image_region::apply(gpu, &result, &prepared)?
                    } else {
                        result
                    })
                }
                Operation::TonalRanges {
                    sampling,
                    window,
                    white,
                    controls,
                    pivot,
                    space,
                } => {
                    let result = crate::nodes::finish::tone_equalizer::apply_with_white(
                        gpu,
                        &input(0).buffer,
                        &input(1).buffer,
                        inherited,
                        crate::nodes::finish::tone_equalizer::Response {
                            sampling: *sampling,
                            controls: *controls,
                            pivot: *pivot,
                            space: *space,
                        },
                        *white,
                        profile,
                    )?;
                    Some(if let Some(prepared) = window.crop(inherited)? {
                        crate::nodes::finish::image_region::apply(gpu, &result, &prepared)?
                    } else {
                        result
                    })
                }
                Operation::Tone {
                    curve, exposure, ..
                } => {
                    let mut output = gpu.output(0)?;
                    let curve = gpu.upload_shared("Color-mode tone curve", curve)?;
                    let uniform = gpu.uniform(&ScalarParams {
                        source: dimensions,
                        value: [*exposure, 0., 0., 0.],
                    })?;
                    dispatch(
                        Kernel::Tone,
                        &mut [
                            (0, Read(&input(0).buffer)),
                            (1, Read(&curve)),
                            (2, Read(&uniform)),
                            (3, Write(output.write())),
                        ],
                        groups,
                    );
                    Some(output)
                }
                Operation::SharpSignal { scale, .. } => {
                    if !scale.is_finite() || *scale <= 0. || *scale > 1. {
                        return Err("invalid high-pass working scale".into());
                    }
                    let mut output = gpu.output_storage(
                        "Native signed mono high-pass",
                        u64::from(inherited[0]) * u64::from(inherited[1]) * 4,
                    )?;
                    let margin = crate::nodes::finish::sharpen::signal_margin(*scale);
                    let uniform = gpu.uniform(&ScalarParams {
                        source: dimensions,
                        value: [*scale, margin as f32, 0., 0.],
                    })?;
                    dispatch(
                        Kernel::SharpSignal,
                        &mut [
                            (0, Read(&input(0).buffer)),
                            (2, Read(&uniform)),
                            (3, Write(output.write())),
                        ],
                        groups,
                    );
                    Some(output)
                }
                Operation::Sharpen { amount, .. } | Operation::MonoSharpen { amount, .. } => {
                    if input(0).description.unwrap().extent != input(1).description.unwrap().extent
                    {
                        return Err("sharpen inputs have different image extents".into());
                    }
                    // A camera base of zero means Off too. Running the
                    // native kernel at zero would still clamp signed RGB.
                    if *amount == 0. {
                        Some(input(0).buffer.clone())
                    } else {
                        let mut output = gpu.output(0)?;
                        let uniform = gpu.uniform(&ScalarParams {
                            source: dimensions,
                            value: [*amount, 0., 0., 0.],
                        })?;
                        dispatch(
                            if matches!(node.operation, Operation::MonoSharpen { .. }) {
                                Kernel::MonoSharpen
                            } else {
                                Kernel::Sharpen
                            },
                            &mut [
                                (0, Read(&input(0).buffer)),
                                (1, Read(&input(1).buffer)),
                                (2, Read(&uniform)),
                                (3, Write(output.write())),
                            ],
                            groups,
                        );
                        Some(output)
                    }
                }
                Operation::Encode {
                    params,
                    space,
                    destination,
                } => {
                    let (resized, encoded_params) = crate::nodes::finish::resize::apply(
                        gpu,
                        &input(0).buffer,
                        params,
                        profile,
                    )?;
                    let transform = gpu.uniform(&destination.transform(*space))?;
                    let mut output = gpu.storage(
                        "Encoded packed RGB16",
                        desc.expect("encoded description").byte_len(),
                    )?;
                    let uniform = gpu.uniform(&encoded_params)?;
                    dispatch(
                        Kernel::Encode,
                        &mut [
                            (0, Read(&resized)),
                            (1, Read(&uniform)),
                            (2, Write(output.write())),
                            (3, Read(&transform)),
                        ],
                        [extent[0].div_ceil(8), extent[1].div_ceil(8)],
                    );
                    Some(output)
                }
            };
            let mut diagnostic =
                diagnostic.map(|(mut observation, started, before, shared_start)| {
                    observation.host_milliseconds = Some(started.elapsed().as_secs_f64() * 1000.);
                    observation.activity = Some(engine.gpu.activity().since(before));
                    observation.nested_gpu_end = profile.gpu.len();
                    let shared_end = profile.mode.gpu().then(|| trace.len());
                    (observation, started, shared_start.zip(shared_end))
                });
            profile.record(node.operation.label(), start);
            let publication = profile.mode.enabled().then(Instant::now);
            if !cached[index] {
                values[index] = output.map(|buffer| Value {
                    working_scale,
                    view_baked,
                    view,
                    buffer,
                    description: desc,
                });
            }
            for (slot, &id) in node.outputs.iter().enumerate() {
                if let (Some(view), Some(value)) = (graph.outputs[id].view, values[id].as_mut()) {
                    value.view = Some(view);
                }
                if let Some(value) = values[id].as_ref() {
                    if !cached[id] {
                        node_gpu.returned(slot, &value.buffer);
                    }
                    execution.store(&graph.outputs[id].cache_name(), value);
                }
            }
            let learned = node_gpu.learn();
            if let (Some(bytes), Some(log)) = (learned, log.as_mut()) {
                log.runs.push(LoggedRun {
                    node: node_index,
                    kind: node.operation.kind(),
                    bytes,
                });
            }
            if let Some((observation, _, _)) = &mut diagnostic {
                observation.publication_ms =
                    publication.map(|start| start.elapsed().as_secs_f64() * 1000.);
                let diagnostic_started = Instant::now();
                for (output, &id) in observation.outputs.iter_mut().zip(&node.outputs) {
                    output.published = !cached[id] && values[id].is_some();
                    output.resource = values[id].as_ref().map(resource_observation);
                }
                observation.memory_after_publication = boundary_memory(values, execution);
                observation.diagnostic_overhead_ms +=
                    diagnostic_started.elapsed().as_secs_f64() * 1000.;
            }
            trace_graph_outputs(
                graph_id,
                graph,
                &node.outputs,
                values,
                cached,
                reachable.as_deref(),
                execution,
            );
            if crate::diagnostics::enabled() {
                engine.gpu.trace_memory();
            }
            *stage_completed += 1;
            *pending_stages += 1;
            let retirement = profile.mode.enabled().then(Instant::now);
            for &id in &reads[node_index] {
                consumers[id] -= 1;
                if consumers[id] == 0 {
                    values[id] = None;
                }
            }
            if let Some((mut observation, started, shared_range)) = diagnostic {
                observation.retirement_ms =
                    retirement.map(|start| start.elapsed().as_secs_f64() * 1000.);
                let diagnostic_started = Instant::now();
                observation.memory_after_retirement = boundary_memory(values, execution);
                observation.diagnostic_overhead_ms +=
                    diagnostic_started.elapsed().as_secs_f64() * 1000.;
                observation.total_ms = Some(started.elapsed().as_secs_f64() * 1000.);
                if let (Some(ranges), Some((start, end))) = (shared_ranges.as_mut(), shared_range) {
                    ranges.push((profile.nodes.len(), start, end));
                }
                *pending_observation = Some(profile.nodes.len());
                profile.nodes.push(observation);
            }
            if *stage_completed == *stage_total {
                continue;
            }
            return Ok(true);
        }
        Ok(false)
    }

    /// Called after the tick's GPU wait. Publishes progress for the step.
    pub(super) fn complete_tick(
        &mut self,
        waited: web_time::Duration,
        profile: &mut Profile,
        progress: Option<&dyn Fn(super::RenderProgress)>,
    ) {
        if let Some(index) = self.pending_observation.take() {
            let waited_ms = waited.as_secs_f64() * 1000.;
            let observation = &mut profile.nodes[index];
            observation.completion_wait_ms = Some(waited_ms);
            observation.total_ms = observation.total_ms.map(|total| total + waited_ms);
            profile.record_duration(TICK_WAIT_STAGE, waited);
        }
        if self.pending_stages > 0 {
            if let Some(progress) = progress {
                progress(super::RenderProgress::Stage {
                    completed: self.stage_completed,
                    total: self.stage_total,
                });
            }
            self.pending_stages = 0;
        }
    }

    pub(super) fn finish(self, engine: &Engine, profile: &mut Profile) -> Result<Vec<Value>> {
        let Self {
            graph_id,
            trace,
            mut values,
            shared_ranges,
            targets,
            memory,
            log,
            ..
        } = self;
        let gpu = &engine.gpu;
        let shared_gpu_base = profile.mode.gpu().then_some(profile.gpu.len());
        gpu.finish_trace(&trace, profile)?;
        if let Some((window, names)) = memory {
            let report = window.report();
            if let (Some(path), Some(entry)) = (gpu_memory_log(), &log) {
                // The log is measurement only, so a failed write must not fail the render.
                if let Err(error) = log_gpu_memory(path, graph_id, &names, &report, entry) {
                    eprintln!("Could not append to {GPU_MEMORY_LOG}: {error}");
                }
            }
            if let Some(graph_id) = graph_id.filter(|_| profile.mode.enabled()) {
                profile
                    .gpu_memory
                    .push(crate::profile::GraphMemory { graph_id, report });
            }
        }
        if let (Some(base), Some(ranges)) = (shared_gpu_base, shared_ranges) {
            for (index, start, end) in ranges {
                profile.nodes[index].shared_gpu_start = Some(base + start);
                profile.nodes[index].shared_gpu_end = Some(base + end);
            }
        }
        crate::diagnostics::event(
            crate::diagnostics::Category::Graph,
            "graph.complete",
            |fields| {
                if let Some(graph_id) = graph_id {
                    fields.u64("graph_id", graph_id);
                }
            },
        );
        Ok(targets.iter().filter_map(|id| values[*id].take()).collect())
    }
}

#[cfg(test)]
mod support_failure_tests {
    use super::*;

    #[test]
    fn scheduling_results_stay_typed_and_terminal_errors_keep_camera_context() {
        let metadata = Metadata::synthetic(
            crate::source::ProcessingFamily::Merrill,
            [3, 2],
            [("CAMMODEL".into(), "test camera".into())].into(),
        );
        for (kind, error) in [
            Box::new(SourceRequired) as Box<dyn std::error::Error + Send + Sync>,
            Box::new(crate::interactive::Superseded),
            Box::new(crate::priority::Interrupted),
        ]
        .into_iter()
        .enumerate()
        {
            let returned =
                report_failure(error, "execute-graph", &metadata, serde_json::Value::Null);
            assert!(match kind {
                0 => returned.is::<SourceRequired>(),
                1 => returned.is::<crate::interactive::Superseded>(),
                _ => returned.is::<crate::priority::Interrupted>(),
            });
            assert!(!returned.is::<crate::support::ReportedError>());
        }
        let error = report_failure(
            std::io::Error::from_raw_os_error(5).into(),
            "execute-graph",
            &metadata,
            serde_json::json!({"target_ids":[2]}),
        );
        let report = &error
            .downcast_ref::<crate::support::ReportedError>()
            .unwrap()
            .report;
        assert_eq!(
            report.operation.settings.as_ref().unwrap()["camera"],
            "test camera"
        );
        assert!(report.causes.iter().any(|cause| cause.os_code == Some(5)));
    }
}

#[cfg(test)]
mod observation_tests {
    use super::*;
    use crate::{
        graph::DataType,
        image::{Description, Space, View},
        interactive::Cache,
        nodes::finish::root_detail,
        profile::Mode,
        render::Settings,
    };
    use std::sync::Arc;

    fn resumable_fixture(engine: &Engine) -> (RenderedImage, Graph, usize) {
        fixture_at(engine, [2, 2])
    }

    fn fixture_at(engine: &Engine, extent: [u32; 2]) -> (RenderedImage, Graph, usize) {
        let image = rendered(
            engine,
            extent,
            Space::NormalizedCodeRgb,
            &[100_f32, -200., 13000.],
        );
        let mut graph = Graph::default();
        let input = graph
            .add(
                Operation::RenderedInput {
                    data: DataType::NormalizedCodeRgb,
                },
                &[],
            )
            .unwrap();
        let target = graph
            .add(
                Operation::CodeGain(
                    crate::nodes::color::code_gain::Prepared::new(extent, 2.).unwrap(),
                ),
                &[input],
            )
            .unwrap();
        graph
            .add(
                Operation::ImageAlias {
                    dehaze_basis: None,
                    data: DataType::LinearCodeRgb,
                    output: "unused.trailing",
                },
                &[target],
            )
            .unwrap();
        (image, graph, target)
    }

    /// A root input of `space` that repeats `pixel` over `extent`.
    fn rendered(engine: &Engine, extent: [u32; 2], space: Space, pixel: &[f32]) -> RenderedImage {
        RenderedImage {
            buffer: engine
                .gpu
                .test_context()
                .upload(
                    "rendered test input",
                    &pixel.repeat((extent[0] * extent[1]) as usize),
                )
                .unwrap(),
            description: Description::new(extent, space),
            view: View {
                sampling: None,
                crop: [0, 0, extent[0], extent[1]],
                rotation: 0,
                extent,
            },
            metadata: Arc::new(Metadata::synthetic(
                crate::source::ProcessingFamily::Merrill,
                extent,
                Default::default(),
            )),
            settings: Settings::new("Sunlight", "Standard"),
            owner: engine.owner.clone(),
            regional: None,
            dehaze_basis: None,
        }
    }

    #[test]
    #[ignore = "gpu"]
    fn a_node_is_planned_from_its_seed_until_it_runs_and_then_from_what_it_took() {
        use super::super::allocation::Basis;
        // A fresh device, so nothing has been learned.
        let engine = Engine::new().unwrap();
        let plan = |(image, graph, gain): &(RenderedImage, Graph, usize)| {
            let traversal = engine
                .start_graph(
                    Input::Rendered(image),
                    graph,
                    &[*gain],
                    &mut Profile::default(),
                    &mut Execution::default(),
                    None,
                )
                .unwrap();
            traversal
                .allocation_plan(&engine.gpu, graph, Input::Rendered(image))
                .unwrap()[*gain]
        };
        // Wide enough that the scratch is not mostly rounding.
        let small = fixture_at(&engine, [64, 32]);
        let large = fixture_at(&engine, [128, 64]);
        let seed = plan(&small);
        assert_eq!(seed.basis, Basis::Generic);
        let output_bytes = small.0.description.byte_len();
        assert_eq!(
            seed.allocation,
            super::super::allocation::generic(output_bytes).unwrap()
        );

        let window = engine.gpu_memory_window();
        let values = engine
            .run_graph(
                Input::Rendered(&small.0),
                &small.1,
                &[small.2],
                &mut Profile::default(),
                &mut Execution::default(),
            )
            .unwrap();
        // The run's peak: its output and the scratch beside it.
        let measured = window.report().node("CodeGain").unwrap().peak_bytes;
        drop(values);
        let learned = plan(&small);
        assert_eq!(learned.basis, Basis::Learned);
        assert_eq!(learned.allocation.output_bytes, output_bytes);
        let scratch = measured - output_bytes;
        assert_eq!(learned.allocation.temporary_bytes, scratch);
        // Four times the pixels: four times the output and the scratch.
        let scaled = plan(&large);
        assert_eq!(scaled.basis, Basis::Learned);
        assert_eq!(
            scaled.allocation,
            super::super::allocation::GpuAllocation::new(4 * output_bytes, 4 * scratch).unwrap()
        );
    }

    #[test]
    fn only_exact_output_lengths_reach_the_gpu() {
        for (data, declared, planned) in [
            (DataType::HighlightMask, Some(24), 24),
            (DataType::AdaptiveToneFit, Some(60), 60),
            (DataType::Histogram, None, 5 * 3 * 16),
        ] {
            let mut graph = Graph::default();
            let id = graph.add(Operation::RenderedInput { data }, &[]).unwrap();
            let output = planned_output(&graph.outputs[id], [5, 3]).unwrap();
            assert_eq!(output.declaration.bytes, declared);
            assert_eq!(output.bytes, planned);
        }
    }

    #[test]
    #[ignore = "gpu originals"]
    fn adaptive_fit_keeps_its_size_across_scales_and_releases_it_only_once() {
        use crate::render::{allocation::Basis, recipes, BaseResponse, PhotographicMethod, Scale};

        let engine = Engine::new().unwrap();
        let source = Source::open(crate::test_originals().join("blue-parking-sign.x3f")).unwrap();
        let input = recipes::RecipeInput::Original(&source);
        let family = crate::render::family_of(&source.metadata).unwrap();
        let mut settings = Settings::new(
            family.default_white_balance(&source.metadata).unwrap(),
            family.default_color_mode(&source.metadata),
        );
        settings.photographic.tone_method = PhotographicMethod::Universal;
        settings.photographic.base_response = BaseResponse::Natural;
        let build = |divisor| {
            let mut settings = settings.clone();
            settings.parameters.working_scale = Scale::new(divisor).unwrap();
            let built = recipes::build_camera(
                &engine,
                input,
                &settings,
                &["final"],
                &mut Profile::default(),
                &mut Execution::default(),
            )
            .unwrap();
            let fit = built
                .graph
                .outputs
                .iter()
                .position(|o| o.data == DataType::AdaptiveToneFit)
                .unwrap();
            (built.graph, fit)
        };
        let (large, fit) = build(4);
        let values = engine
            .run_graph(
                input.context(),
                &large,
                &[fit],
                &mut Profile::default(),
                &mut Execution::default(),
            )
            .unwrap();
        let bytes = values[0].buffer.size();
        assert_eq!(bytes, 60);

        let (mut small, fit) = build(16);
        let consumer = small
            .nodes
            .iter()
            .position(|node| node.inputs.contains(&fit))
            .unwrap();
        let traversal = engine
            .start_graph(
                input.context(),
                &small,
                &small.nodes[consumer].outputs,
                &mut Profile::default(),
                &mut Execution::default(),
                None,
            )
            .unwrap();
        let plan = |graph: &Graph| {
            traversal
                .allocation_plan(&engine.gpu, graph, input.context())
                .unwrap()
        };
        let retained = plan(&small);
        let cost = retained[small.outputs[fit].producer];
        assert_eq!(cost.basis, Basis::Learned);
        assert_eq!(cost.allocation.output_bytes, values[0].buffer.capacity());
        small.session_outputs.retain(|id| *id != fit);
        let released = plan(&small);
        assert_eq!(
            released[consumer].released_bytes,
            retained[consumer].released_bytes + bytes
        );
    }

    fn highlight_graph(extent: [u32; 2], mode: Option<bool>) -> (Graph, usize) {
        use crate::nodes::sensor::highlight_restoration::Prepared;
        // Directional only, channel limits without extension, and extension.
        let prepared = Prepared::new(
            extent,
            [1, 1, extent[0] - 1, extent[1] - 1],
            1.,
            [1.; 3],
            [1., 0., 0., 0., 1., 0., 0., 0., 1.],
        )
        .unwrap();
        let prepared = match mode {
            Some(extend) => prepared
                .with_channel_limits([14000.; 3], 13000., extend)
                .unwrap(),
            None => prepared,
        };
        let mut graph = Graph::default();
        let input = graph
            .add(
                Operation::RenderedInput {
                    data: DataType::CorrectedSensorRgb,
                },
                &[],
            )
            .unwrap();
        let restored = graph
            .add(
                Operation::HighlightRestoration(Arc::new(prepared)),
                &[input],
            )
            .unwrap();
        (graph, restored)
    }

    #[test]
    #[ignore = "gpu"]
    fn pooling_cannot_treat_mask_padding_as_an_extra_column() {
        use crate::nodes::sensor::pool::{Prepared, Signal};
        let engine = Engine::test_executor();
        let image = rendered(
            &engine,
            [10, 6],
            Space::CorrectedSensorRgb,
            &[1000., 15000., 3000.],
        );
        let (mut graph, restored) = highlight_graph([10, 6], None);
        let mask = graph
            .named_output(restored, "highlight-restoration.mask")
            .unwrap();
        // Both widths occupy twelve bytes per row.
        let pool = Prepared::new([11, 6], 2, Signal::Mask).unwrap();
        let half = graph.add(Operation::PoolSignal(pool), &[mask]).unwrap();
        let result = engine.run_graph(
            Input::Rendered(&image),
            &graph,
            &[half],
            &mut Profile::default(),
            &mut Execution::default(),
        );
        let error = result.err().expect("accepted mask padding as samples");
        assert!(
            error.to_string().contains("pool input extent mismatch"),
            "{error}"
        );
    }

    #[test]
    #[ignore = "gpu"]
    fn inspection_inherits_the_pooled_mask_grid_even_on_a_cache_hit() {
        use crate::nodes::{
            finish::mask_image,
            sensor::pool::{Prepared, Signal},
        };

        let extent = [10, 6];
        let engine = Engine::test_executor();
        let image = rendered(
            &engine,
            extent,
            Space::CorrectedSensorRgb,
            &[1000., 15000., 3000.],
        );
        let context = Input::Rendered(&image);
        let (mut graph, restored) = highlight_graph(extent, None);
        let mask = graph
            .named_output(restored, "highlight-restoration.mask")
            .unwrap();
        let pool = Prepared::new(extent, 2, Signal::Mask).unwrap();
        let half = graph.add(Operation::PoolSignal(pool), &[mask]).unwrap();
        let inspect = graph
            .add(
                Operation::MaskImage {
                    params: mask_image::Params::new([5, 3]).unwrap(),
                    output: "inspection",
                },
                &[half],
            )
            .unwrap();
        graph.retain_for_session(half);
        assert_eq!(graph.extents(extent)[inspect], [5, 3]);

        let mut cache = Cache::default();
        let mut execution = Execution {
            cache: Some(&mut cache),
            ..Default::default()
        };
        for cached in [false, true] {
            execution.plan(&graph, &[inspect]).unwrap();
            let traversal = engine
                .start_graph(
                    context,
                    &graph,
                    &[inspect],
                    &mut Profile::default(),
                    &mut execution,
                    None,
                )
                .unwrap();
            assert_eq!(traversal.cached[half], cached);
            let cost = traversal
                .allocation_plan(&engine.gpu, &graph, context)
                .unwrap()[graph.outputs[inspect].producer];
            assert_eq!(cost.input_extent, Some([5, 3]));
            assert_eq!(cost.allocation.output_bytes, 60);
            drop(traversal);
            let values = engine
                .run_graph(
                    context,
                    &graph,
                    &[inspect],
                    &mut Profile::default(),
                    &mut execution,
                )
                .unwrap();
            assert_eq!(values[0].description.unwrap().extent, [5, 3]);
            let expected: [f32; 15] = [0., 0., 0., 0., 0., 0., 1., 1., 1., 0., 0., 1., 1., 1., 0.];
            assert_eq!(
                engine.gpu.readback(&values[0].buffer).unwrap(),
                bytemuck::cast_slice::<f32, u8>(&expected)
            );
        }
    }

    #[test]
    #[ignore = "gpu"]
    fn half_scale_graph_pools_packed_highlight_masks_and_recovery_flags() {
        use crate::nodes::sensor::pool::{Prepared, Signal};

        // Five bytes of data and three bytes of padding per reduced row.
        let extent = [10, 6];
        let engine = Engine::test_executor();
        let image = rendered(
            &engine,
            extent,
            Space::CorrectedSensorRgb,
            &[1000., 15000., 3000.],
        );
        // Only the interior has green coverage. Green recovery sets bit one everywhere.
        let covered = [0, 255, 255, 255, 0, 0, 0, 0];
        let flags = [2, 2, 2, 2, 2, 0, 0, 0];
        for (mode, name, signal, rows) in [
            (
                None,
                "highlight-restoration.mask",
                Signal::Mask,
                [[0; 8], covered, covered],
            ),
            (
                Some(true),
                "highlight-restoration.recovery-flags",
                Signal::Flags,
                [flags; 3],
            ),
        ] {
            let (mut graph, restored) = highlight_graph(extent, mode);
            let input = graph.named_output(restored, name).unwrap();
            let pool = Prepared::new(extent, 2, signal).unwrap();
            let pooled = graph.add(Operation::PoolSignal(pool), &[input]).unwrap();
            let result = engine
                .run_graph(
                    Input::Rendered(&image),
                    &graph,
                    &[pooled],
                    &mut Profile::default(),
                    &mut Execution::default(),
                )
                .unwrap();
            let bytes = engine.gpu.readback(&result[0].buffer).unwrap();
            assert_eq!(bytes, rows.concat(), "{name}");
        }
    }

    #[test]
    #[ignore = "gpu"]
    fn highlight_restorations_first_estimate_is_what_it_takes() {
        let extent = [96, 64];
        for mode in [None, Some(false), Some(true)] {
            let recovery = mode.is_some();
            // A fresh device, so nothing has been learned.
            let engine = Engine::new().unwrap();
            let image = rendered(
                &engine,
                extent,
                Space::CorrectedSensorRgb,
                &[1000., 15000., 3000.],
            );
            let (graph, restored) = highlight_graph(extent, mode);
            let mut targets = vec![
                restored,
                graph
                    .named_output(restored, "highlight-restoration.mask")
                    .unwrap(),
            ];
            if recovery {
                targets.push(
                    graph
                        .named_output(restored, "highlight-restoration.recovery-flags")
                        .unwrap(),
                );
            }
            let traversal = engine
                .start_graph(
                    Input::Rendered(&image),
                    &graph,
                    &targets,
                    &mut Profile::default(),
                    &mut Execution::default(),
                    None,
                )
                .unwrap();
            let seed = traversal
                .allocation_plan(&engine.gpu, &graph, Input::Rendered(&image))
                .unwrap()[graph.outputs[restored].producer];
            drop(traversal);
            let window = engine.gpu_memory_window();
            let values = engine
                .run_graph(
                    Input::Rendered(&image),
                    &graph,
                    &targets,
                    &mut Profile::default(),
                    &mut Execution::default(),
                )
                .unwrap();
            let measured = window
                .report()
                .node("HighlightRestoration")
                .unwrap()
                .peak_bytes;
            drop(values);
            assert_eq!(seed.basis, super::super::allocation::Basis::Audited);
            assert_eq!(
                seed.allocation.output_bytes + seed.allocation.temporary_bytes,
                measured,
                "{mode:?}"
            );
        }
    }

    #[test]
    #[ignore = "gpu"]
    fn every_render_allocation_is_charged_and_outputs_belong_to_their_declared_names() {
        use crate::{gpu_memory::Owner, nodes::sensor::calibration::ColorParams};
        // A fresh device, so its books hold only this test.
        let engine = Engine::new().unwrap();
        let (image, graph, gain) = resumable_fixture(&engine);
        let alias = graph.outputs.len() - 1;
        // Saturation's output is created by the executor at its declared size.
        let mut toned = image.clone();
        toned.description = Description::new(
            image.description.extent,
            Space::ToneMappedRgb(crate::color_space::ColorSpace::Srgb),
        );
        let mut tone_graph = Graph::default();
        let root = tone_graph
            .add(
                Operation::RenderedInput {
                    data: DataType::ToneMappedRgb(crate::color_space::ColorSpace::Srgb),
                },
                &[],
            )
            .unwrap();
        let saturated = tone_graph
            .add(
                Operation::Saturation {
                    params: ColorParams {
                        source: [0; 4],
                        matrix: [[2., 0., 0., 0.], [0., 2., 0., 0.], [0., 0., 2., 0.]],
                    },
                    space: crate::color_space::ColorSpace::Srgb,
                },
                &[root],
            )
            .unwrap();
        let declared = |graph: &Graph, id: usize| Owner::Output {
            node: graph.nodes[graph.outputs[id].producer].operation.kind(),
            output: graph.outputs[id].name,
        };
        // wgpu's own count of live buffers checks the books independently:
        // a buffer created without a charge raises it alone.
        let live = || {
            engine.wait_for_submitted_work().unwrap();
            let buffers = engine.gpu.live_buffers();
            (buffers, engine.gpu.memory_totals().charges as isize)
        };
        let before = live();
        let window = engine.gpu_memory_window();
        let run = |graph: &Graph, input: &RenderedImage, roots: &[usize]| {
            engine
                .run_graph(
                    Input::Rendered(input),
                    graph,
                    roots,
                    &mut Profile::default(),
                    &mut Execution::default(),
                )
                .unwrap()
        };
        let values = run(&graph, &image, &[gain, alias]);
        assert_eq!(values[0].buffer.owner(), declared(&graph, gain));
        // The alias passes the gain on, so the buffer keeps the gain's owner.
        assert!(values[1].buffer.shares_storage(&values[0].buffer));
        assert_eq!(values[1].buffer.owner(), declared(&graph, gain));
        let toned_values = run(&tone_graph, &toned, &[saturated]);
        assert_eq!(
            toned_values[0].buffer.owner(),
            declared(&tone_graph, saturated)
        );
        assert_eq!(toned_values[0].buffer.size(), toned.description.byte_len());

        let after = live();
        assert_eq!(
            after.0 - before.0,
            after.1 - before.1,
            "wgpu buffers and charges created by the renders"
        );
        assert!(after.1 > before.1);
        let report = window.report();
        let kinds: std::collections::HashSet<_> = graph
            .nodes
            .iter()
            .chain(&tone_graph.nodes)
            .map(|node| node.operation.kind())
            .collect();
        for owner in &report.owners {
            assert!(
                matches!(
                    owner.category,
                    "node" | "output" | "spare" | "upload-staging" | "readback" | "test"
                ),
                "a render allocation outside its nodes: {owner:?}"
            );
            assert!(
                owner.node.is_none_or(|node| kinds.contains(node)),
                "{owner:?}"
            );
        }
        assert_eq!(
            report.owners.iter().map(|o| o.held_bytes).sum::<u64>(),
            report.held_bytes
        );
        let totals = engine.gpu.memory_totals();
        assert_eq!(totals.held, report.held_bytes);
        assert_eq!(totals.counted_by_owners, totals.held + totals.in_flight);
        assert_eq!(totals.in_flight_by_owners, totals.in_flight);
        assert_eq!(totals.counted_by_charges, totals.held + totals.in_flight);
        assert_eq!(totals.in_flight_by_charges, totals.in_flight);
        assert_eq!(
            totals.created - totals.freed,
            totals.held + totals.in_flight
        );

        // Everything the allocator created is freed once nothing holds it.
        drop((values, toned_values, image, toned));
        engine.release_reuse_storage();
        engine.wait_for_submitted_work().unwrap();
        let totals = engine.gpu.memory_totals();
        assert_eq!((totals.held, totals.in_flight), (0, 0));
        assert_eq!(totals.created, totals.freed);
        let end = live();
        assert_eq!(end.1, 0);
        assert_eq!(before.0 - end.0, before.1, "every charged buffer is gone");
    }

    #[test]
    #[ignore = "gpu"]
    fn packed_lab_preserves_the_requested_intermediate_and_reuses_the_last_read() {
        use crate::nodes::color::packed_lab::{Direction, Prepared};
        let engine = Engine::new().unwrap();
        let (mut image, _, _) = resumable_fixture(&engine);
        let extent = image.description.extent;
        let samples = [100_f32, 200., 13000.].repeat(4);
        image.buffer = engine
            .gpu
            .test_context()
            .upload("Unsigned RGB codes", &samples)
            .unwrap();
        image.description = Description::new(extent, Space::UnsignedCodeRgb);
        let mut graph = Graph::default();
        let source = graph
            .add(
                Operation::RenderedInput {
                    data: DataType::UnsignedCodeRgb,
                },
                &[],
            )
            .unwrap();
        let convert = |direction| {
            Operation::PackedLab(
                Prepared::new(extent, direction, [1., 0., 0., 0., 1., 0., 0., 0., 1.]).unwrap(),
            )
        };
        let lab = graph.add(convert(Direction::Forward), &[source]).unwrap();
        let rgb = graph.add(convert(Direction::Inverse), &[lab]).unwrap();
        let render = |roots: &[usize]| {
            let before = engine.gpu_activity();
            let values = engine
                .run_graph(
                    Input::Rendered(&image),
                    &graph,
                    roots,
                    &mut Profile::default(),
                    &mut Execution::default(),
                )
                .unwrap();
            let copied = engine.gpu_activity().since(before).device_copy_bytes;
            let bytes: Vec<_> = values
                .iter()
                .map(|v| engine.gpu.readback(&v.buffer).unwrap())
                .collect();
            (bytes, copied)
        };
        let (lab_only, _) = render(&[lab]);
        let (rgb_only, copied) = render(&[rgb]);
        let (both, retained_copied) = render(&[lab, rgb]);
        assert_eq!(both, [lab_only[0].clone(), rgb_only[0].clone()]);
        assert_ne!(both[0], both[1]);
        assert_eq!(retained_copied, copied + image.buffer.size());
        assert_eq!(
            engine.gpu.readback(&image.buffer).unwrap(),
            bytemuck::cast_slice::<_, u8>(&samples)
        );
    }

    #[test]
    #[ignore = "gpu"]
    fn each_tick_waits_once_and_preserves_samples_and_progress() {
        let engine = Engine::new().unwrap();
        let (image, graph, target) = resumable_fixture(&engine);
        let never_cancel = || false;
        {
            for cancellable in [false, true] {
                let progress = std::cell::RefCell::new(Vec::new());
                let report = |stage| progress.borrow_mut().push(stage);
                let mut execution = Execution {
                    cancel: cancellable.then_some(&never_cancel as &dyn Fn() -> bool),
                    progress: Some(&report),
                    ..Default::default()
                };
                let mut profile = Profile::new(Mode::Wall);
                let values = engine
                    .run_graph(
                        Input::Rendered(&image),
                        &graph,
                        &[target],
                        &mut profile,
                        &mut execution,
                    )
                    .unwrap();
                assert_eq!(profile.nodes.iter().filter(|node| node.executed).count(), 2);
                assert_eq!(
                    profile
                        .nodes
                        .iter()
                        .filter(|node| node.completion_wait_ms.is_some())
                        .count(),
                    2,
                    "cancellable={cancellable}",
                );
                assert_eq!(
                    *progress.borrow(),
                    [
                        super::super::RenderProgress::Stage {
                            completed: 1,
                            total: 2
                        },
                        super::super::RenderProgress::Stage {
                            completed: 2,
                            total: 2
                        },
                    ],
                );
                let bytes = engine.gpu.readback(&values[0].buffer).unwrap();
                let samples: &[f32] = bytemuck::cast_slice(&bytes);
                assert_eq!(samples, [200_f32, -400., 24000.].repeat(4));
            }
        }
        let error = engine
            .run_graph(
                Input::Rendered(&image),
                &graph,
                &[target, usize::MAX],
                &mut Profile::default(),
                &mut Execution::default(),
            )
            .err()
            .expect("unknown target must be rejected");
        let report = &error
            .downcast_ref::<crate::support::ReportedError>()
            .unwrap()
            .report;
        assert_eq!(report.operation.phase.as_deref(), Some("execute-graph"));
        let details = report.operation.settings.as_ref().unwrap();
        assert_eq!(details["extent"], serde_json::json!([2, 2]));
        assert_eq!(
            details["operation"]["target_ids"],
            serde_json::json!([target, usize::MAX])
        );
        assert_eq!(
            details["operation"]["target_names"],
            serde_json::json!([graph.outputs[target].name, null])
        );
        assert_eq!(details["operation"]["node_count"], graph.nodes.len());
    }

    #[test]
    #[ignore = "gpu"]
    fn resumed_graph_preserves_signed_samples_progress_and_trailing_observations() {
        let engine = Engine::new().unwrap();
        let (image, graph, target) = resumable_fixture(&engine);
        let progress = std::cell::RefCell::new(Vec::new());
        let report = |stage| {
            if let super::super::RenderProgress::Stage { completed, total } = stage {
                progress.borrow_mut().push((completed, total));
            }
        };
        let mut execution = Execution {
            cancel: Some(&|| false),
            progress: Some(&report),
            ..Default::default()
        };
        let mut profile = Profile::new(Mode::Wall);
        let context = Input::Rendered(&image);
        let mut state = engine
            .start_graph(
                context,
                &graph,
                &[target],
                &mut profile,
                &mut execution,
                Some(1),
            )
            .unwrap();
        assert!(state
            .step(&engine, context, &graph, &mut profile, &mut execution,)
            .unwrap());
        assert!(progress.borrow().is_empty(), "progress waits for the tick");
        state.complete_tick(web_time::Duration::ZERO, &mut profile, execution.progress);
        assert_eq!(*progress.borrow(), [(1, 2)]);
        // The caller regains control with a live input and can resume later.
        assert!(state.values[0].is_some());
        assert!(
            !state
                .step(&engine, context, &graph, &mut profile, &mut execution,)
                .unwrap(),
            "the last required node also consumes trailing skipped nodes"
        );
        state.complete_tick(web_time::Duration::ZERO, &mut profile, execution.progress);
        assert_eq!(*progress.borrow(), [(1, 2), (2, 2)]);
        assert!(!state
            .step(&engine, context, &graph, &mut profile, &mut execution,)
            .unwrap());
        assert_eq!(profile.nodes.len(), 3);
        assert!(!profile.nodes[2].executed);
        let values = state.finish(&engine, &mut profile).unwrap();
        let bytes = engine.gpu.readback(&values[0].buffer).unwrap();
        let samples: &[f32] = bytemuck::cast_slice(&bytes);
        assert_eq!(samples, [200_f32, -400., 24000.].repeat(4));
        assert_eq!(values[0].description.unwrap().extent, [2, 2]);
    }

    #[test]
    #[ignore = "gpu"]
    fn cancellation_between_advancements_does_not_execute_the_next_operation() {
        let engine = Engine::new().unwrap();
        let (image, graph, target) = resumable_fixture(&engine);
        let cancelled = std::cell::Cell::new(false);
        let cancel = || cancelled.get();
        let mut execution = Execution {
            cancel: Some(&cancel),
            ..Default::default()
        };
        let mut profile = Profile::new(Mode::Wall);
        let context = Input::Rendered(&image);
        let mut state = engine
            .start_graph(
                context,
                &graph,
                &[target],
                &mut profile,
                &mut execution,
                Some(1),
            )
            .unwrap();
        assert!(state
            .step(&engine, context, &graph, &mut profile, &mut execution,)
            .unwrap());
        cancelled.set(true);
        let before = engine.gpu_activity();
        assert!(state
            .step(&engine, context, &graph, &mut profile, &mut execution,)
            .is_err());
        assert_eq!(engine.gpu_activity().dispatches, before.dispatches);
        assert!(state.values[target].is_none());
        assert_eq!(profile.nodes.len(), 1);
    }

    #[test]
    #[ignore = "gpu"]
    fn cancelled_graph_never_publishes_unresolved_shared_trace_indices() {
        let engine = Engine::new().unwrap();
        assert!(
            engine
                .device()
                .features()
                .contains(wgpu::Features::TIMESTAMP_QUERY),
            "this ignored test requires GPU timestamp-query support"
        );
        let extent = [8, 8];
        let image = RenderedImage {
            buffer: engine
                .gpu
                .test_context()
                .upload("calibrated fixture", &[1_f32; 8 * 8 * 3])
                .unwrap(),
            description: Description::new(extent, Space::CalibratedLayers),
            view: View {
                sampling: None,
                crop: [0, 0, 8, 8],
                rotation: 0,
                extent,
            },
            metadata: Arc::new(Metadata::synthetic(
                crate::source::ProcessingFamily::Merrill,
                [8, 8],
                Default::default(),
            )),
            settings: Settings::new("Sunlight", "Standard"),
            owner: engine.owner.clone(),
            regional: None,
            dehaze_basis: None,
        };
        let mut graph = Graph::default();
        let input = graph
            .add(
                Operation::RenderedInput {
                    data: DataType::CalibratedLayers,
                },
                &[],
            )
            .unwrap();
        let space = crate::color_space::ColorSpace::Srgb;
        let color = graph
            .add(
                Operation::Color {
                    params: bytemuck::Zeroable::zeroed(),
                    rectangle: None,
                    space,
                },
                &[input],
            )
            .unwrap();
        let target = graph
            .add(
                Operation::ImageAlias {
                    dehaze_basis: None,
                    data: DataType::LinearRgb(space),
                    output: "cancel.target",
                },
                &[color],
            )
            .unwrap();
        let checks = std::cell::Cell::new(0);
        let cancel = || {
            let n = checks.get() + 1;
            checks.set(n);
            n == 3
        };
        let mut execution = Execution {
            cancel: Some(&cancel),
            ..Default::default()
        };
        let mut profile = Profile::new(Mode::Gpu);
        let result = engine.run_graph(
            Input::Rendered(&image),
            &graph,
            &[target],
            &mut profile,
            &mut execution,
        );
        assert!(result.is_err());
        assert!(profile
            .nodes
            .iter()
            .any(|node| node.operation == "Color" && node.executed));
        assert!(profile
            .nodes
            .iter()
            .all(|node| node.shared_gpu_start.is_none() && node.shared_gpu_end.is_none()));
    }

    #[test]
    #[ignore = "gpu"]
    fn cached_main_and_missing_side_preserve_main_and_report_partial_publication() {
        let engine = Engine::new().unwrap();
        let extent = [8, 8];
        let image = RenderedImage {
            buffer: engine
                .gpu
                .test_context()
                .upload("linear fixture", &[100_i32; 8 * 8 * 3])
                .unwrap(),
            description: Description::new(extent, Space::LinearCodeRgb),
            view: View {
                sampling: None,
                crop: [0, 0, 8, 8],
                rotation: 0,
                extent,
            },
            metadata: Arc::new(Metadata::synthetic(
                crate::source::ProcessingFamily::Merrill,
                [8, 8],
                Default::default(),
            )),
            settings: Settings::new("Sunlight", "Standard"),
            owner: engine.owner.clone(),
            regional: None,
            dehaze_basis: None,
        };
        let mut graph = Graph::default();
        let input = graph
            .add(
                Operation::RenderedInput {
                    data: DataType::LinearCodeRgb,
                },
                &[],
            )
            .unwrap();
        let prepared = root_detail::Prepared::new(extent, [0, 0, 8, 8], 0.5, 100, 1.).unwrap();
        let main = graph
            .add(Operation::RootDetail(prepared), &[input])
            .unwrap();
        let side = graph.named_output(main, "detail.signal").unwrap();
        graph.retain_for_session(main);
        let mut cache = Cache::default();
        let mut execution = Execution {
            cache: Some(&mut cache),
            ..Default::default()
        };
        execution.plan(&graph, &[main]).unwrap();
        let retained = engine
            .run_graph(
                Input::Rendered(&image),
                &graph,
                &[main],
                &mut Profile::default(),
                &mut execution,
            )
            .unwrap()
            .remove(0);
        execution.plan(&graph, &[main, side]).unwrap();
        let mut profile = Profile::new(Mode::Wall);
        let results = engine
            .run_graph(
                Input::Rendered(&image),
                &graph,
                &[main, side],
                &mut profile,
                &mut execution,
            )
            .unwrap();
        assert!(retained.buffer.shares_storage(&results[0].buffer));
        let observation = profile
            .nodes
            .iter()
            .find(|node| node.operation == "RootDetail")
            .unwrap();
        assert!(observation.executed);
        assert_eq!(observation.outputs.len(), 2);
        let first = &observation.outputs[0];
        assert!(
            first.required
                && first.cached_available
                && !first.requested_for_execution
                && !first.published
        );
        let second = &observation.outputs[1];
        assert!(
            second.required
                && !second.cached_available
                && second.requested_for_execution
                && second.published
        );
    }
}
