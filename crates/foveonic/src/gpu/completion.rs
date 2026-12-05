//! Paces polling for GPU completions and waits for buffer mappings while parking the caller outside wgpu's device locks.

use crate::platform::sync::mpsc;
use crate::priority::Gate;
use crate::source::Result;
use web_time::{Duration, Instant};

// A render waits many times, once per tick, so a coarse interval adds up.
// Keep 100 us polling for fast interactive passes (< 2 ms), then back off
// gently on long GPU waits so polling does not hammer wgpu device locks.
// Native targets sleep for the interval (see `platform::sync::mpsc::pause_for`).
// Callbacks run inside `poll` there, so waking on the channel gains little. A
// browser delivers them from its event loop and wakes the waiting task.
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
                mpsc::pause_for(&receiver, poll_interval(started.elapsed()))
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
