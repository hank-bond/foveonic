//! Checks manual GPU capture without gate waits and preserves explicit synchronized measurements.

use super::*;
use crate::platform::sync::mpsc;
use crate::{
    diagnostics::{CaptureConfig, Recorder},
    priority,
    profile::{Mode, Profile},
};
use std::path::PathBuf;
use std::time::Duration;

fn encode(gpu: &Gpu, trace: &mut GpuTrace, pipeline: &wgpu::ComputePipeline) {
    let kernel = crate::gpu::shader::color::matrix::MAIN;
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    {
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("Diagnostic test pass"),
            timestamp_writes: trace.writes(0),
        });
        pass.set_pipeline(pipeline);
        pass.dispatch_workgroups(1, 1, 1);
    }
    let submission = gpu.submit(
        encoder,
        super::super::Work::kernel(crate::gpu::shader::color::matrix::MAIN, 1),
    );
    gpu.record_dispatch(
        trace,
        gpu.diagnostics.dispatch_submission(submission),
        0,
        kernel,
        [1, 1],
        kernel.label(),
    );
}

#[test]
#[ignore = "gpu"]
fn manual_capture_resolves_on_normal_poll_without_a_foreground_gate_wait() {
    let gpu = Gpu::new().unwrap();
    assert!(gpu
        .device
        .features()
        .contains(wgpu::Features::TIMESTAMP_QUERY));
    let pipeline = pipeline(&gpu);
    let temporary = tempfile::tempdir().unwrap();
    let recorder = Recorder::new();
    recorder
        .start(CaptureConfig {
            mode: Mode::Gpu,
            ..Default::default()
        })
        .unwrap()
        .recv()
        .unwrap()
        .unwrap();
    let trace = {
        let _node = diag::enter(Context {
            task: 7,
            revision: 11,
            photo: 3,
            purpose: "current",
            node: Some(42),
        });
        let mut trace = gpu.trace(false, 1);
        encode(&gpu, &mut trace, &pipeline);
        trace
    };
    assert_eq!(
        trace
            .query
            .as_ref()
            .unwrap()
            .reservation
            .context
            .unwrap()
            .node,
        Some(42)
    );
    let executor = gpu.executor(crate::priority::Priority::Viewport);
    assert!(Arc::ptr_eq(&gpu.diagnostics, &executor.diagnostics));
    let gate = Arc::new(priority::Gate::default());
    let job_gate = gate.clone();
    let (entered_send, entered) = mpsc::channel();
    let (proceed, proceed_receive) = mpsc::channel();
    let (send, receive) = mpsc::channel();
    let profile = crate::platform::thread::scope(|scope| {
        let job = scope.spawn(move || {
            job_gate.run(priority::Priority::Speculative, || {
                entered_send.send(()).unwrap();
                // Viewport demand arrives while the capture is resolving.
                proceed_receive.recv().unwrap();
                let profile = executor.resolve_trace(trace);
                send.send(()).unwrap();
                profile
            })
        });
        entered.recv_timeout(Duration::from_secs(5)).unwrap();
        let foreground = gate.demand(crate::priority::Priority::Viewport);
        proceed.send(()).unwrap();
        let completed = receive.recv_timeout(Duration::from_secs(5));
        // Always release the gate before joining if a regression reintroduces blocking.
        drop(foreground);
        let result = job.join().unwrap();
        completed.expect("capture timestamp resolution waited behind the foreground gate");
        result
    });
    assert!(
        profile.is_none(),
        "manual capture must not select the synchronous profiler"
    );
    // This represents the application's existing completion/presentation polling;
    // resolve_trace itself must never poll or wait for its readback.
    gpu.device
        .poll(wgpu::PollType::wait_indefinitely())
        .expect("GPU polling failed");
    assert_eq!(gpu.diagnostics.pending.load(Ordering::Acquire), 0);

    let mut headless = gpu.trace(true, 1);
    encode(&gpu, &mut headless, &pipeline);
    let mut profile = Profile::new(Mode::Gpu);
    gpu.resolve_trace(headless)
        .unwrap()
        .collect(&gpu, &mut profile)
        .unwrap();
    assert_eq!(
        profile.gpu.len(),
        1,
        "explicit scientific GPU profiling retains its result"
    );
    assert_eq!(gpu.diagnostics.pending.load(Ordering::Acquire), 0);
    assert!(profile.gpu[0].milliseconds.is_some());
    // Timing is diagnostic: with GPU memory full the work goes untimed.
    let mut full = gpu.trace(true, 1);
    encode(&gpu, &mut full, &pipeline);
    gpu.failing_allocations.store(1, Ordering::Relaxed);
    let mut untimed = Profile::new(Mode::Gpu);
    gpu.resolve_trace(full)
        .unwrap()
        .collect(&gpu, &mut untimed)
        .unwrap();
    assert_eq!(untimed.gpu.len(), 1);
    assert!(untimed.gpu[0].milliseconds.is_none());
    // Failure before the first write must not look like an empty successful group.
    let events = diag::test_events::start();
    gpu.failing_allocations.store(1, Ordering::Relaxed);
    let mut missing = gpu.trace(false, 1);
    encode(&gpu, &mut missing, &pipeline);
    assert!(gpu.resolve_trace(missing).is_none());
    let failures = events.named("gpu.query.failed");
    assert_eq!(failures.len(), 1);
    assert_eq!(failures[0].str("reason"), Some("timestamp allocation"));
    assert!(events.named("gpu.query.resolved").is_empty());
    drop(events);
    let directory = std::env::var_os("FOVEONIC_GPU_DIAGNOSTIC_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| temporary.path().join("gpu"));
    recorder
        .stop_save(
            directory,
            serde_json::json!({"scenario":"async-gpu-timestamp-test","gpu_observations":"device"}),
        )
        .unwrap()
        .recv()
        .unwrap()
        .unwrap();
}

#[test]
#[ignore = "gpu"]
fn executor_clones_share_one_bounded_capture_query_budget() {
    let gpu = Gpu::new().unwrap();
    assert!(gpu
        .device
        .features()
        .contains(wgpu::Features::TIMESTAMP_QUERY));
    let recorder = Recorder::new();
    let temporary = tempfile::tempdir().unwrap();
    recorder
        .start(CaptureConfig {
            mode: Mode::Gpu,
            ..Default::default()
        })
        .unwrap()
        .recv()
        .unwrap()
        .unwrap();
    let executor = gpu.executor(crate::priority::Priority::Viewport);
    // The observed native Quattro burst needs 23 tiny traces before a normal
    // poll services callbacks. Both executor handles use the same admission cap.
    let mut traces: Vec<_> = (0..23)
        .map(|index| {
            let trace = if index % 2 == 0 {
                gpu.trace(false, 1)
            } else {
                executor.trace(false, 1)
            };
            assert!(trace.query.is_some(), "normal 23-trace burst was dropped");
            trace
        })
        .collect();
    assert_eq!(executor.diagnostics.pending.load(Ordering::Acquire), 23);
    for _ in traces.len()..MAX_PENDING {
        let trace = executor.trace(false, 1);
        assert!(trace.query.is_some());
        traces.push(trace);
    }
    assert_eq!(
        executor.diagnostics.pending.load(Ordering::Acquire),
        MAX_PENDING
    );
    assert!(gpu.trace(false, 1).query.is_none());
    assert!(executor.trace(false, 1).query.is_none());
    assert!(executor.trace(true, 1).query.is_none());
    let mut context = executor.test_context().timed(Mode::Off);
    let sensor = crate::source::SensorSamples::Unsigned(vec![1, 2]);
    context.upload_sensor("at capacity", &sensor).unwrap();
    drop(traces);
    assert_eq!(gpu.diagnostics.pending.load(Ordering::Acquire), 0);
    context
        .upload_sensor("capacity recovered", &sensor)
        .unwrap();
    assert!(context.finish_timings().is_empty());
    assert_eq!(executor.activity().timestamp_resolves, 1);
    executor
        .device
        .poll(wgpu::PollType::wait_indefinitely())
        .unwrap();
    recorder
        .stop_save(
            temporary.path().join("budget"),
            serde_json::json!({"scenario":"gpu-query-budget"}),
        )
        .unwrap()
        .recv()
        .unwrap()
        .unwrap();
}

fn pipeline(gpu: &Gpu) -> wgpu::ComputePipeline {
    let shader = gpu
        .device
        .create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Diagnostic test shader"),
            source: wgpu::ShaderSource::Wgsl("@compute @workgroup_size(1) fn main() {}".into()),
        });
    gpu.device
        .create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("Diagnostic test pipeline"),
            layout: None,
            module: &shader,
            entry_point: Some("main"),
            compilation_options: Default::default(),
            cache: None,
        })
}

#[test]
#[ignore = "gpu"]
fn abandoned_timing_readback_releases_the_device() {
    let gpu = Gpu::new().unwrap();
    let ledger = Arc::downgrade(&gpu.ledger);
    let mut trace = gpu.trace(true, 1);
    encode(&gpu, &mut trace, &pipeline(&gpu));
    drop(gpu.resolve_trace(trace).unwrap());
    drop(gpu);
    assert!(ledger.upgrade().is_none());
}

#[test]
#[ignore = "gpu"]
fn headless_queries_share_the_device_limit() {
    let gpu = Gpu::new().unwrap();
    let other = gpu.executor(priority::Priority::Viewport);
    let traces: Vec<_> = (0..MAX_PENDING).map(|_| gpu.trace(true, 1)).collect();
    assert!(traces.iter().all(|t| t.query.is_some()));
    assert!(other.trace(true, 1).query.is_none());
    drop(traces);
    assert!(other.trace(true, 1).query.is_some());
}
