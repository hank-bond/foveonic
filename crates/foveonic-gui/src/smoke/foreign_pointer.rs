//! Records pointer input from the operating system while a smoke check or scenario runs.

use eframe::egui;

/// Checks inject their own input after the operating system's events reach the frame.
/// Pointer events already present came from a person or another program, so the run
/// that saw them cannot vouch for its timings or its pointer-driven results.
#[derive(Default)]
pub(super) struct ForeignPointer {
    /// The last cursor position the operating system reported, in physical screen
    /// pixels. A resting cursor can be reported again, or at a new window-relative
    /// position after the window moves, resizes or changes scale. None of that is a
    /// hand on the mouse.
    position: Option<egui::Pos2>,
    events: usize,
    actions: Vec<&'static str>,
}

impl ForeignPointer {
    /// Observes the operating system's events for one frame. `origin` is the window's
    /// inner top-left on screen in points and `pixels_per_point` its scale. `action`
    /// is the step in progress, or `None` outside the checked steps.
    pub(super) fn observe(
        &mut self,
        events: &[egui::Event],
        origin: egui::Vec2,
        pixels_per_point: f32,
        action: Option<&'static str>,
    ) {
        for event in events {
            let foreign = match event {
                egui::Event::PointerMoved(local) => {
                    let screen = ((*local + origin).to_vec2() * pixels_per_point).to_pos2();
                    self.position
                        .replace(screen)
                        .is_some_and(|last| last.distance(screen) > SAME_POSITION)
                }
                egui::Event::PointerButton { .. }
                | egui::Event::MouseWheel { .. }
                | egui::Event::Touch { .. }
                | egui::Event::Zoom(_)
                | egui::Event::Rotate(_) => true,
                _ => false,
            };
            if let (true, Some(action)) = (foreign, action) {
                self.events += 1;
                if !self.actions.contains(&action) {
                    self.actions.push(action);
                }
            }
        }
    }

    /// The events counted since the last call. The cursor position is kept, so the
    /// next case in a reused session still sees its first movement.
    pub(super) fn take(&mut self) -> serde_json::Value {
        let evidence = serde_json::json!({"events": self.events, "actions": self.actions});
        self.events = 0;
        self.actions.clear();
        evidence
    }
}

/// Rounding in window and scale conversions moves a resting cursor by a fraction of a pixel.
const SAME_POSITION: f32 = 0.5;

#[cfg(test)]
mod tests {
    use super::*;

    fn moved(x: f32, y: f32) -> egui::Event {
        egui::Event::PointerMoved(egui::pos2(x, y))
    }

    #[test]
    fn a_resting_cursor_and_input_outside_the_steps_do_not_count() {
        let mut pointer = ForeignPointer::default();
        pointer.observe(
            &[moved(5., 10.), moved(6., 10.)],
            egui::Vec2::ZERO,
            1.,
            None,
        );
        pointer.observe(&[moved(6., 10.)], egui::Vec2::ZERO, 1., Some("slider-drag"));
        assert_eq!(pointer.take()["events"], 0);
    }

    #[test]
    fn moving_resizing_or_rescaling_the_window_under_a_resting_cursor_does_not_count() {
        let mut pointer = ForeignPointer::default();
        let origin = egui::vec2(100., 100.);
        pointer.observe(&[moved(5., 10.)], origin, 1., Some("viewport-resize"));
        // The window moved 10 points right, so the same screen point is 10 points further left.
        pointer.observe(
            &[moved(-5., 10.)],
            egui::vec2(110., 100.),
            1.,
            Some("viewport-resize"),
        );
        // The scale doubled: screen points halve while physical pixels stay put.
        pointer.observe(
            &[moved(-2.5, 5.)],
            egui::vec2(55., 50.),
            2.,
            Some("viewport-resize"),
        );
        assert_eq!(pointer.take()["events"], 0);
    }

    #[test]
    fn movement_and_buttons_count_by_step_and_each_case_sees_its_first_movement() {
        let mut pointer = ForeignPointer::default();
        pointer.observe(&[moved(5., 10.)], egui::Vec2::ZERO, 1., None);
        pointer.observe(&[moved(7., 10.)], egui::Vec2::ZERO, 1., Some("slider-drag"));
        pointer.observe(
            &[egui::Event::PointerButton {
                pos: egui::pos2(7., 10.),
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            }],
            egui::Vec2::ZERO,
            1.,
            Some("settle"),
        );
        assert_eq!(
            pointer.take(),
            serde_json::json!({"events": 2, "actions": ["slider-drag", "settle"]})
        );
        // The next case in a reused session starts with the cursor position already known.
        pointer.observe(&[moved(9., 10.)], egui::Vec2::ZERO, 1., Some("slider-drag"));
        assert_eq!(pointer.take()["events"], 1);
    }
}
