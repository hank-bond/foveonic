//! Paces polling for GPU completions and waits for buffer mappings while parking the caller outside wgpu's device locks.

use crate::platform::sync::mpsc;
use crate::priority::Gate;
use crate::source::Result;
use web_time::{Duration, Instant};

// A render waits many times, once per tick, so a coarse interval adds up.
// Keep 100 us polling for fast interactive passes (< 2 ms), then back off
// gently on long GPU waits so polling does not hammer wgpu device locks.
// The interval is a sleep, not a timed channel wait: Windows rounds timed
// parking up to its 15.6 ms timer tick, while sleep uses a high-resolution
// timer. Callbacks run inside `poll`, so waking on the channel gains little.
const FAST_POLL_INTERVAL: Duration = Duration::from_micros(100);
const MEDIUM_POLL_INTERVAL: Duration = Duration::from_micros(250);
const SLOW_POLL_INTERVAL: Duration = Duration::from_micros(500);
const LONG_POLL_INTERVAL: Duration = Duration::from_millis(1);
const FAST_WINDOW: Duration = Duration::from_millis(2);
const MEDIUM_WINDOW: Duration = Duration::from_millis(8);
const SLOW_WINDOW: Duration = Duration::from_millis(20);

pub(super) fn poll_interval(elapsed: Duration) -> Duration {
    if elapsed < FAST_WINDOW {
        FAST_POLL_INTERVAL
    } else if elapsed < MEDIUM_WINDOW {
        MEDIUM_POLL_INTERVAL
    } else if elapsed < SLOW_WINDOW {
        SLOW_POLL_INTERVAL
    } else {
        LONG_POLL_INTERVAL
    }
}

/// Waits for a buffer mapping. The caller supplies its interruption policy:
/// speculative readback may be interrupted. wgpu keeps a mapping callback
/// pending once the device is lost, so the wait fails then.
pub(super) fn wait<T>(
    device: &wgpu::Device,
    receiver: mpsc::Receiver<T>,
    gate: &Gate,
    tier: crate::priority::Priority,
    mut check: impl FnMut() -> Result<()>,
) -> Result<T> {
    let mut started = Instant::now();
    loop {
        check()?;
        if gate.device_lost() {
            return Err(super::failure(
                "device-lost",
                "the GPU device was lost".into(),
                serde_json::Value::Null,
            ));
        }
        if gate.before_gpu_step(tier) {
            // Time held for a display motion does not count toward GPU backoff.
            started = Instant::now();
        }
        device.poll(wgpu::PollType::Poll).map_err(|error| {
            super::failure("poll-completion", error.into(), serde_json::Value::Null)
        })?;
        match receiver.try_recv() {
            Ok(value) => return Ok(value),
            Err(mpsc::TryRecvError::Empty) => {
                crate::platform::thread::sleep(poll_interval(started.elapsed()))
            }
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
mod backoff_tests {
    use super::*;

    #[test]
    fn poll_interval_keeps_fast_cadence_then_backs_off_gently() {
        assert_eq!(poll_interval(Duration::ZERO), FAST_POLL_INTERVAL);
        assert_eq!(poll_interval(Duration::from_millis(1)), FAST_POLL_INTERVAL);
        assert_eq!(
            poll_interval(Duration::from_millis(2)),
            MEDIUM_POLL_INTERVAL
        );
        assert_eq!(poll_interval(Duration::from_millis(8)), SLOW_POLL_INTERVAL);
        assert_eq!(poll_interval(Duration::from_millis(20)), LONG_POLL_INTERVAL);
    }
}

#[cfg(test)]
#[path = "completion_test.rs"]
mod tests;
