//! Resolves GPU timestamps once for native captures and headless reports.

use super::{Gpu, GpuTrace};
use crate::diagnostics::{self as diag, Category, Context, GpuInterval};
use crate::{
    platform::sync::{mpsc, Mutex},
    profile::{GpuTiming, Profile},
    source::Result,
};
use std::sync::{
    atomic::{AtomicU64, AtomicUsize, Ordering},
    Arc,
};

// A normal Quattro capture can enqueue 23 independent traces before the next
// application poll. Keep room for that burst without adding a profiling poll.
// Metal permits 32 counter sample buffers, one per timestamp query set:
// https://developer.apple.com/metal/limits/
// At 4096 timestamps per trace, explicit timestamp slots plus resolve/readback
// payload are bounded to 32 * 4096 * 8 * 3 = 3 MiB.
// Driver object overhead and bounded scalar pass metadata are additional.
const MAX_PENDING: usize = 32;
static NEXT_CLOCK: AtomicU64 = AtomicU64::new(1);

/// One identity and query budget for a device/queue and all its executor clones.
pub(super) struct DeviceDiagnostics {
    pub clock: u64,
    submission: AtomicU64,
    query: AtomicU64,
    pending: Arc<AtomicUsize>,
    readbacks: Mutex<std::collections::HashMap<u64, Readback>>,
}
impl Default for DeviceDiagnostics {
    fn default() -> Self {
        Self {
            clock: NEXT_CLOCK.fetch_add(1, Ordering::Relaxed),
            submission: AtomicU64::new(1),
            query: AtomicU64::new(1),
            pending: Default::default(),
            readbacks: Mutex::new(Default::default()),
        }
    }
}
impl DeviceDiagnostics {
    pub fn submission(&self) -> u64 {
        if diag::enabled() {
            self.submission.fetch_add(1, Ordering::Relaxed)
        } else {
            0
        }
    }
    /// Headless requests also need a distinct number for each batch.
    pub(super) fn dispatch_submission(&self, recorded: u64) -> u64 {
        if recorded == 0 {
            self.submission.fetch_add(1, Ordering::Relaxed)
        } else {
            recorded
        }
    }

    // fetch_update remains available on the workspace minimum Rust version.
    #[allow(deprecated)]
    pub(super) fn reserve(&self, passes: u32, supported: bool) -> Option<QueryReservation> {
        let capture = diag::active_mode().gpu().then(diag::capture_id).flatten();
        let id = self.query.fetch_add(1, Ordering::Relaxed);
        let reason = if !supported {
            Some("timestamps-unsupported")
        } else if passes > wgpu::QUERY_SET_MAX_QUERIES / 2 {
            Some("query-capacity")
        } else if self
            .pending
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |pending| {
                (pending < MAX_PENDING).then_some(pending + 1)
            })
            .is_err()
        {
            Some("pending-budget")
        } else {
            None
        };
        if let Some(reason) = reason {
            let capture = capture?;
            diag::event_in_capture(capture, Category::Gpu, "gpu.query.dropped", |fields| {
                fields
                    .u64("capture_id", capture)
                    .u64("query", id)
                    .u64("clock_id", self.clock)
                    .str("reason", reason)
                    .u64("maximum_passes", passes as u64);
            });
            return None;
        }
        let trace = QueryReservation {
            pending: self.pending.clone(),
            clock: self.clock,
            capture,
            id,
            context: diag::current_context(),
            complete: false,
        };
        trace.event("gpu.query.started", |fields| {
            fields.u64("maximum_passes", passes as u64);
        });
        trace.pending();
        Some(trace)
    }
}

