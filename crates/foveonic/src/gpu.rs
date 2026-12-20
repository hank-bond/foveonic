//! Owns the GPU device, compute kernels, buffer uploads, and export readback.

use crate::profile::{Profile, Timing};
use crate::source::Result;
#[cfg(test)]
use wgpu::util::DeviceExt;

#[derive(Debug)]
struct DiagnosticError {
    message: String,
    cause: Box<dyn std::error::Error + Send + Sync>,
}
impl std::fmt::Display for DiagnosticError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}
impl std::error::Error for DiagnosticError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(self.cause.as_ref())
    }
}

/// How many recent stage names a device-loss report carries.
const RECENT_STAGES: usize = 4;
/// The stages most recently submitted, newest last. A lost device reports no
/// operation, so its report names these instead.
static RECENT: crate::platform::sync::Mutex<[&str; RECENT_STAGES]> =
    crate::platform::sync::Mutex::new([""; RECENT_STAGES]);

/// Sensor widening runs one invocation per code. This is the workgroup
/// declared in sensor_widen.wgsl, which a kernel test checks.
const SENSOR_WIDEN_WORKGROUP: u32 = 256;
/// Workgroups per dispatch row, below the 65,535 per-dimension limit. A full
/// Merrill frame takes a few dozen rows.
const SENSOR_WIDEN_ROW_GROUPS: u32 = 4096;
const PACKED_SENSOR_LABEL: &str = "Packed sensor codes";
/// A resolved timestamp query.
const TIMESTAMP_BYTES: u64 = 8;
/// Copy usage lets wgpu clear storage and lets one image initialize another.
const STORAGE_USAGE: wgpu::BufferUsages = wgpu::BufferUsages::STORAGE
    .union(wgpu::BufferUsages::COPY_SRC)
    .union(wgpu::BufferUsages::COPY_DST);

/// Bytes `Gpu::upload_sensor` sends: Float32 samples as they are, 16-bit codes
/// packed two to a word.
pub(crate) fn sensor_upload_bytes(samples: &crate::source::SensorSamples) -> Option<u64> {
    let bytes = match samples {
        crate::source::SensorSamples::Float(values) => values.len().checked_mul(4)?,
        _ => samples.len().checked_mul(2)?.next_multiple_of(4),
    };
    u64::try_from(bytes).ok()
}

pub(crate) fn submitted_stage(stage: &'static str) {
    let mut recent = RECENT
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    recent.rotate_left(1);
    recent[RECENT_STAGES - 1] = stage;
}

/// The stages most recently submitted to the GPU, oldest first.
pub fn recent_stages() -> Vec<&'static str> {
    let recent = RECENT
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    recent
        .iter()
        .copied()
        .filter(|stage| !stage.is_empty())
        .collect()
}

fn failure(
    phase: &str,
    error: Box<dyn std::error::Error + Send + Sync>,
    details: serde_json::Value,
) -> Box<dyn std::error::Error + Send + Sync> {
    crate::support::reported_error(
        "gpu",
        error,
        crate::support::OperationContext {
            component: Some("GPU".into()),
            phase: Some(phase.into()),
            settings: Some(details),
            ..Default::default()
        },
    )
}

// Use the test harness so a lifetime investigation adds no work to app builds.
macro_rules! trace_buffers {
    ($($arg:tt)*) => {
        #[cfg(test)]
        $crate::gpu::test_trace("buffers", format_args!($($arg)*));
    };
}
pub(crate) use trace_buffers;

mod attribution;
mod completion;
mod context;
mod device_memory;
mod diagnostics;
mod field;
#[cfg(test)]
pub(crate) use field::modules as color_field_modules;
mod kernels;
mod ledger;
mod pipelines;
#[cfg(test)]
mod reflection;
#[cfg(feature = "test-support")]
pub use ledger::live_devices;
pub use ledger::SubmissionId;
use ledger::{Operation, Work};
mod scheduling;
pub(crate) use scheduling::Tick;
mod storage;
pub use attribution::{MemoryReport, MemoryWindow, Owner, OwnerBytes};
pub(crate) use attribution::{NodeMemory, RunBytes};
pub(crate) use context::{Context, DeclaredOutput};
pub use device_memory::{DeviceMemory, MemoryPool};

pub use kernels::Kernel;
pub(crate) use kernels::{bindings, shader};
pub(crate) use storage::{Binding, ReadGuard, ReuseScope, SpareRelease, WriteGuard};

/// The device's memory now: the engine's GPU limit and what is used.
#[derive(Clone, Copy, Debug)]
pub struct GpuMemoryNow {
    /// Whether CPU and GPU memory count as one total, decided when the
    /// device was made.
    pub pool: MemoryPool,
    pub limit_bytes: u64,
    pub used_bytes: u64,
    /// The part of `used_bytes` the engine released that its submitted
    /// work still uses. It is free once that work retires.
    pub in_flight_bytes: u64,
}

/// The GPU work one job has submitted on a shared executor: its first and
/// last submissions. A job waits for its own work only. Dropping this before
/// `retire` waits too, so a job that ends early, by an error or a panic,
/// releases no storage its submitted work still uses.
pub(crate) struct OwnWork {
    ledger: std::sync::Arc<ledger::Ledger>,
    /// The first submission the unretired work can have made, and its last.
    first: Option<SubmissionId>,
    last: Option<SubmissionId>,
    /// The executor's tier. A wait is held by the tier of the work that
    /// waits, which can outrank the work it waits for.
    tier: std::sync::Arc<crate::platform::sync::Mutex<crate::priority::Priority>>,
}

/// GPU work did not run to completion, so its results cannot be used. On
/// macOS the system aborts command buffers under GPU contention.
#[derive(Debug)]
pub struct WorkFailed;

impl std::fmt::Display for WorkFailed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("GPU work did not run to completion")
    }
}

impl std::error::Error for WorkFailed {}

/// Whether `error` came from GPU work that did not run to completion.
pub(crate) fn work_failed(error: &(dyn std::error::Error + 'static)) -> bool {
    std::iter::successors(Some(error), |error| error.source()).any(|error| error.is::<WorkFailed>())
}

impl OwnWork {
    /// Run `work` on the executor, recording what it submits as this job's.
    pub(crate) fn record<T>(&mut self, gpu: &Gpu, work: impl FnOnce() -> T) -> T {
        let before = gpu.last_submission();
        let next = self.ledger.next_submission();
        let result = work();
        let after = gpu.last_submission();
        if after != before {
            self.last = after;
            self.first.get_or_insert(next);
        }
        result
    }

    pub(crate) fn last(&self) -> Option<SubmissionId> {
        self.last
    }

    /// Wait for the job's work to finish. Fails if any submission from its
    /// first to its last failed: other executors' submissions lie between
    /// them, so one of theirs failing fails this job too.
    pub(crate) fn retire(&mut self) -> Result<()> {
        let (Some(first), Some(last)) = (self.first, self.last) else {
            return Ok(());
        };
        let mut waiter = self.ledger.waiter(tier(&self.tier));
        self.ledger.wait_until(last, "own-work", &mut waiter)?;
        self.first = None;
        self.last = None;
        if self.ledger.books().failed_within(first, last) {
            return Err(failure(
                "submitted-work-failed",
                Box::new(WorkFailed),
                serde_json::Value::Null,
            ));
        }
        Ok(())
    }
}

/// The tier of the calling thread's work on an executor: its priority
/// context's, else the executor's own.
fn tier(
    executor: &crate::platform::sync::Mutex<crate::priority::Priority>,
) -> crate::priority::Priority {
    crate::priority::context()
        .map_or_else(|| *executor.lock().unwrap(), |context| context.priority())
}

impl Drop for OwnWork {
    fn drop(&mut self) {
        let _ = self.retire();
    }
}

#[derive(Clone)]
struct TracePass {
    label: &'static str,
    submission: u64,
    context: Option<crate::diagnostics::Context>,
}

#[derive(Default)]
pub(crate) struct GpuTrace {
    query: Option<wgpu::QuerySet>,
    _query_charge: Option<attribution::Charge>,
    passes: Vec<TracePass>,
    capture: Option<std::sync::Arc<diagnostics::CaptureTrace>>,
    finished: std::cell::Cell<bool>,
    legacy: bool,
    omitted: u32,
    maximum_passes: u32,
}

impl GpuTrace {
    /// Timestamp owners have separate device/readback lifetimes and no audited
    /// allocation contract. An ordinary trace owns only its pass-vector heap.
    pub(crate) fn account(&self, retained: &mut crate::recipe::RetainedBytes) -> Option<()> {
        if self.query.is_some() || self.capture.is_some() {
            return None;
        }
        retained.add_bytes(self.passes.capacity() * size_of::<TracePass>());
        Some(())
    }

    pub(crate) fn len(&self) -> usize {
        self.passes.len()
    }

    fn writes(&mut self, kernel: Kernel) -> Option<wgpu::ComputePassTimestampWrites<'_>> {
        let query = self.query.as_ref()?;
        let index = self.passes.len() as u32 * 2;
        if !self.legacy && self.passes.len() >= self.maximum_passes as usize {
            self.omitted += 1;
            return None;
        }
        self.passes.push(TracePass {
            label: kernel.label(),
            submission: 0,
            context: crate::diagnostics::current_context(),
        });
        Some(wgpu::ComputePassTimestampWrites {
            query_set: query,
            beginning_of_pass_write_index: Some(index),
            end_of_pass_write_index: Some(index + 1),
        })
    }

    fn submitted(&mut self, first: usize, submission: u64) {
        for pass in &mut self.passes[first..] {
            pass.submission = submission;
        }
    }
}

/// wgpu's DX12 allocator takes this as its block size for image buffers and
/// uses half of it for host-visible memory. The first is its default. The
/// second is twice its default.
pub(crate) const DX12_MEMORY_BLOCK_BYTES: u64 = 256 << 20;

/// The allocator settings processing uses, for whoever creates the device.
/// On DX12 an upload passes through host-visible memory, and one larger than
/// a block gets a heap of its own, created and destroyed on every fresh
/// render. An 88 MB Merrill sensor did not fit the default 64 MiB block. The
/// larger block holds about 64 MiB more at idle. Vulkan uses wgpu's smallest
/// blocks: with its default 128-256 MiB blocks the core GPU tests peaked
/// 0.7 GB higher and ran out of memory on a 6 GB RTX 3050, while the small
/// blocks peaked below wgpu 25. They slow small edits only when the buffer
/// pool frees its spare between renders and the next edit allocates again.
/// Metal has no such allocator.
pub fn memory_hints(adapter: &wgpu::AdapterInfo) -> wgpu::MemoryHints {
    match adapter.backend {
        wgpu::Backend::Dx12 => wgpu::MemoryHints::Manual {
            suballocated_device_memory_block_size: DX12_MEMORY_BLOCK_BYTES..DX12_MEMORY_BLOCK_BYTES,
        },
        wgpu::Backend::Vulkan => wgpu::MemoryHints::MemoryUsage,
        _ => wgpu::MemoryHints::Performance,
    }
}

