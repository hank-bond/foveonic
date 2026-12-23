//! Tracks which kinds of display motion are in force and when each rests.

use crate::rendering::view_plan::{SETTLE, VIEW_SETTLE};
use foveonic::priority::Motion;
use web_time::Instant;

/// What moved in one frame.
#[derive(Clone, Copy, Default)]
pub(crate) struct Moved {
    /// A photo was panned or zoomed.
    pub viewport: bool,
    pub loupe: bool,
    pub browser_scrolled: bool,
    /// The window changed size, so its surface is reconfigured.
    pub window_resized: bool,
}

/// Each kind of motion lasts until the display has rested for the settle
/// time. The app states each to the priority gate, which holds the GPU work
/// below it for as long.
#[derive(Default)]
pub(crate) struct DisplayMotion {
    until: [Option<Instant>; Motion::ALL.len()],
}

impl DisplayMotion {
    /// Take in a frame's movements and end the motions that have rested.
    pub(crate) fn observe(&mut self, moved: Moved, now: Instant) {
        let rest = |motion| match motion {
            Motion::PhotoView if moved.loupe => Some(SETTLE),
            Motion::PhotoView => moved.viewport.then_some(VIEW_SETTLE),
            Motion::BrowserScroll => moved.browser_scrolled.then_some(SETTLE),
            Motion::WindowResize => moved.window_resized.then_some(SETTLE),
            Motion::ViewportWork => None,
        };
        for motion in Motion::ALL {
            let until = &mut self.until[motion.index()];
            if let Some(wait) = rest(motion) {
                // A pan must not shorten a loupe hold on the same GPU tier.
                *until = (*until).max(Some(now + wait));
            } else if until.is_some_and(|until| until <= now) {
                *until = None;
            }
        }
    }

    /// When this kind of motion rests, if it is in force.
    pub(crate) fn until(&self, motion: Motion) -> Option<Instant> {
        self.until[motion.index()]
    }

    /// State each kind of motion, in force or rested, to whatever holds work for it.
    pub(crate) fn state(&self, mut to: impl FnMut(Motion, Option<Instant>)) {
        for motion in Motion::ALL
            .into_iter()
            .filter(|motion| motion.armed_by_display())
        {
            to(motion, self.until(motion));
        }
    }

    pub(crate) fn any(&self) -> bool {
        self.until.iter().any(Option::is_some)
    }

    /// The first moment a motion in force rests.
    pub(crate) fn next_rest(&self) -> Option<Instant> {
        self.until.iter().flatten().min().copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_movement_arms_its_own_kind_of_motion() {
        let now = Instant::now();
        for (moved, expected) in [
            (
                Moved {
                    browser_scrolled: true,
                    ..Default::default()
                },
                [false, true, false, false],
            ),
            (
                Moved {
                    viewport: true,
                    ..Default::default()
                },
                [true, false, false, false],
            ),
            (
                Moved {
                    loupe: true,
                    ..Default::default()
                },
                [true, false, false, false],
            ),
            (
                Moved {
                    window_resized: true,
                    ..Default::default()
                },
                [false, false, true, false],
            ),
            (Moved::default(), [false, false, false, false]),
        ] {
            let mut motion = DisplayMotion::default();
            motion.observe(moved, now);
            assert_eq!(
                Motion::ALL.map(|kind| motion.until(kind).is_some()),
                expected
            );
        }
    }

    /// Rendered previews run ahead of need, and the navigator and scopes
    /// are auxiliary. A browser scroll holds the first and not the others. A
    /// moving photo view holds them all.
    #[test]
    fn a_browser_scroll_holds_previews_and_a_moving_view_holds_scopes_too() {
        use foveonic::priority::Priority;
        let now = Instant::now();
        // The app's own GPU work asks the gate the motions were stated to.
        let during = |moved| {
            let mut motion = DisplayMotion::default();
            motion.observe(moved, now);
            let gate = foveonic::priority::Gate::default();
            motion.state(|kind, until| {
                gate.moving_until(kind, until);
            });
            [Priority::Speculative, Priority::Auxiliary]
                .map(|tier| gate.gpu_held_until(tier).is_some())
        };
        assert_eq!(during(Moved::default()), [false, false]);
        assert_eq!(
            during(Moved {
                browser_scrolled: true,
                ..Default::default()
            }),
            [true, false]
        );
        for moved in [
            Moved {
                viewport: true,
                ..Default::default()
            },
            Moved {
                loupe: true,
                ..Default::default()
            },
        ] {
            assert_eq!(during(moved), [true, true]);
        }
    }

    #[test]
    fn a_viewport_move_keeps_an_existing_loupe_hold() {
        let start = Instant::now();
        let mut motion = DisplayMotion::default();
        motion.observe(
            Moved {
                loupe: true,
                ..Default::default()
            },
            start,
        );
        motion.observe(
            Moved {
                viewport: true,
                ..Default::default()
            },
            start + VIEW_SETTLE,
        );
        assert_eq!(motion.until(Motion::PhotoView), Some(start + SETTLE));
    }

    #[test]
    fn a_motion_rests_after_the_settle_time_and_the_other_continues() {
        let start = Instant::now();
        let mut motion = DisplayMotion::default();
        motion.observe(
            Moved {
                viewport: true,
                browser_scrolled: true,
                ..Default::default()
            },
            start,
        );
        // The grid keeps scrolling after the view has stopped.
        let later = start + VIEW_SETTLE;
        assert_eq!(motion.next_rest(), Some(later));
        assert_eq!(motion.until(Motion::BrowserScroll), Some(start + SETTLE));
        motion.observe(
            Moved {
                browser_scrolled: true,
                ..Default::default()
            },
            later,
        );
        assert_eq!(motion.until(Motion::PhotoView), None);
        assert_eq!(motion.until(Motion::BrowserScroll), Some(later + SETTLE));
        assert_eq!(motion.next_rest(), Some(later + SETTLE));
        motion.observe(Moved::default(), later + SETTLE);
        assert!(!motion.any());
    }
}
