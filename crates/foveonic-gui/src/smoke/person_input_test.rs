//! Checks that a person's input cannot change a scripted check.

use super::*;
use crate::DiscardTextures as _;

const SCREEN: egui::Vec2 = egui::vec2(400., 100.);

fn button(pos: egui::Pos2, pressed: bool) -> egui::Event {
    egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    }
}

/// Drags a slider with scripted input while `person` arrives from the system on
/// every frame, as a hand on the mouse would. Returns the slider's final value.
fn scripted_drag(person: &[egui::Event], remove_person: bool) -> f32 {
    let ctx = egui::Context::default();
    let mut value = 0.0_f32;
    let mut rect = egui::Rect::NOTHING;
    let frame = |events: Vec<egui::Event>, value: &mut f32, rect: &mut egui::Rect| {
        let mut input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, SCREEN)),
            ..Default::default()
        };
        input.events = person.to_vec();
        if remove_person {
            remove(&mut input.events);
        }
        input.events.extend(events);
        let _ = ctx
            .run_ui(input, |ui| {
                *rect = ui
                    .add(egui::Slider::new(value, 0.0..=100.).show_value(false))
                    .rect;
            })
            .discard_textures();
    };
    frame(Vec::new(), &mut value, &mut rect);
    let at = |fraction: f32| {
        egui::pos2(
            rect.lerp_inside(egui::vec2(fraction, 0.5)).x,
            rect.center().y,
        )
    };
    let script = [
        vec![egui::Event::PointerMoved(at(0.2)), button(at(0.2), true)],
        vec![egui::Event::PointerMoved(at(0.4))],
        vec![egui::Event::PointerMoved(at(0.6))],
        vec![button(at(0.6), false)],
    ];
    for events in script {
        frame(events, &mut value, &mut rect);
    }
    value
}

#[test]
fn a_hand_on_the_mouse_or_keyboard_cannot_change_a_scripted_drag() {
    let clean = scripted_drag(&[], true);
    assert!(clean > 0., "the scripted drag moved the slider");
    let person = [
        egui::Event::PointerMoved(egui::pos2(390., 90.)),
        button(egui::pos2(390., 90.), false),
        egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0., 40.),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Unknown,
            modifiers: egui::Modifiers::NONE,
        },
        egui::Event::ModifiersChanged(egui::Modifiers::SHIFT),
        egui::Event::Key {
            key: egui::Key::ArrowLeft,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::SHIFT,
        },
    ];
    assert_ne!(
        scripted_drag(&person, false),
        clean,
        "a hand changes the drag"
    );
    assert_eq!(scripted_drag(&person, true), clean);
}