/// The slot covers both encoding and the asynchronous readback, even with no recorder.
pub(super) struct QueryReservation {
    pending: Arc<AtomicUsize>,
    clock: u64,
    capture: Option<u64>,
    id: u64,
    context: Option<Context>,
    complete: bool,
}
impl QueryReservation {
    fn event(&self, name: &str, fields: impl FnOnce(&mut diag::Fields<'_>)) {
        if let Some(capture) = self.capture {
            diag::with_context(self.context, || {
                diag::event_in_capture(capture, Category::Gpu, name, |values| {
                    values
                        .u64("capture_id", capture)
                        .u64("query", self.id)
                        .u64("clock_id", self.clock);
                    fields(values);
                })
            });
        }
    }
    fn pending(&self) {
        self.event("gpu.query.pending", |fields| {
            fields
                .u64("pending", self.pending.load(Ordering::Acquire) as u64)
                .u64("limit", MAX_PENDING as u64);
        });
    }
    fn resolved(&mut self, passes: usize) {
        self.complete = true;
        self.event("gpu.query.resolved", |fields| {
            fields.u64("passes", passes as u64);
        });
    }
    pub(super) fn failed(&mut self, reason: &str) {
        self.complete = true;
        self.event("gpu.query.failed", |fields| {
            fields.str("reason", reason);
        });
    }
}
impl Drop for QueryReservation {
    fn drop(&mut self) {
        if !self.complete {
            self.event("gpu.query.dropped", |fields| {
                fields.str("reason", "unfinalized");
            });
        }
        self.pending.fetch_sub(1, Ordering::AcqRel);
        self.pending();
    }
}

// The device owns the callback. Keep its resources here so dropping the last
// executor can release them even when nobody polls the device again.
struct Readback {
    query: super::TimestampQueries,
    passes: Vec<GpuTiming>,
    buffer: wgpu::Buffer,
    _charges: [super::attribution::Charge; 2],
    sender: Option<mpsc::Sender<Vec<GpuTiming>>>,
    period: f64,
}
impl Readback {
    fn finish(mut self, result: std::result::Result<(), wgpu::BufferAsyncError>) {
        let reservation = &mut self.query.reservation;
        let passes = &mut self.passes;
        match result {
            Ok(()) => {
                {
                    let bytes = self
                        .buffer
                        .slice(..)
                        .get_mapped_range()
                        .expect("mapped timestamps");
                    for (pass, pair) in passes.iter_mut().zip(bytes.as_chunks::<16>().0) {
                        let (a, b) = pair.split_at(8);
                        let start = u64::from_ne_bytes(a.try_into().unwrap());
                        let end = u64::from_ne_bytes(b.try_into().unwrap());
                        pass.milliseconds = end
                            .checked_sub(start)
                            .map(|ticks| ticks as f64 * self.period / 1_000_000.);
                        if let Some(capture_id) = reservation.capture {
                            diag::with_context(reservation.context, || {
                                diag::gpu_interval(
                                    pass.kernel,
                                    &GpuInterval {
                                        capture_id,
                                        submission: pass.submission,
                                        clock_id: pass.clock_id,
                                        start_tick: start,
                                        end_tick: end,
                                        nanoseconds_per_tick: self.period,
                                    },
                                    |fields| {
                                        fields
                                            .u64("query", reservation.id)
                                            .u64("dispatch", pass.dispatch as u64)
                                            .str("stage", pass.stage);
                                    },
                                );
                            });
                        }
                    }
                }
                self.buffer.unmap();
                reservation.resolved(passes.len());
            }
            Err(error) => reservation.failed(&error.to_string()),
        }
        if let Some(sender) = self.sender {
            let _ = sender.send(self.passes);
        }
    }
}

/// Only explicit headless GPU reports wait for the results, in submission order.
pub(crate) struct PendingTimings(mpsc::Receiver<Vec<GpuTiming>>);

impl PendingTimings {
    pub(crate) fn collect(self, gpu: &Gpu, profile: &mut Profile) -> Result<()> {
        if let Ok(timings) = self.0.try_recv() {
            profile.gpu.extend(timings);
            return Ok(());
        }
        let _wait = diag::scope_with(Category::Gpu, "gpu.wait", |fields| {
            fields
                .str("reason", "timestamps")
                .bool("blocking_poll", false);
        });
        let timings = super::completion::wait(
            &gpu.device,
            self.0,
            &gpu.gate,
            gpu.tier(),
            crate::priority::checkpoint_or_cancel,
        )?;
        profile.gpu.extend(timings);
        Ok(())
    }
}

impl Gpu {
    /// Resolving a group never polls the device or waits on the foreground gate.
    pub(super) fn resolve_trace(&self, trace: GpuTrace) -> Option<PendingTimings> {
        if trace.passes.is_empty() {
            if let Some(mut query) = trace.query {
                query.reservation.resolved(0);
            }
            return None;
        }
        let (sender, receiver) = trace.headless.then(mpsc::channel).unzip();
        let output = receiver.map(PendingTimings);
        let Some(mut query) = trace.query else {
            if let Some(sender) = sender {
                let _ = sender.send(trace.passes);
            }
            return output;
        };
        let group = &mut query.reservation;
        if !trace.headless && group.capture != diag::capture_id() {
            return None;
        }
        let count = trace.passes.len() as u32 * 2;
        let size = u64::from(count) * super::TIMESTAMP_BYTES;
        let buffer = |label, usage| {
            self.allocate(super::Owner::Profiling, label, size, |device| {
                device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some(label),
                    size,
                    usage,
                    mapped_at_creation: false,
                })
            })
        };
        let buffers = || -> crate::source::Result<_> {
            let resolved = buffer(
                "Capture timestamp resolve",
                wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
            )?;
            let readback = buffer(
                "Capture timestamp readback",
                wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            )?;
            Ok((resolved, readback))
        };
        // A capture is diagnostic: with GPU memory full it goes without these timings.
        let ((resolved, resolved_charge), (readback, readback_charge)) = match buffers() {
            Ok(buffers) => buffers,
            Err(error) => {
                group.failed(&error.to_string());
                if let Some(sender) = sender {
                    let _ = sender.send(trace.passes);
                }
                return output;
            }
        };
        let mut encoder = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("Capture timestamp resolve"),
            });
        encoder.resolve_query_set(&query.set, 0..count, &resolved, 0);
        encoder.copy_buffer_to_buffer(&resolved, 0, &readback, 0, size);
        self.activity
            .lock()
            .expect("GPU activity counter")
            .timestamp_resolves += 1;
        let submission = self.submit_diagnostic(encoder);
        group.event("gpu.query.resolve_submitted", |fields| {
            fields
                .u64("submission", submission)
                .u64("bytes", size)
                .bool("diagnostic", true);
        });
        let id = group.id;
        let pending = Readback {
            query,
            passes: trace.passes,
            buffer: readback.clone(),
            _charges: [resolved_charge, readback_charge],
            sender,
            period: f64::from(self.queue.get_timestamp_period()),
        };
        self.diagnostics
            .readbacks
            .lock()
            .unwrap()
            .insert(id, pending);
        let device = Arc::downgrade(&self.diagnostics);
        readback
            .slice(..)
            .map_async(wgpu::MapMode::Read, move |result| {
                if let Some(device) = device.upgrade() {
                    let pending = device.readbacks.lock().unwrap().remove(&id).unwrap();
                    pending.finish(result);
                }
            });
        output
    }
}

#[cfg(test)]
#[path = "diagnostics_test.rs"]
mod tests;