/// The optional features processing uses, for whoever creates the device.
/// Timestamp queries serve diagnostic captures.
pub fn device_features(supported: wgpu::Features) -> wgpu::Features {
    supported & wgpu::Features::TIMESTAMP_QUERY
}

/// Keep Windows GUI and headless processing on the packaged DX12 compiler, and a
/// browser on WebGPU, which the engine's compute needs.
pub fn instance_descriptor() -> wgpu::InstanceDescriptor {
    #[cfg(windows)]
    {
        wgpu::InstanceDescriptor {
            backends: wgpu::Backends::DX12,
            backend_options: wgpu::BackendOptions {
                dx12: wgpu::Dx12BackendOptions {
                    shader_compiler: wgpu::Dx12Compiler::default_dynamic_dxc(),
                    ..Default::default()
                },
                ..Default::default()
            },
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        }
    }
    #[cfg(browser)]
    {
        wgpu::InstanceDescriptor {
            backends: wgpu::Backends::BROWSER_WEBGPU,
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        }
    }
    #[cfg(not(any(windows, browser)))]
    {
        wgpu::InstanceDescriptor::new_without_display_handle()
    }
}

// Opt-in test output survives a native crash before libtest reports the result.
#[cfg(test)]
pub(crate) fn test_trace(phase: &str, details: std::fmt::Arguments<'_>) {
    static MODE: crate::platform::sync::OnceLock<String> = crate::platform::sync::OnceLock::new();
    let mode = MODE.get_or_init(|| std::env::var("FOVEONIC_GPU_TEST_TRACE").unwrap_or_default());
    if mode == "buffers" || (mode == "1" && phase != "buffers") {
        let thread = crate::platform::thread::current();
        eprintln!(
            "FOVEONIC_GPU_TEST_TRACE thread={:?} phase={phase} {details}",
            thread.name().unwrap_or("unnamed")
        );
    }
}

/// Workgroups of the stalling kernel: enough to occupy every core.
#[cfg(test)]
const STALL_WORKGROUPS: u32 = 1024;

/// Encode a kernel whose every invocation loops `iterations` times on a
/// value the compiler cannot fold away.
#[cfg(test)]
fn encode_stall(device: &wgpu::Device, encoder: &mut wgpu::CommandEncoder, iterations: u32) {
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("Test stall"),
        source: wgpu::ShaderSource::Wgsl(
            "@group(0) @binding(0) var<storage, read_write> data: array<u32>;
            @compute @workgroup_size(64)
            fn main(@builtin(global_invocation_id) id: vec3<u32>) {
                var x = id.x;
                for (var i = 0u; i < data[0]; i++) { x = x * 1664525u + 1013904223u; }
                if (x == 0xffffffffu) { data[1] = x; }
            }"
            .into(),
        ),
    });
    let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some("Test stall"),
        layout: None,
        module: &module,
        entry_point: Some("main"),
        compilation_options: Default::default(),
        cache: None,
    });
    let data = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("Test stall"),
        contents: bytemuck::cast_slice(&[iterations, 0]),
        usage: wgpu::BufferUsages::STORAGE,
    });
    let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("Test stall"),
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: data.as_entire_binding(),
        }],
    });
    let mut pass = encoder.begin_compute_pass(&Default::default());
    pass.set_pipeline(&pipeline);
    pass.set_bind_group(0, &bind_group, &[]);
    pass.dispatch_workgroups(STALL_WORKGROUPS, 1, 1);
}

pub struct Gpu {
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pipelines: std::sync::Arc<[crate::platform::sync::OnceLock<wgpu::ComputePipeline>]>,
    field: std::sync::Arc<
        crate::platform::sync::OnceLock<
            std::result::Result<field::FieldKernels, field::CompilationFailure>,
        >,
    >,
    #[cfg(test)]
    shader_checks: Vec<pipelines::ShaderChecks>,
    pub adapter_name: String,
    activity: crate::platform::sync::Mutex<crate::profile::GpuActivity>,
    /// Every engine submission on the device, shared by its executors.
    ledger: std::sync::Arc<ledger::Ledger>,
    /// This executor's latest submission.
    last: crate::platform::sync::Mutex<Option<SubmissionId>>,
    /// The tier of the scheduler's current tick. Work run through the
    /// priority gate states its tier there instead.
    tier: std::sync::Arc<crate::platform::sync::Mutex<crate::priority::Priority>>,
    diagnostics: std::sync::Arc<diagnostics::DeviceDiagnostics>,
    /// How CPU and GPU memory count on this device, decided when it was made.
    pool: MemoryPool,
    recycler: std::sync::Arc<storage::Recycler>,
    uploads: std::sync::Arc<storage::UploadCache>,
    /// Every resource the engine holds on the device, by owner.
    attribution: std::sync::Arc<attribution::Attribution>,
    gate: std::sync::Arc<crate::priority::Gate>,
    #[cfg(test)]
    observed: std::sync::Arc<scheduling::Observed>,
    /// Tests make this many allocations fail as if GPU memory were full.
    #[cfg(test)]
    pub(crate) failing_allocations: std::sync::atomic::AtomicU32,
    /// Tests report this pool and device memory instead of the device's.
    #[cfg(test)]
    reported_memory:
        std::sync::Arc<crate::platform::sync::Mutex<Option<(MemoryPool, DeviceMemory)>>>,
    /// Tests make an allocation fail, as a full device would, when what the
    /// engine holds and has in flight would exceed this many bytes.
    #[cfg(any(test, feature = "test-support"))]
    capacity: std::sync::Arc<crate::platform::sync::Mutex<Option<u64>>>,
    /// Tests make the device's next submission, from any executor, also run
    /// a kernel of this many iterations per invocation, long enough for the
    /// driver to abort the command buffer.
    #[cfg(test)]
    stalling_submission: std::sync::Arc<crate::platform::sync::Mutex<Option<u32>>>,
}

/// A texture for showing an image, and its charge.
pub(crate) struct DisplayTexture {
    pub(crate) texture: wgpu::Texture,
    _charge: attribution::Charge,
}

/// An upload's host memory. Dropping it queues the copy, which goes with
/// the next submission, and its staging stays counted until that retires.
pub(crate) struct Staged {
    // Fields drop in order: the view queues the copy before the charge
    // waits for a submission to carry it.
    view: wgpu::QueueWriteBufferView,
    _charge: attribution::Charge,
}

impl std::ops::Deref for Staged {
    type Target = wgpu::QueueWriteBufferView;
    fn deref(&self) -> &Self::Target {
        &self.view
    }
}

impl std::ops::DerefMut for Staged {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.view
    }
}

/// GPU memory was full when creating a resource. The scheduler frees cache
/// and spare storage and retries the render once before failing it. A
/// failure the user may report names what asked, for how much, and how full
/// the device was.
#[derive(Debug)]
pub struct OutOfGpuMemory {
    owner: Owner,
    label: String,
    bytes: u64,
    /// What the device reported this process using, or where it reports no
    /// usage, what the engine held and had in flight.
    used_bytes: u64,
    /// The driver's budget for this process. Drivers have refused
    /// allocations a few hundred MiB under it.
    budget_bytes: Option<u64>,
    /// The device's size, reported where there is no budget.
    size_bytes: Option<u64>,
}
impl std::fmt::Display for OutOfGpuMemory {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mib = |bytes: u64| bytes.div_ceil(1 << 20);
        write!(f, "not enough GPU memory for {}", self.label)?;
        // Outputs are allocated under their node's run, and the label names the output.
        let owner = self.owner.node().unwrap_or(self.owner.category());
        write!(f, " ({owner})")?;
        write!(
            f,
            ": {} MiB requested with {} MiB in use",
            mib(self.bytes),
            mib(self.used_bytes)
        )?;
        match (self.budget_bytes, self.size_bytes) {
            (Some(budget), _) => write!(f, " of the device's {} MiB budget", mib(budget))?,
            (None, Some(size)) => write!(f, " of the device's {} MiB", mib(size))?,
            (None, None) => {}
        }
        Ok(())
    }
}
impl std::error::Error for OutOfGpuMemory {}

impl Gpu {
    /// The priority order this device's work follows. Everything that
    /// shares the device shares it, so a motion holds all of their GPU work.
    pub fn priority(&self) -> std::sync::Arc<crate::priority::Gate> {
        self.gate.clone()
    }

    /// Create a resource of `bytes` charged to `owner`, returning
    /// `OutOfGpuMemory` instead of reaching the device's uncaptured-error
    /// handler when GPU memory is full. wgpu 28 and later never place
    /// GPU-only resources in system memory on Vulkan.
    fn allocate<T>(
        &self,
        owner: Owner,
        label: &str,
        bytes: u64,
        create: impl FnOnce(&wgpu::Device) -> T,
    ) -> Result<(T, attribution::Charge)> {
        let out_of_memory = || -> Result<(T, attribution::Charge)> {
            let (_, device) = self.device_memory();
            Err(Box::new(OutOfGpuMemory {
                owner,
                label: label.into(),
                bytes,
                used_bytes: device.usage_bytes.unwrap_or_else(|| self.counted_bytes()),
                budget_bytes: device.budget_bytes,
                size_bytes: device.size_bytes,
            }))
        };
        // fetch_update remains available on the workspace minimum Rust version.
        #[cfg(test)]
        #[allow(deprecated)]
        if self
            .failing_allocations
            .fetch_update(
                std::sync::atomic::Ordering::Relaxed,
                std::sync::atomic::Ordering::Relaxed,
                |left| left.checked_sub(1),
            )
            .is_ok()
        {
            return out_of_memory();
        }
        #[cfg(any(test, feature = "test-support"))]
        {
            let capacity = *self.capacity.lock().expect("device capacity");
            if capacity.is_some_and(|capacity| self.counted_bytes() + bytes > capacity) {
                return out_of_memory();
            }
        }
        let scope = self.device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
        let resource = create(&self.device);
        match crate::platform::block_on(scope.pop()) {
            None => Ok((resource, self.attribution.charge(owner, bytes))),
            Some(_) => out_of_memory(),
        }
    }

    /// A texture for showing an image, charged to the display at wgpu's
    /// estimate of its size.
    pub(crate) fn display_texture(
        &self,
        descriptor: &wgpu::TextureDescriptor<'_>,
    ) -> Result<DisplayTexture> {
        let label = descriptor.label.unwrap_or("Display texture");
        let bytes = descriptor.theoretical_memory_footprint();
        let (texture, charge) = self.allocate(Owner::Display, label, bytes, |device| {
            device.create_texture(descriptor)
        })?;
        Ok(DisplayTexture {
            texture,
            _charge: charge,
        })
    }

