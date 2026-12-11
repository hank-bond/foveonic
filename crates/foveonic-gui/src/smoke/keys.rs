//! Sends key presses through egui-winit in the running app and checks that each workspace shortcut runs, or leaves a focused text field alone.

use super::{App, Smoke};
use crate::{browser::Mark, preferences::FolderMode, shortcuts};
use eframe::egui::{self, Key, Modifiers};
use serde_json::json;
use std::collections::VecDeque;
use std::path::PathBuf;

pub(super) const TARGETS: &[&str] = &["keys-focused", "keys-browse", "keys-paste", "keys-import"];
/// The drive copies and pastes between two photos, and hides two in Import.
const MINIMUM_PHOTOS: usize = 3;
/// Frames between asking for a text field's focus and pressing the key.
const FOCUS_FRAMES: u32 = 2;
/// Frames a press waits before its effect is checked: twice what settings
/// paste needs, the press's frame and the clipboard's answer.
const SETTLE_FRAMES: u32 = 2 * (1 + shortcuts::CLIPBOARD_ANSWER_FRAMES as u32);
/// An exposure no photo starts with, so the paste check sees the copied recipe.
const COPIED_EXPOSURE: f32 = 0.625;

/// A key press as a person makes it. `COMMAND` is Cmd on macOS and Ctrl elsewhere.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Press {
    pub key: Key,
    pub modifiers: Modifiers,
}
const fn press(key: Key, modifiers: Modifiers) -> Press {
    Press { key, modifiers }
}
const COMMAND_SHIFT: Modifiers = Modifiers::COMMAND.plus(Modifiers::SHIFT);

/// What a check compares before and after a press.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
struct Snapshot {
    tool: String,
    crop: bool,
    rotate: bool,
    direct_color: bool,
    before: String,
    selected: Option<PathBuf>,
    highlighted: usize,
    rating: u8,
    mark: String,
    turns: Option<u8>,
    exposure: Option<f32>,
    visible: usize,
    text_focused: bool,
}
impl Snapshot {
    fn take(app: &App, ctx: &egui::Context) -> Self {
        let selected = app.selected.clone();
        let settings = app.selected_settings();
        Self {
            tool: format!("{:?}", crate::photo_tools::selected(ctx)),
            crop: crate::crop_tool::active(ctx),
            rotate: crate::rotate_tool::active(ctx),
            direct_color: crate::editor::direct_color::active(ctx),
            before: format!("{:?}", app.before.active),
            highlighted: app.browser.processing_selection(selected.as_deref()).len(),
            rating: selected
                .as_deref()
                .map_or(0, |path| app.browser.rating(path).stars()),
            mark: format!(
                "{:?}",
                selected
                    .as_deref()
                    .map_or(Mark::Unmarked, |path| app.browser.mark(path))
            ),
            turns: settings.map(|settings| settings.rotation.turns),
            exposure: settings.map(|settings| settings.exposure),
            visible: app
                .browser
                .files
                .iter()
                .filter(|path| !app.browser.excluded.contains(*path))
                .count(),
            text_focused: ctx.memory(|memory| memory.has_focus(crate::browser::search_id())),
            selected,
        }
    }
    /// Whether no workspace action ran, ignoring what typing changed: a search
    /// hides photos, and hidden photos leave the highlights.
    fn same_workspace(&self, other: &Self) -> bool {
        let filtered = self.visible != other.visible;
        Self {
            visible: other.visible,
            text_focused: other.text_focused,
            highlighted: if filtered {
                other.highlighted
            } else {
                self.highlighted
            },
            ..self.clone()
        } == *other
    }
}

type Holds = fn(&Snapshot, &Snapshot) -> bool;

/// A press and what it should do.
#[derive(Clone, Copy)]
struct Check {
    press: Press,
    text_focused: bool,
    expect: &'static str,
    holds: Holds,
}

