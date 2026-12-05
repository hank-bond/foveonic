//! Checks admission, waits and cost learning against a fake clock and a fake GPU
//! queue, and the release of a real device's ledger.

use super::*;
use std::cell::RefCell;
use std::collections::VecDeque;

/// CPU time between two submissions, during which nothing polls.
const ENCODE: Duration = Duration::from_micros(50);
/// CPU time one poll takes.
const POLL: Duration = Duration::from_micros(5);

/// A queue that runs each submission for its true GPU time, in order.
struct FakeGpu {
    base: Instant,
    clock: Duration,
    /// Unfinished submissions and when each finishes.
    queue: VecDeque<(SubmissionId, Duration)>,
    /// A submission the driver aborts: it completes without running.
    aborted: Option<SubmissionId>,
    /// Failed command buffers the device has counted.
    device_failures: u64,
}

impl FakeGpu {
    fn new() -> RefCell<Self> {
        RefCell::new(Self {
            base: Instant::now(),
            clock: Duration::ZERO,
            queue: VecDeque::new(),
            aborted: None,
            device_failures: 0,
        })
    }

    fn now(&self) -> Instant {
        self.base + self.clock
    }
}

/// Submit as the executor does: nothing waits after a submission.
fn submit(gpu: &RefCell<FakeGpu>, books: &Mutex<Books>, id: SubmissionId, cost: Duration) {
    submit_after(gpu, books, id, cost, 0);
}

/// Submit after `outside` untracked submissions have been made on the device.
fn submit_after(
    gpu: &RefCell<FakeGpu>,
    books: &Mutex<Books>,
    id: SubmissionId,
    cost: Duration,
    outside: u64,
) {
    let mut gpu = gpu.borrow_mut();
    let start = gpu
        .queue
        .back()
        .map_or(gpu.clock, |&(_, done)| done.max(gpu.clock));
    gpu.queue.push_back((id, start + cost));
    lock(books).submitted(id, gpu.now(), outside);
}

/// Higher demand, in fake time: work that can pause waits until it ends.
struct Demand {
    until: Duration,
}

struct FakeWaiter<'a> {
    gpu: &'a RefCell<FakeGpu>,
    books: &'a Mutex<Books>,
    demand: Option<Demand>,
    /// The device is lost: nothing unfinished will ever complete.
    lost: bool,
}

impl<'a> FakeWaiter<'a> {
    fn new(gpu: &'a RefCell<FakeGpu>, books: &'a Mutex<Books>) -> Self {
        Self {
            gpu,
            books,
            demand: None,
            lost: false,
        }
    }
}

impl Waiter for FakeWaiter<'_> {
    fn now(&self) -> Instant {
        self.gpu.borrow().now()
    }

    fn hold(&mut self) -> bool {
        false
    }

    fn device_lost(&self) -> bool {
        self.lost
    }

    fn give_way(&mut self) {
        if let Some(demand) = self.demand.take() {
            let mut gpu = self.gpu.borrow_mut();
            gpu.clock = gpu.clock.max(demand.until);
        }
    }

    fn poll(&mut self) -> Result<()> {
        if self.lost {
            return Err("device lost".into());
        }
        let mut gpu = self.gpu.borrow_mut();
        gpu.clock += POLL;
        while let Some(&(id, done)) = gpu.queue.front() {
            if done > gpu.clock {
                break;
            }
            gpu.queue.pop_front();
            if gpu.aborted == Some(id) {
                gpu.device_failures += 1;
            }
            lock(self.books).retired(id, gpu.now(), gpu.device_failures);
        }
        Ok(())
    }

    fn pause(&mut self, waited: Duration) {
        self.gpu.borrow_mut().clock += super::super::completion::poll_interval(waited);
    }
}

fn encode(gpu: &RefCell<FakeGpu>) {
    gpu.borrow_mut().clock += ENCODE;
}

/// Books that already know what `label` costs per unit.
fn measured(label: &'static str, units: u64, cost: Duration) -> Mutex<Books> {
    let mut books = Books::default();
    books.costs.insert(
        cost_key(Operation::Transfer(label), units),
        nanoseconds(cost) / units as f64,
    );
    Mutex::new(books)
}

