//! Defines workspace actions and routes their keys and menu requests before widgets, preserving text and modal input.

use eframe::egui::{self, Key, Modifiers};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BrowserAction {
    SelectAll,
    TogglePick,
    Hide,
    Arrow(Key),
    Rate(u8),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Browser(BrowserAction),
    CopySettings,
    PasteSettings,
    BeforeCamera,
    BeforeDefaults,
    DirectColor,
    Crop,
    Rotate,
    CycleRotate,
    RotateLeft,
    RotateRight,
    Pointer,
    Loupe,
    FinishTool,
    ExitTool,
}

pub struct Invocation {
    pub action: Action,
    pub modifiers: Modifiers,
    pub text: Option<String>,
}

#[derive(Clone, Copy)]
enum ModifierRule {
    Exact(Modifiers),
    Navigation,
}

struct Binding {
    key: Key,
    modifiers: ModifierRule,
    action: Action,
}
impl Binding {
    const fn new(key: Key, modifiers: Modifiers, action: Action) -> Self {
        Self {
            key,
            modifiers: ModifierRule::Exact(modifiers),
            action,
        }
    }
    const fn arrow(key: Key) -> Self {
        Self {
            key,
            modifiers: ModifierRule::Navigation,
            action: Action::Browser(BrowserAction::Arrow(key)),
        }
    }
    fn matches(&self, key: Key, modifiers: Modifiers) -> bool {
        self.key == key
            && match self.modifiers {
                ModifierRule::Exact(expected) => modifiers.matches_exact(expected),
                ModifierRule::Navigation => {
                    modifiers.is_none()
                        || modifiers.shift_only()
                        || modifiers.matches_exact(Modifiers::ALT)
                }
            }
    }
}

const BINDINGS: &[Binding] = &[
    Binding::new(Key::C, Modifiers::NONE, Action::Crop),
    Binding::new(Key::R, Modifiers::NONE, Action::Rotate),
    Binding::new(Key::R, Modifiers::SHIFT, Action::CycleRotate),
    Binding::new(Key::ArrowLeft, Modifiers::COMMAND, Action::RotateLeft),
    Binding::new(Key::ArrowRight, Modifiers::COMMAND, Action::RotateRight),
    Binding::new(Key::V, Modifiers::NONE, Action::Pointer),
    Binding::new(Key::P, Modifiers::NONE, Action::Loupe),
    Binding::new(Key::Enter, Modifiers::NONE, Action::FinishTool),
    Binding::new(Key::D, Modifiers::NONE, Action::DirectColor),
    Binding::new(Key::Escape, Modifiers::NONE, Action::ExitTool),
    Binding::new(Key::Y, Modifiers::NONE, Action::BeforeCamera),
    Binding::new(Key::Y, Modifiers::SHIFT, Action::BeforeDefaults),
    Binding::new(
        Key::Num0,
        Modifiers::NONE,
        Action::Browser(BrowserAction::Rate(0)),
    ),
    Binding::new(
        Key::Num1,
        Modifiers::NONE,
        Action::Browser(BrowserAction::Rate(1)),
    ),
    Binding::new(
        Key::Num2,
        Modifiers::NONE,
        Action::Browser(BrowserAction::Rate(2)),
    ),
    Binding::new(
        Key::Num3,
        Modifiers::NONE,
        Action::Browser(BrowserAction::Rate(3)),
    ),
    Binding::new(
        Key::Num4,
        Modifiers::NONE,
        Action::Browser(BrowserAction::Rate(4)),
    ),
    Binding::new(
        Key::Num5,
        Modifiers::NONE,
        Action::Browser(BrowserAction::Rate(5)),
    ),
    Binding::new(
        Key::A,
        Modifiers::COMMAND,
        Action::Browser(BrowserAction::SelectAll),
    ),
    Binding::new(
        Key::Space,
        Modifiers::NONE,
        Action::Browser(BrowserAction::TogglePick),
    ),
    Binding::new(
        Key::Delete,
        Modifiers::NONE,
        Action::Browser(BrowserAction::Hide),
    ),
    Binding::new(
        Key::Backspace,
        Modifiers::NONE,
        Action::Browser(BrowserAction::Hide),
    ),
    Binding::arrow(Key::ArrowLeft),
    Binding::arrow(Key::ArrowRight),
    Binding::arrow(Key::ArrowUp),
    Binding::arrow(Key::ArrowDown),
    Binding::new(
        Key::C,
        Modifiers::COMMAND.plus(Modifiers::SHIFT),
        Action::CopySettings,
    ),
    Binding::new(
        Key::V,
        Modifiers::COMMAND.plus(Modifiers::SHIFT),
        Action::PasteSettings,
    ),
];

pub struct Availability {
    pub browser: bool,
    pub import: bool,
    pub settings: bool,
    pub viewport_hovered: bool,
    pub framing_active: bool,
}
impl Availability {
    fn allows(&self, action: Action) -> bool {
        match action {
            Action::Browser(BrowserAction::TogglePick) => {
                self.browser && self.import && !self.viewport_hovered
            }
            Action::Browser(BrowserAction::Hide) => self.browser && self.import,
            Action::Browser(_) => self.browser,
            Action::FinishTool => self.settings && self.framing_active,
            Action::DirectColor
            | Action::Crop
            | Action::Rotate
            | Action::RotateLeft
            | Action::RotateRight
            | Action::CycleRotate
            | Action::Pointer
            | Action::Loupe
            | Action::ExitTool
            | Action::CopySettings
            | Action::PasteSettings
            | Action::BeforeCamera
            | Action::BeforeDefaults => self.settings,
        }
    }
}

