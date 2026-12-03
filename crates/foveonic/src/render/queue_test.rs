//! Checks tier order, rank, submission order, replacement and waiting jobs.

use super::*;
use crate::render::Purpose;

#[derive(Debug, PartialEq)]
struct Work {
    target: &'static str,
    priority: Priority,
    revision: u32,
    rank: usize,
    kind: Kind,
}

#[derive(Debug, PartialEq, Clone, Copy)]
enum Kind {
    Patch,
    Whole,
    Other,
}

impl Job for Work {
    type Target = &'static str;
    fn target(&self) -> &&'static str {
        &self.target
    }
    fn purpose(&self) -> Purpose {
        match self.priority {
            Priority::Viewport => Purpose::Edit,
            Priority::Auxiliary => Purpose::Auxiliary,
            Priority::Thumbnail => Purpose::Thumbnail,
            Priority::Summary => unreachable!("no render job reads summaries"),
            Priority::Export => Purpose::Export,
            Priority::Speculative => Purpose::Speculative,
        }
    }
    fn rank(&self) -> usize {
        self.rank
    }
    fn waits_behind(&self, ahead: &Self) -> bool {
        self.kind == Kind::Whole && ahead.kind == Kind::Patch
    }
}

fn work(target: &'static str, priority: Priority, revision: u32) -> Work {
    Work {
        target,
        priority,
        revision,
        rank: 0,
        kind: Kind::Other,
    }
}

fn next(queue: &Queue<Work>) -> Option<(&'static str, u32)> {
    let tier = queue.best_tier()?;
    queue
        .next(tier, |queued| !queued.waiting)
        .map(|queued| (queued.job.target, queued.job.revision))
}

#[test]
fn higher_tiers_come_first_then_submission_order() {
    let mut queue = Queue::new();
    queue.submit(work("thumb", Priority::Thumbnail, 1));
    queue.submit(work("b", Priority::Viewport, 1));
    queue.submit(work("a", Priority::Viewport, 1));
    assert_eq!(next(&queue), Some(("b", 1)));
    queue.take(&"b");
    assert_eq!(next(&queue), Some(("a", 1)));
    queue.take(&"a");
    assert_eq!(next(&queue), Some(("thumb", 1)));
}

#[test]
fn rank_orders_a_tier_before_submission_and_follows_replacement() {
    let ranked = |target, revision, rank| Work {
        rank,
        ..work(target, Priority::Viewport, revision)
    };
    let mut queue = Queue::new();
    queue.submit(ranked("whole", 1, 1));
    queue.submit(ranked("patch", 1, 0));
    assert_eq!(
        next(&queue),
        Some(("patch", 1)),
        "the better rank starts first"
    );
    queue.submit(ranked("whole", 2, 0));
    queue.submit(ranked("patch", 2, 1));
    assert_eq!(
        next(&queue),
        Some(("whole", 2)),
        "a resubmission takes its new rank"
    );
}

#[test]
fn reranking_in_place_keeps_a_waiting_job_waiting() {
    let mut queue = Queue::new();
    queue.submit(work("a", Priority::Viewport, 1));
    queue.submit(work("b", Priority::Viewport, 1));
    let mut a = queue.take(&"a").unwrap();
    a.waiting = true;
    queue.put_back(a);
    queue.update(|job| job.rank = if job.target == "a" { 0 } else { 1 });
    assert_eq!(next(&queue), Some(("b", 1)), "a still waits for its input");
}

#[test]
fn replacement_keeps_its_place_and_takes_the_new_priority() {
    let mut queue = Queue::new();
    queue.submit(work("a", Priority::Viewport, 1));
    queue.submit(work("b", Priority::Viewport, 1));
    queue.submit(work("a", Priority::Viewport, 2));
    assert_eq!(next(&queue), Some(("a", 2)), "a slider drag keeps its turn");
    queue.submit(work("a", Priority::Speculative, 3));
    assert_eq!(next(&queue), Some(("b", 1)));
    assert_eq!(queue.jobs().count(), 2);
}

