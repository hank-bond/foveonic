//! Runs X3F decoding and other independent CPU work on one host-sized pool.

use crate::{priority, source::Result};
use std::sync::{Arc, LazyLock};

pub(crate) struct Pool(rayon::ThreadPool);

type PoolFailure = Arc<dyn std::error::Error + Send + Sync>;

#[derive(Debug)]
struct SharedPoolError(PoolFailure);
impl std::fmt::Display for SharedPoolError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(f)
    }
}
impl std::error::Error for SharedPoolError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(self.0.as_ref())
    }
}

static HOST: LazyLock<std::result::Result<Pool, PoolFailure>> = LazyLock::new(|| {
    Pool::new(available_workers()).map_err(|error| {
        Arc::from(crate::support::reported_error(
            "decode_pool.create",
            error,
            crate::support::OperationContext {
                component: Some("processing CPU pool".into()),
                ..Default::default()
            },
        ))
    })
});

pub(crate) fn available_workers() -> usize {
    crate::platform::thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get)
}

/// Cooperative tasks share one thread, so a pool adds no capacity there. Its
/// work also must not interleave: a task that gives way inside pool work would
/// leave its unfinished jobs on the deque that the next task's work waits on.
fn runs_inline() -> bool {
    runs_inline_for(&crate::platform::CAPABILITIES)
}
fn runs_inline_for(capabilities: &crate::platform::Capabilities) -> bool {
    capabilities.threads == crate::platform::Threads::Cooperative
}

/// All processing CPU tasks share this persistent pool. It is
/// independent of the UI's global Rayon pool and creates no workers per photo.
pub(crate) fn shared() -> Result<&'static Pool> {
    HOST.as_ref()
        .map_err(|error| Box::new(SharedPoolError(error.clone())) as _)
}

/// Run borrowed CPU preparation within the same capacity as sensor decoding.
/// File I/O stays on its caller. Start plane and row phases from the caller,
/// never from inside this work.
pub(crate) fn cpu<T: Send>(work: impl FnOnce() -> Result<T> + Send) -> Result<T> {
    if runs_inline() {
        priority::checkpoint_or_cancel()?;
        return work();
    }
    let diagnostic = crate::diagnostics::current_context();
    let _admission = crate::diagnostics::scope(crate::diagnostics::Category::Cpu, "cpu.install");
    let scheduling = priority::context();
    shared()?.0.install(|| {
        let _context = diagnostic.map(crate::diagnostics::enter);
        let _work = crate::diagnostics::scope(crate::diagnostics::Category::Cpu, "cpu.execute");
        priority::with_context(scheduling, || {
            priority::checkpoint_or_cancel()?;
            work()
        })
    })
}
impl Pool {
    fn new(threads: usize) -> Result<Self> {
        Ok(Self(
            rayon::ThreadPoolBuilder::new()
                .num_threads(threads)
                .thread_name(|i| format!("processing-cpu-{i}"))
                .build()?,
        ))
    }
    pub fn threads(&self) -> usize {
        self.0.current_num_threads()
    }
    /// Borrow plane work safely: fragments and plane joins share the same FIFO
    /// workers, without copying compressed data or creating child threads.
    pub fn parts<I: Send, T: Send>(
        &self,
        parts: impl ExactSizeIterator<Item = I>,
        decode: impl Fn(I) -> Result<T> + Sync,
    ) -> Result<Vec<T>> {
        let mut results: Vec<_> = (0..parts.len()).map(|_| None).collect();
        self.0.in_place_scope_fifo(|scope| {
            for (index, (part, result)) in parts.zip(&mut results).enumerate() {
                let scheduling = priority::context();
                let diagnostic = crate::diagnostics::current_context();
                let decode = &decode;
                scope.spawn_fifo(move |_| {
                    let _context = diagnostic.map(crate::diagnostics::enter);
                    let _scope = crate::diagnostics::scope_with(
                        crate::diagnostics::Category::Cpu,
                        "decode.plane.part",
                        |fields| {
                            fields.u64("part", index as u64);
                        },
                    );
                    *result = Some(priority::decoding(scheduling, || {
                        priority::checkpoint_or_cancel()?;
                        decode(part)
                    }));
                });
            }
        });
        results
            .into_iter()
            .map(|result| {
                result
                    .ok_or_else(|| "missing sensor decode result".into())
                    .and_then(|r| r)
            })
            .collect()
    }
    fn rows<T: Send>(
        &self,
        output: &mut [T],
        row_size: usize,
        decode: &(impl Fn(usize, &mut [T]) -> Result<()> + Sync),
    ) -> Result<()> {
        let chunk_rows = (output.len() / row_size).div_ceil(self.threads());
        let chunk_size = chunk_rows * row_size;
        let mut results: Vec<_> = output.chunks(chunk_size).map(|_| None).collect();
        self.0.in_place_scope_fifo(|scope| {
            for (chunk, (output, result)) in
                output.chunks_mut(chunk_size).zip(&mut results).enumerate()
            {
                let scheduling = priority::context();
                let diagnostic = crate::diagnostics::current_context();
                scope.spawn_fifo(move |_| {
                    let _context = diagnostic.map(crate::diagnostics::enter);
                    let _scope = crate::diagnostics::scope_with(
                        crate::diagnostics::Category::Cpu,
                        "decode.rows",
                        |fields| {
                            fields.u64("first_row", (chunk * chunk_rows) as u64);
                            fields.u64("rows", (output.len() / row_size) as u64);
                        },
                    );
                    *result = Some(priority::decoding(scheduling, || {
                        priority::checkpoint_or_cancel()?;
                        decode(chunk * chunk_rows, output)
                    }));
                });
            }
        });
        // Scope completion joins every chunk. Row order, rather than completion
        // order, chooses the earliest damaged row when several chunks fail.
        results
            .into_iter()
            .try_for_each(|result| result.ok_or("missing sensor row result")?)
    }
}

/// Run one flat phase of plane work on the shared pool. The file caller waits
/// outside the pool, so a worker never waits on its own fragments.
pub(crate) fn plane_parts<I: Send, T: Send>(
    parts: impl ExactSizeIterator<Item = I>,
    decode: impl Fn(I) -> Result<T> + Sync,
) -> Result<Vec<T>> {
    if runs_inline() {
        return parts
            .map(|part| {
                priority::checkpoint_or_cancel()?;
                decode(part)
            })
            .collect();
    }
    let pool = shared()?;
    debug_assert!(pool.0.current_thread_index().is_none());
    pool.parts(parts, decode)
}

/// Decode independent rows into disjoint output slices on the same processing
/// pool as sensor planes. Every task inherits its caller's priority and cancellation.
pub(crate) fn rows<T: Send>(
    output: &mut [T],
    row_size: usize,
    decode: impl Fn(usize, &mut [T]) -> Result<()> + Sync,
) -> Result<()> {
    if output.is_empty() {
        return Ok(());
    }
    assert!(row_size != 0 && output.len().is_multiple_of(row_size));
    if runs_inline() {
        priority::checkpoint_or_cancel()?;
        return decode(0, output);
    }
    let pool = shared()?;
    // A processing-pool worker waiting here can take a paused lower-tier job
    // and never resume.
    debug_assert!(pool.0.current_thread_index().is_none());
    pool.rows(output, row_size, &decode)
}

#[cfg(test)]
#[path = "decode_pool_test.rs"]
mod tests;
