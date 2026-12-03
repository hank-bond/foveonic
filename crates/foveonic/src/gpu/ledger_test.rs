//! Checks admission, waits and cost learning against a fake clock and a fake GPU queue.

use super::*;
use std::cell::RefCell;
use std::collections::VecDeque;

/// CPU time between two submissions, during which nothing polls.
const ENCODE: Duration = Duration::from_micros(50);

/// A queue that runs each submission for its true GPU time, in order.
struct FakeGpu {
    base: Instant,
    clock: Duration,
    /// Unfinished submissions and when each finishes.
    queue: VecDeque<(SubmissionId, Duration)>,
}

impl FakeGpu {
    fn new() -> RefCell<Self> {
        RefCell::new(Self {
            base: Instant::now(),
            clock: Duration::ZERO,
            queue: VecDeque::new(),
        })
    }

    fn now(&self) -> Instant {
        self.base + self.clock
    }
}

fn submit(gpu: &RefCell<FakeGpu>, books: &Mutex<Books>, id: SubmissionId, cost: Duration) {
    let mut gpu = gpu.borrow_mut();
    let start = gpu
        .queue
        .back()
        .map_or(gpu.clock, |&(_, done)| done.max(gpu.clock));
    gpu.queue.push_back((id, start + cost));
    lock(books).submitted(id, gpu.now());
}

/// Higher demand, in fake time: work that can pause waits until it ends.
struct Demand {
    until: Duration,
}

struct FakeWaiter<'a> {
    gpu: &'a RefCell<FakeGpu>,
    books: &'a Mutex<Books>,
    /// The work becomes stale after this many pauses.
    stale_after: Option<usize>,
    demand: Option<Demand>,
    pauses: usize,
}

impl<'a> FakeWaiter<'a> {
    fn new(gpu: &'a RefCell<FakeGpu>, books: &'a Mutex<Books>) -> Self {
        Self {
            gpu,
            books,
            stale_after: None,
            demand: None,
            pauses: 0,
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

    fn give_way(&mut self) {
        if let Some(demand) = self.demand.take() {
            let mut gpu = self.gpu.borrow_mut();
            gpu.clock = gpu.clock.max(demand.until);
        }
    }

    fn stale(&self) -> bool {
        self.stale_after.is_some_and(|after| self.pauses >= after)
    }

    fn poll(&mut self) -> Result<()> {
        let mut gpu = self.gpu.borrow_mut();
        while let Some(&(id, done)) = gpu.queue.front() {
            if done > gpu.clock {
                break;
            }
            gpu.queue.pop_front();
            lock(self.books).retired(id, gpu.now());
        }
        Ok(())
    }

    fn pause(&mut self, waited: Duration) {
        self.pauses += 1;
        self.gpu.borrow_mut().clock += super::super::completion::poll_interval(waited);
    }
}

fn encode(gpu: &RefCell<FakeGpu>) {
    gpu.borrow_mut().clock += ENCODE;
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
        ("small", 1, Duration::from_micros(20)),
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

/// Admission is the only wait before a submission, and nothing waits after
/// it: lower-tier work submits beside one unfinished submission without
/// waiting, and the next waits once, until only one is left ahead of it.
#[test]
fn a_submission_waits_once_and_only_before_it_is_submitted() {
    let gpu = FakeGpu::new();
    let books = Mutex::new(Books::default());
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

/// Work stops waiting for room once higher demand or cancellation makes it
/// stale, so the thread hands back to the work that superseded it.
#[test]
fn stale_work_stops_waiting_for_room() {
    let gpu = FakeGpu::new();
    let books = Mutex::new(Books::default());
    let first = admit(
        &books,
        Priority::Viewport,
        &work("first", 1),
        &mut FakeWaiter::new(&gpu, &books),
    );
    submit(&gpu, &books, first, Duration::from_secs(1));
    let mut waiter = FakeWaiter {
        stale_after: Some(3),
        ..FakeWaiter::new(&gpu, &books)
    };
    admit(
        &books,
        Priority::Viewport,
        &work("unmeasured", 1),
        &mut waiter,
    );
    assert_eq!(waiter.pauses, 3);
    assert_eq!(lock(&books).status(first), Status::Unfinished);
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

/// A wait for a submission whose callback wgpu dropped fails instead of hanging.
#[test]
fn a_lost_callback_fails_the_wait() {
    let gpu = FakeGpu::new();
    let books = Mutex::new(Books::default());
    let id = lock(&books)
        .reserve(
            Priority::Viewport,
            &work("lost", 1),
            false,
            gpu.borrow().now(),
        )
        .unwrap();
    lock(&books).lost(id);
    assert_eq!(lock(&books).status(id), Status::Lost);
    let mut waiter = FakeWaiter::new(&gpu, &books);
    assert!(wait_until(&books, id, "test", &mut waiter).is_err());
}

/// A tick's wait returns once the submission it names has retired, and
/// earlier ones with it.
#[test]
fn waiting_until_a_submission_retires_everything_before_it() {
    let gpu = FakeGpu::new();
    let books = Mutex::new(Books::default());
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
    assert_eq!(lock(&books).status(ids[0]), Status::Retired);
    assert_eq!(lock(&books).status(ids[2]), Status::Unfinished);
}

/// Only intervals seen at both ends are charged: a completion found by a
/// poll after a long gap, or an interval that may include untracked work,
/// teaches nothing.
#[test]
fn only_tracked_intervals_are_charged() {
    let start = Instant::now();
    let at = |ms: u64| start + Duration::from_millis(ms);
    let mut books = Books::default();
    let late = books
        .reserve(Priority::Viewport, &work("late", 1), false, at(0))
        .unwrap();
    books.polled(at(1));
    books.retired(late, at(10));
    let after_untracked = books
        .reserve(
            Priority::Viewport,
            &work("after untracked", 1),
            false,
            at(10),
        )
        .unwrap();
    books.untracked(at(11));
    books.polled(at(12));
    books.retired(after_untracked, at(13));
    let tracked = books
        .reserve(Priority::Viewport, &work("tracked", 1), false, at(13))
        .unwrap();
    books.polled(at(15));
    books.retired(tracked, at(16));
    books.learn();
    assert_eq!(books.estimate(&work("late", 1)), None);
    assert_eq!(books.estimate(&work("after untracked", 1)), None);
    assert_eq!(
        books.estimate(&work("tracked", 1)),
        Some(nanoseconds(Duration::from_millis(3)))
    );
}

/// Completions one poll finds together share their time by size while any
/// is unmeasured, instead of the first taking all of it.
#[test]
fn completions_seen_together_share_their_time() {
    let start = Instant::now();
    let mut books = Books::default();
    let small = books
        .reserve(Priority::Viewport, &work("small", 1), true, start)
        .unwrap();
    let large = books
        .reserve(Priority::Viewport, &work("large", 3), true, start)
        .unwrap();
    let seen = start + Duration::from_millis(4);
    books.polled(seen - Duration::from_micros(100));
    books.retired(small, seen);
    books.retired(large, seen);
    books.learn();
    assert_eq!(
        books.estimate(&work("small", 1)),
        Some(nanoseconds(Duration::from_millis(1)))
    );
    assert_eq!(
        books.estimate(&work("large", 3)),
        Some(nanoseconds(Duration::from_millis(3)))
    );
}
