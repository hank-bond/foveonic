//! Applies workspace commands through browser selection and the existing per-photo editing session.

use crate::{
    inspect,
    shortcuts::{self, Action},
    App,
};
use eframe::egui;
use foveonic::{
    render::{controls::Entries, Recipe},
    source::ProcessingFamily,
};

pub enum Edit {
    CopySettings,
    Rotate,
    CycleRotate,
    QuarterTurn(bool),
    PasteSettings(String),
    Before(crate::editor::Rendition),
}

impl App {
    pub fn capture_actions(&mut self, ctx: &egui::Context, input: &mut egui::RawInput) {
        self.actions.clear();
        let mut browser = Vec::new();
        let viewport_hovered = input
            .events
            .iter()
            .rev()
            .find_map(|event| match event {
                egui::Event::PointerMoved(pos) => Some(*pos),
                _ => None,
            })
            .or_else(|| ctx.pointer_hover_pos())
            .is_some_and(|pos| crate::photo_tools::viewport_contains(ctx, pos));
        for invocation in shortcuts::capture(
            ctx,
            input,
            shortcuts::Availability {
                browser: !self.browser.files.is_empty(),
                import: self.browser.import_mode,
                settings: self.selection_loaded(),
                viewport_hovered,
                framing_active: crate::crop_tool::active(ctx) || crate::rotate_tool::active(ctx),
            },
        ) {
            match invocation.action {
                Action::Browser(action) => browser.push((action, invocation.modifiers)),
                Action::DirectColor => {
                    use crate::editor::{advanced_color, direct_color};
                    let advanced = advanced_color::state(ctx).advanced;
                    if direct_color::active(ctx) {
                        direct_color::exit(ctx);
                    } else if direct_color::can_pick(
                        advanced,
                        self.multi_edit.editable_ready(),
                        self.edit_selection
                            .paths()
                            .iter()
                            .map(|path| self.multi_edit.settings(path)),
                    ) {
                        self.exit_before();
                        if advanced {
                            direct_color::toggle_advanced(ctx);
                        } else {
                            direct_color::toggle(ctx);
                        }
                    }
                }
                Action::ExitTool => {
                    crate::photo_tools::escape(ctx);
                }
                Action::Rotate => self.actions.push(Edit::Rotate),
                Action::CycleRotate => self.actions.push(Edit::CycleRotate),
                Action::RotateLeft => self.actions.push(Edit::QuarterTurn(false)),
                Action::RotateRight => self.actions.push(Edit::QuarterTurn(true)),
                Action::Crop => {
                    self.exit_before();
                    self.output = "final".into();
                    self.channel = -1;
                    self.comparison = Default::default();
                    crate::crop_tool::toggle(ctx);
                }
                Action::Loupe => crate::loupe_tool::activate(ctx),
                Action::Pointer | Action::FinishTool => crate::photo_tools::pointer(ctx),
                Action::CopySettings => self.actions.push(Edit::CopySettings),
                Action::PasteSettings => {
                    if let Some(text) = invocation.text {
                        self.actions.push(Edit::PasteSettings(text));
                    }
                }
                Action::BeforeCamera => self
                    .actions
                    .push(Edit::Before(crate::editor::Rendition::Camera)),
                Action::BeforeDefaults => self
                    .actions
                    .push(Edit::Before(crate::editor::Rendition::Defaults)),
            }
        }
        self.browser.set_actions(browser);
    }

