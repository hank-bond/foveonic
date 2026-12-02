//! Tracks which kinds of display motion are in force and when each rests.

use foveonic::priority::{Motion, Priority};
use std::time::Instant;

/// What moved in one frame.
#[derive(Clone, Copy, Default)]
pub(crate) struct Moved {
    /// A photo was panned or zoomed.
    pub viewport: bool,
    pub loupe: bool,
    pub browser_scrolled: bool,
}

/// Each kind of motion lasts until the display has rested for the settle
/// time. The render thread holds back the work each kind names for as long.
#[derive(Default)]
pub(crate) struct DisplayMotion {
    until: [Option<Instant>; Motion::ALL.len()],
}

impl DisplayMotion {
    /// Take in a frame's movements and end the motions that have rested.
    pub(crate) fn observe(&mut self, moved: Moved, now: Instant) {
        let arms = |motion| match motion {
            Motion::PhotoView => moved.viewport || moved.loupe,
            Motion::BrowserScroll => moved.browser_scrolled,
        };
        for motion in Motion::ALL {
            let until = &mut self.until[motion.index()];
            if arms(motion) {
                *until = Some(now + crate::rendering::view_plan::SETTLE);
            } else if until.is_some_and(|until| until <= now) {
                *until = None;
            }
        }
    }

    /// When this kind of motion rests, if it is in force.
    pub(crate) fn until(&self, motion: Motion) -> Option<Instant> {
        self.until[motion.index()]
    }

    /// Whether a motion in force holds work of this tier, by the one policy
    /// the render thread also follows. Work the app starts itself asks here.
    pub(crate) fn holds(&self, tier: Priority) -> bool {
        Motion::ALL
            .into_iter()
            .any(|motion| self.until(motion).is_some() && motion.holds(tier))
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
    use crate::rendering::view_plan::SETTLE;

    #[test]
    fn each_movement_arms_its_own_kind_of_motion() {
        let now = Instant::now();
        for (moved, expected) in [
            (
                Moved {
                    browser_scrolled: true,
                    ..Default::default()
                },
                [false, true],
            ),
            (
                Moved {
                    viewport: true,
                    ..Default::default()
                },
                [true, false],
            ),
            (
                Moved {
                    loupe: true,
                    ..Default::default()
                },
                [true, false],
            ),
            (Moved::default(), [false, false]),
        ] {
            let mut motion = DisplayMotion::default();
            motion.observe(moved, now);
            assert_eq!(
                [Motion::PhotoView, Motion::BrowserScroll].map(|kind| motion.until(kind).is_some()),
                expected
            );
        }
    }

    /// Rendered previews run ahead of need, and the navigator and scopes
    /// are auxiliary. A browser scroll holds the first and not the others. A
    /// moving photo view holds them all.
    #[test]
    fn a_browser_scroll_holds_previews_and_a_moving_view_holds_scopes_too() {
        let now = Instant::now();
        let during = |moved| {
            let mut motion = DisplayMotion::default();
            motion.observe(moved, now);
            [Priority::Speculative, Priority::Auxiliary].map(|tier| motion.holds(tier))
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
        let later = start + SETTLE;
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
