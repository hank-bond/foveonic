//! Services completion notifications while parking the caller outside wgpu's device locks.

use crate::priority::Gate;
use crate::source::Result;
use std::{
    sync::mpsc,
    time::{Duration, Instant},
};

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

fn poll_interval(elapsed: Duration) -> Duration {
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

/// The callback captures work submitted before registration, including any UI
/// submission that raced with it. Submissions after registration do not extend it.
pub(super) fn submitted(device: &wgpu::Device, queue: &wgpu::Queue, gate: &Gate) -> Result<()> {
    wait(device, marker(queue, gate), Some(gate), || Ok(()))
}

/// Signals once the work submitted so far has finished. Registering can flush
/// pending writes as a submission, so it goes through the gate like a submit.
pub(super) fn marker(queue: &wgpu::Queue, gate: &Gate) -> mpsc::Receiver<()> {
    let (sender, receiver) = mpsc::channel();
    gate.submitting(|| {
        queue.on_submitted_work_done(move || {
            let _ = sender.send(());
        })
    });
    receiver
}

/// The caller supplies its existing interruption policy. Submitted-stage waits
/// drain fully before cancellation, while speculative readback may be interrupted.
pub(super) fn wait<T>(
    device: &wgpu::Device,
    receiver: mpsc::Receiver<T>,
    gate: Option<&Gate>,
    mut check: impl FnMut() -> Result<()>,
) -> Result<T> {
    let mut started = Instant::now();
    loop {
        check()?;
        if gate.is_some_and(Gate::before_gpu_step) {
            // Time held for a display motion does not count toward GPU backoff.
            started = Instant::now();
        }
        device.poll(wgpu::PollType::Poll).map_err(|error| {
            super::failure("poll-completion", error.into(), serde_json::Value::Null)
        })?;
        match receiver.try_recv() {
            Ok(value) => return Ok(value),
            Err(mpsc::TryRecvError::Empty) => std::thread::sleep(poll_interval(started.elapsed())),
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