/// A transfer whose size gives it its own size class.
fn work(label: &'static str, units: u64) -> Work {
    Work::transfer(label, units * TRANSFER_BYTES_PER_UNIT)
}

/// Viewport work of mixed sizes, from far below to near the allowance. Each
/// submission is admitted only when the predicted GPU time queued ahead of it
/// plus its own fits the allowance, or when nothing is queued. The bound is
/// on the estimate, not on time. Costs are learned as the work retires, so
/// after a few rounds the queue holds several submissions at once.
#[test]
fn the_queued_estimate_never_exceeds_the_allowance_unless_the_queue_was_empty() {
    const ROUNDS: usize = 200;
    let kinds = [
        // Longer than encoding the next submission, so a poll sees it
        // unfinished and it is measured. Shorter work stays unmeasured and
        // runs alone, which costs nothing: it is done before the next is ready.
        ("small", 1, Duration::from_micros(200)),
        ("medium", 16, Duration::from_millis(1)),
        ("large", 256, Duration::from_millis(5)),
        ("slow", 1024, Duration::from_millis(12)),
    ];
    let gpu = FakeGpu::new();
    let books = Mutex::new(Books::default());
    let mut deepest = 0;
    for round in 0..ROUNDS {
        let (label, units, cost) = kinds[round % kinds.len()];
        encode(&gpu);
        let mut waiter = FakeWaiter::new(&gpu, &books);
        let id = admit(&books, Priority::Viewport, &work(label, units), &mut waiter);
        {
            let books = lock(&books);
            assert!(
                books.queued() <= VIEWPORT_QUEUED_GPU_TIME || books.unfinished() == 1,
                "round {round}: {:?} queued in {} submissions",
                books.queued(),
                books.unfinished()
            );
            deepest = deepest.max(books.unfinished());
        }
        submit(&gpu, &books, id, cost);
    }
    assert!(deepest > 2, "learned costs never let work queue together");
    let learned = lock(&books).estimate(&work("large", 256)).unwrap();
    let truth = nanoseconds(Duration::from_millis(5));
    assert!(
        (learned - truth).abs() < truth / 4.,
        "learned {learned} ns for 5 ms of work"
    );
}

/// From a cold start, with the UI repainting between every engine
/// submission so no interval is ever charged and with a new size class each
/// time, as a drag over new patch sizes makes, nothing waits after it is
/// submitted. Unmeasured work counts as the whole allowance, so each joins
/// only an empty queue, and each waits at most once, at admission.
#[test]
fn unmeasured_work_never_waits_after_submission() {
    const ROUNDS: u32 = 40;
    let gpu = FakeGpu::new();
    let books = Mutex::new(Books::default());
    for round in 0..ROUNDS {
        encode(&gpu);
        let waits = lock(&books).admission_waits;
        let mut waiter = FakeWaiter::new(&gpu, &books);
        let id = admit(
            &books,
            Priority::Viewport,
            &work("patch", 1 << (round % 20)),
            &mut waiter,
        );
        assert!(lock(&books).admission_waits <= waits + 1);
        assert_eq!(lock(&books).unfinished(), 1, "round {round}");
        submit_after(
            &gpu,
            &books,
            id,
            Duration::from_millis(3),
            u64::from(round) + 1,
        );
    }
    assert_eq!(lock(&books).waits, 0);
    lock(&books).learn();
    assert_eq!(lock(&books).estimate(&work("patch", 1)), None);
}

