//! Checks binding conflicts, availability and focus rules, the settings clipboard round trip and menu requests; the key drive covers each binding end to end.

use super::*;
use crate::DiscardTextures as _;

fn available() -> Availability {
    Availability {
        browser: true,
        import: true,
        settings: true,
        viewport_hovered: false,
        framing_active: false,
    }
}
#[test]
fn pointer_and_loupe_shortcuts_leave_h_and_plain_clipboard_with_widgets() {
    let ctx = egui::Context::default();
    let mut input = egui::RawInput {
        events: vec![
            key(Key::V, Modifiers::NONE),
            key(Key::P, Modifiers::NONE),
            key(Key::H, Modifiers::NONE),
            egui::Event::Paste("text".into()),
            egui::Event::Copy,
        ],
        ..Default::default()
    };
    let actions = capture(&ctx, &mut input, available());
    assert_eq!(
        actions
            .iter()
            .map(|invocation| invocation.action)
            .collect::<Vec<_>>(),
        [Action::Pointer, Action::Loupe]
    );
    assert_eq!(input.events.len(), 3);
    assert!(matches!(
        input.events[0],
        egui::Event::Key { key: Key::H, .. }
    ));
}
fn key(key: Key, modifiers: Modifiers) -> egui::Event {
    egui::Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers,
    }
}

#[test]
fn enter_finishes_only_while_a_framing_tool_is_active() {
    let ctx = egui::Context::default();
    for framing_active in [false, true] {
        let mut input = egui::RawInput {
            events: vec![key(Key::Enter, Modifiers::NONE)],
            ..Default::default()
        };
        let mut availability = available();
        availability.framing_active = framing_active;
        let actions = capture(&ctx, &mut input, availability);
        assert_eq!(actions.len(), usize::from(framing_active));
        assert_eq!(input.events.is_empty(), framing_active);
        if framing_active {
            assert_eq!(actions[0].action, Action::FinishTool);
        }
    }
}

#[test]
fn bindings_have_no_conflicts_and_keep_navigation_modifiers_separate() {
    for (index, binding) in BINDINGS.iter().enumerate() {
        for modifiers in [
            Modifiers::NONE,
            Modifiers::SHIFT,
            Modifiers::ALT,
            Modifiers::COMMAND,
            Modifiers::COMMAND.plus(Modifiers::SHIFT),
        ] {
            if binding.matches(binding.key, modifiers) {
                assert!(!BINDINGS[index + 1..]
                    .iter()
                    .any(|other| other.matches(binding.key, modifiers)));
            }
        }
    }
    let ctx = egui::Context::default();
    let mut input = egui::RawInput {
        events: vec![
            key(Key::ArrowRight, Modifiers::SHIFT),
            key(Key::ArrowLeft, Modifiers::ALT),
            key(Key::ArrowDown, Modifiers::ALT.plus(Modifiers::SHIFT)),
        ],
        ..Default::default()
    };
    let actions = capture(&ctx, &mut input, available());
    assert_eq!(actions.len(), 2);
    assert_eq!(actions[0].modifiers, Modifiers::SHIFT);
    assert_eq!(actions[1].modifiers, Modifiers::ALT);
    assert_eq!(input.events.len(), 1);
}

/// The modifiers egui-winit reports for Command+Shift on macOS and Ctrl+Shift elsewhere.
const COMMAND_SHIFT: [Modifiers; 2] = [
    Modifiers::MAC_CMD
        .plus(Modifiers::COMMAND)
        .plus(Modifiers::SHIFT),
    Modifiers::CTRL
        .plus(Modifiers::COMMAND)
        .plus(Modifiers::SHIFT),
];

fn requests_paste(ctx: &egui::Context) -> bool {
    let output = ctx.run_ui(Default::default(), |_| {}).discard_textures();
    let root = &output.viewport_output[&egui::ViewportId::ROOT];
    root.commands.contains(&egui::ViewportCommand::RequestPaste) && root.repaint_delay.is_zero()
}

// eframe answers a clipboard request two frames later.
#[test]
fn a_clipboard_request_takes_the_answer_two_frames_later_and_then_lapses() {
    let ctx = egui::Context::default();
    let press = || egui::RawInput {
        events: vec![key(Key::V, COMMAND_SHIFT[0])],
        ..Default::default()
    };
    let paste = || egui::RawInput {
        events: vec![egui::Event::Paste("recipe".into())],
        ..Default::default()
    };
    assert!(capture(&ctx, &mut press(), available()).is_empty());
    assert!(capture(&ctx, &mut egui::RawInput::default(), available()).is_empty());
    let actions = capture(&ctx, &mut paste(), available());
    assert_eq!(actions[0].text.as_deref(), Some("recipe"));

    assert!(capture(&ctx, &mut press(), available()).is_empty());
    for _ in 0..2 {
        assert!(capture(&ctx, &mut egui::RawInput::default(), available()).is_empty());
    }
    let mut late = paste();
    assert!(capture(&ctx, &mut late, available()).is_empty());
    assert_eq!(late.events.len(), 1);
}

// Browsers send the key and then their own paste event in the same frame.
#[test]
fn a_paste_event_after_the_key_in_one_frame_needs_no_request() {
    let ctx = egui::Context::default();
    let mut input = egui::RawInput {
        events: vec![
            key(Key::V, COMMAND_SHIFT[1]),
            egui::Event::Paste("recipe".into()),
        ],
        ..Default::default()
    };
    let actions = capture(&ctx, &mut input, available());
    assert_eq!(actions.len(), 1);
    assert_eq!(actions[0].text.as_deref(), Some("recipe"));
    assert!(input.events.is_empty());
    assert!(!requests_paste(&ctx));
}