enum Step {
    /// Starts one of TARGETS, so each part has its own smoke deadline.
    Part(&'static str),
    Press(Check),
    Act {
        name: &'static str,
        act: fn(&mut App, &egui::Context),
        ready: fn(&App) -> bool,
    },
}

fn unfocused(press: Press, expect: &'static str, holds: Holds) -> Step {
    Step::Press(Check {
        press,
        text_focused: false,
        expect,
        holds,
    })
}

fn typed(press: Press, expect: &'static str, holds: Holds) -> Step {
    Step::Press(Check {
        press,
        text_focused: true,
        expect,
        holds,
    })
}

/// The press leaves the workspace alone, and the clearing presses after a
/// printable key empty the search it typed into.
fn focused(key: Press) -> Vec<Step> {
    let unchanged: Holds = |before, after| before.same_workspace(after);
    let mut steps = vec![typed(key, "no workspace action", unchanged)];
    if printable(key).is_some() {
        steps.push(typed(
            press(Key::A, Modifiers::COMMAND),
            "no workspace action",
            unchanged,
        ));
        steps.push(typed(
            press(Key::Backspace, Modifiers::NONE),
            "search cleared",
            |before, after| before.same_workspace(after) && after.visible >= before.visible,
        ));
    }
    steps
}

/// The presses with no text field focused, in an order where each starts
/// from the state the one before left.
fn browse() -> Vec<Step> {
    use Key::*;
    let none = Modifiers::NONE;
    vec![
        unfocused(press(C, none), "crop starts", |_, a| a.crop),
        unfocused(press(Escape, none), "crop ends", |_, a| !a.crop),
        unfocused(press(R, none), "rotate starts", |_, a| a.rotate),
        unfocused(press(Enter, none), "rotate finishes", |_, a| {
            !a.rotate && a.tool == "Pointer"
        }),
        unfocused(press(R, Modifiers::SHIFT), "rotate cycles", |_, a| a.rotate),
        unfocused(press(Escape, none), "rotate ends", |_, a| !a.rotate),
        unfocused(
            press(ArrowRight, Modifiers::COMMAND),
            "turns right",
            |b, a| a.turns.zip(b.turns).is_some_and(|(a, b)| a == (b + 1) % 4),
        ),
        unfocused(
            press(ArrowLeft, Modifiers::COMMAND),
            "turns left",
            |b, a| a.turns.zip(b.turns).is_some_and(|(a, b)| (a + 1) % 4 == b),
        ),
        unfocused(press(P, none), "loupe", |_, a| a.tool == "Loupe"),
        unfocused(press(V, none), "pointer", |_, a| a.tool == "Pointer"),
        unfocused(press(D, none), "direct color opens", |_, a| a.direct_color),
        unfocused(press(D, none), "direct color closes", |_, a| {
            !a.direct_color
        }),
        unfocused(press(Y, none), "before camera", |_, a| a.before == "Camera"),
        unfocused(press(Y, none), "current again", |_, a| {
            a.before == "Current"
        }),
        unfocused(press(Y, Modifiers::SHIFT), "before defaults", |_, a| {
            a.before == "Defaults"
        }),
        unfocused(press(Y, Modifiers::SHIFT), "current again", |_, a| {
            a.before == "Current"
        }),
        unfocused(press(Num1, none), "one star", |_, a| a.rating == 1),
        unfocused(press(Num2, none), "two stars", |_, a| a.rating == 2),
        unfocused(press(Num3, none), "three stars", |_, a| a.rating == 3),
        unfocused(press(Num4, none), "four stars", |_, a| a.rating == 4),
        unfocused(press(Num5, none), "five stars", |_, a| a.rating == 5),
        unfocused(press(Num0, none), "no stars", |_, a| a.rating == 0),
        unfocused(press(A, Modifiers::COMMAND), "all highlighted", |_, a| {
            a.highlighted == a.visible
        }),
        unfocused(press(ArrowRight, none), "next photo", |b, a| {
            a.selected != b.selected && a.highlighted == 1
        }),
        unfocused(press(ArrowLeft, none), "previous photo", |b, a| {
            a.selected != b.selected
        }),
        unfocused(
            press(ArrowRight, Modifiers::SHIFT),
            "range extends",
            |_, a| a.highlighted == 2,
        ),
        unfocused(
            press(ArrowLeft, Modifiers::ALT),
            "previous photo, same view",
            |b, a| a.selected != b.selected,
        ),
        // A list has a photo below; a grid of a few photos may have one row.
        Step::Act {
            name: "list layout",
            act: |app, _| app.preferences.value.organizer = crate::preferences::Organizer::List,
            ready: |_| true,
        },
        unfocused(press(ArrowDown, none), "photo below", |b, a| {
            a.selected != b.selected
        }),
        unfocused(press(ArrowUp, none), "photo above", |b, a| {
            a.selected != b.selected
        }),
    ]
}

fn paste() -> Vec<Step> {
    vec![
        Step::Act {
            name: "edit exposure",
            act: |app, _| app.smoke_edit(|settings| settings.exposure = COPIED_EXPOSURE),
            ready: |app| app.smoke_recipe().exposure == COPIED_EXPOSURE,
        },
        unfocused(press(Key::C, COMMAND_SHIFT), "settings copied", |b, a| {
            b.same_workspace(a)
        }),
        unfocused(
            press(Key::ArrowRight, Modifiers::NONE),
            "another photo",
            |b, a| a.selected != b.selected && a.exposure != Some(COPIED_EXPOSURE),
        ),
        unfocused(press(Key::V, COMMAND_SHIFT), "settings pasted", |_, a| {
            a.exposure == Some(COPIED_EXPOSURE)
        }),
    ]
}

fn import() -> Vec<Step> {
    let mut steps = vec![Step::Act {
        name: "open for import",
        act: |app, _| {
            let root = app.browser.root.clone().expect("smoke folder is open");
            app.open(root, FolderMode::Import);
        },
        ready: |app| app.browser.import_mode && app.opening.is_none(),
    }];
    for key in [Key::Space, Key::Delete, Key::Backspace] {
        steps.extend(focused(press(key, Modifiers::NONE)));
    }
    let none = Modifiers::NONE;
    steps.extend([
        unfocused(press(Key::Space, none), "picked", |_, a| a.mark == "Pick"),
        unfocused(press(Key::Space, none), "unpicked", |_, a| {
            a.mark == "Unmarked"
        }),
        // A hidden photo is concealed, or stays in view marked hidden when concealment is off.
        unfocused(press(Key::Delete, none), "hidden", |b, a| {
            a.visible < b.visible || a.mark == "Hidden"
        }),
        unfocused(press(Key::Backspace, none), "hidden", |b, a| {
            a.visible < b.visible || a.mark == "Hidden"
        }),
    ]);
    steps
}

fn steps() -> VecDeque<Step> {
    let mut steps = vec![Step::Part("keys-focused")];
    for (key, modifiers) in shortcuts::chords() {
        steps.extend(focused(press(key, modifiers)));
    }
    steps.push(Step::Part("keys-browse"));
    steps.extend(browse());
    steps.push(Step::Part("keys-paste"));
    steps.extend(paste());
    steps.push(Step::Part("keys-import"));
    steps.extend(import());
    steps.into()
}

/// Every binding has a press that shows it ran, so a new shortcut needs a case here.
fn uncovered(steps: &VecDeque<Step>) -> Vec<Press> {
    shortcuts::chords()
        .map(|(key, modifiers)| press(key, modifiers))
        .filter(|binding| {
            !steps.iter().any(|step| {
                matches!(step, Step::Press(check) if !check.text_focused && check.press == *binding)
            })
        })
        .collect()
}

enum Pending {
    Acting(fn(&App) -> bool),
    Focusing(u32),
    Sent(u32, Box<Snapshot>),
}

pub(super) struct Drive {
    steps: VecDeque<Step>,
    pending: Option<Pending>,
    /// The press being checked.
    current: Option<Check>,
    results: Vec<serde_json::Value>,
    failed: usize,
    screenshot_requested: bool,
}
impl Drive {
    pub(super) fn new() -> Self {
        let steps = steps();
        let missing = uncovered(&steps);
        assert!(
            missing.is_empty(),
            "shortcuts without a key drive case: {missing:?}"
        );
        Self {
            steps,
            pending: None,
            current: None,
            results: Vec::new(),
            failed: 0,
            screenshot_requested: false,
        }
    }