/// Admission is the only wait before a measured submission, and nothing
/// waits after it: lower-tier work submits beside one unfinished submission
/// without waiting, and the next waits once, until only one is left ahead.
#[test]
fn a_submission_waits_once_and_only_before_it_is_submitted() {
    let gpu = FakeGpu::new();
    let books = measured("export", 1, Duration::from_millis(3));
    for expected_waits in [0, 0, 1, 2] {
        encode(&gpu);
        let mut waiter = FakeWaiter::new(&gpu, &books);
        let id = admit(&books, Priority::Export, &work("export", 1), &mut waiter);
        assert_eq!(lock(&books).admission_waits, expected_waits);
        // Nothing ahead but one: it went in as soon as the queue let it.
        assert!(lock(&books).unfinished() <= LOWER_TIER_AHEAD + 1);
        submit(&gpu, &books, id, Duration::from_millis(3));
    }
    assert_eq!(lock(&books).unfinished(), LOWER_TIER_AHEAD + 1);
    assert_eq!(lock(&books).waits, 0);
}

/// Work that can pause does not take a place while higher demand lasts: it
/// gives way first, and is admitted only after the demand has ended.
#[test]
fn paused_work_is_admitted_only_after_higher_demand_ends() {
    let gpu = FakeGpu::new();
    let books = Mutex::new(Books::default());
    let demand_ends = Duration::from_millis(40);
    let mut waiter = FakeWaiter {
        demand: Some(Demand { until: demand_ends }),
        ..FakeWaiter::new(&gpu, &books)
    };
    let id = admit(&books, Priority::Export, &work("export", 1), &mut waiter);
    submit(&gpu, &books, id, Duration::from_millis(1));
    assert!(gpu.borrow().clock >= demand_ends);
}

/// A command buffer the driver aborts completes as if it had run, and a
/// callback wgpu drops never runs. Each marks its own submission failed, the
/// ones around it stay clean, and neither leaves a wait hanging.
#[test]
fn aborted_work_and_lost_callbacks_count_as_failures() {
    let gpu = FakeGpu::new();
    let books = measured("step", 1, Duration::from_millis(2));
    let submit_step = || {
        let id = admit(
            &books,
            Priority::Viewport,
            &work("step", 1),
            &mut FakeWaiter::new(&gpu, &books),
        );
        submit(&gpu, &books, id, Duration::from_millis(2));
        id
    };
    let before = submit_step();
    let aborted = submit_step();
    gpu.borrow_mut().aborted = Some(aborted);
    let after = submit_step();
    wait_until(&books, after, "test", &mut FakeWaiter::new(&gpu, &books)).unwrap();
    assert_eq!(lock(&books).status(before), Status::Done);
    assert!(lock(&books).failed_within(aborted, aborted));
    assert!(!lock(&books).failed_within(before, before));
    assert!(!lock(&books).failed_within(after, after));
    let lost = lock(&books)
        .reserve(Priority::Viewport, &work("lost", 1), gpu.borrow().now())
        .unwrap();
    lock(&books).failed(lost, gpu.borrow().now());
    wait_until(&books, lost, "test", &mut FakeWaiter::new(&gpu, &books)).unwrap();
    assert!(lock(&books).failed_within(lost, lost));
    assert!(lock(&books).failed_within(before, lost));
}

/// A tick's wait returns once the submission it names has retired, and
/// earlier ones with it.
#[test]
fn waiting_until_a_submission_retires_everything_before_it() {
    let gpu = FakeGpu::new();
    let books = measured("step", 1, Duration::from_millis(2));
    let ids: Vec<_> = (0..3)
        .map(|_| {
            let id = admit(
                &books,
                Priority::Viewport,
                &work("step", 1),
                &mut FakeWaiter::new(&gpu, &books),
            );
            submit(&gpu, &books, id, Duration::from_millis(2));
            id
        })
        .collect();
    let mut waiter = FakeWaiter::new(&gpu, &books);
    wait_until(&books, ids[1], "test", &mut waiter).unwrap();
    assert_eq!(lock(&books).waits, 1);
    assert_eq!(lock(&books).status(ids[0]), Status::Done);
    assert_eq!(lock(&books).status(ids[2]), Status::Unfinished);
}