#[test]
fn menu_requests_run_through_the_shortcut_path_on_the_next_frame() {
    let ctx = egui::Context::default();
    request(&ctx, Action::CopySettings);
    request(&ctx, Action::PasteSettings);
    let mut input = egui::RawInput::default();
    let actions = capture(&ctx, &mut input, available());
    assert_eq!(
        actions.iter().map(|a| a.action).collect::<Vec<_>>(),
        [Action::CopySettings]
    );
    assert!(requests_paste(&ctx));
    input.events = vec![egui::Event::Paste("recipe".into())];
    let actions = capture(&ctx, &mut input, available());
    assert_eq!(actions[0].action, Action::PasteSettings);
    assert_eq!(actions[0].text.as_deref(), Some("recipe"));
    // An answered request leaves later pastes to widgets.
    input.events = vec![egui::Event::Paste("text".into())];
    assert!(capture(&ctx, &mut input, available()).is_empty());
    assert_eq!(input.events.len(), 1);

    let mut unavailable = available();
    unavailable.settings = false;
    request(&ctx, Action::PasteSettings);
    assert!(capture(&ctx, &mut input, unavailable).is_empty());
    assert!(!requests_paste(&ctx));
}

#[test]
fn menus_show_the_platform_shortcut_of_the_binding() {
    let ctx = egui::Context::default();
    // Formatting checks whether the fonts can show modifier symbols; egui's
    // default fonts cannot, so macOS shows names here.
    let _ = ctx.run_ui(Default::default(), |_| {}).discard_textures();
    ctx.set_os(egui::os::OperatingSystem::Windows);
    assert_eq!(shortcut_text(&ctx, Action::PasteSettings), "Ctrl+Shift+V");
    ctx.set_os(egui::os::OperatingSystem::Mac);
    assert_eq!(shortcut_text(&ctx, Action::CopySettings), "Shift+Cmd+C");
}

#[test]
fn unavailable_actions_and_unfocused_windows_keep_their_events() {
    let ctx = egui::Context::default();
    let mut input = egui::RawInput {
        events: vec![
            key(Key::C, COMMAND_SHIFT[1]),
            key(Key::Space, Modifiers::NONE),
            key(Key::ArrowRight, Modifiers::NONE),
        ],
        ..Default::default()
    };
    let mut availability = available();
    availability.settings = false;
    availability.import = false;
    let actions = capture(&ctx, &mut input, availability);
    assert_eq!(actions.len(), 1);
    assert_eq!(input.events.len(), 2);
    input.focused = false;
    assert!(capture(&ctx, &mut input, available()).is_empty());
    assert_eq!(input.events.len(), 2);
}

#[test]
fn text_editors_menus_and_modals_keep_clipboard_commands() {
    let ctx = egui::Context::default();
    let mut value = "text".to_owned();
    let _ = ctx
        .run_ui(Default::default(), |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                ui.text_edit_singleline(&mut value).request_focus();
            });
        })
        .discard_textures();
    let mut input = egui::RawInput {
        events: vec![
            key(Key::C, COMMAND_SHIFT[0]),
            key(Key::V, COMMAND_SHIFT[0]),
            egui::Event::Copy,
            egui::Event::Paste("text".into()),
        ],
        ..Default::default()
    };
    assert!(capture(&ctx, &mut input, available()).is_empty());
    assert_eq!(input.events.len(), 4);
    ctx.memory_mut(|memory| {
        if let Some(id) = memory.focused() {
            memory.surrender_focus(id);
        }
    });
    egui::Popup::open_id(&ctx, egui::Id::unique("menu"));
    assert!(capture(&ctx, &mut input, available()).is_empty());
    egui::Popup::close_all(&ctx);
    let _ = ctx
        .run_pass(Default::default(), |ctx| {
            egui::Modal::new(egui::Id::unique("modal")).show(ctx, |ui| {
                ui.label("Modal");
            });
        })
        .discard_textures();
    assert!(capture(&ctx, &mut input, available()).is_empty());
    assert_eq!(input.events.len(), 4);
    assert!(!requests_paste(&ctx));
}

#[test]
fn viewport_hover_leaves_space_for_panning_in_import_without_disabling_hide() {
    let ctx = egui::Context::default();
    let mut availability = available();
    availability.viewport_hovered = true;
    let mut input = egui::RawInput {
        events: vec![
            key(Key::Space, Modifiers::NONE),
            key(Key::Delete, Modifiers::NONE),
        ],
        ..Default::default()
    };
    let actions = capture(&ctx, &mut input, availability);
    assert_eq!(actions.len(), 1);
    assert_eq!(actions[0].action, Action::Browser(BrowserAction::Hide));
    assert_eq!(input.events.len(), 1);
    assert!(matches!(
        input.events[0],
        egui::Event::Key {
            key: Key::Space,
            ..
        }
    ));
}

#[test]
fn browser_space_picks_independently_of_the_viewport_tool() {
    let ctx = egui::Context::default();
    for tool in [
        crate::photo_tools::Tool::Pointer,
        crate::photo_tools::Tool::Crop,
        crate::photo_tools::Tool::Rotate,
        crate::photo_tools::Tool::ColorRange,
    ] {
        crate::photo_tools::select(&ctx, tool);
        let mut input = egui::RawInput {
            events: vec![key(Key::Space, Modifiers::NONE)],
            ..Default::default()
        };
        let actions = capture(&ctx, &mut input, available());
        assert_eq!(actions.len(), 1);
        assert_eq!(
            actions[0].action,
            Action::Browser(BrowserAction::TogglePick)
        );
        assert_eq!(crate::photo_tools::selected(&ctx), tool);
    }
}