    /// Browser actions run first, so Select All and Paste in one input frame
    /// target the new highlights. Recipe edits then join the normal edit/render path.
    pub fn dispatch_actions(&mut self, ctx: &egui::Context) -> bool {
        if self.actions.is_empty() {
            return false;
        }
        // A folder picker can change readiness after capture.
        if !self.selection_loaded() {
            self.actions.clear();
            return false;
        }
        let before_output = self.output.clone();
        let mut changed = false;
        for edit in std::mem::take(&mut self.actions) {
            match edit {
                edit @ (Edit::Rotate | Edit::CycleRotate) => {
                    self.exit_before();
                    self.output = "final".into();
                    self.channel = -1;
                    self.comparison = Default::default();
                    if matches!(edit, Edit::CycleRotate) {
                        crate::rotate_tool::cycle(ctx);
                    } else {
                        crate::rotate_tool::invoke(ctx);
                    }
                }
                Edit::QuarterTurn(clockwise) => {
                    if self.edit_editing(&crate::multi_edit_runtime::Change::Turn { clockwise }) {
                        self.exit_before();
                        for path in self.edit_selection.paths() {
                            self.browser.rotate_cached(path, clockwise);
                        }
                        changed = true;
                    }
                }
                Edit::Before(target) => self.toggle_before(target),
                // Several edited photos have no one recipe to copy.
                Edit::CopySettings if self.multi_edit.multiple() => {
                    self.activity
                        .operation("Copy settings is available when editing one photo");
                }
                Edit::CopySettings => {
                    let settings = self
                        .selected_settings()
                        .expect("actions wait for loaded settings");
                    // A photo whose summary is not read has no family to copy for.
                    match self.selected_family() {
                        Some(family) => {
                            ctx.copy_text(clipboard_text(settings, family));
                            self.activity.operation("Copied image settings");
                        }
                        None => {
                            self.fail("Cannot copy settings before the photo is read".to_owned())
                        }
                    }
                }
                Edit::PasteSettings(text) => match clipboard_entries(&text) {
                    Ok(copied) => {
                        let paths = self.browser.processing_selection(self.selected.as_deref());
                        let edited = self.paste_entries(&paths, &copied);
                        changed |= edited.render_changed();
                        if self.sidecars.applying() {
                            for path in &edited.changed_previews {
                                self.previews.invalidate_path(path);
                            }
                        }
                        if let Some(settings) = self.selected_settings().cloned() {
                            let family = self.selected_family();
                            let metadata = self.selected_metadata();
                            inspect::normalize(
                                &settings,
                                &mut self.output,
                                &mut self.channel,
                                metadata.as_deref(),
                                family,
                            );
                        }
                        self.report_paste();
                    }
                    Err(error) => {
                        self.fail(format!("Cannot paste settings: {error}"));
                    }
                },
            }
        }
        changed || self.output != before_output
    }
}

/// Copied settings on the clipboard: the copied photo's control entries for
/// its family, under a marker that ordinary text does not have.
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Clipboard {
    foveonic_settings: u32,
    entries: Entries,
}

/// The clipboard form's version. Another version is refused.
const CLIPBOARD_VERSION: u32 = 3;

fn clipboard_text(settings: &Recipe, family: ProcessingFamily) -> String {
    let clipboard = Clipboard {
        foveonic_settings: CLIPBOARD_VERSION,
        entries: foveonic::render::controls::entries(settings, family),
    };
    serde_json::to_string_pretty(&clipboard).expect("entries serialize")
}

pub(crate) fn clipboard_entries(text: &str) -> foveonic::source::Result<Entries> {
    let clipboard: Clipboard = serde_json::from_str(text)?;
    if clipboard.foveonic_settings != CLIPBOARD_VERSION {
        return Err("settings copied by another version".into());
    }
    Ok(clipboard.entries)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copied_settings_are_the_familys_entries_without_render_parameters() {
        let mut source = Recipe::new("Shade", "Vivid");
        source.exposure = 0.7;
        source.tone_enabled = false;
        source.noise.method = foveonic::render::MerrillNoiseMethod::MultiscaleRows;

        let text = clipboard_text(&source, ProcessingFamily::Quattro);
        let copied = clipboard_entries(&text).unwrap();
        assert_eq!(copied["/exposure"], 0.7);
        assert_eq!(copied["/tone_enabled"], false);
        assert!(!copied.contains_key("/noise/method"), "not Quattro's");
        assert!(!text.contains("working_scale"));
        assert!(clipboard_entries("ordinary clipboard text").is_err());
        assert!(clipboard_entries("{\"exposure\": 1}").is_err());
        let previous =
            r#"{"foveonic_settings":2,"entries":{"/exposure":0.7,"/highlight_amount":0.4}}"#;
        assert!(clipboard_entries(previous).is_err());
        for version in [1, 999] {
            let mut incompatible: serde_json::Value = serde_json::from_str(&text).unwrap();
            incompatible["foveonic_settings"] = version.into();
            assert!(clipboard_entries(&incompatible.to_string()).is_err());
        }
    }
}