/// Only intervals seen at both ends are charged: a completion found by a
/// poll after a long gap, one no poll saw unfinished after it could start, or
/// one that an untracked submission may have run beside, teaches nothing.
#[test]
fn only_tracked_intervals_are_charged() {
    let start = Instant::now();
    let at = |ms: u64| start + Duration::from_millis(ms);
    let mut books = Books::default();
    let reserve = |books: &mut Books, label, ms, outside| {
        let id = books
            .reserve(Priority::Viewport, &work(label, 1), at(ms))
            .unwrap();
        books.submitted(id, at(ms), outside);
        id
    };
    let late = reserve(&mut books, "late", 0, 0);
    books.polled(at(1));
    books.retired(late, at(10), 0);
    let unbracketed = reserve(&mut books, "unbracketed", 11, 0);
    books.polled(at(10));
    books.retired(unbracketed, at(12), 0);
    let beside_outside = reserve(&mut books, "beside outside", 13, 1);
    books.polled(at(14));
    books.retired(beside_outside, at(15), 0);
    let tracked = reserve(&mut books, "tracked", 15, 1);
    books.polled(at(17));
    books.retired(tracked, at(18), 0);
    books.learn();
    for label in ["late", "unbracketed", "beside outside"] {
        assert_eq!(books.estimate(&work(label, 1)), None, "{label}");
    }
    assert_eq!(
        books.estimate(&work("tracked", 1)),
        Some(nanoseconds(Duration::from_millis(3)))
    );
}

/// A tiny kernel submitted while the next dispatch encodes slowly finishes
/// long before anything polls. It must not be charged the encoding time.
#[test]
fn a_tiny_kernel_is_not_charged_the_encoding_after_it() {
    const SLOW_ENCODE: Duration = Duration::from_micros(1500);
    let tiny = Duration::from_micros(20);
    let gpu = FakeGpu::new();
    let books = Mutex::new(Books::default());
    for round in 0..200 {
        let (label, units, cost) = match round % 2 {
            0 => ("tiny", 1, tiny),
            _ => ("large", 256, Duration::from_millis(5)),
        };
        gpu.borrow_mut().clock += SLOW_ENCODE;
        let mut waiter = FakeWaiter::new(&gpu, &books);
        let id = admit(&books, Priority::Viewport, &work(label, units), &mut waiter);
        submit(&gpu, &books, id, cost);
    }
    lock(&books).learn();
    let learned = lock(&books).estimate(&work("tiny", 1));
    if let Some(learned) = learned {
        assert!(
            learned < nanoseconds(Duration::from_micros(200)),
            "learned {learned} ns for 20 us of work"
        );
    }
}

/// A poll that finds several submissions done, or a submission that holds
/// several kernels, shares the time between its operations by size while
/// none is measured.
#[test]
fn operations_seen_together_share_their_time() {
    let start = Instant::now();
    let mut books = Books::default();
    let mixed = Work(vec![
        (Operation::Transfer("small"), 1),
        (Operation::Transfer("large"), 3),
    ]);
    let id = books.reserve_regardless(&mixed, start);
    books.submitted(id, start, 0);
    let seen = start + Duration::from_millis(4);
    books.polled(seen - Duration::from_micros(100));
    books.retired(id, seen, 0);
    books.learn();
    let small = Work(vec![(Operation::Transfer("small"), 1)]);
    let large = Work(vec![(Operation::Transfer("large"), 3)]);
    assert_eq!(
        books.estimate(&small),
        Some(nanoseconds(Duration::from_millis(1)))
    );
    assert_eq!(
        books.estimate(&large),
        Some(nanoseconds(Duration::from_millis(3)))
    );
}