    /// The most GPU memory a node kind took for its size, once one of its
    /// runs on this device has finished.
    pub(crate) fn learned(&self, kind: &str) -> Option<attribution::NodeMemory> {
        self.attribution.learned(kind)
    }

    /// Open a window over which the device's GPU memory is reported by owner.
    pub(crate) fn memory_window(&self) -> MemoryWindow {
        self.attribution.open_window(self.pool)
    }

    #[cfg(test)]
    pub(crate) fn memory_totals(&self) -> attribution::Totals {
        self.attribution.totals()
    }

    /// Buffers the device holds, counted by wgpu itself: an independent
    /// check that every buffer is charged. wgpu counts only with its
    /// `counters` feature, which the crate's dev-dependencies enable.
    #[cfg(test)]
    pub(crate) fn live_buffers(&self) -> isize {
        self.device.get_internal_counters().hal.buffers.read()
    }

    /// The engine's GPU limit and what the device holds now, read live so
    /// the limit follows a driver budget that shrinks when other programs
    /// take memory. Metal's budget is fixed, so there only usage moves. What
    /// the engine does not hold, such as the GUI's textures and driver
    /// memory, counts as used. Spare storage and cached uploads do not, as
    /// they do not count against the target: the next render allocates out
    /// of them, so counting them would release storage only to allocate it
    /// again. Where the device reports no usage, what the engine holds and
    /// has in flight stands in. `None` where the device reports neither a
    /// budget nor a size and the build sets no fixed limit.
    pub(crate) fn memory_now(&self) -> Option<GpuMemoryNow> {
        let (pool, device) = self.device_memory();
        let limit_bytes = device.limit_bytes()?;
        let (held, in_flight_bytes) = self.attribution.now();
        let used_bytes = device.usage_bytes.unwrap_or(held + in_flight_bytes);
        Some(GpuMemoryNow {
            pool,
            limit_bytes,
            used_bytes: used_bytes.saturating_sub(self.kept_for_reuse_bytes()),
            in_flight_bytes,
        })
    }

    /// The device's pool and what it reports about its memory now.
    fn device_memory(&self) -> (MemoryPool, DeviceMemory) {
        #[cfg(test)]
        if let Some(reported) = *self.reported_memory.lock().expect("reported memory") {
            return reported;
        }
        (self.pool, device_memory::read(&self.device))
    }

    /// Make allocations fail once what the engine holds and has in flight
    /// would exceed `capacity`, on every executor of the device.
    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn limit_capacity(&self, capacity: Option<u64>) {
        *self.capacity.lock().expect("device capacity") = capacity;
    }

    /// What the engine holds and has in flight on the device now.
    pub(crate) fn counted_bytes(&self) -> u64 {
        let (held, in_flight) = self.attribution.now();
        held + in_flight
    }

    /// Report `pool` and `memory` instead of the device's, on every executor of it.
    #[cfg(test)]
    pub(crate) fn report_memory(&self, pool: MemoryPool, memory: DeviceMemory) {
        *self.reported_memory.lock().expect("reported memory") = Some((pool, memory));
    }

    /// Record the device's memory now as trace counters: what the engine
    /// holds, what it released that is still in flight, and the device's numbers.
    pub(crate) fn trace_memory(&self) {
        use crate::diagnostics::{counter, Category::Memory};
        let (held, in_flight) = self.attribution.now();
        counter(Memory, "gpu_memory.held_bytes", held as f64);
        counter(Memory, "gpu_memory.in_flight_bytes", in_flight as f64);
        let (_, device) = self.device_memory();
        if let Some(untracked) = device.untracked(held + in_flight) {
            counter(Memory, "gpu_memory.untracked_bytes", untracked as f64);
        }
        for (name, value) in [
            ("gpu_memory.device_size_bytes", device.size_bytes),
            ("gpu_memory.device_budget_bytes", device.budget_bytes),
            ("gpu_memory.device_usage_bytes", device.usage_bytes),
            ("gpu_memory.others_bytes", device.others_bytes()),
            ("gpu_memory.limit_bytes", device.limit_bytes()),
        ] {
            if let Some(value) = value {
                counter(Memory, name, value as f64);
            }
        }
    }

    /// Host memory the GPU copies into all of `buffer` before the next
    /// submission; none for an empty buffer. It is not zeroed, so write all
    /// of it. Uploads never map their buffer: wgpu zeroes a mapping while it
    /// holds the device lock a display frame's present needs, which stopped
    /// the display for seconds under memory pressure.
    fn stage(&self, label: &str, buffer: &wgpu::Buffer) -> Result<Option<Staged>> {
        let Some(size) = wgpu::BufferSize::new(buffer.size()) else {
            return Ok(None);
        };
        // `allocate` reports running out of memory; wgpu returns none only
        // for an invalid write or a lost device, which a retry cannot fix.
        let (staged, charge) = self.allocate(Owner::UploadStaging, label, size.get(), |_| {
            self.queue.write_buffer_with(buffer, 0, size)
        })?;
        Ok(Some(Staged {
            view: staged.ok_or("staging an upload failed")?,
            _charge: charge.into_staged(),
        }))
    }
    /// Keep storage released from now on as spare for later requests.
    pub(crate) fn reuse_scope(&self) -> ReuseScope {
        self.recycler.scope()
    }

    /// Free all spare storage and cached read-only uploads now.
    #[cfg(test)]
    pub(crate) fn drop_spare(&self) {
        // Clear cached uploads before draining the recycler so any recyclable upload returns and drops.
        self.uploads.clear();
        self.recycler.drop_spare();
    }

    #[cfg(test)]
    pub(crate) fn spare_bytes(&self) -> u64 {
        self.recycler.spare_bytes()
    }

    #[cfg(test)]
    pub(crate) fn observed(&self) -> &scheduling::Observed {
        &self.observed
    }

    /// Free spare and cached uploads, oldest first, until at most `keep`
    /// bytes of them remain. Spare goes before uploads, which are small and
    /// cost a rebuild to replace.
    pub(crate) fn trim_kept_for_reuse(&self, keep: u64, reason: SpareRelease) {
        self.recycler
            .trim_to(keep.saturating_sub(self.uploads.bytes()), reason);
        if self.kept_for_reuse_bytes() > keep {
            self.uploads.trim_to(keep);
            // A dropped upload's storage can return as spare.
            self.recycler
                .trim_to(keep.saturating_sub(self.uploads.bytes()), reason);
        }
    }

    /// Resident storage kept only to make later work cheaper: spare buffers
    /// and cached read-only uploads. Trimming memory frees what does not fit.
    pub(crate) fn kept_for_reuse_bytes(&self) -> u64 {
        self.recycler.spare_bytes() + self.uploads.bytes()
    }

    /// Record the job's own work: see [`OwnWork`].
    pub(crate) fn own_work(&self) -> OwnWork {
        OwnWork {
            ledger: self.ledger.clone(),
            first: None,
            last: None,
            tier: self.tier.clone(),
        }
    }

    /// This executor's latest submission.
    pub fn last_submission(&self) -> Option<SubmissionId> {
        *self.last.lock().unwrap()
    }

    /// Wait until the submission and everything before it have finished.
    pub(crate) fn wait_until(&self, id: SubmissionId, reason: &'static str) -> Result<()> {
        let mut waiter = self.ledger.waiter(self.tier());
        self.ledger.wait_until(id, reason, &mut waiter)
    }

    /// The scheduler states the tier of the tick it runs next.
    pub(crate) fn set_tier(&self, tier: crate::priority::Priority) {
        *self.tier.lock().unwrap() = tier;
    }

    /// The tier of this executor's work. Admission, waits and motion holds
    /// all use this one.
    fn tier(&self) -> crate::priority::Priority {
        tier(&self.tier)
    }

    /// Make the submission `ahead` of the next one on this device fail when
    /// it completes, as an aborted command buffer does, counting the next as one.
    #[cfg(all(test, macos))]
    pub(crate) fn fail_submission(&self, ahead: u64) {
        // SAFETY: the raw queue is only asked to mark a later submission.
        unsafe { self.queue.as_hal::<wgpu::hal::api::Metal>() }
            .expect("a Metal queue")
            .fail_submission(ahead);
    }

    /// Make the device's next submission also run a kernel looping
    /// `iterations` times per invocation: a real long command buffer, which
    /// the driver aborts once it outlasts the GPU's watchdog.
    #[cfg(test)]
    pub(crate) fn stall_next_submission(&self, iterations: u32) {
        *self.stalling_submission.lock().unwrap() = Some(iterations);
    }

    #[cfg(test)]
    fn stall_if_asked(&self, mut encoder: wgpu::CommandEncoder) -> wgpu::CommandEncoder {
        if let Some(iterations) = self.stalling_submission.lock().unwrap().take() {
            encode_stall(&self.device, &mut encoder, iterations);
        }
        encoder
    }

    /// Waits for submissions to finish on this device so far.
    #[cfg(test)]
    pub(crate) fn waits(&self) -> u64 {
        self.ledger.books().waits
    }

    /// Unfinished submissions on this device, as last seen.
    #[cfg(test)]
    pub(crate) fn unfinished_submissions(&self) -> usize {
        self.ledger.books().unfinished()
    }

    /// Whether the executor's latest submission is unfinished, as last seen.
    #[cfg(test)]
    pub(crate) fn has_unfinished_work(&self) -> bool {
        self.last_submission()
            .is_some_and(|id| self.ledger.books().status(id) == ledger::Status::Unfinished)
    }

    // Numerical tests share immutable device/kernel resources, while each
    // executor starts with private activity counters and fresh test-owned data.
    #[cfg(test)]
    pub(crate) fn test_executor() -> Self {
        static SEED: crate::platform::sync::OnceLock<Gpu> = crate::platform::sync::OnceLock::new();
        SEED.get_or_init(|| Self::new().expect("numerical test GPU initialization failed"))
            .executor(crate::priority::Priority::Viewport)
    }