    /// Writes every press's evidence and the final window, then fails the
    /// check if any press did not do what it expects.
    fn finish(&self, directory: &std::path::Path, image: &egui::ColorImage) {
        std::fs::create_dir_all(directory).unwrap();
        std::fs::write(
            directory.join("keys.json"),
            serde_json::to_vec_pretty(&json!({
                "platform": std::env::consts::OS,
                "presses": self.results,
                "failed": self.failed,
            }))
            .unwrap(),
        )
        .unwrap();
        let bytes: Vec<_> = image
            .pixels
            .iter()
            .flat_map(|pixel| pixel.to_array())
            .collect();
        image::save_buffer(
            directory.join("keys.png"),
            &bytes,
            image.width() as u32,
            image.height() as u32,
            image::ColorType::Rgba8,
        )
        .unwrap();
        assert_eq!(self.failed, 0, "key drive failures are listed in keys.json");
    }
}

impl App {
    pub(super) fn smoke_keys_tick(&mut self, ctx: &egui::Context) {
        let mut smoke = self.smoke.take().unwrap();
        let mut drive = smoke.keys.take().unwrap_or_else(Drive::new);
        if smoke.index < smoke.targets.len() && self.keys_step(ctx, &mut smoke, &mut drive) {
            if let Some(image) = smoke.screenshot("keys") {
                drive.finish(&smoke.directory, &image);
                smoke.index = smoke.targets.len();
                smoke.capture.request_close(ctx);
            } else if !drive.screenshot_requested {
                drive.screenshot_requested = true;
                smoke.request_screenshot(ctx, "keys");
            }
        }
        smoke.keys = Some(drive);
        self.smoke = Some(smoke);
    }

