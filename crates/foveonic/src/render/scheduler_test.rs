//! Checks admission rules with a recording host over real working photos.

use super::*;
use crate::diagnostics::test_events;
use crate::gpu::MemoryPool;
use crate::render::{driver::tests::fixture, driver::tests::settings, NativePhoto, Resolution};
use std::path::{Path, PathBuf};

struct TestJob {
    target: &'static str,
    photo: PathBuf,
    key: PhotoKey,
    /// The photo is not resident until the job loads it alone.
    loads: bool,
    purpose: Purpose,
    exclusive: bool,
    rank: usize,
    /// A whole image, which waits behind a patch short of room.
    whole: bool,
    /// The host completes the job itself without rendering.
    finishes: bool,
    expect_cancelled: bool,
}

impl Job for TestJob {
    type Target = &'static str;
    fn target(&self) -> &&'static str {
        &self.target
    }
    fn purpose(&self) -> Purpose {
        self.purpose
    }
    fn exclusive(&self) -> bool {
        self.exclusive
    }
    fn rank(&self) -> usize {
        self.rank
    }
    fn photo(&self) -> Option<&Path> {
        Some(&self.photo)
    }
    fn waits_behind(&self, ahead: &Self) -> bool {
        self.whole && !ahead.whole
    }
}

#[derive(Default)]
struct RecordingHost {
    /// Each start attempt with whether the job would run alone.
    starts: Vec<(&'static str, bool)>,
    rendered: Vec<&'static str>,
    cancelled: Vec<&'static str>,
    yielded: Vec<&'static str>,
    waiting: Option<&'static str>,
    cancel: Option<&'static str>,
    /// Record failed jobs instead of failing the test.
    failed: Option<Vec<(&'static str, String)>>,
    /// Unfinished GPU submissions when each job was delivered.
    unfinished_at_delivery: Vec<usize>,
    /// Added to every render's exposure, so a second round reruns only the
    /// finishing stages.
    exposure: f32,
    shadows: f64,
    /// Renders started from now whose GPU submission `failing_submission`
    /// (the second if zero) the device reports failed, as when macOS aborts
    /// a command buffer.
    #[cfg(macos)]
    failing_starts: u32,
    #[cfg(macos)]
    failing_submission: u64,
    /// The job whose first start arms the device's next submission with a
    /// kernel long enough for the driver to abort its command buffer. That
    /// submission is the job's own when it steps first in its tick.
    stalling: Option<&'static str>,
    /// What each delivered job's image held, when recorded.
    delivered: Option<Vec<(&'static str, Vec<u8>)>>,
}

impl Host<TestJob> for RecordingHost {
    fn start(
        &mut self,
        engine: &mut Engine,
        _: &mut WorkingSet,
        job: &mut TestJob,
        alone: bool,
    ) -> Start {
        self.starts.push((job.target, alone));
        if self.waiting == Some(job.target) {
            return Start::Waiting;
        }
        if job.finishes {
            return Start::Finished;
        }
        if job.loads && !alone {
            return Start::Deferred;
        }
        #[cfg(macos)]
        if self.failing_starts > 0 {
            self.failing_starts -= 1;
            engine.gpu.fail_submission(if self.failing_submission == 0 {
                2
            } else {
                self.failing_submission
            });
        }
        if self.stalling == Some(job.target) {
            self.stalling = None;
            engine.gpu.stall_next_submission(STALL_ITERATIONS);
        }
        Start::Render(Box::new(Render {
            key: job.key,
            settings: {
                let mut settings = edit(self.exposure);
                if self.shadows != 0.0 {
                    settings.recipe.tone.shadows = self.shadows;
                }
                settings
            },
            outputs: Outputs::Named(vec!["final".into()]),
            profile: Profile::default(),
        }))
    }
    fn interruption(&self, job: &TestJob) -> Interruption {
        if self.cancel == Some(job.target) {
            Interruption::Cancel
        } else {
            Interruption::Continue
        }
    }
    fn yielded(&mut self, job: &TestJob) {
        self.yielded.push(job.target);
    }
    fn finish(&mut self, engine: &mut Engine, _: &mut WorkingSet, job: TestJob, outcome: Outcome) {
        self.unfinished_at_delivery
            .push(engine.gpu.unfinished_submissions());
        match (outcome, &mut self.failed) {
            (Outcome::Rendered(artifacts, _), _) => {
                if let Some(delivered) = &mut self.delivered {
                    let shown = artifacts[0].content.shown().expect("a shown image");
                    delivered.push((job.target, engine.readback_image(shown).unwrap()));
                }
                assert!(!job.expect_cancelled);
                self.rendered.push(job.target);
            }
            (Outcome::Cancelled, _) if self.cancel == Some(job.target) || job.expect_cancelled => {
                self.cancelled.push(job.target);
            }
            (Outcome::Failed(error), Some(failed)) => failed.push((job.target, error.to_string())),
            _ => panic!("{} failed", job.target),
        }
    }
}

/// The settings of every test job's render.
fn edit(exposure: f32) -> RenderRequest {
    let mut settings = settings();
    settings.parameters.preview_region = Some([0, 0, 64, 64]);
    settings.recipe.exposure += exposure;
    settings
}

fn scheduler() -> Scheduler<TestJob> {
    let mut scheduler = Scheduler::new(
        Engine::new().unwrap(),
        Some(u64::MAX),
        ImageCache::default(),
    );
    // One combined target and a roomy GPU limit, whatever the host's GPU.
    leave_gpu_room(&scheduler, ROOMY);
    let (engine, working) = scheduler.engine_and_working();
    for photo in [1, 2] {
        working
            .insert_native(photo, NativePhoto::new(fixture()), engine, Purpose::Edit)
            .unwrap();
    }
    scheduler
}

fn job(target: &'static str, photo: u64, loads: bool) -> TestJob {
    TestJob {
        target,
        photo: PathBuf::from(photo.to_string()),
        key: PhotoKey {
            photo,
            resolution: Resolution::Native,
        },
        loads,
        purpose: Purpose::Edit,
        exclusive: false,
        rank: 0,
        whole: false,
        finishes: false,
        expect_cancelled: false,
    }
}

/// Executions begun and then set aside because they did not fit, each of
/// which built the job's graph: waits recorded for jobs not yet running.
fn abandoned(events: &test_events::Capture) -> usize {
    let deferred = events.named("memory.admission_deferred");
    deferred
        .iter()
        .filter(|wait| wait.bool("running") == Some(false))
        .count()
}

fn admitted(scheduler: &Scheduler<TestJob>) -> Vec<&'static str> {
    scheduler.admitted().map(|job| job.target).collect()
}

fn queued(scheduler: &Scheduler<TestJob>) -> Vec<&'static str> {
    scheduler.queued().map(|job| job.target).collect()
}

#[test]
#[ignore = "gpu originals"]
fn one_job_per_photo_and_loading_waits_until_alone() {
    let mut scheduler = scheduler();
    let mut host = RecordingHost::default();
    scheduler.submit(job("first", 1, false));
    scheduler.submit(job("same photo", 1, false));
    scheduler.submit(job("loads", 2, true));
    assert!(scheduler.tick(&mut host));
    assert_eq!(admitted(&scheduler), ["first"]);
    assert_eq!(host.starts, [("first", true), ("loads", false)]);
    while scheduler.tick(&mut host) {}
    assert!(scheduler.is_idle());
    assert_eq!(host.rendered.len(), 3);
    // It retries once after each finished job, not on every tick, and loads alone.
    let loads: Vec<bool> = host
        .starts
        .iter()
        .filter(|(target, _)| *target == "loads")
        .map(|(_, alone)| *alone)
        .collect();
    assert_eq!(loads, [false, false, true]);
}

#[test]
#[ignore = "gpu originals"]
fn waiting_job_stays_queued_until_ready() {
    let mut scheduler = scheduler();
    let mut host = RecordingHost {
        waiting: Some("waiting"),
        ..Default::default()
    };
    scheduler.submit(job("waiting", 1, false));
    assert!(scheduler.tick(&mut host));
    assert!(!scheduler.tick(&mut host));
    assert_eq!(host.starts, [("waiting", true)]);
    assert_eq!(scheduler.queued().count(), 1);
}

#[test]
#[ignore = "gpu originals"]
fn lowering_the_target_retires_the_newest_submitted_job() {
    let mut scheduler = scheduler();
    let mut host = RecordingHost::default();
    // The older job ranks lower, so it is admitted after the newer one.
    scheduler.submit(TestJob {
        rank: 1,
        ..job("older", 1, false)
    });
    scheduler.submit(job("newer", 2, false));
    assert!(scheduler.tick(&mut host));
    assert_eq!(admitted(&scheduler), ["newer", "older"]);
    scheduler.set_memory_preference(Some(0));
    assert!(scheduler.tick(&mut host));
    assert_eq!(admitted(&scheduler), ["older"]);
    assert_eq!(queued(&scheduler), ["newer"]);
    while scheduler.tick(&mut host) {}
    assert_eq!(host.rendered, ["older", "newer"]);
}

#[test]
#[ignore = "gpu originals"]
fn exclusive_job_starts_after_admitted_jobs_finish() {
    let mut scheduler = scheduler();
    let mut host = RecordingHost::default();
    scheduler.submit(job("first", 1, false));
    scheduler.submit(TestJob {
        exclusive: true,
        ..job("exclusive", 2, false)
    });
    assert!(scheduler.tick(&mut host));
    assert_eq!(admitted(&scheduler), ["first"]);
    while scheduler.tick(&mut host) {}
    assert_eq!(host.starts, [("first", true), ("exclusive", true)]);
    assert_eq!(host.rendered, ["first", "exclusive"]);
}

#[test]
#[ignore = "gpu originals"]
fn higher_tier_demand_retires_every_lower_tier_job() {
    let mut scheduler = scheduler();
    let mut host = RecordingHost::default();
    for (target, photo) in [("thumbnail 1", 1), ("thumbnail 2", 2)] {
        scheduler.submit(TestJob {
            purpose: Purpose::Thumbnail,
            ..job(target, photo, false)
        });
    }
    assert!(scheduler.tick(&mut host));
    assert_eq!(admitted(&scheduler), ["thumbnail 1", "thumbnail 2"]);
    scheduler.submit(job("edit", 1, false));
    assert!(scheduler.tick(&mut host));
    assert_eq!(admitted(&scheduler), ["edit"]);
    let mut retired = queued(&scheduler);
    retired.sort();
    assert_eq!(retired, ["thumbnail 1", "thumbnail 2"]);
    host.yielded.sort();
    assert_eq!(host.yielded, ["thumbnail 1", "thumbnail 2"]);
    while scheduler.tick(&mut host) {}
    assert_eq!(host.rendered[0], "edit");
    assert_eq!(host.rendered.len(), 3);
}

#[test]
#[ignore = "gpu originals"]
fn width_cap_limits_jobs_running_together() {
    let mut scheduler = scheduler();
    let mut host = RecordingHost::default();
    scheduler.set_width_cap(Some(1));
    scheduler.submit(job("first", 1, false));
    scheduler.submit(job("second", 2, false));
    while scheduler.tick(&mut host) {}
    assert_eq!(host.rendered, ["first", "second"]);
    assert_eq!(scheduler.widest(), 1);
}

/// What two edits of photos 1 and 2 need when nothing else is held.
fn needed_by_two_edits() -> u64 {
    let mut scheduler = scheduler();
    scheduler.submit(job("first", 1, false));
    scheduler.submit(job("second", 2, false));
    assert!(scheduler.tick(&mut RecordingHost::default()));
    assert_eq!(admitted(&scheduler), ["first", "second"]);
    scheduler
        .needed(&MemoryReservation::default(), None)
        .unwrap()
        .total()
}

#[test]
#[ignore = "gpu originals"]
fn a_waiting_peer_does_not_force_an_early_release() {
    let needed = needed_by_two_edits();
    let mut scheduler = scheduler();
    let mut host = RecordingHost::default();
    // Three photos that were rendered earlier and are no longer needed hold
    // their stages, as full-size copies do after zooming back out.
    let leftovers = [3, 4, 5];
    for photo in leftovers {
        let (engine, working) = scheduler.engine_and_working();
        working
            .insert_native(photo, NativePhoto::new(fixture()), engine, Purpose::View)
            .unwrap();
    }
    for (target, photo) in ["third", "fourth", "fifth"].into_iter().zip(leftovers) {
        scheduler.submit(job(target, photo, false));
    }
    while scheduler.tick(&mut host) {}
    scheduler.set_eviction_protected([1, 2].map(|photo| PhotoKey {
        photo,
        resolution: Resolution::Native,
    }));
    // The two edits fit only once leftovers go: the margin is less than the
    // leftovers hold.
    let held = scheduler
        .engine()
        .memory_resources(&scheduler.working, &MemoryReservation::default())
        .total_bytes;
    scheduler.set_memory_preference(Some(needed + held / 2));
    scheduler.submit(job("first", 1, false));
    scheduler.submit(job("second", 2, false));
    assert!(scheduler.tick(&mut host));
    assert_eq!(admitted(&scheduler), ["first"]);
    assert_eq!(queued(&scheduler), ["second"]);
    assert!(leftovers
        .iter()
        .all(|photo| scheduler.working.contains(PhotoKey {
            photo: *photo,
            resolution: Resolution::Native,
        })));
    while scheduler.tick(&mut host) {}
    assert!(host.rendered.ends_with(&["first", "second"]));
}

#[test]
#[ignore = "gpu originals"]
fn admission_keeps_cache_that_could_not_make_room() {
    let needed = needed_by_two_edits();
    let mut scheduler = scheduler();
    let events = test_events::start();
    let mut host = RecordingHost::default();
    let leftover = PhotoKey {
        photo: 3,
        resolution: Resolution::Native,
    };
    let (engine, working) = scheduler.engine_and_working();
    working
        .insert_native(
            leftover.photo,
            NativePhoto::new(fixture()),
            engine,
            Purpose::View,
        )
        .unwrap();
    scheduler.submit(job("third", leftover.photo, false));
    while scheduler.tick(&mut host) {}
    // The two edits need more than the target on their own, so they take
    // turns whether or not the leftover goes.
    scheduler.set_memory_preference(Some(needed / 2));
    scheduler.submit(job("first", 1, false));
    scheduler.submit(job("second", 2, false));
    assert!(scheduler.tick(&mut host));
    assert_eq!(admitted(&scheduler), ["first"]);
    assert!(scheduler.working.contains(leftover));
    assert!(events.named("memory.released_for_admission").is_empty());
    while scheduler.tick(&mut host) {}
}

/// A job put back for lack of memory counts as one wait when it is admitted,
/// however often it was tried meanwhile.
#[test]
#[ignore = "gpu originals"]
fn a_job_that_waited_for_memory_counts_once_when_admitted() {
    let needed = needed_by_two_edits();
    let mut scheduler = scheduler();
    let events = test_events::start();
    let mut host = RecordingHost::default();
    scheduler.set_memory_preference(Some(needed / 2));
    scheduler.submit(job("first", 1, false));
    scheduler.submit(job("second", 2, false));
    assert!(scheduler.tick(&mut host));
    assert_eq!(admitted(&scheduler), ["first"]);
    assert!(events.named("memory.admitted_after_wait").is_empty());
    while scheduler.tick(&mut host) {}
    assert_eq!(host.rendered, ["first", "second"]);
    assert_eq!(events.named("memory.admitted_after_wait").len(), 1);
    // The target kept it waiting, not the roomy GPU limit.
    let deferred = events.named("memory.admission_deferred");
    assert!(!deferred.is_empty());
    for shortfall in &deferred {
        assert!(
            shortfall.u64("target_short_gpu_bytes") > Some(0),
            "{shortfall:?}"
        );
        assert_eq!(shortfall.u64("gpu_limit_over_bytes"), Some(0));
        assert!(shortfall.u64("future_bytes").is_some());
    }
}

/// During a drag over photos that take turns, a job that does not fit beside
/// the running one is tried again only when memory changes: after a job
/// finishes, or when the target grows. The app restates an unchanged target
/// after every delivered frame. Each restatement used to begin and abandon the
/// waiting jobs again, building their graphs and draining the GPU every tick;
/// six DP3 Merrill tiles abandoned 793 admissions in one owner capture.
#[test]
#[ignore = "gpu originals"]
fn a_drag_that_takes_turns_retries_a_job_only_when_memory_changes() {
    let needed = needed_by_two_edits();
    let mut scheduler = scheduler();
    let events = test_events::start();
    let mut host = RecordingHost::default();
    scheduler.set_memory_preference(Some(needed / 2));
    for _ in 0..4 {
        // Every frame of the drag resubmits both photos' edits and restates
        // the unchanged target.
        scheduler.submit(job("first", 1, false));
        scheduler.submit(job("second", 2, false));
        for _ in 0..3 {
            scheduler.set_memory_preference(Some(needed / 2));
            scheduler.tick(&mut host);
            assert!(scheduler.admitted().count() <= 1, "the photos took turns");
        }
    }
    while scheduler.tick(&mut host) {}
    assert!(!host.rendered.is_empty());
    let abandoned = abandoned(&events);
    assert!(
        abandoned <= host.rendered.len(),
        "{abandoned} admissions abandoned for {} finished jobs",
        host.rendered.len()
    );
}

#[test]
#[ignore = "gpu originals"]
fn newer_job_for_a_running_target_waits_behind_queued_targets() {
    let mut scheduler = scheduler();
    let mut host = RecordingHost::default();
    scheduler.set_width_cap(Some(1));
    scheduler.submit(job("first", 1, false));
    scheduler.submit(job("second", 2, false));
    assert!(scheduler.tick(&mut host));
    assert_eq!(admitted(&scheduler), ["first"]);
    // A slider keeps moving: the running target's next edit arrives before
    // the second target has run at all.
    scheduler.submit(job("first", 1, false));
    while scheduler.tick(&mut host) {}
    assert_eq!(host.rendered, ["first", "second", "first"]);
}

#[test]
#[ignore = "gpu originals"]
fn admitting_a_peer_never_drops_cached_images_for_width() {
    const CACHED_BYTES: u64 = ROOMY / 4;
    for purpose in [Purpose::Speculative, Purpose::Edit] {
        let mut scheduler = scheduler();
        let mut host = RecordingHost::default();
        let peer = |target, photo| TestJob {
            purpose,
            ..job(target, photo, false)
        };
        scheduler.submit(peer("first", 1));
        assert!(scheduler.tick(&mut host));
        assert_eq!(admitted(&scheduler), ["first"]);
        scheduler.set_memory_preference(Some(CACHED_BYTES / 2));
        let mut reservation = MemoryReservation::default();
        reservation.exclusive_gpu_bytes = CACHED_BYTES;
        let _cached = scheduler.image_cache.insert((), reservation);
        scheduler.submit(peer("second", 2));
        assert!(scheduler.tick(&mut host));
        assert_eq!(host.starts, [("first", true), ("second", false)]);
        let cached = scheduler.image_cache.reservation().exclusive_bytes();
        assert_eq!(admitted(&scheduler), ["first"]);
        assert_eq!(queued(&scheduler), ["second"]);
        assert_eq!(cached, CACHED_BYTES);
        scheduler.set_memory_preference(Some(CACHED_BYTES * 2));
        while scheduler.tick(&mut host) {}
        assert_eq!(host.rendered, ["first", "second"]);
    }
}

/// Jobs that finish in the same tick wait once between them, and each is
/// delivered only after its work has retired. Delivering the final image
/// submits nothing, so nothing is unfinished at delivery.
#[test]
#[ignore = "gpu originals"]
fn jobs_finishing_in_one_tick_wait_once_and_deliver_retired_work() {
    let mut scheduler = scheduler();
    let mut host = RecordingHost::default();
    scheduler.submit(job("first", 1, false));
    scheduler.submit(job("second", 2, false));
    while scheduler.tick(&mut host) {}
    host = RecordingHost {
        exposure: 0.5,
        ..Default::default()
    };
    scheduler.submit(job("first", 1, false));
    scheduler.submit(job("second", 2, false));
    while host.rendered.is_empty() {
        let waits = scheduler.engine().gpu.waits();
        assert!(scheduler.tick(&mut host));
        if !host.rendered.is_empty() {
            assert_eq!(scheduler.engine().gpu.waits() - waits, 1);
        }
    }
    assert_eq!(host.rendered, ["first", "second"]);
    assert_eq!(host.unfinished_at_delivery, [0, 0]);
}

/// From a cold start, when no operation's cost is known yet, every tick
/// still waits for submitted work at most once: nothing waits after a
/// submission to time it.
#[test]
#[ignore = "gpu originals"]
fn a_cold_tick_waits_at_most_once() {
    let mut scheduler = scheduler();
    let mut host = RecordingHost::default();
    scheduler.submit(job("first", 1, false));
    scheduler.submit(job("second", 2, false));
    let mut ticks = 0;
    loop {
        let waits = scheduler.engine().gpu.waits();
        let more = scheduler.tick(&mut host);
        assert!(scheduler.engine().gpu.waits() - waits <= 1, "tick {ticks}");
        ticks += 1;
        if !more {
            break;
        }
    }
    assert_eq!(host.rendered.len(), 2);
}

#[test]
#[ignore = "gpu originals"]
fn multi_job_tick_keeps_work_in_flight_and_settles_on_retirement() {
    let mut scheduler = scheduler();
    let mut host = RecordingHost::default();
    scheduler.submit(job("first", 1, false));
    scheduler.submit(job("second", 2, false));

    let mut observed_in_flight = false;
    while scheduler.tick(&mut host) {
        if admitted(&scheduler) == ["first", "second"]
            && scheduler.engine().gpu.has_unfinished_work()
        {
            observed_in_flight = true;
            // Cancelling one peer while multi-job work is in flight must settle
            // retired work cleanly and let the surviving peer finish.
            host.cancel = Some("second");
            break;
        }
    }
    assert!(
        observed_in_flight,
        "ongoing multi-job ticks must leave GPU work in flight rather than draining every step"
    );

    assert!(scheduler.tick(&mut host));
    assert_eq!(host.cancelled, ["second"]);
    assert_eq!(admitted(&scheduler), ["first"]);
    while scheduler.tick(&mut host) {}
    assert!(!scheduler.engine().gpu.has_unfinished_work());
    assert_eq!(host.rendered, ["first"]);
}

fn fail_allocations(scheduler: &mut Scheduler<TestJob>, count: u32) {
    let (engine, _) = scheduler.engine_and_working();
    engine
        .gpu
        .failing_allocations
        .store(count, std::sync::atomic::Ordering::Relaxed);
}

#[test]
#[ignore = "gpu originals"]
fn a_job_out_of_gpu_memory_retries_once_and_then_fails() {
    for (shortages, rendered) in [(1, true), (2, false)] {
        let events = test_events::start();
        // The photo is not eviction-protected: the retry must still find it.
        let mut scheduler = scheduler();
        let mut host = RecordingHost {
            failed: Some(Vec::new()),
            ..Default::default()
        };
        fail_allocations(&mut scheduler, shortages);
        scheduler.submit(job("short", 1, false));
        while scheduler.tick(&mut host) {}
        assert!(scheduler.is_idle());
        assert_eq!(host.starts, [("short", true), ("short", true)]);
        // A second shortage fails the job instead of retrying it, and each
        // shortage is reported once.
        let seen = events.named("memory.out_of_gpu_memory");
        assert_eq!(seen.len(), shortages as usize);
        let retried = seen
            .iter()
            .filter(|shortage| shortage.bool("retried") == Some(true));
        assert_eq!(retried.count(), 1);
        if rendered {
            assert_eq!(host.rendered, ["short"]);
        } else {
            let failed = host.failed.unwrap();
            assert_eq!(failed.len(), 1);
            // The error names what asked, for how much, and how full the device was.
            let message = &failed[0].1;
            assert!(message.contains("not enough GPU memory"), "{message}");
            // The photo's first allocation is its sensor codes.
            assert!(
                message.contains("Packed sensor codes (Source): "),
                "{message}"
            );
            assert!(message.contains("MiB requested with"), "{message}");
            assert!(message.contains("MiB budget"), "{message}");
        }
    }
}

#[test]
#[ignore = "gpu originals"]
fn a_job_retried_after_a_gpu_memory_shortage_runs_alone() {
    let mut scheduler = scheduler();
    let mut host = RecordingHost::default();
    scheduler.submit(job("first", 1, false));
    scheduler.submit(job("second", 2, false));
    assert!(scheduler.tick(&mut host));
    assert_eq!(admitted(&scheduler), ["first", "second"]);
    fail_allocations(&mut scheduler, 1);
    while scheduler.tick(&mut host) {
        if admitted(&scheduler).len() > 1 {
            assert!(host.starts.len() == 2, "a retried job joined another");
        }
    }
    assert!(scheduler.is_idle());
    assert_eq!(host.rendered.len(), 2);
    let (retried, alone) = *host.starts.last().unwrap();
    assert_eq!(host.starts.len(), 3);
    assert!(alone, "{retried} retried beside another job");
}

/// A submission that does not run to completion, as when macOS aborts a
/// command buffer under GPU contention, does not deliver what the storage
/// held before. The job runs once more, alone, and is delivered. If that
/// fails too, the job fails, and the photo keeps none of the stages either
/// attempt stored.
#[test]
#[ignore = "gpu originals macos"]
#[cfg(macos)]
fn a_job_whose_gpu_work_failed_runs_once_more_and_keeps_none_of_its_stages() {
    for failing_starts in [1, 2] {
        let mut scheduler = scheduler();
        let stages = |scheduler: &Scheduler<TestJob>| {
            scheduler
                .working
                .native(1)
                .unwrap()
                .checkpoints()
                .entries
                .len()
        };
        let before = stages(&scheduler);
        let mut host = RecordingHost {
            failed: Some(Vec::new()),
            failing_starts,
            ..Default::default()
        };
        scheduler.submit(job("edit", 1, false));
        while scheduler.tick(&mut host) {}
        assert!(scheduler.is_idle());
        assert_eq!(host.starts, [("edit", true), ("edit", true)]);
        let failed = host.failed.take().unwrap();
        if failing_starts == 1 {
            assert_eq!(host.rendered, ["edit"]);
            assert!(stages(&scheduler) > before);
        } else {
            assert!(host.rendered.is_empty());
            assert_eq!(failed.len(), 1);
            assert!(
                failed[0].1.contains("did not run to completion"),
                "{failed:?}"
            );
            assert_eq!(stages(&scheduler), before);
        }
    }
}

/// What a photo's stored stages hold, read back from the GPU.
#[cfg(macos)]
fn stored_bytes(scheduler: &Scheduler<TestJob>, photo: u64) -> Vec<Vec<u8>> {
    let gpu = &scheduler.engine().gpu;
    let photo = scheduler.working.native(photo).unwrap();
    photo
        .cache
        .buffers()
        .map(|buffer| gpu.readback(buffer).unwrap())
        .collect()
}

/// Recomputing an evicted checkpoint gives it the same recipe identity as the
/// earlier successful render. Its new storage still needs a successful write.
#[test]
#[ignore = "gpu originals macos"]
#[cfg(macos)]
fn failed_rebuild_discards_only_the_new_writes_before_retry() {
    let mut scheduler = scheduler();
    let mut host = RecordingHost {
        delivered: Some(Vec::new()),
        ..Default::default()
    };
    scheduler.submit(job("edit", 1, false));
    while scheduler.tick(&mut host) {}
    let stored = |scheduler: &Scheduler<TestJob>| {
        scheduler
            .working
            .native(1)
            .unwrap()
            .cache
            .buffers()
            .map(|buffer| buffer.identity())
            .collect::<Vec<_>>()
    };
    let warm = stored(&scheduler);
    let guard = scheduler.working.guard(job("edit", 1, false).key).unwrap();
    let cache = scheduler.working.execution_mut(&guard).cache_mut();
    while cache.trim_optional(true).is_some() {}
    while cache.drop_restart_input().is_some() {}
    drop(guard);
    let kept = stored(&scheduler);
    assert!(!kept.is_empty() && kept.len() < warm.len());

    host.failing_starts = 1;
    host.failing_submission = 1;
    let start = scheduler.engine().gpu_activity();
    scheduler.submit(job("edit", 1, false));
    while scheduler.tick(&mut host) {
        if queued(&scheduler) == ["edit"] {
            break;
        }
    }
    assert_eq!(queued(&scheduler), ["edit"]);
    assert_eq!(stored(&scheduler), kept);
    let retry = scheduler.engine().gpu_activity();
    while scheduler.tick(&mut host) {}
    let rebuilt = scheduler.engine().gpu_activity().since(retry);
    assert!(rebuilt.dispatches > 0);
    assert_eq!(rebuilt.dispatches, retry.since(start).dispatches);
    assert_eq!(host.starts.len(), 3);
    let images = host.delivered.unwrap();
    assert_eq!(images.len(), 2);
    assert!(images[0] == images[1]);
    assert_eq!(stored(&scheduler).len(), warm.len());
}

/// A failed render releases only the stages it stored. That is safe only if
/// it cannot have written into a stage stored before: GPU writes need sole
/// ownership, which a stored stage never gives, so an edit whose work fails
/// leaves every earlier stage holding exactly what it held.
#[test]
#[ignore = "gpu originals macos"]
#[cfg(macos)]
fn a_failed_edit_leaves_earlier_stages_unchanged() {
    let mut scheduler = scheduler();
    let mut host = RecordingHost::default();
    scheduler.submit(job("edit", 1, false));
    while scheduler.tick(&mut host) {}
    let stored = stored_bytes(&scheduler, 1);
    assert!(!stored.is_empty());
    // Both attempts fail at their first submission.
    let mut host = RecordingHost {
        failed: Some(Vec::new()),
        exposure: 0.5,
        failing_starts: 2,
        failing_submission: 1,
        ..Default::default()
    };
    scheduler.submit(job("edit", 1, false));
    while scheduler.tick(&mut host) {}
    assert_eq!(host.failed.unwrap().len(), 1);
    assert_eq!(stored_bytes(&scheduler, 1), stored);
}

/// One photo serves one job at a time, so two jobs for it never share stages
/// a failed one stored. With the first job's work failing, both are still
/// delivered, one after the other.
#[test]
#[ignore = "gpu originals macos"]
#[cfg(macos)]
fn jobs_for_one_photo_take_turns_when_one_fails() {
    let mut scheduler = scheduler();
    let mut host = RecordingHost {
        failing_starts: 1,
        ..Default::default()
    };
    scheduler.submit(job("first", 1, false));
    scheduler.submit(job("second", 1, false));
    while scheduler.tick(&mut host) {
        assert!(
            admitted(&scheduler).len() <= 1,
            "{:?}",
            admitted(&scheduler)
        );
    }
    assert_eq!(host.starts.len(), 3);
    let mut rendered = host.rendered.clone();
    rendered.sort();
    assert_eq!(rendered, ["first", "second"]);
}

/// Iterations per invocation of the stalling kernel. On an M1 Pro a quarter
/// of this runs for 8 s; the driver aborts this many after 7 to 16 s.
const STALL_ITERATIONS: u32 = 1 << 26;

/// Two viewport jobs run together on two photos, and the driver aborts a
/// real command buffer of the first: its first submission also runs a
/// kernel that outlasts the GPU's watchdog. Only that job fails; it runs once
/// more and both deliver exactly what they deliver when nothing fails, and
/// both photos keep the stages they keep then. On an M1 Pro the driver
/// aborted the stall when this test ran in a process of its own, and let it
/// finish when it ran after the GPU failure tests; then the test fails at
/// its first check instead of proving nothing.
#[test]
#[ignore = "gpu originals macos"]
#[cfg(macos)]
fn a_command_buffer_the_driver_aborts_fails_only_its_job_which_runs_once_more() {
    let run = |stalling| {
        let mut scheduler = scheduler();
        let mut host = RecordingHost {
            stalling,
            failed: Some(Vec::new()),
            delivered: Some(Vec::new()),
            ..Default::default()
        };
        scheduler.submit(job("aborted", 1, false));
        scheduler.submit(job("beside", 2, false));
        while scheduler.tick(&mut host) {}
        assert!(scheduler.is_idle());
        let stored = [stored_bytes(&scheduler, 1), stored_bytes(&scheduler, 2)];
        let mut delivered = host.delivered.take().unwrap();
        delivered.sort();
        assert_eq!(host.failed.take().unwrap(), []);
        let failures = scheduler.engine().gpu.priority().failed_command_buffers();
        (host.starts, failures, delivered, stored)
    };
    let (clean_starts, clean_failures, clean, clean_stored) = run(None);
    assert_eq!(clean_starts, [("aborted", true), ("beside", false)]);
    assert_eq!(clean_failures, 0);
    let (starts, failures, delivered, stored) = run(Some("aborted"));
    // The device counts Metal command buffers, and the stalled submission
    // holds several: on an M1 Pro the driver sometimes aborts another of
    // them along with the stalled one.
    assert_ne!(
        failures, 0,
        "the driver did not abort the stalled command buffer"
    );
    assert_eq!(
        starts,
        [("aborted", true), ("beside", false), ("aborted", true)]
    );
    // Compared without assert_eq!, which would print every sample.
    assert!(delivered == clean, "a delivered image differs");
    assert!(stored == clean_stored, "a stored stage differs");
}

/// Bytes of a photo's finishing inputs that are optional checkpoints: where
/// camera stages end and every finishing edit, such as exposure, restarts.
fn finishing_input_bytes(working: &WorkingSet, photo: u64) -> u64 {
    working
        .native(photo)
        .unwrap()
        .checkpoints()
        .entries
        .iter()
        .filter(|entry| entry.primary && !entry.restart && !entry.sensor_data)
        .map(|entry| entry.byte_len)
        .sum()
}

/// Bytes of a photo's other optional checkpoints.
fn other_optional_bytes(working: &WorkingSet, photo: u64) -> u64 {
    working
        .native(photo)
        .unwrap()
        .checkpoints()
        .entries
        .iter()
        .filter(|entry| !entry.primary && !entry.restart && !entry.sensor_data)
        .map(|entry| entry.byte_len)
        .sum()
}

/// After a noise edit, an editing photo's finishing input is an optional
/// checkpoint. Admission releasing cache to run photos together must not
/// drop it while it fits the target, so the next exposure edit restarts
/// there instead of rerunning the camera chain. Another editing photo's
/// other optional stages, here the noise stages after its exposure edit,
/// are ordinary cache that admission releases. Only a trim to the target
/// drops the finishing input, and then the exposure edit reruns the stages
/// after the noise edit's restart inputs and still matches a fresh render.
/// Memory stays within the target either way; only the order of release
/// changes.
/// Render an edit of a working photo outside the queue, as the photo's
/// earlier edits did.
fn render(
    scheduler: &mut Scheduler<TestJob>,
    photo: u64,
    settings: &RenderRequest,
) -> (Box<crate::image::RenderedImage>, Profile) {
    let (engine, working) = scheduler.engine_and_working();
    let mut profile = Profile::new(crate::profile::Mode::Wall);
    let Some(crate::render::PhotoRender::Rendered(mut artifacts)) =
        crate::render::driver::render_working_photo(
            engine,
            working,
            PhotoKey {
                photo,
                resolution: Resolution::Native,
            },
            settings,
            &["final"],
            Purpose::Edit,
            &|| false,
            &mut profile,
            None,
        )
        .unwrap()
    else {
        panic!("render")
    };
    let crate::inspection::Content::Image(image) = artifacts.remove(0).content else {
        panic!("image")
    };
    (image, profile)
}

/// Settings before and after a noise edit, so the finishing input is an
/// optional checkpoint.
fn noise_edits() -> (RenderRequest, RenderRequest) {
    let mut initial = settings();
    initial.recipe.reconstruction = Some(Default::default());
    let mut noise_edited = initial.clone();
    noise_edited
        .recipe
        .reconstruction
        .as_mut()
        .unwrap()
        .texture
        .fine = 0.1;
    (initial, noise_edited)
}

#[test]
#[ignore = "gpu originals"]
fn admission_keeps_an_editing_photos_finishing_input_while_it_fits_the_target() {
    let key = |photo| PhotoKey {
        photo,
        resolution: Resolution::Native,
    };
    let (initial, noise_edited) = noise_edits();
    let mut exposed = noise_edited.clone();
    exposed.recipe.exposure = 0.5;
    let mut executed = Vec::new();
    for room in [true, false] {
        let mut scheduler = scheduler();
        scheduler.set_eviction_protected([key(1), key(2)]);
        for photo in [1, 2] {
            render(&mut scheduler, photo, &initial);
            render(&mut scheduler, photo, &noise_edited);
        }
        render(&mut scheduler, 2, &exposed);
        let held = |scheduler: &Scheduler<TestJob>| {
            scheduler
                .engine()
                .memory_resources(&scheduler.working, &MemoryReservation::default())
                .total_bytes
        };
        let total = held(&scheduler);
        let finishing: u64 = [1, 2]
            .map(|photo| finishing_input_bytes(&scheduler.working, photo))
            .iter()
            .sum();
        let other = other_optional_bytes(&scheduler.working, 2);
        assert!(finishing > 0 && other > 0, "{finishing} {other}");
        let limit = total - finishing - other;
        // Admission wants room below what is held; the target has room or not.
        scheduler.set_memory_preference(Some(if room { total } else { limit }));
        let target = scheduler.bounds(false).target;
        let resources = scheduler.resources(&MemoryReservation::default());
        scheduler.release_down_to(
            &MemoryReservation::default(),
            resources,
            MemoryTarget::Combined(limit),
            target,
            SpareRelease::Admission,
        );
        assert_eq!(other_optional_bytes(&scheduler.working, 2), 0);
        let kept: u64 = [1, 2]
            .map(|photo| finishing_input_bytes(&scheduler.working, photo))
            .iter()
            .sum();
        eprintln!(
            "room {room}: finishing inputs {finishing} bytes, kept {kept}, other {other}, held {} of {total}",
            held(&scheduler)
        );
        assert_eq!(kept, if room { finishing } else { 0 });
        let (image, profile) = render(&mut scheduler, 1, &exposed);
        executed.push(profile.nodes.iter().filter(|node| node.executed).count());
        let engine = scheduler.engine();
        let source = &scheduler.working.native(1).unwrap().source;
        let fresh = engine
            .render(source, &exposed, &mut Profile::default())
            .unwrap();
        assert_eq!(
            engine.readback_image(&image).unwrap(),
            engine.readback_image(&fresh).unwrap()
        );
    }
    eprintln!("exposure edit executed nodes with room, without: {executed:?}");
    assert!(
        executed[0] < executed[1],
        "the kept finishing input saved no work: {executed:?}"
    );
}

#[test]
#[ignore = "gpu originals"]
fn memory_retry_keeps_only_sensor_data_for_the_failed_photo() {
    let mut scheduler = scheduler();
    protect(&mut scheduler, &[1]);
    let (initial, changed) = noise_edits();
    render(&mut scheduler, 1, &initial);
    render(&mut scheduler, 1, &changed);
    let checkpoints = |s: &Scheduler<TestJob>| s.working.native(1).unwrap().checkpoints().entries;
    assert!(checkpoints(&scheduler)
        .iter()
        .any(|entry| entry.restart && !entry.sensor_data));
    fail_allocations(&mut scheduler, 1);
    let mut host = RecordingHost::default();
    scheduler.submit(job("short", 1, false));
    while scheduler.tick(&mut host) {}
    assert_eq!(host.starts.len(), 2);
    assert_eq!(host.rendered, ["short"]);
    let kept = checkpoints(&scheduler);
    assert!(!kept.is_empty());
    assert!(kept.iter().all(|entry| entry.sensor_data));

    host.exposure = 0.5;
    scheduler.submit(job("next", 1, false));
    while scheduler.tick(&mut host) {}
    assert_eq!(host.rendered, ["short", "next"]);
    assert!(checkpoints(&scheduler)
        .iter()
        .any(|entry| !entry.sensor_data));
}

/// A job that runs out of GPU memory retries alone after every cache the
/// running jobs do not hold is released, editing photos' optional stages
/// included: the device is short, and the target does not describe it.
#[test]
#[ignore = "gpu originals"]
fn running_out_of_gpu_memory_releases_editing_photos_optional_stages() {
    let mut scheduler = scheduler();
    scheduler.set_eviction_protected([1, 2].map(|photo| PhotoKey {
        photo,
        resolution: Resolution::Native,
    }));
    let (initial, noise_edited) = noise_edits();
    render(&mut scheduler, 2, &initial);
    render(&mut scheduler, 2, &noise_edited);
    assert!(finishing_input_bytes(&scheduler.working, 2) > 0);
    let mut host = RecordingHost::default();
    fail_allocations(&mut scheduler, 1);
    scheduler.submit(job("short", 1, false));
    while scheduler.tick(&mut host) {}
    assert_eq!(host.rendered, ["short"]);
    assert_eq!(
        finishing_input_bytes(&scheduler.working, 2),
        0,
        "the retry kept another editing photo's optional stage"
    );
}

#[test]
#[ignore = "gpu originals"]
fn speculative_render_retry_preserves_the_active_edit() {
    let mut scheduler = scheduler();
    protect(&mut scheduler, &[2]);
    let (initial, changed) = noise_edits();
    render(&mut scheduler, 2, &initial);
    render(&mut scheduler, 2, &changed);
    let before = photo_bytes(&scheduler.working, 2);
    let mut host = RecordingHost::default();
    fail_allocations(&mut scheduler, 1);
    scheduler.submit(TestJob {
        purpose: Purpose::Speculative,
        ..job("whole", 1, false)
    });
    while scheduler.tick(&mut host) {}
    assert_eq!(host.starts.len(), 2);
    assert_eq!(host.rendered, ["whole"]);
    assert_eq!(photo_bytes(&scheduler.working, 2), before);
}

#[test]
#[ignore = "gpu originals"]
fn speculative_texture_retry_preserves_the_active_edit() {
    let mut scheduler = scheduler();
    protect(&mut scheduler, &[2]);
    let (image, _) = render(&mut scheduler, 2, &settings());
    let before = photo_bytes(&scheduler.working, 2);
    fail_allocations(&mut scheduler, 1);
    let (engine, working) = scheduler.engine_and_working();
    engine.gpu.set_tier(Priority::Speculative);
    working
        .retry_delivery(engine, || {
            engine.display_texture(&image, None, &mut Profile::default())
        })
        .unwrap();
    assert_eq!(photo_bytes(working, 2), before);
}

/// A Speculative job runs only when its result fits free memory. One that
/// did not, with nothing admitted, waits for room no admitted job will free,
/// so it must hold nothing back: whole images and idle preparation behind it
/// still run.
#[test]
#[ignore = "gpu originals"]
fn a_lone_speculative_job_short_of_free_memory_holds_nothing_back() {
    let events = test_events::start();
    let mut scheduler = scheduler();
    let mut host = RecordingHost::default();
    scheduler.set_memory_preference(Some(1));
    scheduler.submit(TestJob {
        purpose: Purpose::Speculative,
        ..job("patch", 1, false)
    });
    scheduler.submit(TestJob {
        purpose: Purpose::Speculative,
        rank: 1,
        whole: true,
        finishes: true,
        ..job("whole", 2, false)
    });
    while scheduler.tick(&mut host) {}
    assert_eq!(abandoned(&events), 1, "the patch did not fit free memory");
    // Its result lacked room under the target; the GPU limit is roomy.
    let deferred = events.named("memory.admission_deferred");
    let [shortfall] = deferred.as_slice() else {
        panic!("one wait: {deferred:?}")
    };
    assert!(
        shortfall.u64("target_short_gpu_bytes") > Some(0),
        "{shortfall:?}"
    );
    assert_eq!(shortfall.u64("gpu_limit_over_bytes"), Some(0));
    assert!(host.starts.iter().any(|(target, _)| *target == "whole"));
}

/// Viewport work rests after a tick that stepped it. A viewport job that
/// waits, as for its original, steps nothing and arms no rest, so it does
/// not hold run-ahead work for as long as it waits.
#[test]
#[ignore = "gpu originals"]
fn only_a_viewport_tick_that_steps_arms_the_viewport_rest() {
    let mut scheduler = scheduler();
    let gate = scheduler.engine().priority();
    let rests = || gate.gpu_held_until(Priority::Speculative).is_some();
    let mut host = RecordingHost {
        waiting: Some("waits"),
        ..Default::default()
    };
    scheduler.submit(job("waits", 1, false));
    while scheduler.tick(&mut host) {}
    assert!(
        !rests(),
        "a viewport tick that stepped nothing armed the rest"
    );
    scheduler.submit(job("edit", 1, false));
    while scheduler.tick(&mut host) {}
    assert_eq!(host.rendered, ["edit"]);
    assert!(rests());
}

fn protect(scheduler: &mut Scheduler<TestJob>, photos: &[u64]) {
    scheduler.set_eviction_protected(photos.iter().map(|&photo| PhotoKey {
        photo,
        resolution: Resolution::Native,
    }));
}

/// Report a device whose GPU limit leaves `room` beside what the engine
/// holds and has in flight now. It reports no usage, so what the engine
/// holds stands in for it as jobs run. Returns what it reports.
fn leave_gpu_room(scheduler: &Scheduler<TestJob>, room: u64) -> crate::gpu::DeviceMemory {
    let gpu = &scheduler.engine().gpu;
    report_gpu(scheduler, None, ROOMY);
    let limit = gpu.memory_now().unwrap().used_bytes.saturating_add(room);
    report_gpu(scheduler, None, limit)
}

/// Report a unified device, as on Apple silicon, using `usage` bytes, or
/// what the engine holds when `None`, whose GPU limit is at least `limit`.
fn report_gpu(
    scheduler: &Scheduler<TestJob>,
    usage: Option<u64>,
    limit: u64,
) -> crate::gpu::DeviceMemory {
    const MIB: u64 = 1 << 20;
    // The margin is 256 MiB until a tenth of the budget exceeds it.
    let mut budget_bytes = limit.saturating_add(256 * MIB);
    if budget_bytes / 10 > 256 * MIB {
        budget_bytes = limit.saturating_mul(10).div_ceil(9);
    }
    let memory = crate::gpu::DeviceMemory {
        budget_bytes: Some(budget_bytes),
        usage_bytes: usage,
        ..Default::default()
    };
    let gpu = &scheduler.engine().gpu;
    gpu.report_memory(MemoryPool::Shared, memory);
    assert!(gpu.memory_now().unwrap().limit_bytes >= limit);
    memory
}

const ROOMY: u64 = 1 << 40;

/// Report a device whose budget is smaller than its margin, so the GPU
/// limit is zero.
fn exhaust_gpu_budget(scheduler: &Scheduler<TestJob>) {
    scheduler.engine().gpu.report_memory(
        MemoryPool::Shared,
        crate::gpu::DeviceMemory {
            budget_bytes: Some(1),
            ..Default::default()
        },
    );
}

/// The estimated GPU peak of a test job's render of `photo`, as admission
/// sees it before the render's first step.
fn estimated_peak(scheduler: &mut Scheduler<TestJob>, photo: u64) -> u64 {
    let (engine, working) = scheduler.engine_and_working();
    let mut profile = Profile::default();
    let Ok(RenderExecutionStart::Ready(execution)) = engine.begin_render_execution(
        working,
        PhotoKey {
            photo,
            resolution: Resolution::Native,
        },
        &edit(0.),
        &["final"],
        &|| false,
        &mut profile,
        None,
    ) else {
        panic!("a render of photo {photo}")
    };
    let peak = execution.future_bytes().unwrap();
    let _ = execution.finish(engine, working, Err(Box::new(Superseded)), &mut profile);
    peak
}

/// What a working photo holds, none once it is evicted.
fn photo_bytes(working: &WorkingSet, photo: u64) -> u64 {
    working.native(photo).map_or(0, |native| {
        native
            .checkpoints()
            .entries
            .iter()
            .map(|entry| entry.byte_len)
            .sum()
    })
}

/// The GPU limit is read again at every admission. A job that fits beside
/// a running one while the budget is large waits once the budget shrinks,
/// as when another program takes GPU memory, and runs beside it again once
/// the budget grows.
#[test]
#[ignore = "gpu originals"]
fn the_gpu_limit_follows_the_budget_between_admissions() {
    let events = test_events::start();
    let mut scheduler = scheduler();
    let mut host = RecordingHost::default();
    // A job over the limit releases every other photo's cache.
    protect(&mut scheduler, &[1, 2]);
    leave_gpu_room(&scheduler, ROOMY);
    scheduler.submit(job("first", 1, false));
    assert!(scheduler.tick(&mut host));
    assert_eq!(admitted(&scheduler), ["first"]);
    exhaust_gpu_budget(&scheduler);
    scheduler.submit(job("second", 2, false));
    scheduler.tick(&mut host);
    assert_eq!(admitted(&scheduler), ["first"], "the second waited");
    let deferred = events.named("memory.admission_deferred");
    let shortfall = deferred.last().expect("the wait is recorded");
    assert!(
        shortfall.u64("gpu_limit_over_bytes") > Some(0),
        "{shortfall:?}"
    );
    assert_eq!(shortfall.u64("gpu_limit_bytes"), Some(0));
    leave_gpu_room(&scheduler, ROOMY);
    while scheduler.tick(&mut host) {}
    assert_eq!(host.rendered, ["first", "second"]);
    assert_eq!(scheduler.widest(), 1);
    // A new edit, so neither finds its image already rendered.
    host.exposure += 0.5;
    leave_gpu_room(&scheduler, ROOMY);
    scheduler.submit(job("first", 1, false));
    scheduler.submit(job("second", 2, false));
    while scheduler.tick(&mut host) {}
    assert_eq!(scheduler.widest(), 2, "they ran together");
    assert!(events.named("memory.over_limit_alone").is_empty());
}

/// The first job's peak counts against the GPU limit. When it does not fit
/// beside what is held, admission releases cache before it runs, here a
/// photo rendered earlier that nothing needs, instead of running over. It
/// frees spare storage too, though releasing the photo made the room: a
/// full device cannot place a request no spare buffer fits.
#[test]
#[ignore = "gpu originals"]
fn the_first_job_releases_cache_to_fit_the_gpu_limit() {
    let mut scheduler = scheduler();
    let mut host = RecordingHost::default();
    let leftover = PhotoKey {
        photo: 3,
        resolution: Resolution::Native,
    };
    let (engine, working) = scheduler.engine_and_working();
    working
        .insert_native(
            leftover.photo,
            NativePhoto::new(fixture()),
            engine,
            Purpose::View,
        )
        .unwrap();
    scheduler.submit(job("leftover", leftover.photo, false));
    while scheduler.tick(&mut host) {}
    protect(&mut scheduler, &[1, 2]);
    let before = photo_bytes(&scheduler.working, leftover.photo);
    // Room for all but half of what the leftover holds.
    let peak = estimated_peak(&mut scheduler, 1);
    leave_gpu_room(&scheduler, peak - before / 2);
    let events = test_events::start();
    scheduler.submit(job("edit", 1, false));
    assert!(scheduler.tick(&mut host));
    assert_eq!(admitted(&scheduler), ["edit"]);
    assert!(
        photo_bytes(&scheduler.working, leftover.photo) < before,
        "the leftover made room"
    );
    assert!(!events.named("memory.released_for_admission").is_empty());
    assert!(
        events
            .named("memory.spare_released")
            .iter()
            .any(|freed| freed.str("reason") == Some("admission")),
        "spare went too"
    );
    assert!(events.named("memory.over_limit_alone").is_empty());
    while scheduler.tick(&mut host) {}
}

/// A job that cannot fit the GPU limit even with every cache released runs
/// alone, so nothing waits forever, and nothing joins it.
#[test]
#[ignore = "gpu originals"]
fn a_job_too_large_for_the_limit_runs_alone() {
    let events = test_events::start();
    let mut scheduler = scheduler();
    let mut host = RecordingHost::default();
    protect(&mut scheduler, &[1, 2]);
    exhaust_gpu_budget(&scheduler);
    scheduler.submit(job("first", 1, false));
    scheduler.submit(job("second", 2, false));
    assert!(scheduler.tick(&mut host));
    assert_eq!(admitted(&scheduler), ["first"]);
    assert_eq!(events.named("memory.over_limit_alone").len(), 1);
    while scheduler.tick(&mut host) {}
    assert_eq!(host.rendered, ["first", "second"]);
    assert_eq!(scheduler.widest(), 1);
    assert_eq!(events.named("memory.over_limit_alone").len(), 2);
}

/// A walk of everything held costs milliseconds with full-resolution photos.
/// A lone job over the GPU limit checks the limit against the device's usage,
/// which needs no walk, and releases from one walk. Nothing here is
/// releasable, so trimming takes no step that would walk again.
#[test]
#[ignore = "gpu originals"]
fn a_lone_job_over_the_limit_walks_what_is_held_once_more_than_one_that_fits() {
    use crate::render::memory::WALKS;
    let walks_to_admit = |over_the_limit: bool| {
        let events = test_events::start();
        let mut scheduler = scheduler();
        protect(&mut scheduler, &[1]);
        // A discrete device, so only GPU memory is released.
        let gpu = &scheduler.engine().gpu;
        gpu.report_memory(
            MemoryPool::Separate,
            crate::gpu::DeviceMemory {
                budget_bytes: Some(if over_the_limit { 1 } else { ROOMY }),
                ..Default::default()
            },
        );
        scheduler.submit(job("first", 1, false));
        let walks = WALKS.with(|walks| walks.get());
        assert!(scheduler.tick(&mut RecordingHost::default()));
        let over_limit_alone = events.named("memory.over_limit_alone").len();
        assert_eq!(over_limit_alone, usize::from(over_the_limit));
        assert!(events.named("memory.released_for_admission").is_empty());
        WALKS.with(|walks| walks.get()) - walks
    };
    let fits = walks_to_admit(false);
    let over = walks_to_admit(true);
    assert_eq!(
        over,
        fits + 1,
        "{over} walks over the limit, {fits} when it fits"
    );
}

/// Memory the engine does not hold, such as other programs' or the GUI's,
/// counts as used: a job waits when it fills the
/// GPU limit, though the engine itself holds little.
#[test]
#[ignore = "gpu originals"]
fn memory_the_engine_does_not_hold_counts_as_used() {
    let mut scheduler = scheduler();
    let mut host = RecordingHost::default();
    protect(&mut scheduler, &[1, 2]);
    let reported = leave_gpu_room(&scheduler, ROOMY);
    scheduler.submit(job("first", 1, false));
    assert!(scheduler.tick(&mut host));
    let gpu = &scheduler.engine().gpu;
    gpu.report_memory(
        MemoryPool::Shared,
        crate::gpu::DeviceMemory {
            usage_bytes: reported.limit_bytes(),
            ..reported
        },
    );
    scheduler.submit(job("second", 2, false));
    scheduler.tick(&mut host);
    assert_eq!(admitted(&scheduler), ["first"], "the second waited");
    leave_gpu_room(&scheduler, ROOMY);
    while scheduler.tick(&mut host) {}
    assert_eq!(host.rendered, ["first", "second"]);
    assert_eq!(scheduler.widest(), 1);
}

/// Beside a discrete GPU, the CPU and the GPU each have a target, and a
/// shortfall on one side releases nothing that frees only the other: an
/// editing photo's optional GPU stages stay while only system memory is
/// short, and go when GPU memory is.
#[test]
#[ignore = "gpu originals"]
fn a_shortfall_releases_only_from_its_side() {
    let mut scheduler = scheduler();
    protect(&mut scheduler, &[1]);
    // After an exposure edit, the noise edit's stages are optional.
    let (initial, noise_edited) = noise_edits();
    let mut exposed = noise_edited.clone();
    exposed.recipe.exposure = 0.5;
    for settings in [&initial, &noise_edited, &exposed] {
        render(&mut scheduler, 1, settings);
    }
    let optional = other_optional_bytes(&scheduler.working, 1);
    assert!(optional > 0);
    let release = |scheduler: &mut Scheduler<TestJob>, cpu_bytes, gpu_bytes| {
        let target = MemoryTarget::Split {
            cpu_bytes,
            gpu_bytes,
        };
        let (engine, working) = scheduler.engine_and_working();
        let reservation = MemoryReservation::default();
        let resources = engine.memory_resources(working, &reservation);
        engine.release_memory(
            working,
            target,
            target,
            &reservation,
            resources,
            SpareRelease::Target,
        )
    };
    let trim = release(&mut scheduler, 0, u64::MAX);
    assert!(trim.over_target_bytes > 0, "system memory stays short");
    assert_eq!(other_optional_bytes(&scheduler.working, 1), optional);
    release(&mut scheduler, u64::MAX, 0);
    assert_eq!(other_optional_bytes(&scheduler.working, 1), 0);
}

/// Render a photo the test jobs do not use, so it is cache nothing needs,
/// and protect the photos they do use. Returns the bytes it holds.
fn render_leftover(scheduler: &mut Scheduler<TestJob>) -> u64 {
    let (engine, working) = scheduler.engine_and_working();
    working
        .insert_native(LEFTOVER, NativePhoto::new(fixture()), engine, Purpose::View)
        .unwrap();
    scheduler.submit(job("leftover", LEFTOVER, false));
    while scheduler.tick(&mut RecordingHost::default()) {}
    protect(scheduler, &[1, 2]);
    photo_bytes(&scheduler.working, LEFTOVER)
}

const LEFTOVER: u64 = 3;

/// Free the device's spare and let its work retire.
fn drop_spare(scheduler: &Scheduler<TestJob>) {
    let engine = scheduler.engine();
    engine.gpu.trim_kept_for_reuse(0, SpareRelease::Unused);
    engine.wait_for_submitted_work().unwrap();
}

/// What a test job's edit of photo 1 adds to the engine's GPU memory at its
/// peak after `render_leftover`, measured on a scheduler of its own.
fn added_by_an_edit() -> u64 {
    let mut scheduler = scheduler();
    render_leftover(&mut scheduler);
    drop_spare(&scheduler);
    let window = scheduler.engine().gpu.memory_window();
    scheduler.submit(job("edit", 1, false));
    while scheduler.tick(&mut RecordingHost::default()) {}
    let report = window.report();
    report.peak_bytes - report.opened_bytes
}

/// A lone job whose estimate does not fit the GPU limit releases what it
/// can before it starts, here a photo rendered earlier that nothing needs,
/// though the estimate says releasing cannot make the room. The device then
/// has the room the job really needs, which its estimate cannot tell, so it
/// never runs out of memory. The leftover's spare fits the edit, so this
/// does not show that freeing spare is needed.
#[test]
#[ignore = "gpu originals"]
fn a_lone_job_over_the_limit_releases_what_it_can_before_it_runs() {
    let added = added_by_an_edit();
    let mut scheduler = scheduler();
    let before = render_leftover(&mut scheduler);
    let events = test_events::start();
    let gpu = &scheduler.engine().gpu;
    assert!(gpu.kept_for_reuse_bytes() > 0);
    // The device has room for the edit only once the leftover is gone.
    assert!(before / 2 < added, "the edit fits beside half the leftover");
    gpu.limit_capacity(Some(gpu.counted_bytes() + added - before / 2));
    exhaust_gpu_budget(&scheduler);
    let mut host = RecordingHost {
        failed: Some(Vec::new()),
        ..Default::default()
    };
    scheduler.submit(job("edit", 1, false));
    while scheduler.tick(&mut host) {}
    assert_eq!(host.failed.take().unwrap(), []);
    assert_eq!(host.rendered, ["edit"]);
    assert!(photo_bytes(&scheduler.working, LEFTOVER) < before);
    assert!(events.named("memory.out_of_gpu_memory").is_empty());
    // Nothing more could go, so it ran over the limit.
    assert_eq!(events.named("memory.over_limit_alone").len(), 1);
}

/// A device refuses an allocation when it is full, whatever admission
/// estimated: here the GPU limit is roomy, so admission releases nothing.
/// The retry must find the room the shortage released, though memory
/// released is in use until submitted work retires, and the failed
/// attempt's storage returns as spare after the failure.
#[test]
#[ignore = "gpu originals"]
fn a_job_out_of_gpu_memory_retries_with_released_memory_freed() {
    // Spare a fresh buffer replaces is freed before it and counted until its
    // work retires, so the peak varies by about a buffer with when that work
    // retires. The largest of a few runs is what the retry may need.
    let added = (0..3).map(|_| added_by_an_edit()).max().unwrap();
    let mut scheduler = scheduler();
    let before = render_leftover(&mut scheduler);
    let events = test_events::start();
    drop_spare(&scheduler);
    let gpu = &scheduler.engine().gpu;
    // The device is short of the edit's peak by the leftover, more than the
    // peak varies, and the retry releases the leftover.
    gpu.limit_capacity(Some(gpu.counted_bytes() + added - before));
    let mut host = RecordingHost {
        failed: Some(Vec::new()),
        ..Default::default()
    };
    scheduler.submit(job("edit", 1, false));
    while scheduler.tick(&mut host) {}
    let shortages = events.named("memory.out_of_gpu_memory");
    let [shortage] = shortages.as_slice() else {
        panic!("one shortage, as the device was full: {shortages:?}")
    };
    assert_eq!(shortage.bool("retried"), Some(true));
    assert_eq!(host.failed.take().unwrap(), []);
    assert_eq!(host.rendered, ["edit"]);
    assert_eq!(photo_bytes(&scheduler.working, LEFTOVER), 0);
}

/// Spare storage is GPU memory the next render allocates out of, so it does
/// not count against the GPU limit, as it does not count against the
/// target: a job that fits beside everything else releases no cache for it.
#[test]
#[ignore = "gpu originals"]
fn spare_storage_does_not_count_against_the_gpu_limit() {
    let events = test_events::start();
    let mut scheduler = scheduler();
    let mut host = RecordingHost::default();
    let leftover = PhotoKey {
        photo: 3,
        resolution: Resolution::Native,
    };
    let (engine, working) = scheduler.engine_and_working();
    working
        .insert_native(
            leftover.photo,
            NativePhoto::new(fixture()),
            engine,
            Purpose::View,
        )
        .unwrap();
    scheduler.submit(job("leftover", leftover.photo, false));
    while scheduler.tick(&mut host) {}
    protect(&mut scheduler, &[1, 2]);
    let spare = scheduler.engine().gpu.kept_for_reuse_bytes();
    assert!(spare > 0);
    let before = photo_bytes(&scheduler.working, leftover.photo);
    // The device's usage is the spare alone, and the limit has room for
    // the job's peak.
    let peak = estimated_peak(&mut scheduler, 1);
    report_gpu(&scheduler, Some(spare), peak);
    scheduler.submit(job("edit", 1, false));
    assert!(scheduler.tick(&mut host));
    assert_eq!(photo_bytes(&scheduler.working, leftover.photo), before);
    assert!(events.named("memory.over_limit_alone").is_empty());
    while scheduler.tick(&mut host) {}
}

#[cfg(macos)]
fn running_failed_submission(failing_starts: u32) -> (Scheduler<TestJob>, RecordingHost) {
    let mut scheduler = scheduler();
    let mut host = RecordingHost {
        failing_starts,
        failing_submission: 1,
        failed: Some(Vec::new()),
        ..Default::default()
    };
    scheduler.submit(TestJob {
        expect_cancelled: true,
        ..job("view", 1, false)
    });
    for _ in 0..3 {
        assert!(scheduler.tick(&mut host));
    }
    (scheduler, host)
}

#[test]
#[ignore = "gpu originals macos"]
#[cfg(macos)]
fn a_cancelled_job_with_failed_gpu_work_does_not_restart() {
    let (mut scheduler, mut host) = running_failed_submission(1);
    host.cancel = Some("view");
    assert!(scheduler.tick(&mut host));
    assert!(scheduler.is_idle());
    assert_eq!(host.starts.len(), 1);
    assert_eq!(host.cancelled, ["view"]);
}

#[test]
#[ignore = "gpu originals macos"]
#[cfg(macos)]
fn a_failed_submission_leaves_the_replacement_its_retry() {
    for cancel in [true, false] {
        let (mut scheduler, mut host) = running_failed_submission(2);
        if cancel {
            host.cancel = Some("view");
            host.waiting = Some("view");
        }
        scheduler.submit(job("view", 1, false));
        if cancel {
            assert!(scheduler.tick(&mut host));
            assert_eq!(queued(&scheduler), ["view"]);
            host.cancel = None;
            host.waiting = None;
            scheduler.submit(job("view", 1, false));
        }
        while scheduler.tick(&mut host) {}
        assert_eq!(host.cancelled, ["view"]);
        assert_eq!(host.starts.len(), if cancel { 4 } else { 3 });
        assert!(host.failed.unwrap().is_empty());
        assert_eq!(host.rendered, ["view"]);
    }
}

#[test]
#[ignore = "gpu originals"]
fn a_shortage_leaves_the_replacement_its_retry() {
    let events = test_events::start();
    let mut scheduler = scheduler();
    let mut host = RecordingHost {
        failed: Some(Vec::new()),
        ..Default::default()
    };
    scheduler.submit(TestJob {
        expect_cancelled: true,
        ..job("view", 1, false)
    });
    assert!(scheduler.tick(&mut host));
    scheduler.submit(job("view", 1, false));
    fail_allocations(&mut scheduler, 2);
    while scheduler.tick(&mut host) {}
    assert!(host.failed.unwrap().is_empty());
    assert_eq!(host.cancelled, ["view"]);
    assert_eq!(host.rendered, ["view"]);
    assert_eq!(host.starts.len(), 3);
    let shortages = events.named("memory.out_of_gpu_memory");
    assert_eq!(shortages.len(), 2);
    assert_eq!(shortages[0].bool("retried"), Some(false));
    assert_eq!(shortages[1].bool("retried"), Some(true));
}

#[test]
#[ignore = "gpu originals macos"]
#[cfg(macos)]
fn a_failed_submission_does_not_hide_an_allocation_shortage() {
    let events = test_events::start();
    let mut scheduler = scheduler();
    let mut host = RecordingHost {
        failing_starts: 1,
        failing_submission: 1,
        ..Default::default()
    };
    scheduler.submit(job("view", 1, false));
    for _ in 0..3 {
        assert!(scheduler.tick(&mut host));
    }
    fail_allocations(&mut scheduler, 1);
    while scheduler.tick(&mut host) {}
    assert_eq!(host.starts.len(), 2);
    assert_eq!(host.rendered, ["view"]);
    let shortages = events.named("memory.out_of_gpu_memory");
    assert_eq!(shortages.len(), 1);
    assert_eq!(shortages[0].bool("retried"), Some(true));
}

#[test]
#[ignore = "gpu originals"]
fn replacing_a_queued_retry_gives_the_new_job_its_own_retry() {
    let mut scheduler = scheduler();
    let mut host = RecordingHost {
        failed: Some(Vec::new()),
        ..Default::default()
    };
    fail_allocations(&mut scheduler, 2);
    scheduler.submit(job("view", 1, false));
    assert!(scheduler.tick(&mut host));
    assert_eq!(queued(&scheduler), ["view"]);
    scheduler.submit(job("view", 1, false));
    while scheduler.tick(&mut host) {}
    assert!(host.failed.unwrap().is_empty());
    assert_eq!(host.rendered, ["view"]);
    assert_eq!(host.starts.len(), 3);
}

#[test]
#[ignore = "gpu originals"]
fn cancellation_after_a_failed_step_prevents_retry() {
    let mut scheduler = scheduler();
    let mut host = RecordingHost::default();
    scheduler.submit(job("view", 1, false));
    assert!(scheduler.tick(&mut host));
    let admitted = scheduler.admitted.pop().unwrap();
    host.cancel = Some("view");
    scheduler.finish(admitted, Err(Box::new(crate::gpu::WorkFailed)), &mut host);
    assert_eq!(host.cancelled, ["view"]);
    assert!(scheduler.is_idle());
}

#[test]
#[ignore = "gpu originals macos"]
#[cfg(macos)]
fn publication_retry_uploads_a_curve_from_a_failed_submission_again() {
    let mut scheduler = scheduler();
    let mut host = RecordingHost::default();
    scheduler.submit(job("initial", 1, false));
    while scheduler.tick(&mut host) {}
    assert_eq!(host.rendered, ["initial"]);

    // A changed tone table and just one dispatch. The queued upload and
    // the shader that reads it are submitted together.
    host.shadows = 0.25;
    host.failing_starts = 1;
    host.failing_submission = 1;
    let before = scheduler.engine().gpu_activity();
    scheduler.submit(job("shadows", 1, false));
    while scheduler.tick(&mut host) {
        if queued(&scheduler) == ["shadows"] {
            break;
        }
    }
    assert_eq!(queued(&scheduler), ["shadows"]);
    assert_eq!(host.rendered, ["initial"]);
    let retry = scheduler.engine().gpu_activity();
    let failed = retry.since(before);
    assert_eq!(failed.dispatches, 1, "{failed:?}");
    assert_eq!(failed.submissions, 1, "{failed:?}");
    assert!(failed.upload_bytes > 0, "{failed:?}");
    assert_eq!(scheduler.engine().priority().failed_command_buffers(), 1);
    while scheduler.tick(&mut host) {}
    let rebuilt = scheduler.engine().gpu_activity().since(retry);
    assert_eq!(host.rendered, ["initial", "shadows"]);
    assert_eq!(rebuilt.dispatches, failed.dispatches);
    assert_eq!(
        rebuilt.upload_bytes, failed.upload_bytes,
        "failed {failed:?}, retry {rebuilt:?}"
    );
}

#[test]
#[ignore = "gpu originals macos"]
#[cfg(macos)]
fn overlapping_renders_share_only_verified_uploads() {
    let mut scheduler = Scheduler::new(
        Engine::new().unwrap(),
        Some(u64::MAX),
        ImageCache::default(),
    );
    leave_gpu_room(&scheduler, ROOMY);
    let source = fixture();
    let mut host = RecordingHost::default();
    for (photo, name) in [(1, "warm A"), (2, "warm B")] {
        let (engine, working) = scheduler.engine_and_working();
        working
            .insert_native(
                photo,
                NativePhoto::new(source.clone()),
                engine,
                Purpose::Edit,
            )
            .unwrap();
        scheduler.submit(job(name, photo, false));
        while scheduler.tick(&mut host) {}
    }
    assert_eq!(host.rendered, ["warm A", "warm B"]);

    let (engine, working) = scheduler.engine_and_working();
    let mut settings = edit(0.);
    settings.recipe.tone.shadows = 0.25;
    let mut start = |photo| {
        let mut profile = Profile::default();
        let RenderExecutionStart::Ready(execution) = engine
            .begin_render_execution(
                working,
                PhotoKey {
                    photo,
                    resolution: Resolution::Native,
                },
                &settings,
                &["final"],
                &|| false,
                &mut profile,
                None,
            )
            .unwrap()
        else {
            panic!("expected a warmed native job")
        };
        (execution, profile)
    };
    let (mut a, mut pa) = start(1);
    let (mut b, mut pb) = start(2);

    // Same step order and tick boundary as Scheduler::step_all. Neither job
    // has retired its work when the second asks for the new Shadows curve.
    engine.gpu.fail_submission(1);
    let (mut upload_a, mut upload_b) = (0, 0);
    let before = engine.gpu_activity();
    loop {
        let tick = engine.tick();
        let start = engine.gpu_activity();
        let more = a.step(engine, working, &|| false).unwrap();
        let middle = engine.gpu_activity();
        let first = middle.since(start);
        upload_a += first.upload_bytes;
        assert_eq!(b.step(engine, working, &|| false).unwrap(), more);
        let second = engine.gpu_activity().since(middle);
        upload_b += second.upload_bytes;
        let last = if more { None } else { b.last_submission() };
        let waited = tick.complete(last).unwrap();
        a.complete_tick(waited, &|_| {});
        b.complete_tick(waited, &|_| {});
        if !more {
            break;
        }
    }
    let work = engine.gpu_activity().since(before);
    assert_eq!((work.dispatches, work.submissions), (2, 2), "{work:?}");
    assert!(upload_a > 0, "A never uploaded a curve");
    let producer = a.finish(engine, working, Ok(()), &mut pa);
    let consumer = b.finish(engine, working, Ok(()), &mut pb);
    assert!(producer.is_err_and(|e| crate::gpu::work_failed(e.as_ref())));
    assert!(matches!(consumer, Ok(PhotoRender::Rendered(_))));
    assert_eq!(
        upload_b, upload_a,
        "the second job must supply its own curve"
    );
}
