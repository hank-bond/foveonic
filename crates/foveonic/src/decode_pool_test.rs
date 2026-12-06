//! Verifies planes and rows share the host pool, join failures and preserve cancellation.

use super::*;
use crate::platform::sync::mpsc;
use crate::platform::sync::Condvar;
use crate::platform::sync::Mutex;
use std::time::Duration;

type Latch = (Mutex<bool>, Condvar);

#[test]
fn borrowed_cpu_preparation_and_planes_share_capacity_and_cancellation() {
    let pool = shared().unwrap();
    let gate = Arc::new(priority::Gate::default());
    let values = [3, 5, 7];
    priority::interruptible(gate.clone(), || {
        cpu(|| {
            assert!(pool.0.current_thread_index().is_some());
            assert!(priority::context().is_some());
            Ok(())
        })?;
        // The file caller waits outside the pool while planes run on it.
        assert_eq!(
            plane_parts(0..3, |channel| {
                assert!(pool.0.current_thread_index().is_some());
                Ok(values[channel])
            })?,
            values
        );
        let _foreground = gate.demand(crate::priority::Priority::Viewport);
        let ran = std::sync::atomic::AtomicBool::new(false);
        assert!(cpu(|| {
            ran.store(true, std::sync::atomic::Ordering::Relaxed);
            Ok(())
        })
        .unwrap_err()
        .is::<priority::Interrupted>());
        assert!(!ran.load(std::sync::atomic::Ordering::Relaxed));
        Ok::<_, Box<dyn std::error::Error + Send + Sync>>(())
    })
    .unwrap();
}

struct ReleaseAll(Arc<Vec<Latch>>);
impl Drop for ReleaseAll {
    fn drop(&mut self) {
        for latch in self.0.iter() {
            *latch.0.lock().unwrap() = true;
            latch.1.notify_all();
        }
    }
}
#[test]
fn planes_and_rows_use_the_persistent_host_pool() {
    let pool = shared().unwrap();
    assert!(std::ptr::eq(pool, shared().unwrap()));
    assert_eq!(pool.threads(), available_workers());
    let caller = crate::platform::thread::current().id();
    assert_eq!(
        plane_parts(0..3, |channel| {
            assert!(pool.0.current_thread_index().is_some());
            assert_ne!(crate::platform::thread::current().id(), caller);
            assert!(priority::context().is_none());
            Ok(channel + 1)
        })
        .unwrap(),
        [1, 2, 3]
    );
    let mut output = vec![0; pool.threads() * 4];
    rows(&mut output, 1, |first, chunk| {
        assert!(pool.0.current_thread_index().is_some());
        assert_ne!(crate::platform::thread::current().id(), caller);
        assert!(priority::context().is_none());
        for (offset, value) in chunk.iter_mut().enumerate() {
            *value = first + offset;
        }
        Ok(())
    })
    .unwrap();
    assert_eq!(output, (0..output.len()).collect::<Vec<_>>());
}

#[test]
fn outside_part_join_completes_while_a_worker_is_paused_by_viewport_demand() {
    let pool = Pool::new(2).unwrap();
    let gate = Arc::new(priority::Gate::default());
    let latches = Arc::new(vec![
        (Mutex::new(false), Condvar::new()),
        (Mutex::new(false), Condvar::new()),
    ]);
    let timeout = Duration::from_secs(10);
    let (started, start) = mpsc::channel();
    let (lower_started, lower_start) = mpsc::channel();
    let (done, finished) = mpsc::channel();
    crate::platform::thread::scope(|scope| {
        let _release = ReleaseAll(latches.clone());
        let demand = gate.demand(priority::Priority::Viewport);
        scope.spawn(|| {
            let output = pool.parts(0..2, |index| {
                started.send(index).unwrap();
                let (open, wake) = &latches[index];
                drop(
                    wake.wait_while(open.lock().unwrap(), |open| !*open)
                        .unwrap(),
                );
                Ok(index)
            });
            done.send(output).unwrap();
        });
        let first = start.recv_timeout(timeout).unwrap();
        let second = start.recv_timeout(timeout).unwrap();
        assert_ne!(first, second);
        scope.spawn(|| {
            pool.0.install(|| {
                let context = gate.context(priority::Priority::Export);
                priority::with_context(context, || {
                    lower_started.send(()).unwrap();
                    priority::checkpoint();
                });
            });
        });
        for (index, is_lower_start) in [(first, true), (second, false)] {
            let (open, wake) = &latches[index];
            *open.lock().unwrap() = true;
            wake.notify_one();
            if is_lower_start {
                lower_start.recv_timeout(timeout).unwrap();
            }
        }
        let output = finished.recv_timeout(timeout);
        drop(demand);
        assert_eq!(output.unwrap().unwrap(), [0, 1]);
    });
}

#[test]
fn row_failures_join_every_chunk_and_choose_row_order() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let completed = AtomicUsize::new(0);
    let mut output = [0; 16];
    let error = rows(&mut output, 1, |first, _| {
        completed.fetch_add(1, Ordering::SeqCst);
        Err(if first == 0 {
            "earliest row failed"
        } else {
            "later row failed"
        }
        .into())
    })
    .unwrap_err();
    assert_eq!(error.to_string(), "earliest row failed");
    let rows_per_chunk = 16_usize.div_ceil(shared().unwrap().threads());
    assert_eq!(
        completed.load(Ordering::SeqCst),
        16_usize.div_ceil(rows_per_chunk)
    );
    let gate = Arc::new(priority::Gate::default());
    priority::interruptible(gate.clone(), || {
        gate.interrupt_speculative();
        let mut output = [0; 16];
        let error = rows(&mut output, 1, |_, _| priority::checkpoint_or_cancel()).unwrap_err();
        assert!(error.is::<priority::Interrupted>());
    });
}

#[test]
fn cached_pool_failure_preserves_first_report_and_typed_cause() {
    use std::error::Error;
    let original: Box<dyn Error + Send + Sync> = Box::new(std::io::Error::from_raw_os_error(13));
    let text = original.to_string();
    let reported = crate::support::reported_error(
        "decode_pool.create",
        original,
        crate::support::OperationContext::default(),
    );
    let first = reported
        .downcast_ref::<crate::support::ReportedError>()
        .unwrap()
        .report
        .clone();
    let shared: Arc<dyn Error + Send + Sync> = Arc::from(reported);
    let a = SharedPoolError(shared.clone());
    let b = SharedPoolError(shared);
    assert_eq!(a.to_string(), text);
    let repeated = crate::support::report_error("later", &b, Default::default());
    assert!(Arc::ptr_eq(&first, &repeated));
    let cause = a.source().unwrap().source().unwrap();
    assert_eq!(
        cause
            .downcast_ref::<std::io::Error>()
            .unwrap()
            .raw_os_error(),
        Some(13)
    );
}

#[test]
fn only_cooperative_tasks_run_pool_work_inline() {
    assert!(!runs_inline_for(&crate::platform::NATIVE));
    assert!(runs_inline_for(&crate::platform::BROWSER));
}