#[test]
fn a_running_target_rejoins_at_the_back_and_put_back_never_overwrites_newer_work() {
    let mut queue = Queue::new();
    queue.submit(work("a", Priority::Viewport, 1));
    queue.submit(work("b", Priority::Viewport, 1));
    let running = queue.take(&"a").unwrap();
    queue.submit(work("a", Priority::Viewport, 2));
    assert_eq!(
        next(&queue),
        Some(("b", 1)),
        "the waiting target goes first"
    );
    queue.put_back(running);
    queue.take(&"b").unwrap();
    assert_eq!(next(&queue), Some(("a", 2)), "the newer job stays");
    assert_eq!(queue.jobs().count(), 1);
}

#[test]
fn waiting_jobs_hold_back_lower_tiers_but_not_ready_peers() {
    let mut queue = Queue::new();
    queue.submit(work("loading", Priority::Viewport, 1));
    queue.submit(work("ready", Priority::Viewport, 1));
    queue.submit(work("thumb", Priority::Thumbnail, 1));
    let mut loading = queue.take(&"loading").unwrap();
    loading.waiting = true;
    queue.put_back(loading);
    assert_eq!(next(&queue), Some(("ready", 1)));
    queue.take(&"ready");
    assert_eq!(queue.best_tier(), Some(Priority::Viewport));
    assert_eq!(
        next(&queue),
        None,
        "thumbnails wait behind a loading viewport job"
    );
}

#[test]
fn deferred_speculative_work_neither_runs_nor_holds_a_tier_until_memory_changes() {
    let mut queue = Queue::new();
    queue.submit(work("whole", Priority::Speculative, 1));
    let mut queued = queue.take(&"whole").unwrap();
    queued.deferred = true;
    queue.put_back(queued);
    assert_eq!(queue.best_tier(), None);
    queue.memory_changed();
    assert_eq!(next(&queue), Some(("whole", 1)));
}

/// At the start of a drag in the owner's trace, the latest value's patches did
/// not fit beside the running work and whole images took their place. Patches
/// come first: whole images wait behind a patch waiting for room, patches
/// still take turns, and other work such as a pick is not held.
#[test]
fn a_patch_short_of_room_holds_back_whole_images_until_memory_changes() {
    let of = |target, rank, kind| Work {
        rank,
        kind,
        ..work(target, Priority::Viewport, 1)
    };
    let mut queue = Queue::new();
    queue.submit(of("patch a", 0, Kind::Patch));
    queue.submit(of("patch b", 0, Kind::Patch));
    queue.submit(of("whole a", 1, Kind::Whole));
    queue.submit(of("pick", usize::MAX, Kind::Other));
    let mut patch = queue.take(&"patch a").unwrap();
    patch.deferred = true;
    patch.short_of_room = true;
    queue.put_back(patch);
    assert_eq!(next(&queue), Some(("patch b", 1)), "patches take turns");
    queue.take(&"patch b");
    assert_eq!(next(&queue), Some(("pick", 1)), "a pick is not held");
    queue.take(&"pick");
    assert_eq!(next(&queue), None, "the whole image waits behind the patch");
    queue.memory_changed();
    assert_eq!(next(&queue), Some(("patch a", 1)));
}

/// What a deferred job waits for is room at its own tier. A replacement at
/// another tier is admitted by that tier's rules, so it tries again and holds
/// nothing back.
#[test]
fn a_replacement_at_another_tier_is_no_longer_deferred() {
    let mut queue = Queue::new();
    queue.submit(Work {
        kind: Kind::Patch,
        ..work("patch", Priority::Speculative, 1)
    });
    queue.submit(Work {
        kind: Kind::Whole,
        rank: 1,
        ..work("whole", Priority::Viewport, 1)
    });
    let mut patch = queue.take(&"patch").unwrap();
    patch.deferred = true;
    patch.short_of_room = true;
    queue.put_back(patch);
    queue.submit(Work {
        kind: Kind::Patch,
        ..work("patch", Priority::Viewport, 2)
    });
    assert_eq!(next(&queue), Some(("patch", 2)));
    queue.take(&"patch");
    assert_eq!(next(&queue), Some(("whole", 1)));
}