/// Settings paste needs clipboard text, which arrives only as a paste event.
/// egui-winit turns Command+V into one, but sends Command+Shift+V as a key, so
/// a settings paste asks for the clipboard and takes the paste event that answers.
#[derive(Clone, Default)]
struct Requests {
    /// Actions chosen from menus since the last capture.
    chosen: Vec<Action>,
    /// Captures still to come that take a paste event as the clipboard's answer.
    clipboard_frames: u8,
}

/// eframe handles a frame's clipboard request after painting the next frame,
/// so its answer arrives in the second frame after the request.
pub(crate) const CLIPBOARD_ANSWER_FRAMES: u8 = 2;

fn requests_id() -> egui::Id {
    egui::Id::unique("workspace action requests")
}

/// Run an action chosen from a menu through the same path as its key.
pub fn request(ctx: &egui::Context, action: Action) {
    ctx.data_mut(|data| {
        data.get_temp_mut_or_default::<Requests>(requests_id())
            .chosen
            .push(action);
    });
    ctx.request_repaint();
}

/// Each binding's key and modifiers, with navigation keys unmodified.
pub(crate) fn chords() -> impl Iterator<Item = (Key, Modifiers)> {
    BINDINGS.iter().map(|binding| {
        let modifiers = match binding.modifiers {
            ModifierRule::Exact(modifiers) => modifiers,
            ModifierRule::Navigation => Modifiers::NONE,
        };
        (binding.key, modifiers)
    })
}

/// The action's key, as menus show it beside the item.
pub fn shortcut_text(ctx: &egui::Context, action: Action) -> String {
    let binding = BINDINGS
        .iter()
        .find(|binding| binding.action == action)
        .expect("menu actions have a binding");
    let ModifierRule::Exact(modifiers) = binding.modifiers else {
        panic!("menu actions have exact modifiers");
    };
    ctx.format_shortcut(&egui::KeyboardShortcut::new(modifiers, binding.key))
}

/// Capture only workspace commands. Widget-local editing keys stay with egui.
pub fn capture(
    ctx: &egui::Context,
    input: &mut egui::RawInput,
    available: Availability,
) -> Vec<Invocation> {
    // Requests lapse when they are not answered in time, so a later paste stays with widgets.
    let requests = ctx
        .data_mut(|data| data.remove_temp::<Requests>(requests_id()))
        .unwrap_or_default();
    let mut actions = Vec::new();
    if !input.focused {
        return actions;
    }
    let (focused, modal) =
        ctx.memory(|memory| (memory.focused(), memory.top_modal_layer().is_some()));
    // Load widget state after releasing egui's context lock. DragValue edits
    // use TextEdit with the same focused ID.
    let typing = focused.is_some_and(|id| egui::TextEdit::load_state(ctx, id).is_some());
    if typing || modal || egui::Popup::is_any_open(ctx) || crate::photo_tools::menu_open(ctx) {
        return actions;
    }
    let mut ask_clipboard = false;
    let mut awaiting_clipboard = requests.clipboard_frames > 0;
    for action in requests.chosen {
        if available.allows(action) {
            invoke(&mut actions, &mut ask_clipboard, action, Modifiers::NONE);
        }
    }
    input.events.retain(|event| match event {
        egui::Event::Key {
            key,
            pressed: true,
            modifiers,
            ..
        } => match BINDINGS
            .iter()
            .find(|b| b.matches(*key, *modifiers) && available.allows(b.action))
        {
            Some(binding)
                if crate::mixer::response(ctx).is_some_and(|r| r.has_focus())
                    && modifiers.is_none()
                    && matches!(binding.action, Action::Browser(BrowserAction::Arrow(_))) =>
            {
                true
            }
            Some(binding) => {
                invoke(&mut actions, &mut ask_clipboard, binding.action, *modifiers);
                false
            }
            None => true,
        },
        // A browser sends its own paste event right after the key.
        egui::Event::Paste(text) if ask_clipboard || awaiting_clipboard => {
            ask_clipboard = false;
            awaiting_clipboard = false;
            actions.push(Invocation {
                action: Action::PasteSettings,
                modifiers: Modifiers::NONE,
                text: Some(text.clone()),
            });
            false
        }
        _ => true,
    });
    let clipboard_frames = if ask_clipboard {
        ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaste);
        CLIPBOARD_ANSWER_FRAMES
    } else if awaiting_clipboard {
        requests.clipboard_frames - 1
    } else {
        0
    };
    if clipboard_frames > 0 {
        // Nothing else may wake the app before the answer arrives.
        ctx.request_repaint();
        ctx.data_mut(|data| {
            data.insert_temp(
                requests_id(),
                Requests {
                    chosen: Vec::new(),
                    clipboard_frames,
                },
            )
        });
    }
    actions
}

fn invoke(
    actions: &mut Vec<Invocation>,
    ask_clipboard: &mut bool,
    action: Action,
    modifiers: Modifiers,
) {
    if action == Action::PasteSettings {
        *ask_clipboard = true;
    } else {
        actions.push(Invocation {
            action,
            modifiers,
            text: None,
        });
    }
}

#[cfg(test)]
#[path = "shortcuts_test.rs"]
mod tests;
