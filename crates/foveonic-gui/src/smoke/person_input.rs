//! Keeps a person's pointer and keyboard input out of a running check.

use eframe::egui;

/// Removes input the operating system delivered from a person or another program.
///
/// Checks script their own input and add it after this runs. A hand on the mouse or
/// keyboard would otherwise drive the same egui pointer, focus and modifiers as the
/// check, and change its result.
pub(super) fn remove(events: &mut Vec<egui::Event>) {
    events.retain(|event| !pointer(event) && !keyboard(event));
}

/// Removes only pointer input, for a check whose own key presses arrive as a person's do.
pub(super) fn remove_pointer(events: &mut Vec<egui::Event>) {
    events.retain(|event| !pointer(event));
}

fn pointer(event: &egui::Event) -> bool {
    matches!(
        event,
        egui::Event::PointerMoved(_)
            | egui::Event::MouseMoved(_)
            | egui::Event::PointerButton { .. }
            | egui::Event::PointerGone
            | egui::Event::MouseWheel { .. }
            | egui::Event::Touch { .. }
            | egui::Event::Zoom(_)
            | egui::Event::Rotate(_)
            | egui::Event::MiddleClickPaste { .. }
    )
}

fn keyboard(event: &egui::Event) -> bool {
    matches!(
        event,
        egui::Event::ModifiersChanged(_)
            | egui::Event::Key { .. }
            | egui::Event::Text(_)
            | egui::Event::Ime(_)
            | egui::Event::Copy
            | egui::Event::Cut
            | egui::Event::Paste(_)
            | egui::Event::PasteImage(_)
    )
}

#[cfg(test)]
#[path = "person_input_test.rs"]
mod tests;