    /// A new executor on this device for work of `tier`. The scheduler
    /// restates the tier of each tick it runs.
    pub fn executor(&self, tier: crate::priority::Priority) -> Self {
        Self {
            device: self.device.clone(),
            queue: self.queue.clone(),
            pipelines: self.pipelines.clone(),
            field: self.field.clone(),
            #[cfg(test)]
            shader_checks: self.shader_checks.clone(),
            adapter_name: self.adapter_name.clone(),
            activity: Default::default(),
            ledger: self.ledger.clone(),
            last: Default::default(),
            tier: std::sync::Arc::new(crate::platform::sync::Mutex::new(tier)),
            diagnostics: self.diagnostics.clone(),
            pool: self.pool,
            recycler: self.recycler.clone(),
            uploads: self.uploads.clone(),
            attribution: self.attribution.clone(),
            gate: self.gate.clone(),
            #[cfg(test)]
            observed: self.observed.clone(),
            #[cfg(test)]
            failing_allocations: Default::default(),
            #[cfg(test)]
            reported_memory: self.reported_memory.clone(),
            #[cfg(any(test, feature = "test-support"))]
            capacity: self.capacity.clone(),
            #[cfg(test)]
            stalling_submission: self.stalling_submission.clone(),
        }
    }
    pub fn new() -> Result<Self> {
        #[cfg(test)]
        test_trace(
            "instance-start",
            format_args!("descriptor={:?}", instance_descriptor()),
        );
        let instance = wgpu::Instance::new(instance_descriptor());
        #[cfg(test)]
        test_trace("adapter-start", format_args!(""));
        let adapter =
            crate::platform::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::HighPerformance,
                compatible_surface: None,
                force_fallback_adapter: false,
                apply_limit_buckets: false,
            }))
            .map_err(|error| {
                failure(
                    "request-adapter",
                    Box::new(DiagnosticError {
                        message: format!("no compatible GPU adapter: {error}"),
                        cause: error.into(),
                    }),
                    serde_json::json!({"backends":format!("{:?}",instance_descriptor().backends)}),
                )
            })?;
        let info = adapter.get_info();
        #[cfg(test)]
        test_trace("adapter-ready", format_args!("adapter={info:?}"));
        let adapter_name = info.name.clone();
        let (device, queue) =
            crate::platform::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
                label: Some("Foveonic image engine"),
                required_limits: adapter.limits(),
                required_features: device_features(adapter.features()),
                memory_hints: memory_hints(&info),
                ..Default::default()
            })).map_err(|error| failure("request-device", error.into(), serde_json::json!({
                "adapter":info.name,"vendor":info.vendor,"device":info.device,
                "backend":format!("{:?}",info.backend),"driver":info.driver,"driver_info":info.driver_info,
            })))?;
        #[cfg(test)]
        test_trace("device-ready", format_args!(""));
        crate::support::update_context(
            "gpu",
            serde_json::json!({
                "status":"selected","name":info.name,"vendor":info.vendor,"device":info.device,
                "device_type":format!("{:?}",info.device_type),"backend":format!("{:?}",info.backend),
                "driver":info.driver,"driver_info":info.driver_info,
                "features":format!("{:?}",device.features()),"limits":format!("{:?}",device.limits()),
                "capacity_source":"See system.gpu_inventory. API allocation limits are separate from physical capacity.",
            }),
        );
        Ok(Self::from_device(device, queue, adapter_name))
    }

    pub fn activity(&self) -> crate::profile::GpuActivity {
        *self.activity.lock().expect("GPU activity counter")
    }

    /// Wait for everything on the queue now, including work from outside
    /// the engine: for errors and device-wide trims. A job waits for its own
    /// work instead. This parks the calling worker and must not run on the UI thread.
    pub fn wait_for_submitted_work(&self) -> Result<()> {
        let staged = self.attribution.staged_count();
        // Marking flushes staged copies no submission has carried.
        let id = self.ledger.mark();
        self.attribution.carried(id, staged);
        self.wait_until(id, "submitted-work")
    }

    /// Admit the work at this executor's tier, then submit it. Admission is
    /// the only wait a submission has. Returns the submission's trace id.
    fn submit(&self, encoder: wgpu::CommandEncoder, work: Work) -> u64 {
        #[cfg(test)]
        let encoder = self.stall_if_asked(encoder);
        let trace_id = self.diagnostics.submission();
        let command = {
            let _scope =
                crate::diagnostics::scope(crate::diagnostics::Category::Gpu, "gpu.encode.finish");
            encoder.finish()
        };
        let tier = self.tier();
        let reservation = self
            .ledger
            .admit(tier, &work, &mut self.ledger.waiter(tier));
        self.activity
            .lock()
            .expect("GPU activity counter")
            .submissions += 1;
        {
            let _scope = crate::diagnostics::scope_with(
                crate::diagnostics::Category::Gpu,
                "gpu.submit",
                |fields| {
                    fields
                        .u64("submission", trace_id)
                        .u64("clock_id", self.diagnostics.clock)
                        .bool("diagnostic", false);
                },
            );
            // Copies staged before the submit starts go with it.
            let staged = self.attribution.staged_count();
            let id = self.ledger.submit(reservation, command);
            self.attribution.carried(id, staged);
            *self.last.lock().unwrap() = Some(id);
        }
        #[cfg(test)]
        self.observed
            .submitted(&work, |kernel| self.group_size(kernel));
        trace_id
    }

    /// Diagnostic work is not admitted or tracked: it serves captures only.
    fn submit_diagnostic(&self, encoder: wgpu::CommandEncoder) -> u64 {
        let trace_id = self.diagnostics.submission();
        let command = encoder.finish();
        {
            let _scope = crate::diagnostics::scope_with(
                crate::diagnostics::Category::Gpu,
                "gpu.submit",
                |fields| {
                    fields
                        .u64("submission", trace_id)
                        .u64("clock_id", self.diagnostics.clock)
                        .bool("diagnostic", true);
                },
            );
            self.ledger.submit_untracked(command);
        }
        trace_id
    }

    pub fn copy(&self, source: &ReadGuard, mut target: WriteGuard<'_>, size: u64) {
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        encoder.copy_buffer_to_buffer(source.raw(), 0, target.raw(), 0, size);
        self.activity
            .lock()
            .expect("GPU activity counter")
            .device_copy_bytes += size;
        self.submit(encoder, Work::transfer("buffer copy", size));
        #[cfg(test)]
        target.trace_copy(source, size);
        target.submitted("copy");
    }

    /// Copy already validated byte ranges without exposing unguarded buffers.
    pub fn copy_ranges(
        &self,
        source: &ReadGuard,
        mut target: WriteGuard<'_>,
        ranges: impl IntoIterator<Item = [u64; 3]>,
    ) {
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        let mut total = 0;
        for [from, to, bytes] in ranges {
            encoder.copy_buffer_to_buffer(source.raw(), from, target.raw(), to, bytes);
            total += bytes;
        }
        self.activity
            .lock()
            .expect("GPU activity counter")
            .device_copy_bytes += total;
        self.submit(encoder, Work::transfer("buffer copy", total));
        #[cfg(test)]
        target.trace_copy(source, total);
        target.submitted("copy region");
    }

    fn check_size(&self, size: u64) -> Result<()> {
        let limits = self.device.limits();
        if size == 0
            || size > limits.max_buffer_size
            || size > limits.max_storage_buffer_binding_size
        {
            return Err(failure(
                "validate-buffer-size",
                format!("GPU storage buffer requires {size} bytes, above the supported limit")
                    .into(),
                serde_json::json!({"requested_bytes":size,"max_buffer_bytes":limits.max_buffer_size,
                "max_storage_binding_bytes":limits.max_storage_buffer_binding_size}),
            ));
        }
        Ok(())
    }

    pub fn trace(&self, enabled: bool, maximum_passes: u32) -> GpuTrace {
        if !enabled && !crate::diagnostics::active_mode().gpu() {
            return GpuTrace::default();
        }
        let supported = self
            .device
            .features()
            .contains(wgpu::Features::TIMESTAMP_QUERY);
        let capture = self.diagnostics.capture(maximum_passes, supported);
        let timed = (enabled || capture.is_some()) && supported && maximum_passes > 0;
        // Timing is diagnostic: with GPU memory full the work runs untimed
        // rather than failing.
        let query = if timed {
            self.allocate(
                Owner::Profiling,
                "Stage timestamps",
                u64::from(maximum_passes) * 2 * TIMESTAMP_BYTES,
                |device| {
                    device.create_query_set(&wgpu::QuerySetDescriptor {
                        label: Some("Stage timestamps"),
                        ty: wgpu::QueryType::Timestamp,
                        count: maximum_passes * 2,
                    })
                },
            )
            .ok()
        } else {
            None
        };
        let (query, query_charge) = query.unzip();
        GpuTrace {
            query,
            _query_charge: query_charge,
            passes: Vec::new(),
            capture,
            finished: Default::default(),
            legacy: enabled,
            omitted: 0,
            maximum_passes,
        }
    }

    pub fn finish_trace(&self, trace: &GpuTrace, profile: &mut Profile) -> Result<()> {
        if !profile.mode.gpu() {
            return self.finish_capture_trace(trace);
        }
        if trace.finished.replace(true) {
            return Ok(());
        }
        if trace.passes.is_empty() {
            if let Some(capture) = &trace.capture {
                capture.resolved(0);
            }
            return Ok(());
        }
        // Timing is diagnostic: with GPU memory full the work keeps its
        // results and goes untimed.
        let untimed = |error: Box<dyn std::error::Error + Send + Sync>| {
            if !error.is::<OutOfGpuMemory>() {
                return Err(error);
            }
            if let Some(capture) = &trace.capture {
                capture.failed(&error.to_string());
            }
            Ok(())
        };
        let query = trace.query.as_ref().expect("timestamps have a query set");
        let count = trace.passes.len() as u32 * 2;
        let size = u64::from(count) * TIMESTAMP_BYTES;
        let allocated = self.allocate(Owner::Profiling, "Resolved timestamps", size, |device| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("Resolved timestamps"),
                size,
                usage: wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
                mapped_at_creation: false,
            })
        });
        let (resolved, charge) = match allocated {
            Ok(allocated) => allocated,
            Err(error) => return untimed(error),
        };
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        encoder.resolve_query_set(query, 0..count, &resolved, 0);
        self.activity
            .lock()
            .expect("GPU activity counter")
            .timestamp_resolves += 1;
        self.submit(encoder, Work::transfer("timestamp resolve", size));
        let bytes = match self.readback(&ReadGuard::new(resolved, charge, "Resolved timestamps")) {
            Ok(bytes) => bytes,
            Err(error) => return untimed(error),
        };
        let timestamps = bytemuck::cast_slice::<u8, u64>(&bytes);
        let period = f64::from(self.queue.get_timestamp_period());
        for (pass, pair) in trace.passes.iter().zip(timestamps.as_chunks::<2>().0) {
            profile.gpu.push(Timing {
                stage: pass.label,
                milliseconds: pair[1].wrapping_sub(pair[0]) as f64 * period / 1_000_000.,
            });
        }
        diagnostics::publish_trace(trace, timestamps, period);
        Ok(())
    }

    pub fn dispatch(
        &self,
        kernel: Kernel,
        buffers: &mut [(u32, Binding<'_>)],
        groups: [u32; 2],
        trace: &mut GpuTrace,
    ) {
        #[cfg(test)]
        for (slot, binding) in buffers.iter() {
            assert_eq!(
                matches!(binding, Binding::Write(_)),
                self.write_mask(kernel) & (1 << slot) != 0,
                "incorrect buffer guard for {} binding {}",
                kernel.label(),
                slot
            );
        }
        let entries: Vec<_> = buffers
            .iter()
            .map(|(binding, buffer)| wgpu::BindGroupEntry {
                binding: *binding,
                resource: buffer.binding(),
            })
            .collect();
        self.dispatch_entries(kernel, &entries, groups, trace);
        trace_buffers!("DISPATCH {} {buffers:?}", kernel.label());
        submitted_stage(kernel.label());
        // Keep every guard borrowed until submission has put the commands in
        // queue order. A later writer must not get ahead of these reads.
        for (_, binding) in buffers {
            binding.submitted(kernel.label());
        }
    }

    /// Bind the actual resources used by a color-field entry point. Reflection
    /// keeps the many solver passes' access guards tied to their WGSL accesses.
    pub(crate) fn field_dispatch(
        &self,
        kernel: Kernel,
        resources: &mut [(u32, ReadGuard)],
        groups: u32,
        trace: &mut GpuTrace,
    ) {
        let (used, writes) = self.field_data().bindings[kernel.index() - kernels::SOURCES.len()];
        let mut bindings: Vec<_> = resources
            .iter_mut()
            .filter(|(slot, _)| used & (1 << *slot) != 0)
            .map(|(slot, buffer)| {
                (
                    *slot,
                    if writes & (1 << *slot) != 0 {
                        Binding::Write(buffer.write())
                    } else {
                        Binding::Read(buffer)
                    },
                )
            })
            .collect();
        assert_eq!(
            bindings.len(),
            used.count_ones() as usize,
            "missing color-field binding"
        );
        self.dispatch(kernel, &mut bindings, [groups.max(1), 1], trace);
    }

    /// Encode a dependent color-field pass sequence under one exclusive resource
    /// borrow and submit it once. Dispatch order preserves dependent writes.
    /// No writer or retained reader can escape before the batch is submitted.
    pub(crate) fn field_batch(
        &self,
        tasks: &[(Kernel, u32)],
        resources: &mut [(u32, ReadGuard)],
        trace: &mut GpuTrace,
    ) {
        self.gate.before_gpu_step(self.tier());
        let _scope =
            crate::diagnostics::scope(crate::diagnostics::Category::Gpu, "gpu.encode.field_batch");
        let first = trace.len();
        let access =
            |kernel: Kernel| self.field_data().bindings[kernel.index() - kernels::SOURCES.len()];
        let (used, writes) = tasks.iter().fold((0, 0), |(u, w), (kernel, _)| {
            let (ku, kw) = access(*kernel);
            (u | ku, w | kw)
        });
        // Borrow once for the whole submission. Repeated kernels use the same
        // bind group, and no write guard is released before queue submission.
        let mut bindings: Vec<_> = resources
            .iter_mut()
            .filter(|(slot, _)| used & (1 << *slot) != 0)
            .map(|(slot, buffer)| {
                (
                    *slot,
                    if writes & (1 << *slot) != 0 {
                        Binding::Write(buffer.write())
                    } else {
                        Binding::Read(buffer)
                    },
                )
            })
            .collect();
        assert_eq!(bindings.len(), used.count_ones() as usize);
        let mut groups: Vec<(usize, wgpu::BindGroup)> = Vec::new();
        for &(kernel, _) in tasks {
            if groups.iter().any(|(key, _)| *key == kernel.index()) {
                continue;
            }
            let (used, _) = access(kernel);
            let entries: Vec<_> = bindings
                .iter()
                .filter(|(slot, _)| used & (1 << *slot) != 0)
                .map(|(slot, buffer)| wgpu::BindGroupEntry {
                    binding: *slot,
                    resource: buffer.binding(),
                })
                .collect();
            let group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some(kernel.label()),
                layout: &self.pipeline(kernel).get_bind_group_layout(0),
                entries: &entries,
            });
            groups.push((kernel.index(), group));
        }
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("Color-field batch"),
            });
        let group_for = |kernel: Kernel| {
            &groups
                .iter()
                .find(|(key, _)| *key == kernel.index())
                .unwrap()
                .1
        };
        if trace.query.is_none() {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("Color-field batch"),
                timestamp_writes: None,
            });
            for &(kernel, count) in tasks {
                pass.set_pipeline(self.pipeline(kernel));
                pass.set_bind_group(0, group_for(kernel), &[]);
                pass.dispatch_workgroups(count.max(1), 1, 1);
            }
        } else {
            // Per-stage diagnostic timestamps need pass boundaries. They are
            // deliberately separate samples, not normal completed render times.
            for &(kernel, count) in tasks {
                let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                    label: Some(kernel.label()),
                    timestamp_writes: trace.writes(kernel),
                });
                pass.set_pipeline(self.pipeline(kernel));
                pass.set_bind_group(0, group_for(kernel), &[]);
                pass.dispatch_workgroups(count.max(1), 1, 1);
            }
        }
        self.activity
            .lock()
            .expect("GPU activity counter")
            .dispatches += tasks.len() as u64;
        let work = Work(
            tasks
                .iter()
                .map(|&(kernel, count)| (Operation::Kernel(kernel), u64::from(count.max(1))))
                .collect(),
        );
        let submission = self.submit(encoder, work);
        trace.submitted(first, submission);
        trace_buffers!("BATCH color-field {bindings:?}");
        for (_, binding) in &mut bindings {
            binding.submitted("color-field batch");
        }
    }

    pub fn view(
        &self,
        input: &ReadGuard,
        params: &crate::nodes::sensor::calibration::EncodeParams,
        sampling: &crate::image::SamplingUniform,
        texture: &wgpu::TextureView,
        kernel: Kernel,
        trace: &mut GpuTrace,
    ) -> Result<()> {
        let display = self.context(Owner::Display);
        let uniform = display.uniform(params)?;
        let sampling = display.uniform(sampling)?;
        self.dispatch_entries(
            kernel,
            &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: input.binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: uniform.binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(texture),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: sampling.binding(),
                },
            ],
            [params.output[0].div_ceil(8), params.output[1].div_ceil(8)],
            trace,
        );
        Ok(())
    }

    fn dispatch_entries(
        &self,
        kernel: Kernel,
        entries: &[wgpu::BindGroupEntry<'_>],
        groups: [u32; 2],
        trace: &mut GpuTrace,
    ) {
        self.gate.before_gpu_step(self.tier());
        let _scope = crate::diagnostics::scope_with(
            crate::diagnostics::Category::Gpu,
            "gpu.encode.dispatch",
            |fields| {
                fields
                    .str("kernel", kernel.label())
                    .u64("groups_x", groups[0] as u64)
                    .u64("groups_y", groups[1] as u64);
            },
        );
        let first = trace.len();
        self.activity
            .lock()
            .expect("GPU activity counter")
            .dispatches += 1;
        let pipeline = self.pipeline(kernel);
        let group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Node inputs"),
            layout: &pipeline.get_bind_group_layout(0),
            entries,
        });
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("Image node"),
            });
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("Image node"),
                timestamp_writes: trace.writes(kernel),
            });
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, &group, &[]);
            pass.dispatch_workgroups(groups[0], groups[1], 1);
        }
        let work = Work::kernel(kernel, u64::from(groups[0]) * u64::from(groups[1]));
        let submission = self.submit(encoder, work);
        trace.submitted(first, submission);
    }

    #[cfg(test)]
    pub fn readback_texture(
        &self,
        texture: &wgpu::Texture,
        extent: [u32; 2],
        bytes_per_row: u32,
    ) -> Result<Vec<u8>> {
        let mut target = self.context(Owner::Readback).storage(
            "Texture test readback",
            u64::from(bytes_per_row) * u64::from(extent[1]),
        )?;
        let mut guard = target.write();
        let mut encoder = self.device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: guard.raw(),
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(bytes_per_row),
                    rows_per_image: Some(extent[1]),
                },
            },
            wgpu::Extent3d {
                width: extent[0],
                height: extent[1],
                depth_or_array_layers: 1,
            },
        );
        self.submit(
            encoder,
            Work::transfer(
                "texture copy",
                u64::from(bytes_per_row) * u64::from(extent[1]),
            ),
        );
        guard.submitted("texture test readback");
        self.readback(&target)
    }

    pub fn readback(&self, source: &ReadGuard) -> Result<Vec<u8>> {
        trace_buffers!("READBACK {}.{}", source.identity().0, source.identity().1);
        let _scope = crate::diagnostics::scope_with(
            crate::diagnostics::Category::Gpu,
            "gpu.readback",
            |fields| {
                fields.u64("bytes", source.size());
            },
        );
        {
            let mut activity = self.activity.lock().expect("GPU activity counter");
            activity.readbacks += 1;
            activity.readback_bytes += source.size();
        }
        let (staging, _charge) = self.allocate(
            Owner::Readback,
            "Export readback",
            source.size(),
            |device| {
                device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("Export readback"),
                    size: source.size(),
                    usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                    mapped_at_creation: false,
                })
            },
        )?;
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("Export readback"),
            });
        encoder.copy_buffer_to_buffer(source.raw(), 0, &staging, 0, source.size());
        let mut copy = self.own_work();
        copy.record(self, || {
            self.submit(encoder, Work::transfer("readback copy", source.size()))
        });
        map_readback(&self.device, &staging, &self.gate, self.tier())?;
        copy.retire()?;
        let slice = staging.slice(..);
        let data = slice.get_mapped_range().expect("mapped").to_vec();
        staging.unmap();
        Ok(data)
    }
}

