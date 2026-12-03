//! Checks admission and waits against a fake clock and a fake GPU queue.

use super::*;
use std::cell::RefCell;
use std::collections::VecDeque;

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
}

fn submit(gpu: &RefCell<FakeGpu>, id: SubmissionId, cost: Duration) {
    let mut gpu = gpu.borrow_mut();
    let start = gpu
        .queue
        .back()
        .map_or(gpu.clock, |&(_, done)| done.max(gpu.clock));
    gpu.queue.push_back((id, start + cost));
}

/// Higher demand, in fake time: work that can pause waits until it ends.
struct Demand {
    until: Duration,
}

struct FakeWaiter<'a> {
    gpu: &'a RefCell<FakeGpu>,
    books: &'a Mutex<Books>,
    demand: Option<Demand>,
}

impl<'a> FakeWaiter<'a> {
    fn new(gpu: &'a RefCell<FakeGpu>, books: &'a Mutex<Books>) -> Self {
        Self {
            gpu,
            books,
            demand: None,
        }
    }
}

impl Waiter for FakeWaiter<'_> {
    fn now(&self) -> Instant {
        let gpu = self.gpu.borrow();
        gpu.base + gpu.clock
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

    fn poll(&mut self) -> Result<()> {
        let mut gpu = self.gpu.borrow_mut();
        while let Some(&(id, done)) = gpu.queue.front() {
            if done > gpu.clock {
                break;
            }
            gpu.queue.pop_front();
            lock(self.books).retired(id);
        }
        Ok(())
    }

    fn pause(&mut self, waited: Duration) {
        self.gpu.borrow_mut().clock += super::super::completion::poll_interval(waited);
    }
}

/// Admission is the only wait before a submission, and nothing waits after
/// it: lower-tier work submits beside one unfinished submission without
/// waiting, and the next waits once, until only one is left ahead of it.
#[test]
fn a_submission_waits_once_and_only_before_it_is_submitted() {
    let gpu = FakeGpu::new();
    let books = Mutex::new(Books::default());
    for expected_waits in [0, 0, 1, 2] {
        let mut waiter = FakeWaiter::new(&gpu, &books);
        let id = admit(&books, Priority::Export, &mut waiter);
        assert_eq!(lock(&books).admission_waits, expected_waits);
        // Nothing ahead but one: it went in as soon as the queue let it.
        assert!(lock(&books).unfinished() <= LOWER_TIER_AHEAD + 1);
        submit(&gpu, id, Duration::from_millis(3));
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
    let id = admit(&books, Priority::Export, &mut waiter);
    submit(&gpu, id, Duration::from_millis(1));
    assert!(gpu.borrow().clock >= demand_ends);
}

/// A wait for a submission whose callback wgpu dropped fails instead of hanging.
#[test]
fn a_lost_callback_fails_the_wait() {
    let gpu = FakeGpu::new();
    let books = Mutex::new(Books::default());
    let id = lock(&books).reserve(Priority::Viewport, false).unwrap();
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
                &mut FakeWaiter::new(&gpu, &books),
            );
            submit(&gpu, id, Duration::from_millis(2));
            id
        })
        .collect();
    let mut waiter = FakeWaiter::new(&gpu, &books);
    wait_until(&books, ids[1], "test", &mut waiter).unwrap();
    assert_eq!(lock(&books).waits, 1);
    assert_eq!(lock(&books).status(ids[0]), Status::Retired);
    assert_eq!(lock(&books).status(ids[2]), Status::Unfinished);
}