    /// Advances the drive by one frame. Returns whether every step has run.
    fn keys_step(&mut self, ctx: &egui::Context, smoke: &mut Smoke, drive: &mut Drive) -> bool {
        if self.opening.is_some() || !self.selection_loaded() {
            return false;
        }
        match drive.pending.take() {
            None => match drive.steps.pop_front() {
                None => return true,
                Some(Step::Part(name)) => {
                    smoke.index = TARGETS.iter().position(|target| *target == name).unwrap();
                    assert!(
                        smoke.index > 0 || self.browser.files.len() >= MINIMUM_PHOTOS,
                        "the key drive needs {MINIMUM_PHOTOS} photos"
                    );
                }
                Some(Step::Act { name, act, ready }) => {
                    drive.results.push(json!({"act": name}));
                    act(self, ctx);
                    drive.pending = Some(Pending::Acting(ready));
                }
                Some(Step::Press(check)) => {
                    let search = crate::browser::search_id();
                    ctx.memory_mut(|memory| {
                        if check.text_focused {
                            memory.request_focus(search);
                        } else if let Some(id) = memory.focused() {
                            memory.surrender_focus(id);
                        }
                    });
                    drive.current = Some(check);
                    drive.pending = Some(Pending::Focusing(0));
                }
            },
            Some(Pending::Acting(ready)) => {
                if !ready(self) {
                    drive.pending = Some(Pending::Acting(ready));
                }
            }
            Some(Pending::Focusing(frames)) if frames < FOCUS_FRAMES => {
                drive.pending = Some(Pending::Focusing(frames + 1));
            }
            Some(Pending::Focusing(_)) => {
                let before = Snapshot::take(self, ctx);
                send(drive.current.unwrap().press);
                drive.pending = Some(Pending::Sent(0, Box::new(before)));
            }
            Some(Pending::Sent(frames, before)) if frames < SETTLE_FRAMES => {
                drive.pending = Some(Pending::Sent(frames + 1, before));
            }
            Some(Pending::Sent(_, before)) => {
                let Check {
                    press,
                    text_focused,
                    expect,
                    holds,
                } = drive.current.take().unwrap();
                let after = Snapshot::take(self, ctx);
                let passed = (!text_focused || before.text_focused) && holds(&before, &after);
                drive.failed += usize::from(!passed);
                drive.results.push(json!({
                    "key": format!("{:?}", press.key),
                    "modifiers": format!("{:?}", press.modifiers),
                    "text_focused": text_focused,
                    "expect": expect,
                    "passed": passed,
                    "before": before,
                    "after": after,
                }));
            }
        }
        ctx.request_repaint();
        false
    }
}

/// The printable character a key types, before Shift.
fn printable(press: Press) -> Option<char> {
    let name = press.key.name();
    match press.key {
        Key::Space => Some(' '),
        _ if name.chars().count() == 1 => name.chars().next().map(|c| c.to_ascii_lowercase()),
        _ => None,
    }
}

/// Delivers a press to the running app through winit's window event handler.
#[cfg(feature = "key-drive")]
fn send(press: Press) {
    for event in window_events(press) {
        eframe::queue_window_event(event);
    }
}
#[cfg(not(feature = "key-drive"))]
fn send(_: Press) {
    panic!("the key drive needs a build with the key-drive feature");
}

/// The window events a platform's winit reports for one press and release.
///
/// This is the only place that builds winit events, through the vendored
/// winit's `KeyEvent::synthetic`. `vendor/winit/FOVEONIC.md` says what changes
/// here when egui-winit supports winit 0.31.
#[cfg(feature = "key-drive")]
fn window_events(press: Press) -> Vec<winit::event::WindowEvent> {
    use winit::event::{ElementState, KeyEvent, WindowEvent};
    use winit::keyboard::{Key as Logical, KeyLocation, ModifiersState, PhysicalKey};
    // Command is Super on macOS and Control on Windows and Linux.
    let command = if cfg!(target_os = "macos") {
        ModifiersState::SUPER
    } else {
        ModifiersState::CONTROL
    };
    let mut held = ModifiersState::empty();
    for (on, state) in [
        (press.modifiers.command, command),
        (press.modifiers.ctrl, ModifiersState::CONTROL),
        (press.modifiers.shift, ModifiersState::SHIFT),
        (press.modifiers.alt, ModifiersState::ALT),
    ] {
        if on {
            held |= state;
        }
    }
    let (code, unmodified) = key_code(press.key);
    let shifted = printable(press).map(|c| {
        if press.modifiers.shift {
            c.to_ascii_uppercase()
        } else {
            c
        }
    });
    // A character key's logical key applies Shift and ignores Control and Super.
    let logical = match (&unmodified, shifted) {
        (Logical::Character(_), Some(c)) => Logical::Character(c.to_string().into()),
        _ => unmodified.clone(),
    };
    // Control turns a letter into its control character; Super leaves it.
    let with_all_modifiers = shifted.map(|c| {
        if held.control_key() && c.is_ascii_alphabetic() {
            char::from(c.to_ascii_uppercase() as u8 & 0x1f)
        } else {
            c
        }
    });
    let key =
        |state, text: Option<char>, with_all_modifiers: Option<char>| WindowEvent::KeyboardInput {
            device_id: winit::event::DeviceId::dummy(),
            event: KeyEvent::synthetic(
                PhysicalKey::Code(code),
                logical.clone(),
                text.map(|c| c.to_string().into()),
                KeyLocation::Standard,
                state,
                false,
                with_all_modifiers.map(|c| c.to_string().into()),
                unmodified.clone(),
            ),
            is_synthetic: false,
        };
    vec![
        WindowEvent::ModifiersChanged(held.into()),
        key(
            ElementState::Pressed,
            with_all_modifiers.filter(|c| !c.is_control()),
            with_all_modifiers,
        ),
        key(ElementState::Released, None, None),
        WindowEvent::ModifiersChanged(ModifiersState::empty().into()),
    ]
}

/// The physical key, and the logical key without modifiers, of each key the bindings use.
#[cfg(feature = "key-drive")]
fn key_code(key: Key) -> (winit::keyboard::KeyCode, winit::keyboard::Key) {
    use winit::keyboard::{Key as Logical, KeyCode, NamedKey};
    let named = |code, named| (code, Logical::Named(named));
    let character = |code, c: &str| (code, Logical::Character(c.into()));
    match key {
        Key::A => character(KeyCode::KeyA, "a"),
        Key::C => character(KeyCode::KeyC, "c"),
        Key::D => character(KeyCode::KeyD, "d"),
        Key::P => character(KeyCode::KeyP, "p"),
        Key::R => character(KeyCode::KeyR, "r"),
        Key::V => character(KeyCode::KeyV, "v"),
        Key::Y => character(KeyCode::KeyY, "y"),
        Key::Num0 => character(KeyCode::Digit0, "0"),
        Key::Num1 => character(KeyCode::Digit1, "1"),
        Key::Num2 => character(KeyCode::Digit2, "2"),
        Key::Num3 => character(KeyCode::Digit3, "3"),
        Key::Num4 => character(KeyCode::Digit4, "4"),
        Key::Num5 => character(KeyCode::Digit5, "5"),
        Key::Space => named(KeyCode::Space, NamedKey::Space),
        Key::Enter => named(KeyCode::Enter, NamedKey::Enter),
        Key::Escape => named(KeyCode::Escape, NamedKey::Escape),
        Key::Delete => named(KeyCode::Delete, NamedKey::Delete),
        Key::Backspace => named(KeyCode::Backspace, NamedKey::Backspace),
        Key::ArrowLeft => named(KeyCode::ArrowLeft, NamedKey::ArrowLeft),
        Key::ArrowRight => named(KeyCode::ArrowRight, NamedKey::ArrowRight),
        Key::ArrowUp => named(KeyCode::ArrowUp, NamedKey::ArrowUp),
        Key::ArrowDown => named(KeyCode::ArrowDown, NamedKey::ArrowDown),
        _ => panic!("the key drive has no winit key for {key:?}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_binding_has_a_press_that_shows_it_ran() {
        assert_eq!(uncovered(&steps()), []);
    }
}