/// Map a submitted staging buffer for CPU reading. The caller unmaps it after use.
/// Shared nonblocking polling keeps completion waits outside device locks.
/// Background readback retains its existing priority and interruption policy.
/// `gate` is the device's: it holds the wait during a display motion and
/// fails it once the device is lost.
pub fn map_readback(
    device: &wgpu::Device,
    buffer: &wgpu::Buffer,
    gate: &crate::priority::Gate,
    tier: crate::priority::Priority,
) -> Result<()> {
    let background = crate::priority::context().is_some();
    let _wait =
        crate::diagnostics::scope_with(crate::diagnostics::Category::Gpu, "gpu.wait", |fields| {
            fields
                .str("reason", "readback")
                .bool("blocking_poll", false);
        });
    let (tx, rx) = crate::platform::sync::mpsc::channel();
    let buffer_bytes = buffer.size();
    buffer
        .slice(..)
        .map_async(wgpu::MapMode::Read, move |result| {
            let result = result.map_err(|error| {
                failure(
                    "map-readback-callback",
                    error.into(),
                    serde_json::json!({"buffer_bytes":buffer_bytes}),
                )
            });
            let _ = tx.send(result);
        });
    completion::wait(device, rx, gate, tier, || {
        if background {
            crate::priority::checkpoint_or_cancel()?;
        }
        Ok(())
    })??;
    Ok(())
}

