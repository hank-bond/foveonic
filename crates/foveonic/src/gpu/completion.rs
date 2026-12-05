//! Services completion notifications while parking the caller outside wgpu's device locks.

use crate::platform::sync::mpsc;
use crate::source::Result;

// A render waits many times, once per tick, so a coarse interval adds up.
#[cfg(not(target_arch = "wasm32"))]
const POLL_INTERVAL: std::time::Duration = std::time::Duration::from_micros(100);

/// The callback captures work submitted before registration, including any UI
/// submission that raced with it. Submissions after registration do not extend it.
pub(super) fn submitted(device: &wgpu::Device, queue: &wgpu::Queue) -> Result<()> {
    wait(device, marker(device, queue), || Ok(()))
}

/// Signals once the work submitted so far has finished.
pub(super) fn marker(device: &wgpu::Device, queue: &wgpu::Queue) -> mpsc::Receiver<()> {
    let (sender, receiver) = mpsc::channel();
    // wgpu 25's browser backend has no submitted-work notification. Mapping a
    // buffer written by one more queued copy resolves after the same work.
    #[cfg(target_arch = "wasm32")]
    {
        const MARKER_BYTES: u64 = 4;
        let buffer = |usage| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("Completion marker"),
                size: MARKER_BYTES,
                usage,
                mapped_at_creation: false,
            })
        };
        let source = buffer(wgpu::BufferUsages::COPY_SRC);
        let target = buffer(wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ);
        let mut encoder = device.create_command_encoder(&Default::default());
        encoder.copy_buffer_to_buffer(&source, 0, &target, 0, MARKER_BYTES);
        queue.submit([encoder.finish()]);
        // wgpu 25 does not destroy a browser buffer on drop, so the pending
        // map survives these handles going out of scope.
        target.slice(..).map_async(wgpu::MapMode::Read, move |_| {
            let _ = sender.send(());
        });
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = device;
        queue.on_submitted_work_done(move || {
            let _ = sender.send(());
        });
    }
    receiver
}

/// The caller supplies its existing interruption policy. Submitted-stage waits
/// drain fully before cancellation, while speculative readback may be interrupted.
pub(super) fn wait<T>(
    device: &wgpu::Device,
    receiver: mpsc::Receiver<T>,
    mut check: impl FnMut() -> Result<()>,
) -> Result<T> {
    loop {
        check()?;
        device.poll(wgpu::PollType::Poll).map_err(|error| {
            super::failure("poll-completion", error.into(), serde_json::Value::Null)
        })?;
        match receive(&receiver) {
            Ok(value) => return Ok(value),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(error) => {
                return Err(super::failure(
                    "completion-channel",
                    error.into(),
                    serde_json::Value::Null,
                ))
            }
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn receive<T>(receiver: &mpsc::Receiver<T>) -> std::result::Result<T, mpsc::RecvTimeoutError> {
    receiver.recv_timeout(POLL_INTERVAL)
}
/// A browser delivers GPU callbacks only from its event loop, so the wait
/// suspends this call stack for one turn instead of parking a thread.
#[cfg(target_arch = "wasm32")]
fn receive<T>(receiver: &mpsc::Receiver<T>) -> std::result::Result<T, mpsc::RecvTimeoutError> {
    receiver.try_recv().map_err(|error| match error {
        mpsc::TryRecvError::Empty => {
            event_loop_turn();
            mpsc::RecvTimeoutError::Timeout
        }
        mpsc::TryRecvError::Disconnected => mpsc::RecvTimeoutError::Disconnected,
    })
}

/// Wait for a GPU future on the calling thread.
#[cfg(not(target_arch = "wasm32"))]
pub fn block_on<F: std::future::Future>(future: F) -> F::Output {
    pollster::block_on(future)
}
/// Browser futures resolve on the event loop. The host page must enter the
/// module through a suspendable export for this wait to return.
#[cfg(target_arch = "wasm32")]
pub fn block_on<F: std::future::Future>(future: F) -> F::Output {
    let mut future = std::pin::pin!(future);
    let mut context = std::task::Context::from_waker(std::task::Waker::noop());
    loop {
        if let std::task::Poll::Ready(output) = future.as_mut().poll(&mut context) {
            return output;
        }
        event_loop_turn();
    }
}
#[cfg(target_arch = "wasm32")]
fn event_loop_turn() {
    crate::cooperative::yield_turn()
}

#[cfg(test)]
#[path = "completion_test.rs"]
mod tests;
