//! Defines workspace actions and routes their keys before widgets, preserving text and modal input.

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

/// Capture only workspace commands. Widget-local editing keys stay with egui.
pub fn capture(
    ctx: &egui::Context,
    input: &mut egui::RawInput,
    available: Availability,
) -> Vec<Invocation> {
    let mut actions = Vec::new();
    if !input.focused {
        return actions;
    }
    let (focused, modal) =
        ctx.memory(|memory| (memory.focused(), memory.top_modal_layer().is_some()));
    // Load widget state after releasing egui's context lock. DragValue edits
    // use TextEdit with the same focused ID.
    let typing = focused.is_some_and(|id| egui::TextEdit::load_state(ctx, id).is_some());
    if typing || modal || egui::Popup::is_any_open(ctx) {
        return actions;
    }
    // Clipboard events carry no modifiers; egui tracks them through change events.
    let mut held = ctx.input(|input| input.modifiers);
    input.events.retain(|event| {
        // egui-winit emits clipboard events instead of C/V key presses, even
        // with Shift held. Retain their payload and leave plain text copy/paste alone.
        let (key, modifiers, text, clipboard) = match event {
            egui::Event::Key {
                key,
                pressed: true,
                modifiers,
                ..
            } => (*key, *modifiers, None, false),
            egui::Event::Copy => (Key::C, held, None, true),
            egui::Event::Paste(text) => (Key::V, held, Some(text), true),
            egui::Event::ModifiersChanged(modifiers) => {
                held = *modifiers;
                return true;
            }
            _ => return true,
        };
        if let Some(binding) = BINDINGS.iter().find(|b| {
            (!clipboard || matches!(b.action, Action::CopySettings | Action::PasteSettings))
                && b.matches(key, modifiers)
                && available.allows(b.action)
        }) {
            actions.push(Invocation {
                action: binding.action,
                modifiers,
                text: text.cloned(),
            });
            false
        } else {
            true
        }
    });
    actions
}

#[cfg(test)]
#[path = "shortcuts_test.rs"]
mod tests;
