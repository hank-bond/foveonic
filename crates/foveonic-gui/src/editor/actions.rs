//! Applies queued editor actions, presets, resets and defaults through the existing editing session.

use super::Scope;
use crate::{
    multi_edit_runtime::{Change, Interaction, Runtime},
    App,
};
use foveonic::render::{
    camera_settings_with,
    controls::{Entries, Skipped},
    Recipe,
};
use std::path::PathBuf;

/// A panel gesture. Field edits carry the subset that participated in the gesture.
#[derive(Clone)]
pub enum Action {
    Fields {
        interaction: Interaction,
        paths: Vec<PathBuf>,
        edits: Vec<crate::multi_edit_controls::Edit>,
    },
    Reset {
        scope: Scope,
        camera: bool,
        paths: Vec<PathBuf>,
    },
    Apply {
        scope: Scope,
        entries: Entries,
        paths: Vec<PathBuf>,
    },
    Save(Scope),
    Default(Scope),
    ClearDefaults(foveonic::source::ProcessingFamily),
    Delete(usize),
    NoiseCalibration,
}

impl App {
    pub(crate) fn apply_editor_action(
        &mut self,
        ctx: &eframe::egui::Context,
        action: Action,
    ) -> bool {
        match action {
            Action::Fields {
                interaction,
                paths,
                edits,
            } => {
                ctx.request_repaint();
                return self.change_paths(interaction, &paths, &Change::Fields(edits));
            }
            Action::Reset {
                scope,
                camera,
                paths,
            } => {
                if matches!(scope, Scope::All | Scope::Tool(super::Section::Dehaze)) {
                    super::dehaze::exit(ctx);
                }
                let defaults = (!camera).then_some(&self.preferences.value.shared.editor.defaults);
                return match self.multi_edit.reset(
                    &paths,
                    scope,
                    defaults,
                    &|p| self.browser.record(p),
                    &mut self.sidecars,
                ) {
                    Ok(edited) => self.finish_edit(edited),
                    Err(error) => {
                        self.fail(error.to_string());
                        false
                    }
                };
            }
            Action::Apply {
                scope,
                entries,
                paths,
            } => {
                return self.edit_paths(
                    &paths,
                    &Change::Apply {
                        entries,
                        within: Some(scope),
                    },
                );
            }
            Action::Save(scope) | Action::Default(scope) => {
                let [path] = self.edit_selection.paths() else {
                    return false;
                };
                let (Some(settings), Some(record)) = (
                    self.multi_edit.settings(path),
                    self.multi_edit.record(path, self.browser.record(path)),
                ) else {
                    return false;
                };
                let family = record.family;
                if matches!(action, Action::Save(_)) {
                    self.editor_ui.start_save(family, scope, settings);
                } else {
                    let defaults = &mut self.preferences.value.shared.editor.defaults;
                    set_default(
                        defaults.0.entry(family).or_default(),
                        scope,
                        settings,
                        family,
                    );
                }
            }
            Action::ClearDefaults(family) => {
                self.preferences
                    .value
                    .shared
                    .editor
                    .defaults
                    .0
                    .remove(&family);
            }
            Action::Delete(index) => {
                self.preferences.value.shared.editor.presets.remove(index);
            }
            Action::NoiseCalibration => self.noise_calibration.open = true,
        }
        false
    }
}

/// Make `scope`'s controls in `settings` a family's defaults. The whole
/// editor replaces them, and a section replaces only its own.
pub(crate) fn set_default(
    defaults: &mut Entries,
    scope: Scope,
    settings: &Recipe,
    family: foveonic::source::ProcessingFamily,
) {
    defaults.retain(|id, _| !scope.holds(id, family));
    defaults.extend(scope.entries(settings, family));
}

/// Individual adjustments and sections keep the active rendering. Only
/// resetting the entire editor may switch between color and monochrome.
pub(crate) fn reset_recipe(
    record: &foveonic::source::MetadataSummary,
    current: &Recipe,
    whole: bool,
    defaults: Option<&foveonic::render::RecipeDefaults>,
) -> foveonic::source::Result<(Recipe, Vec<Skipped>)> {
    let mut entries = defaults.map_or_else(Entries::new, |defaults| {
        defaults.entries(record.family).clone()
    });
    if !whole {
        entries.insert("/rendering".into(), serde_json::json!(current.rendering));
    }
    camera_settings_with(&entries, record)
}

/// Each photo's reset baseline as entries: its own camera values, under the
/// editor `defaults` when given. A section reset keeps the photo's rendering
/// choice. Resolve the full group before applying any changes.
pub(crate) fn reset_baselines(
    photos: &Runtime,
    summary: crate::multi_edit_runtime::SummaryOf,
    defaults: Option<&foveonic::render::RecipeDefaults>,
    paths: &[PathBuf],
    scope: Scope,
) -> foveonic::source::Result<Vec<Entries>> {
    let mut baselines = Vec::with_capacity(paths.len());
    for path in paths {
        let (Some(record), Some(settings)) =
            (photos.record(path, summary(path)), photos.settings(path))
        else {
            return Ok(Vec::new());
        };
        if !scope.applies_to(settings) {
            baselines.push(Entries::new());
            continue;
        }
        let (baseline, skipped) = reset_recipe(record, settings, scope == Scope::All, defaults)?;
        let mut entries = scope.entries(&baseline, record.family);
        // Submit the requested choice to the live photo so it keeps its own
        // value and reports the refusal instead of adopting the camera default.
        for skip in skipped {
            if scope.holds(&skip.id, record.family) {
                entries.insert(skip.id, skip.value);
            }
        }
        baselines.push(entries);
    }
    Ok(baselines)
}

#[cfg(test)]
#[path = "actions_test.rs"]
mod tests;
