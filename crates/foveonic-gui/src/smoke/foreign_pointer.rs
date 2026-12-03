//! Records pointer input from the operating system while a scenario runs its actions.

use eframe::egui;

/// Scenarios inject their own input after the operating system's events reach the frame.
/// Pointer events already present came from a person or another program, so the trial
/// that saw them cannot vouch for its timings or its pointer-driven results.
#[derive(Default)]
pub(super) struct ForeignPointer {
    /// The last position the operating system reported. A windowing system may repeat a
    /// resting cursor's position, which is not a hand on the mouse.
    position: Option<egui::Pos2>,
    events: usize,
    actions: Vec<&'static str>,
}

impl ForeignPointer {
    /// Observes the operating system's events for one frame. `action` is the scenario
    /// action in progress, or `None` outside the measured actions.
    pub(super) fn observe(&mut self, events: &[egui::Event], action: Option<&'static str>) {
        for event in events {
            let foreign = match event {
                egui::Event::PointerMoved(position) => self
                    .position
                    .replace(*position)
                    .is_some_and(|last| last != *position),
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

    pub(super) fn evidence(&self) -> serde_json::Value {
        serde_json::json!({"events": self.events, "actions": self.actions})
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn moved(x: f32) -> egui::Event {
        egui::Event::PointerMoved(egui::pos2(x, 10.))
    }

    #[test]
    fn a_resting_cursor_and_input_outside_the_actions_do_not_count() {
        let mut pointer = ForeignPointer::default();
        pointer.observe(&[moved(5.), moved(6.)], None);
        pointer.observe(&[moved(6.)], Some("slider-drag"));
        assert_eq!(pointer.evidence()["events"], 0);
    }

    #[test]
    fn movement_and_buttons_during_an_action_count_by_action() {
        let mut pointer = ForeignPointer::default();
        pointer.observe(&[moved(5.)], None);
        pointer.observe(&[moved(7.)], Some("slider-drag"));
        pointer.observe(
            &[egui::Event::PointerButton {
                pos: egui::pos2(7., 10.),
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            }],
            Some("settle"),
        );
        assert_eq!(
            pointer.evidence(),
            serde_json::json!({"events": 2, "actions": ["slider-drag", "settle"]})
        );
    }
}