/// A kernel new to a batch of measured ones is charged the time the batch
/// took beyond their prediction, and the measured kernels keep their costs.
/// Kernels always seen together then scale together and keep their split.
#[test]
fn a_new_kernel_beside_measured_ones_takes_the_unpredicted_time() {
    let start = Instant::now();
    let mut books = measured("known", 2, Duration::from_millis(2))
        .into_inner()
        .unwrap();
    let batch = Work(vec![
        (Operation::Transfer("known"), 2),
        (Operation::Transfer("new"), 4),
    ]);
    let charge = |books: &mut Books, elapsed: Duration| {
        let id = books.reserve_regardless(&batch, start);
        books.submitted(id, start, 0);
        books.last_done = None;
        books.polled(start + elapsed - Duration::from_micros(100));
        books.retired(id, start + elapsed, 0);
        books.learn();
    };
    charge(&mut books, Duration::from_millis(5));
    let known = Work(vec![(Operation::Transfer("known"), 2)]);
    let new = Work(vec![(Operation::Transfer("new"), 4)]);
    assert_eq!(
        books.estimate(&known),
        Some(nanoseconds(Duration::from_millis(2)))
    );
    assert_eq!(
        books.estimate(&new),
        Some(nanoseconds(Duration::from_millis(3)))
    );
    charge(&mut books, Duration::from_millis(10));
    let (known, new) = (
        books.estimate(&known).unwrap(),
        books.estimate(&new).unwrap(),
    );
    assert!((new / known - 1.5).abs() < 1e-9, "{known} {new}");
}

/// A new kernel beside overpredicted ones still learns a cost, so its batch
/// does not stay unmeasured and run alone for good.
#[test]
fn a_new_kernel_beside_overpredicted_ones_still_learns() {
    let start = Instant::now();
    let mut books = measured("known", 2, Duration::from_millis(6))
        .into_inner()
        .unwrap();
    let batch = Work(vec![
        (Operation::Transfer("known"), 2),
        (Operation::Transfer("new"), 2),
    ]);
    let id = books.reserve_regardless(&batch, start);
    books.submitted(id, start, 0);
    let elapsed = Duration::from_millis(4);
    books.polled(start + elapsed - Duration::from_micros(100));
    books.retired(id, start + elapsed, 0);
    books.learn();
    let new = books.estimate(&Work(vec![(Operation::Transfer("new"), 2)]));
    assert_eq!(new, Some(nanoseconds(Duration::from_millis(2))));
    assert!(books.estimate(&batch).unwrap() < nanoseconds(Duration::from_millis(8)));
}

/// A reservation that is never submitted gives its place back.
#[test]
fn withdrawn_places_return() {
    let mut books = Books::default();
    let withdrawn = books
        .reserve(Priority::Viewport, &work("withdrawn", 1), Instant::now())
        .unwrap();
    books.withdrawn(withdrawn);
    assert_eq!(books.unfinished(), 0);
    assert!(!books.failed_within(withdrawn, withdrawn));
}

/// wgpu keeps work-done callbacks pending once the device is lost. Admission
/// then stops waiting for room, and a wait fails instead of polling forever.
#[test]
fn a_lost_device_ends_admission_and_fails_waits() {
    let gpu = FakeGpu::new();
    let books = measured("work", 1, Duration::from_millis(5));
    let first = admit(
        &books,
        Priority::Export,
        &work("work", 1),
        &mut FakeWaiter::new(&gpu, &books),
    );
    let second = admit(
        &books,
        Priority::Export,
        &work("work", 1),
        &mut FakeWaiter::new(&gpu, &books),
    );
    let lost = || FakeWaiter {
        lost: true,
        ..FakeWaiter::new(&gpu, &books)
    };
    admit(&books, Priority::Export, &work("work", 1), &mut lost());
    assert_eq!(lock(&books).unfinished(), 3);
    assert!(wait_until(&books, second, "test", &mut lost()).is_err());
    assert_eq!(lock(&books).status(first), Status::Unfinished);
}

/// wgpu holds a work-done callback until a poll runs it, and the device
/// holds the callback. A callback that kept its ledger, which holds the
/// device, would keep the device alive once its executors were gone.
#[test]
#[ignore = "requires a GPU"]
fn dropping_every_executor_releases_the_ledger_with_callbacks_pending() {
    let gpu = super::super::Gpu::new().unwrap();
    let pending = gpu.ledger.mark();
    assert_eq!(gpu.ledger.books().status(pending), Status::Unfinished);
    let ledger = Arc::downgrade(&gpu.ledger);
    drop(gpu);
    assert!(ledger.upgrade().is_none());
}
