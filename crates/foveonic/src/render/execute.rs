//! Executes typed graph operations with selective outputs and guarded GPU storage.

use super::Engine;
use crate::gpu::shader;
use crate::graph::contract::{Invocation, Returned, ScalarParams};
use crate::nodes::{
    color::{pattern, reconstruction},
    sensor::{color_field, despeckle, highlight},
};
use crate::{
    gpu::Binding::{Read, Write},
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
    extents: &[[u32; 2]],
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
                    .u64("width", extents[id][0] as u64)
                    .u64("height", extents[id][1] as u64)
                    .str("name", &graph.outputs[id].cache_name())
                    .str("data_type", &format!("{:?}", graph.outputs[id].data))
                    .bool("seeded", cached[id])
                    .bool("present", values[id].is_some());
                fields
                    .u64("producer", graph.outputs[id].producer as u64)
                    .str(
                        "dependencies",
                        &serde_json::to_string(graph.dependencies(id))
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

fn copy_reason(
    values: &[Option<Value>],
    consumers: &[usize],
    targets: &[usize],
    execution: &Execution<'_>,
    id: usize,
    input: &crate::gpu::ReadGuard,
) -> crate::profile::CopyReason {
    use crate::profile::CopyReason;
    let target = targets.contains(&id);
    let shares = |held: &crate::gpu::ReadGuard| held.shares_storage(input);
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
                        dependencies: graph.nodes[output.producer].inputs.clone(),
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
        // Request only what is missing so a partial run cannot replace retained values.
        let reachable =
            (profile.mode.enabled() || crate::diagnostics::enabled()).then(|| required.clone());
        let required: Vec<bool> = required
            .iter()
            .zip(&cached)
            .map(|(needed, cached)| *needed && !*cached)
            .collect();
        let mut consumers = vec![0; graph.outputs.len()];
        let mut stage_total = 0;
        for node in &graph.nodes {
            if node.outputs.iter().any(|&id| required[id]) {
                stage_total += 1;
                for input in node.distinct_inputs() {
                    consumers[input] += 1;
                }
            }
        }
        for &target in targets {
            consumers[target] += 1;
        }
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
        let mut costs = vec![super::allocation::NodeCost::default(); graph.nodes.len()];
        // Walk backwards so every alias extends its input to the last read of
        // the shared storage. Only producers that run can grant release credit.
        let retained = costs.len();
        let mut last_read = vec![0; graph.outputs.len()];
        for &id in self.targets.iter().chain(&graph.session_outputs) {
            last_read[id] = retained;
        }
        for (index, node) in graph.nodes.iter().enumerate().skip(self.next_node).rev() {
            let outputs: Vec<_> = node.outputs.iter().map(|id| self.required[*id]).collect();
            if !outputs.iter().any(|required| *required) {
                continue;
            }
            let alias = node
                .operation
                .first_input_alias()
                .map(|slot| node.outputs[slot])
                .filter(|&id| self.required[id]);
            for &id in &node.inputs {
                let end = alias
                    .filter(|_| id == node.inputs[0])
                    .map_or(index, |out| last_read[out].max(index));
                last_read[id] = last_read[id].max(end);
            }
            let input_extent = node.input_extent(&self.extents, context.extent());
            let mut output_bytes = 0_u64;
            for (&id, required) in node.outputs.iter().zip(&outputs) {
                if *required {
                    let output = planned_output(&graph.outputs[id], self.extents[id])?;
                    if alias != Some(id) && last_read[id] != retained {
                        let reader = &mut costs[last_read[id]];
                        reader.released_bytes = reader.released_bytes.checked_add(output.bytes)?;
                    }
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
            costs[index] = super::allocation::NodeCost {
                allocation,
                basis,
                input_extent: Some(input_extent),
                ..Default::default()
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
            let run = node.outputs.iter().any(|id| required[*id]);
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
                            requested_for_execution: required[id],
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
                    extents,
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
            let check_extent = |expected: [u32; 2], message: &'static str| -> Result<()> {
                if inherited != expected {
                    return Err(message.into());
                }
                Ok(())
            };
            let inherited_scale = node
                .inputs
                .iter()
                .find_map(|id| values[*id].as_ref().map(|value| value.working_scale))
                .unwrap_or(super::Scale::NATIVE);
            let working_scale = match &node.operation {
                Operation::HighlightEvidence(prepared) => prepared.grid().working_scale(),
                Operation::Source | Operation::SourcePhaseCells { .. } => super::Scale::NATIVE,
                Operation::RenderedInput { .. } => match &context {
                    Input::Rendered(image) => image.settings.parameters.working_scale,
                    _ => super::Scale::NATIVE,
                },
                Operation::PoolSignal(pool) => pool.grid().working_scale(),
                Operation::ReduceLayers(pool) => pool.grid().working_scale(),
                _ => inherited_scale,
            };
            let extent = extents[index];
            let output_description =
                |id: usize| graph.outputs[id].data.image_description(extents[id]);
            let inherited_view = node
                .inputs
                .iter()
                .find_map(|id| values[*id].as_ref().and_then(|value| value.view));
            crate::diagnostics::event(
                crate::diagnostics::Category::Graph,
                "graph.geometry",
                |fields| {
                    fields.u64("node", node_index as u64);
                    fields.str("operation", node.operation.kind());
                    fields.u64("scale", working_scale.divisor() as u64);
                    // A node has a single output grid only when its requested grids agree.
                    let mut grids = node
                        .outputs
                        .iter()
                        .filter(|&&id| required[id])
                        .map(|&id| extents[id]);
                    if let Some([w, h]) = grids.next() {
                        if grids.all(|grid| grid == [w, h]) {
                            fields.u64("width", w as u64);
                            fields.u64("height", h as u64);
                        }
                    }
                    fields.u64("input_scale", inherited_scale.divisor() as u64);
                    fields.u64("input_width", inherited[0] as u64);
                    fields.u64("input_height", inherited[1] as u64);
                },
            );
            let view = match &node.operation {
                Operation::Banding(p) if p.compact_bounds().is_some() => None,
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
                Operation::PoolSignal(pool) => {
                    inherited_view.map(|view| pool.grid().map_view(view))
                }
                Operation::ReduceLayers(pool) => {
                    inherited_view.map(|view| pool.grid().map_view(view))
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
            ) || node
                .inputs
                .iter()
                .any(|id| values[*id].as_ref().is_some_and(|v| v.view_baked))
                || matches!((&node.operation, &context), (Operation::RenderedInput { .. }, Input::Rendered(image)) if image.description.view_baked);
            let inherited_white = node
                .inputs
                .first()
                .and_then(|id| values[*id].as_ref())
                .and_then(|v| v.description)
                .map_or(4095, |d| d.linear_white);
            let describe = |id| {
                output_description(id).map(|mut d| {
                    d.view_baked = view_baked;
                    if matches!(d.space, crate::image::Space::LinearRgb(_)) {
                        d.linear_white = match node.operation {
                            Operation::LinearCodeRgb { white, .. } => white,
                            Operation::RenderedInput { .. } => match &context {
                                Input::Rendered(image) => image.description.linear_white,
                                _ => 4095,
                            },
                            _ => inherited_white,
                        };
                    }
                    d
                })
            };
            let output_value = |id: usize, buffer| Value {
                working_scale,
                view_baked,
                view,
                buffer,
                description: describe(id),
            };
            // Some kernels always write all planes, even when a cached plane already exists.
            let publish = |slot: usize, buffer, values: &mut [Option<Value>]| {
                let id = node.outputs[slot];
                if required[id] {
                    values[id] = Some(output_value(id, buffer));
                }
            };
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
            let mut copy = None;
            let mut take_for_rewrite =
                |input: usize, output: usize, values: &mut [Option<Value>]| {
                    let id = node.inputs[input];
                    let buffer = last_read_or_share(values, consumers, id);
                    if profile.mode.enabled() {
                        let reason =
                            copy_reason(values, consumers, targets, execution, id, &buffer);
                        copy = Some((
                            node.outputs[output],
                            buffer.identity().0,
                            crate::profile::ForcedCopy {
                                stage: node.operation.label(),
                                bytes: buffer.size(),
                                reason,
                            },
                        ));
                    }
                    buffer
                };
            macro_rules! run_node {
                ($prepared:expr) => {{
                    use crate::graph::contract::PreparedNode as _;
                    let prepared = $prepared;
                    let (ports, rewrite) = prepared.bindings();
                    let rewrite = if let Some(pair) = rewrite {
                        if extents[node.inputs[pair.input]] != extents[node.outputs[pair.output]] {
                            return Err("rewrite input and output extents differ".into());
                        }
                        Some(take_for_rewrite(pair.input, pair.output, values))
                    } else {
                        None
                    };
                    let invocation = Invocation {
                        gpu,
                        extent: inherited,
                        input: &|slot| {
                            &values[node.inputs[slot]]
                                .as_ref()
                                .expect("validated input is live")
                                .buffer
                        },
                        required: &|slot| required[node.outputs[slot]],
                        rewrite,
                    };
                    invocation
                        .run(prepared, ports, profile, trace)?
                        .visit(|image| {
                            let (slot, buffer) = image.parts();
                            publish(slot, buffer, values);
                        });
                    None
                }};
            }
            let output = crate::graph::on_nodes!(
                |p, _k| run_node!(p),
                match (&node.operation) {
                    Operation::CodeCrop(prepared) => {
                        check_extent(prepared.input_extent(), "code crop input extent mismatch")?;
                        Some(crate::nodes::finish::code_crop::apply(
                            gpu,
                            &input(0).buffer,
                            prepared,
                            profile,
                        )?)
                    }
                    Operation::ResampleRgb { params, .. } => Some(
                        crate::nodes::finish::resize::apply(
                            gpu,
                            &input(0).buffer,
                            params,
                            profile
                        )?
                        .0,
                    ),
                    Operation::HighlightEvidence(prepared) => {
                        Some(prepared.apply(gpu, &input(0).buffer, profile)?)
                    }
                    Operation::ImageRegion { prepared, .. } => Some(
                        crate::nodes::finish::image_region::apply(gpu, &input(0).buffer, prepared)?,
                    ),
                    Operation::Source | Operation::SourcePhaseCells { .. } => {
                        let Input::Source(source) = &context else {
                            return Err("sensor input context required".into());
                        };
                        let expected =
                            if matches!(node.operation, Operation::SourcePhaseCells { .. }) {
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
                            || input(1).description.map(|d| d.extent)
                                != Some(inherited.map(|v| v * 2))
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
                        check_extent(
                            prepared.extent(),
                            "ordered blue repair extent does not match its input",
                        )?;
                        let output = crate::nodes::sensor::ordered_blue_repair::directional(
                            gpu,
                            &input(0).buffer,
                            prepared,
                            profile,
                        )?;
                        publish(1, output.map, values);
                        required[index].then_some(output.blue)
                    }
                    Operation::DarkOffsetBlueRepair(prepared) => {
                        check_extent(
                            prepared.extent(),
                            "ordered blue repair extent does not match its input",
                        )?;
                        Some(crate::nodes::sensor::ordered_blue_repair::dark_offsets(
                            gpu,
                            &input(0).buffer,
                            prepared,
                            profile,
                        )?)
                    }
                    Operation::GeneralBlueRepair(prepared) => {
                        check_extent(
                            prepared.extent(),
                            "ordered blue repair extent does not match its input",
                        )?;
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
                        check_extent(
                            prepared.extent(),
                            "blue despeckle extent does not match its input",
                        )?;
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
                        check_extent(
                            prepared.extent(),
                            "blue mismatch extent does not match its input",
                        )?;
                        Some(crate::nodes::sensor::blue_mismatch::apply(
                            gpu,
                            &input(0).buffer,
                            prepared,
                            profile,
                        )?)
                    }
                    Operation::CellGain(prepared) => {
                        check_extent(prepared.extent(), "phase-cell gain extent mismatch")?;
                        Some(crate::nodes::color::cell_gain::apply(
                            gpu,
                            &input(0).buffer,
                            prepared,
                            profile,
                        )?)
                    }
                    Operation::SpatialColorGain { prepared, .. } => {
                        check_extent(prepared.extent(), "spatial color-gain extent mismatch")?;
                        Some(crate::nodes::color::spatial_color_gain::apply(
                            gpu,
                            &input(0).buffer,
                            prepared,
                            profile,
                        )?)
                    }
                    Operation::BoxContrast(prepared) => {
                        check_extent(prepared.extent(), "box contrast extent mismatch")?;
                        Some(crate::nodes::finish::box_contrast::apply(
                            gpu,
                            &input(0).buffer,
                            prepared,
                            profile,
                        )?)
                    }
                    Operation::ColumnGain(prepared) => {
                        check_extent(prepared.extent(), "column-gain extent mismatch")?;
                        Some(crate::nodes::sensor::column_gain::apply(
                            gpu,
                            &input(0).buffer,
                            prepared,
                            profile,
                        )?)
                    }
                    Operation::BluePattern(prepared) => {
                        check_extent(prepared.extent(), "blue-pattern extent mismatch")?;
                        Some(crate::nodes::sensor::blue_pattern::apply(
                            gpu,
                            &input(0).buffer,
                            prepared,
                            profile,
                        )?)
                    }
                    Operation::CalibratedDefects(prepared) => {
                        check_extent(prepared.extent(), "calibrated defect extent mismatch")?;
                        Some(crate::nodes::sensor::calibrated_defects::apply(
                            gpu,
                            &input(0).buffer,
                            prepared,
                        )?)
                    }
                    Operation::Multiscale(prepared) => {
                        check_extent(
                            prepared.extent(),
                            "multiscale sensor filter extent mismatch",
                        )?;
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
                        check_extent(prepared.extent(), "phase-detection extent mismatch")?;
                        Some(crate::nodes::sensor::fppd::apply(
                            gpu,
                            &input(0).buffer,
                            prepared,
                            profile,
                        )?)
                    }
                    Operation::PurpleFringe(prepared) => {
                        check_extent(prepared.extent(), "purple-fringe extent mismatch")?;
                        Some(crate::nodes::color::purple_fringe::apply(
                            gpu,
                            &input(0).buffer,
                            prepared,
                            profile,
                        )?)
                    }
                    Operation::SectorColor(prepared) => {
                        check_extent(prepared.extent(), "chroma-sector extent mismatch")?;
                        Some(crate::nodes::color::sector_color::apply(
                            gpu,
                            &input(0).buffer,
                            prepared,
                            profile,
                        )?)
                    }
                    Operation::RawColorBlend(prepared) => {
                        check_extent(prepared.extent(), "raw-color extent mismatch")?;
                        Some(crate::nodes::color::raw_color_blend::apply(
                            gpu,
                            &input(0).buffer,
                            prepared.requires_highlight_mask().then(|| &input(1).buffer),
                            prepared,
                            profile,
                        )?)
                    }
                    Operation::ChannelNoise(prepared) => {
                        check_extent(prepared.extent(), "channel noise filter extent mismatch")?;
                        let output = crate::nodes::color::channel_noise::apply(
                            gpu,
                            &input(0).buffer,
                            prepared,
                            profile,
                        )?;
                        publish(1, output.source_after, values);
                        Some(output.rgb)
                    }
                    Operation::TwoScaleNoise(prepared) => {
                        check_extent(prepared.extent(), "two-scale RGB filter extent mismatch")?;
                        let output = crate::nodes::color::two_scale_noise::apply(
                            gpu,
                            &input(0).buffer,
                            prepared,
                            profile,
                        )?;
                        publish(1, output.source_after, values);
                        Some(output.rgb)
                    }
                    Operation::MaskImage { params, .. } => {
                        check_extent(params.extent(), "mask inspection extent mismatch")?;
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
                            || input(3).description.map(|d| d.extent)
                                != Some(prepared.blue_extent())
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
                        publish(1, output.residual, values);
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
                        check_extent(
                            prepared.extent(),
                            "RGB despeckle extent does not match its input",
                        )?;
                        Some(crate::nodes::sensor::rgb_despeckle::apply(
                            gpu,
                            &input(0).buffer,
                            prepared,
                            profile,
                        )?)
                    }
                    Operation::ChromaClusters(prepared) => {
                        check_extent(
                            prepared.extent(),
                            "RGB cluster extent does not match its input",
                        )?;
                        let source = take_for_rewrite(0, 0, values);
                        Some(crate::nodes::sensor::chroma_clusters::apply(
                            gpu, source, prepared, profile,
                        )?)
                    }
                    Operation::ChromaRepair { prepared, stage } => {
                        check_extent(
                            prepared.extent(),
                            "chroma repair extent does not match its input",
                        )?;
                        let source = take_for_rewrite(0, 0, values);
                        Some(crate::nodes::sensor::chroma_repair::apply(
                            gpu, source, prepared, *stage, profile,
                        )?)
                    }
                    Operation::SparseRepair(prepared) => {
                        if inherited != prepared.extent()
                            || input(1).description.map(|d| d.extent)
                                != Some(prepared.blue_extent())
                        {
                            return Err(
                                "sparse repair input extents do not match its sampling grid".into(),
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
                            publish(1, blue, values);
                        }
                        required[index].then_some(output.rgb)
                    }
                    Operation::HlpCalibration(prepared) => {
                        if inherited != prepared.extent()
                            || input(1).description.map(|d| d.extent)
                                != Some(prepared.blue_extent())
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
                        publish(1, output.blue, values);
                        publish(2, output.scratch, values);
                        required[index].then_some(output.rgb)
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
                        publish(1, layers, values);
                        required[index].then_some(rgb)
                    }
                    Operation::ChromaSmooth(prepared) | Operation::CodeChromaSmooth(prepared) =>
                        Some(crate::nodes::color::chroma::apply(
                            gpu,
                            &input(0).buffer,
                            prepared,
                            profile
                        )?,),
                    Operation::SignedRepair(prepared) => {
                        Some(prepared.apply(gpu, &input(0).buffer, profile)?)
                    }
                    Operation::SignedDespeckle(prepared) => {
                        Some(prepared.apply(gpu, &input(0).buffer, profile)?)
                    }
                    Operation::RedDetail(prepared) =>
                        Some(crate::nodes::sensor::red_detail::apply(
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
                    Operation::LinearCodeBase | Operation::LinearCodeRgb { .. } => {
                        Some(input(0).buffer.clone())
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
                    Operation::Black(params) => {
                        let mut histogram = gpu.zeroed_output(1, "Dark-shield histogram")?;
                        let uniform = gpu.uniform(params)?;
                        dispatch(
                            shader::sensor::black::HISTOGRAM_PASS,
                            &mut [
                                (0, Read(&input(0).buffer)),
                                (1, Write(histogram.write())),
                                (2, Read(&uniform)),
                            ],
                            [params.source[2].div_ceil(64), 1],
                        );
                        let black = if required[index] {
                            let mut black = gpu.output(0)?;
                            dispatch(
                                shader::sensor::black::MEAN_PASS,
                                &mut [
                                    (1, Read(&histogram)),
                                    (2, Read(&uniform)),
                                    (3, Write(black.write())),
                                ],
                                [crate::nodes::sensor::calibration::BLACK_CHANNELS, 1],
                            );
                            Some(black)
                        } else {
                            None
                        };
                        publish(1, histogram, values);
                        black
                    }
                    Operation::Calibrate(calibration) => {
                        let metadata = context.metadata();
                        check_extent(
                            metadata.record.extent.stored,
                            "calibration requires original sensor coordinates",
                        )?;
                        let mut output = gpu.storage(IMAGE_LABEL, bytes)?;
                        let grid = gpu.upload("Spatial gain grids", &calibration.grid_values)?;
                        let uniform = gpu.uniform(&calibration.params)?;
                        dispatch(
                            shader::sensor::calibrate::MAIN,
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
                        let inputs: Vec<_> =
                            (0..node.inputs.len()).map(|i| &input(i).buffer).collect();
                        Some(crate::nodes::monochrome::apply(
                            gpu, *stage, &inputs, prepared, profile,
                        )?)
                    }
                    Operation::NoiseContext(params) => {
                        let context = reconstruction::global_context(
                            gpu,
                            &input(0).buffer,
                            *params,
                            profile,
                        )?;
                        publish(1, context.edges, values);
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
                            values[projected] = Some(output_value(
                                projected,
                                reconstruction::project(
                                    gpu,
                                    base.tiles.as_ref().unwrap(),
                                    *params,
                                    3,
                                    profile,
                                )?,
                            ));
                        }
                        if required[edge_id] {
                            values[edge_id] = Some(output_value(
                                edge_id,
                                reconstruction::project(
                                    gpu,
                                    base.edges.as_ref().unwrap(),
                                    *params,
                                    1,
                                    profile,
                                )?,
                            ));
                        }
                        if required[node.outputs[3]] {
                            values[node.outputs[3]] =
                                Some(output_value(node.outputs[3], base.seed.unwrap()));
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
                            values[projected] = Some(output_value(
                                projected,
                                reconstruction::project(gpu, &tiles, params, 3, profile)?,
                            ));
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
                            values[projected] = Some(output_value(
                                projected,
                                reconstruction::project(gpu, &tiles, *params, 3, profile)?,
                            ));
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
                            values[projected] = Some(output_value(
                                projected,
                                reconstruction::project(gpu, &ratio, *params, 1, profile)?,
                            ));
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
                            values[projected] = Some(output_value(
                                projected,
                                reconstruction::project(
                                    gpu,
                                    result.ratio.as_ref().unwrap(),
                                    *params,
                                    1,
                                    profile,
                                )?,
                            ));
                        }
                        if required[mask] {
                            values[mask] = Some(output_value(
                                mask,
                                reconstruction::project(
                                    gpu,
                                    result.mask.as_ref().unwrap(),
                                    *params,
                                    1,
                                    profile,
                                )?,
                            ));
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
                                layers: required[node.outputs[texture::LAYERS]],
                                change: required[node.outputs[texture::CHANGE]],
                            },
                            profile,
                        )?;
                        if let Some(buffer) = result.change {
                            publish(texture::CHANGE, buffer, values);
                        }
                        if let Some(buffer) = result.layers {
                            publish(texture::LAYERS, buffer, values);
                        }
                        None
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
                        highlight::apply(gpu, Some(&input(0).buffer), prepared, false, profile)?
                            .pixels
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
                        let mut output = gpu.output(0)?;
                        let uniform =
                            gpu.uniform(&crate::nodes::sensor::calibration::ColorUniform {
                                source: [extent[0], extent[1], inherited[0], 0],
                                origin: [left, top, 0, 0],
                                matrix: params.matrix,
                            })?;
                        dispatch(
                            shader::color::matrix::MAIN,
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
                            shader::finish::reference_saturation::MAIN,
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
                        let uniform =
                            gpu.uniform(&[inherited[0], inherited[1], table.period, 0])?;
                        dispatch(
                            shader::color::color_dq::MAIN,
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
                    Operation::ToneMask { guide, .. }
                    | Operation::AdaptiveToneGuide { guide, .. } => {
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
                    Operation::Sharpen { amount, .. } | Operation::MonoSharpen { amount, .. } => {
                        if input(0).description.unwrap().extent
                            != input(1).description.unwrap().extent
                        {
                            return Err("sharpen inputs have different image extents".into());
                        }
                        if node.operation.passes_through() {
                            Some(input(0).buffer.clone())
                        } else {
                            let mut output = gpu.output(0)?;
                            let uniform = gpu.uniform(&ScalarParams {
                                source: dimensions,
                                value: [*amount, 0., 0., 0.],
                            })?;
                            dispatch(
                                if matches!(node.operation, Operation::MonoSharpen { .. }) {
                                    shader::finish::sharpen::MONOCHROME
                                } else {
                                    shader::finish::sharpen::MAIN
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
                            describe(index).expect("encoded description").byte_len(),
                        )?;
                        let uniform = gpu.uniform(&encoded_params)?;
                        dispatch(
                            shader::finish::encode::MAIN,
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
                }
            );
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
            if let Some(buffer) = output {
                publish(0, buffer, values);
            }
            for (slot, &id) in node.outputs.iter().enumerate() {
                if required[id] && values[id].is_none() {
                    return Err(
                        format!("missing requested output {}", graph.outputs[id].name).into(),
                    );
                }
                if let (Some(view), Some(value)) = (graph.outputs[id].view, values[id].as_mut()) {
                    value.view = Some(view);
                }
                if let Some(value) = values[id].as_ref() {
                    if !cached[id] {
                        node_gpu.returned(slot, &value.buffer);
                    }
                }
            }
            if let Some((id, allocation, event)) = copy {
                if values[id]
                    .as_ref()
                    .is_some_and(|value| value.buffer.identity().0 != allocation)
                {
                    profile.copies.push(event);
                }
            }
            execution.store_checkpoints(graph, &node.outputs, values);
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
                extents,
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
            for id in node.distinct_inputs() {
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
        render::{Scale, Settings},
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
    fn pooling_tracks_identity_window_and_padding_in_a_retained_graph() {
        use crate::nodes::sensor::pool::{Prepared, Signal};
        let engine = Engine::test_executor();
        let extent = [9, 7];
        let image = rendered(&engine, extent, Space::CorrectedSensorRgb, &[1., 2., 3.]);
        let unit = Prepared::new(extent, 1, Scale::NATIVE, Signal::Rgb).unwrap();
        let padded = unit.with_extent([17, 15]).unwrap().with_origin([4, 4]);
        let window = Prepared::window(extent, [1, 2, 7, 6], 1, Scale::NATIVE, Signal::Rgb).unwrap();
        for (grid, dispatches, crop, scale) in [
            (padded, 1, [4, 4, 13, 11], 1),
            (window, 1, [0, 0, 6, 4], 1),
            (unit, 0, [0, 0, 9, 7], 1),
            (
                Prepared::new(extent, 2, Scale::new(4).unwrap(), Signal::Rgb).unwrap(),
                1,
                [0, 0, 5, 4],
                4,
            ),
            (
                Prepared::new(extent, 1, Scale::new(2).unwrap(), Signal::Rgb).unwrap(),
                0,
                [0, 0, 9, 7],
                2,
            ),
        ] {
            let mut graph = Graph::default();
            let input = graph
                .add(
                    Operation::RenderedInput {
                        data: DataType::CorrectedSensorRgb,
                    },
                    &[],
                )
                .unwrap();
            graph.retain_for_session(input);
            let pool = graph
                .connect(grid.corrected(), "", |p| Ok([p.input().from(input)]))
                .unwrap();
            let output = pool.id(pool.ports.output()).unwrap().index();
            let before = engine.gpu.activity();
            let result = engine
                .run_graph(
                    Input::Rendered(&image),
                    &graph,
                    &[output],
                    &mut Profile::default(),
                    &mut Execution::default(),
                )
                .unwrap();
            let delta = engine.gpu.activity().since(before);
            assert_eq!(delta.dispatches, dispatches);
            assert_eq!(
                result[0].buffer.identity() == image.buffer.identity(),
                dispatches == 0
            );
            assert_eq!(result[0].working_scale.divisor(), scale);
            assert_eq!(result[0].view.unwrap().crop, crop);
            assert_eq!(result[0].description.unwrap().extent, grid.output_extent());
            let [w, h] = grid.output_extent();
            assert_eq!(result[0].buffer.size(), u64::from(w * h) * 12);
        }
        // A previous run that wrote a buffer must not charge for a forwarded input.
        let learned = engine.gpu.learned("PoolSignal").unwrap();
        for op in [
            Operation::from(unit.corrected()),
            Operation::from(unit.layers(DataType::SensorLayers).unwrap()),
        ] {
            for history in [None, Some(learned)] {
                let (allocation, _) = crate::render::allocation::node_allocation(
                    history,
                    &op,
                    &[true],
                    extent,
                    image.buffer.size(),
                )
                .unwrap();
                assert_eq!(
                    allocation,
                    crate::render::allocation::GpuAllocation::default()
                );
            }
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
            (DataType::BlackLevels, Some(12), 12),
            (DataType::Histogram, Some(49_152), 49_152),
            (DataType::FilteredTiles, None, 5 * 3 * 16),
        ] {
            let mut graph = Graph::default();
            let id = graph.add(Operation::RenderedInput { data }, &[]).unwrap();
            let output = planned_output(&graph.outputs[id], [5, 3]).unwrap();
            assert_eq!(output.declaration.bytes, declared);
            assert_eq!(output.bytes, planned);
        }
    }

    fn planned_costs(
        engine: &Engine,
        graph: &Graph,
        context: Input<'_>,
        targets: &[usize],
        cache: Option<&mut Cache>,
    ) -> Vec<crate::render::allocation::NodeCost> {
        engine
            .start_graph(
                context,
                graph,
                targets,
                &mut Profile::default(),
                &mut Execution {
                    cache,
                    ..Default::default()
                },
                None,
            )
            .unwrap()
            .allocation_plan(&engine.gpu, graph, context)
            .unwrap()
    }

    #[test]
    #[ignore = "gpu originals"]
    fn black_tables_count_once_and_only_levels_are_released_at_calibration() {
        use crate::{nodes::sensor::calibration, render::allocation::Basis};

        let engine = Engine::new().unwrap();
        let source = Source::open(crate::test_originals().join("blue-parking-sign.x3f")).unwrap();
        let mut graph = Graph::default();
        let sensor = graph.add(Operation::Source, &[]).unwrap();
        graph.retain_for_session(sensor);
        let levels = graph
            .add(
                Operation::Black(calibration::black(&source.metadata).unwrap()),
                &[sensor],
            )
            .unwrap();
        let histogram = graph.named_output(levels, "black.histogram").unwrap();
        let calibrated = graph
            .add(
                Operation::Calibrate(
                    calibration::prepare(
                        &source.metadata,
                        "Sunlight",
                        crate::render::merrill_gains(&source.metadata, "Sunlight").unwrap(),
                    )
                    .unwrap(),
                ),
                &[sensor, levels],
            )
            .unwrap();
        let plan = |targets: &[usize], cache: Option<&mut Cache>| {
            planned_costs(&engine, &graph, Input::Source(&source), targets, cache)
        };
        let black = graph.outputs[levels].producer;
        let calibration = graph.outputs[calibrated].producer;
        for (targets, returned, temporary) in [
            (&[levels][..], 12, 49_280),
            (&[histogram][..], 49_152, 128),
            (&[levels, histogram][..], 49_164, 128),
        ] {
            let cost = plan(targets, None)[black];
            assert_eq!(cost.allocation.output_bytes, returned);
            assert_eq!(cost.allocation.temporary_bytes, temporary);
            assert_eq!(cost.basis, Basis::Audited);
        }
        let mut tables = engine
            .run_graph(
                Input::Source(&source),
                &graph,
                &[histogram, levels],
                &mut Profile::default(),
                &mut Execution::default(),
            )
            .unwrap();
        assert_eq!(tables[0].buffer.size(), 49_152);
        assert_eq!(tables[1].buffer.size(), 12);
        for targets in [&[calibrated][..], &[calibrated, histogram][..]] {
            let costs = plan(targets, None);
            assert_eq!(costs[black].basis, Basis::Learned);
            assert_eq!(costs[calibration].released_bytes, tables[1].buffer.size());
        }
        assert_eq!(
            plan(&[calibrated, levels], None)[calibration].released_bytes,
            0
        );

        // A previous checkpoint can still supply levels after it leaves the current roots.
        let mut cache = Cache::holding(&graph, vec![(levels, tables.pop().unwrap())]);
        let partial = plan(&[calibrated, histogram], Some(&mut cache));
        assert_eq!(partial[black].allocation.output_bytes, 49_152);
        assert_eq!(partial[calibration].released_bytes, 0);
    }

    fn blue_repair(extent: [u32; 2], active: bool) -> Operation {
        use crate::nodes::sensor::luma_cluster::{Cluster, Prepared};
        let clusters = if active {
            vec![Cluster {
                origin: [16, 16],
                extent: [1, 1],
                margin: 5,
                points: vec![[0, 0]],
            }]
        } else {
            vec![]
        };
        Operation::LumaClusters(Prepared::new(extent, clusters, 8).unwrap().into())
    }

    #[test]
    #[ignore = "gpu"]
    fn rewrite_charges_owned_capacity_and_copies_only_logical_bytes() {
        const MIB: u64 = 1 << 20;
        let engine = Engine::new().unwrap();
        let _reuse = engine.gpu.reuse_scope();
        let extent = [1024, 512];
        let mut image = rendered(&engine, extent, Space::CorrectedSensorRgb, &[4., 5., 6.]);
        let mut samples = [4_f32, 5., 6.].repeat(1024 * 512);
        samples[(16 * 1024 + 16) * 3 + 2] = 100.;
        image.buffer = engine
            .gpu
            .test_context()
            .upload("blue defect", &samples)
            .unwrap();
        let mut planes = Vec::new();
        for (active, keep) in [(false, false), (true, false), (true, true)] {
            engine.gpu.drop_spare();
            drop(engine.gpu.test_context().storage("spare", 3 * MIB).unwrap());
            let mut graph = Graph::default();
            let rgb = graph
                .add(
                    Operation::RenderedInput {
                        data: DataType::CorrectedSensorRgb,
                    },
                    &[],
                )
                .unwrap();
            let blue = graph
                .add(
                    crate::nodes::color::extract_blue::Prepared(extent).into(),
                    &[rgb],
                )
                .unwrap();
            let repair = graph.add(blue_repair(extent, active), &[blue]).unwrap();
            let targets = if keep {
                vec![repair, blue]
            } else {
                vec![repair]
            };
            let mut profile = Profile::new(Mode::Wall);
            let before = engine.gpu_activity();
            let results = engine
                .run_graph(
                    Input::Rendered(&image),
                    &graph,
                    &targets,
                    &mut profile,
                    &mut Execution::default(),
                )
                .unwrap();
            let output = &results[0].buffer;
            assert_eq!(output.size(), 2 * MIB);
            let copied = engine.gpu_activity().since(before).device_copy_bytes;
            assert_eq!(copied, if keep { output.size() } else { 0 });
            let pixels = engine.gpu.readback(output).unwrap();
            let learned = engine.gpu.learned("LumaClusters");
            if keep {
                let original = &results[1].buffer;
                assert_eq!(engine.gpu.readback(original).unwrap(), planes[0]);
                assert_eq!(pixels, planes[1]);
                assert_ne!(planes[0], planes[1]);
                assert_eq!(original.capacity(), 3 * MIB);
                assert!(!output.shares_storage(original));
                assert_eq!(profile.copies.len(), 1);
                assert_eq!(profile.copies[0].bytes, output.size());
                assert_eq!(
                    profile.copies[0].reason,
                    crate::profile::CopyReason::Requested
                );
            } else {
                planes.push(pixels);
                assert!(profile.copies.is_empty());
                assert_eq!(output.capacity(), 3 * MIB);
                assert_eq!(
                    learned.and_then(|m| m.output.at(output.size())),
                    active.then_some(output.capacity())
                );
            }
        }
    }

    #[test]
    #[ignore = "gpu"]
    fn forwarding_and_rewriting_require_matching_grid_and_length() {
        let engine = Engine::test_executor();
        let extent = [128, 64];
        let mut image = rendered(&engine, extent, Space::CorrectedSensorBlue, &[0.]);
        for (grid, expected) in [([64, 128], "extent"), (extent, "length")] {
            if grid == extent {
                image.buffer = engine
                    .gpu
                    .test_context()
                    .upload("extra sample", &vec![0_f32; 128 * 64 + 1])
                    .unwrap();
            }
            for active in [false, true] {
                let mut graph = Graph::default();
                let blue = graph
                    .add(
                        Operation::RenderedInput {
                            data: DataType::CorrectedSensorBlue,
                        },
                        &[],
                    )
                    .unwrap();
                let repair = graph.add(blue_repair(grid, active), &[blue]).unwrap();
                let err = engine
                    .run_graph(
                        Input::Rendered(&image),
                        &graph,
                        &[repair],
                        &mut Profile::default(),
                        &mut Execution::default(),
                    )
                    .err()
                    .unwrap();
                assert!(err.to_string().contains(expected), "{err}");
            }
        }
    }

    #[test]
    #[ignore = "gpu"]
    fn aliases_release_fresh_storage_once_and_cached_storage_never() {
        use crate::{color_space::ColorSpace, nodes::finish::tone::Tone};

        let engine = Engine::test_executor();
        let (image, mut graph, codes) = resumable_fixture(&engine);
        let context = Input::Rendered(&image);
        let space = ColorSpace::Srgb;
        let rgb = graph
            .add(
                Operation::LinearCodeRgb {
                    space,
                    white: 16384,
                },
                &[codes],
            )
            .unwrap();
        let alias = graph
            .add(
                Operation::ImageAlias {
                    data: DataType::LinearRgb(space),
                    output: "test.alias",
                    dehaze_basis: None,
                },
                &[rgb],
            )
            .unwrap();
        let detail = graph
            .add(
                Operation::SharpSignal(crate::nodes::finish::sharpen::SharpSignal {
                    space,
                    scale: 1.,
                }),
                &[rgb],
            )
            .unwrap();
        let tone = graph
            .add(
                Operation::Tone(Tone {
                    curve: vec![0.; 4096].into(),
                    exposure: 1.,
                    space,
                }),
                &[alias],
            )
            .unwrap();
        let released = |targets: &[usize], cache: Option<&mut Cache>| {
            let costs = planned_costs(&engine, &graph, context, targets, cache);
            [rgb, alias, detail, tone].map(|id| costs[graph.outputs[id].producer].released_bytes)
        };
        let mut values = engine
            .run_graph(
                context,
                &graph,
                &[codes],
                &mut Profile::default(),
                &mut Execution::default(),
            )
            .unwrap();
        let fresh = values.pop().unwrap();
        assert_eq!(
            released(&[tone, detail], None),
            [0, 0, 0, fresh.buffer.size()]
        );
        assert_eq!(released(&[tone, rgb], None), [0; 4]);
        let mut cache = Cache::holding(&graph, vec![(codes, fresh)]);
        assert_eq!(released(&[tone, detail], Some(&mut cache)), [0; 4]);
    }

    #[test]
    #[ignore = "gpu"]
    fn zero_sharpen_keeps_its_input_after_learning_a_nonzero_run() {
        use crate::{color_space::ColorSpace, nodes::finish::sharpen::SharpSignal};

        let engine = Engine::test_executor();
        let space = ColorSpace::Srgb;
        let image = rendered(&engine, [4, 4], Space::LinearRgb(space), &[1., 2., 3.]);
        let context = Input::Rendered(&image);
        let mut graph = Graph::default();
        let input = graph
            .add(
                Operation::RenderedInput {
                    data: DataType::LinearRgb(space),
                },
                &[],
            )
            .unwrap();
        let detail = graph
            .add(
                Operation::SharpSignal(SharpSignal { space, scale: 1. }),
                &[input],
            )
            .unwrap();
        let sharpened = graph
            .add(Operation::Sharpen { space, amount: 1. }, &[input, detail])
            .unwrap();
        let id = graph.outputs[sharpened].producer;
        engine
            .run_graph(
                context,
                &graph,
                &[sharpened],
                &mut Profile::default(),
                &mut Execution::default(),
            )
            .unwrap();
        assert!(engine
            .gpu
            .learned(graph.nodes[id].operation.kind())
            .is_some());
        graph.nodes[id].operation = Operation::Sharpen { space, amount: 0. };
        let costs = planned_costs(&engine, &graph, context, &[sharpened], None);
        assert_eq!(
            costs[id].allocation,
            super::super::allocation::GpuAllocation::default()
        );
        assert_eq!(costs[id].released_bytes, 4 * 4 * 4);
    }

    #[test]
    #[ignore = "gpu originals"]
    fn neutral_texture_extends_its_input_through_stitching() {
        use crate::render::recipes;

        let engine = Engine::test_executor();
        let source = Source::open(crate::test_originals().join("blue-parking-sign.x3f")).unwrap();
        let input = recipes::RecipeInput::Original(&source);
        let mut settings = Settings::new("Sunlight", "Standard");
        settings.parameters.working_scale = Scale::new(8).unwrap();
        settings.reconstruction = Some(crate::noise::Controls {
            chroma: 0,
            luminance: 0,
            detail_enabled: false,
            ..Default::default()
        });
        let mut graph = recipes::build_camera(
            &engine,
            input,
            &settings,
            &["final"],
            &mut Profile::default(),
            &mut Execution::default(),
        )
        .unwrap()
        .graph;
        let texture = graph
            .nodes
            .iter()
            .position(|node| matches!(node.operation, Operation::Texture { .. }))
            .unwrap();
        let tiles = graph.nodes[texture].inputs[0];
        let outputs = &graph.nodes[texture].outputs;
        use crate::nodes::color::texture::{CHANGE, LAYERS};
        assert_eq!(graph.outputs[outputs[LAYERS]].name, "texture.layers-tiles");
        let change = outputs[CHANGE];
        assert_eq!(graph.outputs[change].name, "texture.change");
        let stitch = graph
            .nodes
            .iter()
            .position(|node| matches!(node.operation, Operation::StitchLayers { .. }))
            .unwrap();
        let image = graph.nodes[stitch].outputs[0];
        graph.session_outputs.retain(|id| *id != tiles);
        let mut values = engine
            .run_graph(
                input.context(),
                &graph,
                &[tiles],
                &mut Profile::default(),
                &mut Execution::default(),
            )
            .unwrap();
        let mut cache = Cache::holding(&graph, vec![(tiles, values.pop().unwrap())]);
        let fresh = planned_costs(&engine, &graph, input.context(), &[image], None);
        assert_eq!(fresh[texture].released_bytes, 0);
        assert!(fresh[stitch].released_bytes > 0);
        for targets in [&[image][..], &[image, change][..]] {
            let hit = planned_costs(&engine, &graph, input.context(), targets, Some(&mut cache));
            let expected = if targets.contains(&change) {
                let extent = graph.extents(input.context().extent())[change];
                u64::from(extent[0]) * u64::from(extent[1]) * 4
            } else {
                0
            };
            assert_eq!(hit[texture].allocation.output_bytes, expected);
            assert_eq!(hit[texture].released_bytes, 0);
            assert_eq!(hit[stitch].released_bytes, 0);
        }
    }

    #[test]
    #[ignore = "gpu originals"]
    fn adaptive_fit_keeps_its_size_across_scales_and_releases_it_only_once() {
        use crate::render::{allocation::Basis, recipes, BaseResponse, PhotographicMethod};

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
        let node = graph
            .connect(prepared, "", |p| Ok([p.input.from(input)]))
            .unwrap();
        let restored = node.id(&node.ports.rgb).unwrap().index();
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
        let pool = Prepared::new([11, 6], 2, Scale::new(2).unwrap(), Signal::Mask).unwrap();
        let half = graph.add(pool.corrected().into(), &[mask]).unwrap();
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
        let pool = Prepared::new(extent, 2, Scale::new(2).unwrap(), Signal::Mask).unwrap();
        let half = graph.add(pool.corrected().into(), &[mask]).unwrap();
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
            let pool = Prepared::new(extent, 2, Scale::new(2).unwrap(), signal).unwrap();
            let pooled = graph.add(pool.corrected().into(), &[input]).unwrap();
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
    fn requesting_only_a_highlight_mask_releases_unrequested_planes() {
        // Isolate learned rates from earlier renders.
        let engine = Engine::new().unwrap();
        let extent = [96, 64];
        let image = rendered(
            &engine,
            extent,
            Space::CorrectedSensorRgb,
            &[1000., 15000., 3000.],
        );
        let (graph, rgb) = highlight_graph(extent, Some(true));
        let coverage = graph
            .named_output(rgb, "highlight-restoration.mask")
            .unwrap();
        let flags = graph
            .named_output(rgb, "highlight-restoration.recovery-flags")
            .unwrap();
        let render = |targets: &[usize], profile: &mut Profile| {
            engine
                .run_graph(
                    Input::Rendered(&image),
                    &graph,
                    targets,
                    profile,
                    &mut Execution::default(),
                )
                .unwrap()
        };
        let mask_only = |mask| {
            let mut profile = Profile::new(Mode::Wall);
            let result = render(&[mask], &mut profile);
            let node = profile
                .nodes
                .iter()
                .find(|node| node.operation == "HighlightRestoration")
                .unwrap();
            for output in &node.outputs {
                assert_eq!(output.published, output.requested_for_execution);
            }
            let buffer = &result[0].buffer;
            assert_eq!(node.memory_after_retirement.graph_bytes, buffer.capacity());
            let peak = profile.gpu_memory[0]
                .report
                .node(node.operation)
                .unwrap()
                .peak_bytes;
            let learned = engine.gpu.learned(node.operation).unwrap();
            let pixels = u64::from(extent[0]) * u64::from(extent[1]);
            assert_eq!(learned.output.at(buffer.size()), Some(buffer.capacity()));
            assert_eq!(learned.scratch.at(pixels), Some(peak - buffer.capacity()));
            engine.gpu.readback(buffer).unwrap()
        };
        let mask = mask_only(coverage);
        let full = render(&[rgb, coverage, flags], &mut Profile::default());
        assert_eq!(mask, engine.gpu.readback(&full[1].buffer).unwrap());
        assert_eq!(
            mask_only(flags),
            engine.gpu.readback(&full[2].buffer).unwrap()
        );
    }

    #[test]
    #[ignore = "gpu"]
    fn restoring_one_missing_mask_keeps_cached_rgb_and_the_other_mask() {
        let engine = Engine::test_executor();
        let extent = [10, 6];
        let image = rendered(
            &engine,
            extent,
            Space::CorrectedSensorRgb,
            &[1000., 15000., 3000.],
        );
        let (mut graph, rgb) = highlight_graph(extent, Some(true));
        let coverage = graph
            .named_output(rgb, "highlight-restoration.mask")
            .unwrap();
        let flags = graph
            .named_output(rgb, "highlight-restoration.recovery-flags")
            .unwrap();
        for id in [rgb, coverage, flags] {
            graph.retain_for_session(id);
        }
        for cached in [coverage, flags] {
            let mut cache = Cache::default();
            let mut execution = Execution {
                cache: Some(&mut cache),
                ..Default::default()
            };
            execution.plan(&graph, &[rgb, cached]).unwrap();
            let retained = engine
                .run_graph(
                    Input::Rendered(&image),
                    &graph,
                    &[rgb, cached],
                    &mut Profile::default(),
                    &mut execution,
                )
                .unwrap();
            let targets = [rgb, coverage, flags];
            execution.plan(&graph, &targets).unwrap();
            let mut profile = Profile::new(Mode::Wall);
            let results = engine
                .run_graph(
                    Input::Rendered(&image),
                    &graph,
                    &targets,
                    &mut profile,
                    &mut execution,
                )
                .unwrap();
            let node = profile
                .nodes
                .iter()
                .find(|node| node.operation == "HighlightRestoration")
                .unwrap();
            assert!(node.executed);
            assert!(node.completion_wait_ms.is_some());
            for (slot, id) in targets.into_iter().enumerate() {
                let hit = id == rgb || id == cached;
                let output = node.outputs.iter().find(|out| out.id == id).unwrap();
                assert_eq!(output.cached_available, hit);
                assert_eq!(output.published, !hit);
                if hit {
                    assert!(results[slot]
                        .buffer
                        .shares_storage(&retained[usize::from(id == cached)].buffer));
                }
            }
            let unpack = |value: &Value| {
                crate::nodes::sensor::byte_mask::unpack(
                    &engine.gpu.readback(&value.buffer).unwrap(),
                    extent,
                )
            };
            assert_eq!(unpack(&results[2]), vec![2; 60]);
            let coverage = unpack(&results[1]);
            assert_eq!(coverage[0], 0);
            assert_eq!(coverage[22], 255);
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
    fn prepared_nodes_reject_different_grids_even_at_equal_byte_lengths() {
        use crate::nodes::{color::code_gain, sensor::phase_extraction};

        let engine = Engine::test_executor();
        let extent = [13, 12];
        for [w, h] in [[12, 12], [26, 6]] {
            let gain = code_gain::Prepared::new([w, h], 2.).unwrap();
            let root = root_detail::Prepared::new([w, h], [0, 0, w, h], 0.001, 200, 1.).unwrap();
            let phases = phase_extraction::Params::new(w, h).unwrap().with_triplets();
            for (space, operation, message) in [
                (
                    Space::NormalizedCodeRgb,
                    Operation::CodeGain(gain),
                    "signed code gain extent mismatch",
                ),
                (
                    Space::LinearCodeRgb,
                    Operation::RootDetail(root),
                    "root detail extent mismatch",
                ),
                (
                    Space::SensorLayers,
                    Operation::PhaseExtraction(phases),
                    "phase extraction extent does not match source cells",
                ),
            ] {
                let image = rendered(&engine, extent, space, &[100., -40., 260.]);
                let mut graph = Graph::default();
                let input = graph
                    .add(Operation::RenderedInput { data: space.into() }, &[])
                    .unwrap();
                let target = graph.add(operation, &[input]).unwrap();
                let result = engine.run_graph(
                    Input::Rendered(&image),
                    &graph,
                    &[target],
                    &mut Profile::default(),
                    &mut Execution::default(),
                );
                let Err(error) = result else {
                    panic!("accepted {w} x {h} for {space:?} on {extent:?}")
                };
                assert_eq!(error.to_string(), message);
            }
        }
    }

    fn root_pair(engine: &Engine) -> (RenderedImage, Graph, [usize; 2]) {
        let extent = [8, 8];
        let mut image = rendered(engine, extent, Space::LinearCodeRgb, &[100., -40., 260.]);

        image.description.view_baked = true;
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
        let pair = graph
            .connect(prepared, "", |p| Ok([p.input.from(input)]))
            .unwrap();
        let targets = [
            pair.id(&pair.ports.rgb).unwrap().index(),
            pair.id(&pair.ports.detail).unwrap().index(),
        ];
        (image, graph, targets)
    }

    #[test]
    #[ignore = "gpu"]
    fn sibling_restart_eviction_follows_consumer_order() {
        let engine = Engine::test_executor();
        let (image, mut graph, targets) = root_pair(&engine);
        let detail = crate::nodes::finish::signed_response::prepare_linear_detail(0.5).unwrap();
        let end = graph
            .add(Operation::SignedLinearDetail(detail), &targets)
            .unwrap();
        let mut cache = Cache::default();
        let mut execution = Execution {
            cache: Some(&mut cache),
            ..Default::default()
        };
        execution.plan(&graph, &[end]).unwrap();
        // The scheduler creates a fresh execution on each tick.
        let mut execution = Execution {
            cache: Some(&mut cache),
            ..Default::default()
        };
        engine
            .run_graph(
                Input::Rendered(&image),
                &graph,
                &[end],
                &mut Profile::default(),
                &mut execution,
            )
            .unwrap();
        cache.commit(false, Some(1));
        cache.drop_restart_input().unwrap();
        let execution = Execution {
            cache: Some(&mut cache),
            ..Default::default()
        };
        assert!(!execution.can_reuse(&graph, targets[0]));
        assert!(execution.can_reuse(&graph, targets[1]));
    }

    #[test]
    #[ignore = "gpu"]
    fn partial_cache_hits_preserve_either_output_and_publish_only_the_missing_one() {
        let engine = Engine::test_executor();
        let (image, graph, targets) = root_pair(&engine);
        check_partial_hits(&engine, Input::Rendered(&image), graph, targets);
    }

    #[test]
    #[ignore = "gpu"]
    fn phase_extraction_keeps_either_grid_on_a_partial_hit() {
        use crate::nodes::sensor::phase_extraction::Params;

        let engine = Engine::test_executor();
        let source = crate::render::quattro_tests::source();
        for params in [
            Params::new(3, 2).unwrap(),
            Params::calibrated(3, 2, 2048, 0.5, 14300.).unwrap(),
        ] {
            let mut graph = Graph::default();
            let cells = graph
                .add(Operation::SourcePhaseCells { extent: [3, 2] }, &[])
                .unwrap();
            let pair = graph
                .connect(params, "", |p| Ok([p.input.from(cells)]))
                .unwrap();
            let targets = [
                pair.id(&pair.ports.rgb).unwrap().index(),
                pair.id(&pair.ports.blue).unwrap().index(),
            ];
            check_partial_hits(&engine, Input::Source(&source), graph, targets);
        }
    }

    fn check_partial_hits(
        engine: &Engine,
        input: Input<'_>,
        mut graph: Graph,
        targets: [usize; 2],
    ) {
        let operation = graph.nodes[graph.outputs[targets[0]].producer]
            .operation
            .kind();
        let fresh = engine
            .run_graph(
                input,
                &graph,
                &targets,
                &mut Profile::default(),
                &mut Execution::default(),
            )
            .unwrap();
        if let Input::Rendered(image) = input {
            for value in &fresh {
                assert_eq!(
                    value.description.unwrap().view_baked,
                    image.description.view_baked
                );
            }
        }
        for &target in &targets {
            graph.retain_for_session(target);
        }
        for (targets, expected) in [
            (targets, [&fresh[0], &fresh[1]]),
            ([targets[1], targets[0]], [&fresh[1], &fresh[0]]),
        ] {
            for (cached_slot, &cached) in targets.iter().enumerate() {
                let mut cache = Cache::default();
                let mut execution = Execution {
                    cache: Some(&mut cache),
                    ..Default::default()
                };
                execution.plan(&graph, &[cached]).unwrap();
                let retained = engine
                    .run_graph(
                        input,
                        &graph,
                        &[cached],
                        &mut Profile::default(),
                        &mut execution,
                    )
                    .unwrap()
                    .remove(0);
                execution.plan(&graph, &targets).unwrap();
                let mut profile = Profile::new(Mode::Wall);
                let results = engine
                    .run_graph(input, &graph, &targets, &mut profile, &mut execution)
                    .unwrap();
                assert!(retained.buffer.shares_storage(&results[cached_slot].buffer));
                for (expected, actual) in expected.iter().zip(&results) {
                    assert_eq!(expected.description, actual.description);
                    assert_eq!(
                        engine.gpu.readback(&expected.buffer).unwrap(),
                        engine.gpu.readback(&actual.buffer).unwrap()
                    );
                }
                let observation = profile
                    .nodes
                    .iter()
                    .find(|node| node.operation == operation)
                    .unwrap();
                assert!(observation.executed);
                assert_eq!(observation.outputs.len(), 2);
                for output in &observation.outputs {
                    assert!(output.required);
                    assert_eq!(output.cached_available, output.id == cached);
                    assert_eq!(output.requested_for_execution, output.id != cached);
                    assert_eq!(output.published, output.id != cached);
                }
            }
        }
    }
}