#[cfg(test)]
mod scheduling_tests {
    use super::*;
    use crate::platform::sync::mpsc;
    use std::sync::Arc;
    use std::time::Duration;

    #[test]
    #[ignore = "gpu"]
    fn compact_sensor_upload_preserves_every_unsigned_code() {
        let gpu = Gpu::test_executor();
        // More than one widening row and one copy chunk, ending in half a word.
        let count = (SENSOR_WIDEN_ROW_GROUPS * SENSOR_WIDEN_WORKGROUP) as usize + 17;
        let codes: Vec<u16> = (0..count).map(|v| v as u16).collect();
        let expected: Vec<f32> = codes.iter().map(|&v| f32::from(v)).collect();
        let actual = gpu
            .test_context()
            .upload_sensor(
                "Compact sensor fixture",
                &crate::source::SensorSamples::Unsigned(codes),
            )
            .unwrap();
        assert_eq!(
            gpu.readback(&actual).unwrap(),
            bytemuck::cast_slice::<f32, u8>(&expected)
        );
    }

    #[test]
    #[ignore = "gpu"]
    fn planar_sensor_upload_interleaves_channels_across_chunks() {
        let gpu = Gpu::test_executor();
        // Each plane spans more than one copy chunk. An odd length starts the
        // middle plane halfway through a 32-bit word.
        let count = crate::priority::IO_CHUNK_BYTES / 2 + 7;
        let planes: [Vec<u16>; 3] =
            std::array::from_fn(|c| (0..count).map(|i| (i * 31 + c * 83) as u16).collect());
        let expected: Vec<f32> = (0..count)
            .flat_map(|i| [planes[0][i], planes[1][i], planes[2][i]].map(f32::from))
            .collect();
        let actual = gpu
            .test_context()
            .upload_sensor(
                "Planar sensor fixture",
                &crate::source::SensorSamples::UnsignedPlanes(planes),
            )
            .unwrap();
        assert_eq!(
            gpu.readback(&actual).unwrap(),
            bytemuck::cast_slice::<f32, u8>(&expected)
        );
    }

