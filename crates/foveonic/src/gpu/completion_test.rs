//! Checks submitted-work completion and readback without a blocking device poll.

use wgpu::util::DeviceExt;

#[test]
#[ignore = "requires a GPU, run serialized"]
fn completed_submission_preserves_copy_results_and_allows_later_work() {
    let gpu = crate::gpu::Gpu::test_executor();
    let values = [17_u32, 42, 65535, 1];
    let expected: &[u8] = bytemuck::cast_slice(&values);
    let source = gpu
        .device
        .create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("Completion input"),
            contents: expected,
            usage: wgpu::BufferUsages::COPY_SRC,
        });
    let target = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("Completion readback"),
        size: std::mem::size_of_val(&values) as u64,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    for _ in 0..2 {
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        encoder.copy_buffer_to_buffer(&source, 0, &target, 0, target.size());
        gpu.queue.submit([encoder.finish()]);
        gpu.wait_for_submitted_work().unwrap();
        crate::gpu::map_readback(
            &gpu.device,
            &target,
            &gpu.priority(),
            crate::priority::Priority::Viewport,
        )
        .unwrap();
        assert_eq!(&*target.slice(..).get_mapped_range().unwrap(), expected);
        target.unmap();
    }
}

/// A completion wait must not round up to the Windows timer tick (15.6 ms).
/// The copy runs a few milliseconds, well under one tick on any GPU, so the
/// rounding shows as overhead.
#[test]
#[ignore = "requires a GPU, run serialized"]
fn waiting_for_running_work_adds_far_less_than_a_timer_tick() {
    const BYTES: u64 = 64 << 20;
    const ROUNDS: usize = 9;
    const MOST_OVERHEAD: std::time::Duration = std::time::Duration::from_millis(5);
    let gpu = crate::gpu::Gpu::test_executor();
    let buffer = |usage| {
        gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Completion timing"),
            size: BYTES,
            usage,
            mapped_at_creation: false,
        })
    };
    let source = buffer(wgpu::BufferUsages::COPY_SRC);
    let target = buffer(wgpu::BufferUsages::COPY_DST);
    let submit = || {
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        encoder.copy_buffer_to_buffer(&source, 0, &target, 0, BYTES);
        gpu.queue.submit([encoder.finish()]);
    };
    let median = |wait: &dyn Fn()| {
        let mut times: Vec<_> = (0..ROUNDS)
            .map(|_| {
                let start = web_time::Instant::now();
                submit();
                wait();
                start.elapsed()
            })
            .collect();
        times.sort();
        times[ROUNDS / 2]
    };
    let blocking = median(&|| {
        gpu.device
            .poll(wgpu::PollType::wait_indefinitely())
            .unwrap();
    });
    let completion = median(&|| gpu.wait_for_submitted_work().unwrap());
    assert!(
        completion < blocking + MOST_OVERHEAD,
        "completion wait {completion:?} against blocking {blocking:?}"
    );
}

/// wgpu keeps a mapping callback pending once the device is lost, so a
/// mapping wait fails then instead of polling forever.
#[test]
#[ignore = "requires a GPU"]
fn a_mapping_wait_fails_once_the_device_is_lost() {
    let gpu = crate::gpu::Gpu::new().unwrap();
    let gate = crate::priority::Gate::default();
    gate.lose_device();
    let (_pending, receiver) = crate::platform::sync::mpsc::channel::<()>();
    let waited = super::wait(
        &gpu.device,
        receiver,
        &gate,
        crate::priority::Priority::Viewport,
        || Ok(()),
    );
    assert!(waited.is_err());
}