    /// A display frame's present takes wgpu's exclusive device lock, as
    /// destroying a buffer does. An upload that wrote host memory while it
    /// held the shared side of that lock stopped the display for the whole
    /// write, which under memory pressure lasted seconds.
    #[test]
    #[ignore = "gpu"]
    fn sensor_uploads_leave_the_device_free_for_a_present() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        // A present may wait this share of the time the host takes to write
        // the sensor's bytes. Holding the lock while wgpu zeroed the upload
        // made it wait several times that. Freeing earlier work's memory can
        // still hold the lock briefly, so the typical upload counts.
        const MAX_WAIT_SHARE: f64 = 0.5;
        const UPLOADS: usize = 9;
        // A Merrill HI sensor: three planes of 4704 x 3136 codes.
        const PIXELS: usize = 4704 * 3136;
        // Its own device, so other tests do not hold the lock.
        let gpu = Gpu::new().unwrap();
        let planes: [Vec<u16>; 3] = std::array::from_fn(|c| vec![c as u16; PIXELS]);
        let samples = crate::source::SensorSamples::UnsignedPlanes(planes);
        let mut writes = [Duration::ZERO; UPLOADS];
        for time in &mut writes {
            let mut bytes = Vec::<u8>::with_capacity(PIXELS * 3 * 2);
            let started = web_time::Instant::now();
            bytes.resize(bytes.capacity(), 1);
            *time = started.elapsed();
            std::hint::black_box(bytes);
        }
        // The upload under way, counted from one; zero between uploads.
        let current = AtomicUsize::new(0);
        let finished = AtomicUsize::new(0);
        let mut waits = crate::platform::thread::scope(|scope| {
            let presenter = scope.spawn(|| {
                // Destroying a destroyed buffer only takes and releases the lock.
                let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("Present stand-in"),
                    size: 4,
                    usage: wgpu::BufferUsages::STORAGE,
                    mapped_at_creation: false,
                });
                buffer.destroy();
                let mut longest = [Duration::ZERO; UPLOADS];
                while finished.load(Ordering::Acquire) < UPLOADS {
                    let upload = current.load(Ordering::Acquire);
                    let started = web_time::Instant::now();
                    buffer.destroy();
                    let waited = started.elapsed();
                    // Only a wait within one upload counts.
                    if upload > 0 && current.load(Ordering::Acquire) == upload {
                        longest[upload - 1] = longest[upload - 1].max(waited);
                    }
                    // Paced like frames, so it does not starve the readers.
                    crate::platform::thread::sleep(Duration::from_millis(1));
                }
                longest
            });
            for upload in 1..=UPLOADS {
                current.store(upload, Ordering::Release);
                let output = gpu
                    .test_context()
                    .upload_sensor("Present race sensor", &samples)
                    .unwrap();
                current.store(0, Ordering::Release);
                drop(output);
                gpu.wait_for_submitted_work().unwrap();
                finished.fetch_add(1, Ordering::AcqRel);
            }
            presenter.join().unwrap()
        });
        writes.sort();
        waits.sort();
        let (write, wait) = (writes[UPLOADS / 2], waits[UPLOADS / 2]);
        assert!(
            wait.as_secs_f64() < MAX_WAIT_SHARE * write.as_secs_f64(),
            "a present typically waited {wait:?} during a sensor upload; writing its bytes takes {write:?}"
        );
    }

    #[test]
    #[ignore = "gpu"]
    fn cancelled_compact_upload_does_not_allocate() {
        let gpu = Gpu::new().unwrap();
        let gate = Arc::new(crate::priority::Gate::default());
        let before = gpu.activity();
        crate::priority::interruptible(gate.clone(), || {
            gate.interrupt_speculative();
            let result = gpu.test_context().upload_sensor(
                "Cancelled compact sensor",
                &crate::source::SensorSamples::Unsigned(vec![1; 16]),
            );
            assert!(result.unwrap_err().is::<crate::priority::Interrupted>());
        });
        assert_eq!(gpu.activity().since(before).allocations, 0);
    }

    #[test]
    #[ignore = "gpu"]
    fn background_readback_yields_to_foreground_and_preserves_samples() {
        let gpu = Gpu::new().unwrap();
        let expected = [0x12345678_u32, 0xfedcba98, 7, 0];
        let staging = gpu
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("Cooperative readback fixture"),
                contents: bytemuck::cast_slice(&expected),
                usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            });
        let gate = Arc::new(crate::priority::Gate::default());
        let background_gate = gate.clone();
        let device = gpu.device.clone();
        let (entered_tx, entered_rx) = mpsc::channel();
        let (proceed_tx, proceed_rx) = mpsc::channel();
        let (done_tx, done_rx) = mpsc::channel();
        let thread = crate::platform::thread::spawn(move || {
            background_gate.run(crate::priority::Priority::Speculative, || {
                entered_tx.send(()).unwrap();
                // Viewport demand arrives while the readback is under way.
                proceed_rx.recv().unwrap();
                map_readback(
                    &device,
                    &staging,
                    &background_gate,
                    crate::priority::Priority::Speculative,
                )
                .unwrap();
                let actual = staging
                    .slice(..)
                    .get_mapped_range()
                    .expect("mapped")
                    .to_vec();
                staging.unmap();
                done_tx.send(actual).unwrap();
            })
        });
        entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        let active = gate.demand(crate::priority::Priority::Viewport);
        proceed_tx.send(()).unwrap();
        assert!(done_rx.recv_timeout(Duration::from_millis(30)).is_err());
        let input = gpu
            .test_context()
            .upload("Foreground fixture", &expected)
            .unwrap();
        assert_eq!(
            gpu.readback(&input).unwrap(),
            bytemuck::cast_slice::<u32, u8>(&expected)
        );
        drop(active);
        assert_eq!(
            done_rx.recv_timeout(Duration::from_secs(5)).unwrap(),
            bytemuck::cast_slice::<u32, u8>(&expected)
        );
        thread.join().unwrap();
    }

    #[test]
    #[ignore = "gpu"]
    fn background_executor_yields_submissions_and_keeps_activity_separate() {
        let foreground = Gpu::new().unwrap();
        let background = foreground.executor(crate::priority::Priority::Viewport);
        let gate = Arc::new(crate::priority::Gate::default());
        let (entered_tx, entered_rx) = mpsc::channel();
        let (advance_tx, advance_rx) = mpsc::channel();
        let (done_tx, done_rx) = mpsc::channel();
        let background_gate = gate.clone();
        let thread = crate::platform::thread::spawn(move || {
            background_gate.run(crate::priority::Priority::Speculative, || {
                background.submit(
                    background
                        .device
                        .create_command_encoder(&Default::default()),
                    Work::default(),
                );
                entered_tx.send(()).unwrap();
                advance_rx.recv().unwrap();
                background.submit(
                    background
                        .device
                        .create_command_encoder(&Default::default()),
                    Work::default(),
                );
                done_tx.send(background.activity()).unwrap();
            })
        });
        entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();
        // Interrupt an executor that has already submitted work, rather than
        // only holding a job before its first render begins.
        let active = gate.demand(crate::priority::Priority::Viewport);
        advance_tx.send(()).unwrap();
        assert!(done_rx.recv_timeout(Duration::from_millis(30)).is_err());
        foreground.submit(
            foreground
                .device
                .create_command_encoder(&Default::default()),
            Work::default(),
        );
        foreground
            .device
            .poll(wgpu::PollType::wait_indefinitely())
            .expect("GPU polling failed");
        assert_eq!(foreground.activity().submissions, 1);
        drop(active);
        assert_eq!(
            done_rx
                .recv_timeout(Duration::from_secs(5))
                .unwrap()
                .submissions,
            2
        );
        assert_eq!(foreground.activity().submissions, 1);
        thread.join().unwrap();
    }

    /// Spin until `count` threads are waiting for a motion to rest. A failure is a
    /// hang, never a missed time limit.
    fn held(gate: &crate::priority::Gate, count: usize) {
        while gate.gpu_waiting() < count {
            crate::platform::thread::yield_now();
        }
    }

    const FAR: Duration = Duration::from_secs(3600);

    use crate::priority::{Motion, Priority};

    #[test]
    fn a_motion_holds_a_gpu_step_until_it_rests() {
        let gate = Arc::new(crate::priority::Gate::default());
        gate.moving_until(Motion::PhotoView, Some(web_time::Instant::now() + FAR));
        let worker_gate = gate.clone();
        let thread =
            crate::platform::thread::spawn(move || worker_gate.before_gpu_step(Priority::Viewport));
        held(&gate, 1);
        gate.moving_until(Motion::PhotoView, None);
        assert!(thread.join().unwrap());
        assert!(!gate.before_gpu_step(Priority::Viewport));
    }

    /// One submission by work of each tier, each on its own executor and thread.
    struct Submitters {
        executors: Vec<Arc<Gpu>>,
        gate: Arc<crate::priority::Gate>,
    }
    impl Submitters {
        fn new(gpu: &Gpu, tiers: usize) -> Self {
            Self {
                executors: (0..tiers)
                    .map(|_| Arc::new(gpu.executor(crate::priority::Priority::Viewport)))
                    .collect(),
                gate: gpu.priority(),
            }
        }
        fn submitted(&self, index: usize) -> u64 {
            self.executors[index].activity().submissions
        }
        fn start(&self, index: usize, tier: Priority) -> crate::platform::thread::JoinHandle<()> {
            let (gate, executor) = (self.gate.clone(), self.executors[index].clone());
            crate::platform::thread::spawn(move || {
                gate.run(tier, || {
                    executor.submit(
                        executor.device.create_command_encoder(&Default::default()),
                        Work::default(),
                    );
                });
                executor.wait_for_submitted_work().unwrap();
            })
        }
    }

    /// Viewport, thumbnail and export work each reach the GPU through a
    /// submission. While a photo view moves, every one of them is held and
    /// the device receives nothing, until the motion is lifted or reaches
    /// its end.
    #[test]
    #[ignore = "gpu"]
    fn nothing_is_submitted_while_a_photo_view_is_moving() {
        const TIERS: [Priority; 3] = [Priority::Viewport, Priority::Thumbnail, Priority::Export];
        let gpu = Gpu::new().unwrap();
        let gate = gpu.priority();
        let work = Submitters::new(&gpu, TIERS.len());
        let submitted = || -> u64 { (0..TIERS.len()).map(|index| work.submitted(index)).sum() };
        for lifted_by_deadline in [false, true] {
            let before = submitted();
            gate.moving_until(Motion::PhotoView, Some(web_time::Instant::now() + FAR));
            let workers: Vec<_> = TIERS
                .iter()
                .enumerate()
                .map(|(index, &tier)| work.start(index, tier))
                .collect();
            held(&gate, TIERS.len());
            assert_eq!(submitted(), before, "submitted during motion");
            if lifted_by_deadline {
                gate.moving_until(Motion::PhotoView, Some(web_time::Instant::now()));
            } else {
                gate.moving_until(Motion::PhotoView, None);
            }
            for worker in workers {
                worker.join().unwrap();
            }
            assert_eq!(submitted(), before + TIERS.len() as u64);
        }
    }

    /// A job of each tier is between two GPU steps when a photo view starts
    /// to move. Its next step is not submitted until the view rests: the
    /// motion holds work that is already under way, not only work that has
    /// yet to start.
    #[test]
    #[ignore = "gpu"]
    fn a_job_under_way_submits_nothing_more_once_a_photo_view_moves() {
        const TIERS: [Priority; 4] = [
            Priority::Viewport,
            Priority::Thumbnail,
            Priority::Export,
            Priority::Speculative,
        ];
        let gpu = Gpu::new().unwrap();
        let gate = gpu.priority();
        let executors: Vec<_> = TIERS
            .iter()
            .map(|_| Arc::new(gpu.executor(crate::priority::Priority::Viewport)))
            .collect();
        let submitted = || -> u64 { executors.iter().map(|gpu| gpu.activity().submissions).sum() };
        let (first_done, first) = mpsc::channel();
        let mut resume = Vec::new();
        let jobs: Vec<_> = TIERS
            .iter()
            .zip(&executors)
            .map(|(&tier, executor)| {
                let (gate, executor, first_done) =
                    (gate.clone(), executor.clone(), first_done.clone());
                let (go, wait) = mpsc::channel::<()>();
                resume.push(go);
                crate::platform::thread::spawn(move || {
                    gate.run(tier, || {
                        let step = || {
                            executor.submit(
                                executor.device.create_command_encoder(&Default::default()),
                                Work::default(),
                            )
                        };
                        step();
                        first_done.send(()).unwrap();
                        wait.recv().unwrap();
                        step();
                    });
                    executor.wait_for_submitted_work().unwrap();
                })
            })
            .collect();
        for _ in TIERS {
            first.recv().unwrap();
        }
        assert_eq!(submitted(), TIERS.len() as u64);
        gate.moving_until(Motion::PhotoView, Some(web_time::Instant::now() + FAR));
        for go in resume {
            go.send(()).unwrap();
        }
        held(&gate, TIERS.len());
        assert_eq!(
            submitted(),
            TIERS.len() as u64,
            "a job under way submitted during motion"
        );
        gate.moving_until(Motion::PhotoView, None);
        for job in jobs {
            job.join().unwrap();
        }
        assert_eq!(submitted(), 2 * TIERS.len() as u64);
    }

    /// While the browser scrolls, the photo beside it keeps rendering:
    /// viewport and auxiliary work submit and finish. New thumbnails and
    /// exports submit nothing until the scroll is lifted or reaches its end.
    #[test]
    #[ignore = "gpu"]
    fn a_browser_scroll_holds_thumbnails_and_exports_but_not_the_photo_view() {
        const PROCEED: [Priority; 2] = [Priority::Viewport, Priority::Auxiliary];
        const WAIT: [Priority; 2] = [Priority::Thumbnail, Priority::Export];
        let gpu = Gpu::new().unwrap();
        let gate = gpu.priority();
        let work = Submitters::new(&gpu, PROCEED.len() + WAIT.len());
        for lifted_by_deadline in [false, true] {
            let round = work.submitted(0);
            gate.moving_until(Motion::BrowserScroll, Some(web_time::Instant::now() + FAR));
            let waiting: Vec<_> = WAIT
                .iter()
                .enumerate()
                .map(|(index, &tier)| work.start(PROCEED.len() + index, tier))
                .collect();
            held(&gate, WAIT.len());
            for (index, &tier) in PROCEED.iter().enumerate() {
                work.start(index, tier).join().unwrap();
                assert_eq!(work.submitted(index), round + 1, "{tier:?} did not submit");
            }
            assert_eq!(gate.gpu_waiting(), WAIT.len());
            for (index, tier) in WAIT.iter().enumerate() {
                assert_eq!(
                    work.submitted(PROCEED.len() + index),
                    round,
                    "{tier:?} submitted during the scroll"
                );
            }
            if lifted_by_deadline {
                gate.moving_until(Motion::BrowserScroll, Some(web_time::Instant::now()));
            } else {
                gate.moving_until(Motion::BrowserScroll, None);
            }
            for worker in waiting {
                worker.join().unwrap();
            }
            for index in 0..WAIT.len() {
                assert_eq!(work.submitted(PROCEED.len() + index), round + 1);
            }
        }
    }

    /// With a photo view moving and the browser scrolling, a tier waits if
    /// either holds it. Ending one leaves the other's tiers held.
    #[test]
    #[ignore = "gpu"]
    fn with_both_motions_in_force_a_tier_waits_if_either_holds_it() {
        let gpu = Gpu::new().unwrap();
        let gate = gpu.priority();
        let work = Submitters::new(&gpu, 2);
        let far = web_time::Instant::now() + FAR;
        gate.moving_until(Motion::PhotoView, Some(far));
        gate.moving_until(Motion::BrowserScroll, Some(far));
        let viewport = work.start(0, Priority::Viewport);
        let thumbnail = work.start(1, Priority::Thumbnail);
        held(&gate, 2);
        assert_eq!(work.submitted(0) + work.submitted(1), 0);
        // The view rests while the grid still scrolls.
        gate.moving_until(Motion::PhotoView, None);
        viewport.join().unwrap();
        assert_eq!(work.submitted(0), 1);
        assert_eq!(gate.gpu_waiting(), 1);
        assert_eq!(
            work.submitted(1),
            0,
            "a thumbnail submitted during the scroll"
        );
        // The view moves again: the thumbnail stays held when the scroll rests.
        gate.moving_until(Motion::PhotoView, Some(far));
        gate.moving_until(Motion::BrowserScroll, None);
        let viewport = work.start(0, Priority::Viewport);
        held(&gate, 2);
        assert_eq!(work.submitted(0), 1);
        assert_eq!(
            work.submitted(1),
            0,
            "a thumbnail submitted while the view moved"
        );
        gate.moving_until(Motion::PhotoView, None);
        gate.moving_until(Motion::BrowserScroll, None);
        viewport.join().unwrap();
        thumbnail.join().unwrap();
        assert_eq!(work.submitted(0) + work.submitted(1), 3);
    }

    /// The whole order, tier by tier: a motion holds the GPU work of every
    /// tier it ranks above. Moving any motion in the order fails here.
    #[test]
    fn each_motion_holds_exactly_the_tiers_below_it() {
        const TIERS: [Priority; 6] = [
            Priority::Viewport,
            Priority::Auxiliary,
            Priority::Thumbnail,
            Priority::Summary,
            Priority::Export,
            Priority::Speculative,
        ];
        for (motion, proceeds) in [
            (Motion::PhotoView, &[][..]),
            (Motion::WindowResize, &[][..]),
            (
                Motion::BrowserScroll,
                &[Priority::Viewport, Priority::Auxiliary][..],
            ),
            (Motion::ViewportWork, &TIERS[..5]),
        ] {
            let gate = Arc::new(crate::priority::Gate::default());
            gate.moving_until(motion, Some(web_time::Instant::now() + FAR));
            for tier in TIERS {
                assert_eq!(
                    gate.gpu_held_until(tier).is_none(),
                    proceeds.contains(&tier),
                    "{tier:?} during {motion:?}"
                );
            }
        }
    }

    /// A motion holds GPU steps alone. Thumbnail reads and summary reads are
    /// CPU work, which waits only for demand from a higher tier.
    #[test]
    fn a_motion_does_not_hold_cpu_work() {
        let gate = Arc::new(crate::priority::Gate::default());
        let far = web_time::Instant::now() + FAR;
        gate.moving_until(Motion::PhotoView, Some(far));
        gate.moving_until(Motion::BrowserScroll, Some(far));
        for tier in [Priority::Thumbnail, Priority::Summary] {
            assert!(gate.ready(tier));
            // A hang here is CPU work waiting for a motion.
            gate.run(tier, || {
                crate::priority::checkpoint();
                crate::priority::checkpoint_or_cancel().unwrap();
            });
            assert_eq!(gate.attempt(tier, |cancel| cancel()), Some(false));
        }
        assert_eq!(gate.gpu_waiting(), 0);
    }

    /// Run-ahead work on a thread that also serves the photo view reaches a
    /// GPU step during a browser scroll. It waits on the one gate, so the
    /// photo view's demand, which outranks the scroll, wakes it and it hands
    /// back as at any other checkpoint. Nothing rechecks on a timer: a hang
    /// here is a thread parked while higher work it may run is wanted.
    #[test]
    fn held_run_ahead_work_gives_way_to_the_photo_view_during_a_browser_scroll() {
        let gate = Arc::new(crate::priority::Gate::default());
        gate.moving_until(Motion::BrowserScroll, Some(web_time::Instant::now() + FAR));
        let worker = gate.clone();
        let thread = crate::platform::thread::spawn(move || {
            worker.speculate(|cancelled| {
                worker.before_gpu_step(Priority::Speculative);
                cancelled()
            })
        });
        held(&gate, 1);
        let _view = gate.demand(Priority::Viewport);
        assert_eq!(thread.join().unwrap(), Some(true));
        assert_eq!(gate.gpu_waiting(), 0);
    }

    /// Lower-tier work keeps the submission before its own in flight, and
    /// nothing older. This bounds the work a frame can queue behind, not the
    /// time that work takes.
    #[test]
    #[ignore = "gpu"]
    fn lower_tier_work_keeps_at_most_two_submissions_unfinished() {
        const MOST_UNFINISHED: usize = 2;
        const SUBMISSIONS: usize = 64;
        let gpu = Gpu::new().unwrap();
        let gate = Arc::new(crate::priority::Gate::default());
        let mut most = 0;
        gate.run(crate::priority::Priority::Export, || {
            let tick = gpu.tick();
            for _ in 0..SUBMISSIONS {
                gpu.submit(
                    gpu.device.create_command_encoder(&Default::default()),
                    Work::default(),
                );
                most = most.max(gpu.ledger.books().unfinished());
            }
            tick.complete(gpu.last_submission()).unwrap();
        });
        assert!(
            (1..=MOST_UNFINISHED).contains(&most),
            "{most} lower-tier submissions were unfinished at once"
        );
    }

    #[test]
    fn a_motion_nothing_ends_rests_at_the_time_it_stated() {
        let gate = Arc::new(crate::priority::Gate::default());
        gate.moving_until(Motion::BrowserScroll, Some(web_time::Instant::now() + FAR));
        let worker = gate.clone();
        let thread = crate::platform::thread::spawn(move || {
            worker.run(Priority::Thumbnail, || {
                worker.before_gpu_step(Priority::Thumbnail)
            })
        });
        held(&gate, 1);
        // No frame follows the motion, as when the window is hidden
        // mid-scroll. Nothing ends it but the rest it stated.
        gate.moving_until(
            Motion::BrowserScroll,
            Some(web_time::Instant::now() + Duration::from_millis(1)),
        );
        assert!(thread.join().unwrap());
        assert!(!gate.before_gpu_step(Priority::Thumbnail));
    }

    /// A lower-tier tick of the scheduler runs without a priority context, at
    /// the tier the scheduler stated. Motions hold its submissions by that
    /// tier: a browser scroll holds a Thumbnail tick, and viewport work's rest
    /// holds a Speculative one.
    #[test]
    #[ignore = "gpu"]
    fn a_lower_tier_tick_without_a_context_is_held_by_its_tier() {
        for (motion, tier) in [
            (Motion::BrowserScroll, Priority::Thumbnail),
            (Motion::ViewportWork, Priority::Speculative),
        ] {
            let gpu = Arc::new(Gpu::new().unwrap());
            let gate = gpu.priority();
            gpu.set_tier(tier);
            gate.moving_until(motion, Some(web_time::Instant::now() + FAR));
            let submitter = gpu.clone();
            let thread = crate::platform::thread::spawn(move || {
                submitter.submit(
                    submitter.device.create_command_encoder(&Default::default()),
                    Work::default(),
                );
            });
            while gate.gpu_waiting() == 0 && !thread.is_finished() {
                crate::platform::thread::yield_now();
            }
            assert_eq!(
                gate.gpu_waiting(),
                1,
                "{tier:?} submitted during {motion:?}"
            );
            assert!(gpu.last_submission().is_none());
            gate.moving_until(motion, None);
            thread.join().unwrap();
            assert!(gpu.last_submission().is_some());
        }
    }

    /// A viewport tick retires the lower-tier jobs it displaces. That wait is
    /// the viewport tick's, so viewport work's rest, which holds the
    /// Speculative work being retired, must not hold it.
    #[test]
    #[ignore = "gpu"]
    fn retiring_lower_tier_work_waits_at_the_tier_of_the_tick() {
        const STALL_ITERATIONS: u32 = 1 << 20;
        let gpu = Arc::new(Gpu::new().unwrap());
        let gate = gpu.priority();
        gpu.set_tier(Priority::Speculative);
        let mut own = gpu.own_work();
        gpu.stall_next_submission(STALL_ITERATIONS);
        own.record(&gpu, || {
            gpu.submit(
                gpu.device.create_command_encoder(&Default::default()),
                Work::default(),
            );
        });
        gate.viewport_worked();
        gpu.set_tier(Priority::Viewport);
        let thread = crate::platform::thread::spawn(move || {
            let _ = own.retire();
        });
        while gate.gpu_waiting() == 0 && !thread.is_finished() {
            crate::platform::thread::yield_now();
        }
        let held = gate.gpu_waiting();
        gate.moving_until(Motion::ViewportWork, None);
        thread.join().unwrap();
        assert_eq!(held, 0, "the viewport tick's wait was held");
    }

    /// A lower-tier tick of the scheduler runs without a priority context,
    /// so higher demand cannot pause it. It still keeps one submission ahead
    /// of its own at most: demand must never let it flood the queue ahead of
    /// the work that outranks it.
    #[test]
    #[ignore = "gpu"]
    fn a_lower_tier_tick_keeps_its_bound_while_higher_demand_lasts() {
        const MOST_UNFINISHED: usize = 2;
        const SUBMISSIONS: usize = 64;
        let gpu = Gpu::new().unwrap();
        let _viewport = gpu.priority().demand(crate::priority::Priority::Viewport);
        gpu.set_tier(crate::priority::Priority::Thumbnail);
        let mut most = 0;
        for _ in 0..SUBMISSIONS {
            gpu.submit(
                gpu.device.create_command_encoder(&Default::default()),
                Work::default(),
            );
            most = most.max(gpu.ledger.books().unfinished());
        }
        gpu.wait_for_submitted_work().unwrap();
        assert!(
            most <= MOST_UNFINISHED,
            "{most} submissions were unfinished at once"
        );
    }

    /// A tick leaves its own work in flight and waits for the tick before
    /// it. Completing with a finished job's last submission waits for it.
    #[test]
    #[ignore = "gpu"]
    fn a_tick_keeps_its_work_in_flight_until_a_job_finishes() {
        let gpu = Gpu::new().unwrap();
        let gate = Arc::new(crate::priority::Gate::default());
        gate.run(crate::priority::Priority::Speculative, || {
            let mut own = gpu.own_work();
            let tick = gpu.tick();
            own.record(&gpu, || {
                gpu.submit(
                    gpu.device.create_command_encoder(&Default::default()),
                    Work::default(),
                );
                gpu.submit(
                    gpu.device.create_command_encoder(&Default::default()),
                    Work::default(),
                );
            });
            tick.complete(None).unwrap();
            let first = own.last();
            let last = gpu.tick();
            own.record(&gpu, || {
                gpu.submit(
                    gpu.device.create_command_encoder(&Default::default()),
                    Work::default(),
                );
            });
            assert_ne!(own.last(), first);
            last.complete(own.last()).unwrap();
            assert!(!gpu.has_unfinished_work());
            own.retire().unwrap();
        });
    }

    /// A submission the device reports failed is marked failed itself, never
    /// the one after it: the device counts the failure before the fence value
    /// that retires the submission advances. Each round polls without pause,
    /// so a fence value read ahead of the count would be seen.
    #[test]
    #[ignore = "gpu macos"]
    #[cfg(macos)]
    fn a_failed_submission_is_marked_failed_before_it_retires() {
        const ROUNDS: usize = 300;
        let gpu = Gpu::new().unwrap();
        let mut previous = None;
        for round in 0..ROUNDS {
            let fails = round % 3 == 1;
            if fails {
                gpu.fail_submission(1);
            }
            gpu.submit(
                gpu.device.create_command_encoder(&Default::default()),
                Work::default(),
            );
            let id = gpu.last_submission().unwrap();
            while gpu.ledger.books().status(id) == ledger::Status::Unfinished {
                gpu.device.poll(wgpu::PollType::Poll).unwrap();
            }
            let books = gpu.ledger.books();
            assert_eq!(books.failed_within(id, id), fails, "round {round}");
            if let Some(previous) = previous {
                assert_eq!(books.failed_within(previous, previous), round % 3 == 2);
            }
            previous = Some(id);
        }
    }

    /// A readback whose copy did not run fails instead of returning what the
    /// staging buffer held. The next readback of the same storage succeeds.
    #[test]
    #[ignore = "gpu macos"]
    #[cfg(macos)]
    fn a_readback_whose_copy_failed_fails() {
        let gpu = Gpu::new().unwrap();
        let samples = [1_u32, 2, 3, 4];
        let source = gpu
            .test_context()
            .upload("Failed readback fixture", &samples)
            .unwrap();
        gpu.wait_for_submitted_work().unwrap();
        gpu.fail_submission(1);
        let error = gpu.readback(&source).unwrap_err();
        assert!(work_failed(error.as_ref()), "{error}");
        assert_eq!(
            gpu.readback(&source).unwrap(),
            bytemuck::cast_slice::<u32, u8>(&samples)
        );
    }
}

#[cfg(test)]
mod accounting_tests {
    use super::*;

    #[test]
    fn ordinary_trace_counts_reserved_pass_capacity_without_a_device() {
        let mut trace = GpuTrace::default();
        trace.passes.reserve_exact(3);
        trace.passes.push(TracePass {
            label: "example",
            submission: 1,
            context: Some(Default::default()),
        });
        let expected = trace.passes.capacity() * size_of::<TracePass>();
        for clear in [false, true] {
            if clear {
                trace.passes.clear();
            }
            let mut retained = crate::recipe::RetainedBytes::default();
            assert_eq!(trace.account(&mut retained), Some(()));
            assert_eq!(retained.bytes(), expected);
        }
    }
}

#[cfg(test)]
mod pipeline_tests {
    use super::*;

    /// Engines build pipelines on first use, so a test must build every one
    /// to catch a shader the GPU rejects.
    #[test]
    #[ignore = "gpu"]
    fn every_kernel_pipeline_builds() {
        let lazy = Gpu::new().unwrap();
        let mut built = 0;
        let gpu = Gpu::from_device_progress(
            lazy.device.clone(),
            lazy.queue.clone(),
            lazy.adapter_name.clone(),
            &mut Profile::default(),
            &mut |done, _| built = done,
        )
        .unwrap();
        assert_eq!(built, kernels::SOURCES.len());
        assert!(gpu
            .pipelines
            .iter()
            .all(|pipeline| pipeline.get().is_some()));
        gpu.prepare_color_field().unwrap();
    }
}
