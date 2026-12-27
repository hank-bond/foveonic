//! Drives a foreground exposure edit after a real import batch starts.

use std::path::{Path, PathBuf};

use eframe::egui;
use serde_json::{json, Value};

use super::{journey::ExposureJourney, App};

#[derive(Clone, Copy)]
enum Phase {
    Prepare,
    Scan,
    Batch,
    Done,
}

pub(super) struct BackgroundEdit {
    pub(super) model: ExposureJourney,
    phase: Phase,
    initial_exposures: Vec<f32>,
    at_edit: Option<Value>,
    /// Each edited photo's shown request when the edit was applied. Its
    /// delivery is the first frame showing newer requests at the edited
    /// exposures for every photo.
    shown_at_edit: Option<Vec<Option<u64>>>,
    delivery: Option<Value>,
    /// Completed batch photos seen after the edit was delivered.
    completed_after_delivery: Option<usize>,
}

/// The request shown for a photo and its exposure.
fn shown(app: &App, path: &Path) -> Option<(u64, f32)> {
    app.active_image()
        .filter(|frame| frame.request.path == path)
        .or_else(|| app.photo_layers(path)[0])
        .map(|frame| (frame.request.id.0, frame.artifact.settings.recipe.exposure))
}

impl BackgroundEdit {
    pub(super) fn new(exposures: Vec<f32>) -> Self {
        Self {
            model: ExposureJourney::new(exposures.clone()),
            phase: Phase::Prepare,
            initial_exposures: exposures,
            at_edit: None,
            shown_at_edit: None,
            delivery: None,
            completed_after_delivery: None,
        }
    }

    pub(super) fn advance(
        &mut self,
        app: &mut App,
        ctx: &egui::Context,
        paths: &[PathBuf],
        destination: &Path,
    ) -> Result<bool, String> {
        match self.phase {
            Phase::Prepare => {
                if paths.is_empty() || paths.len() != self.initial_exposures.len() {
                    return Err(
                        "background edit requires one starting exposure per selected photo".into(),
                    );
                }
                if app.edit_selection.paths() != paths {
                    return Err(
                        "background edit requires all declared photos selected for editing".into(),
                    );
                }
                let mut observed = Vec::with_capacity(paths.len());
                for path in paths {
                    let settings = app.multi_edit.settings(path).ok_or_else(|| {
                        format!("missing starting settings for {}", path.display())
                    })?;
                    if settings.exposure_auto {
                        return Err(format!("manual exposure required for {}", path.display()));
                    }
                    observed.push(settings.exposure);
                }
                self.model.check_exposures(&observed)?;
                if observed
                    .iter()
                    .any(|value| !value.is_finite() || *value < -4.0 || *value + 0.25 > 4.0)
                {
                    return Err("starting exposure cannot accept the +0.25 edit".into());
                }
                if !app.browser.import_mode {
                    return Err("background edit requires import mode".into());
                }
                crate::automation::reveal(Some("/exposure"));
                app.browser.hide_reviewed = false;
                app.browser
                    .marks
                    .insert(paths[0].clone(), crate::browser::Mark::Pick);
                app.browser.refresh_filter();
                app.preferences.value.processing_destination = Some(destination.to_owned());
                app.preferences.value.import_processing.copy_only = false;
                app.preferences.value.import_processing.format = foveonic::output::Format::Tiff;
                app.import.rescan(&mut app.browser, Some(destination));
                self.phase = Phase::Scan;
            }
            Phase::Scan => {
                if app.import.ready(&app.browser, &app.sidecars) {
                    let Some(exposure) = crate::automation::snapshot().and_then(|snapshot| {
                        snapshot
                            .controls
                            .into_iter()
                            .find(|control| control.pointer.as_deref() == Some("/exposure"))
                    }) else {
                        return Ok(false);
                    };
                    if !exposure.visible {
                        return Ok(false);
                    }
                    if !exposure.enabled {
                        return Err(
                            "Exposure control is disabled before background processing".into()
                        );
                    }
                    app.process();
                    let progress = app.import.smoke_batch_progress();
                    if !progress.running || progress.total != 1 || !progress.errors.is_empty() {
                        return Err("could not submit the single-photo background import".into());
                    }
                    self.phase = Phase::Batch;
                }
            }
            Phase::Batch => {
                let progress = app.import.smoke_batch_progress();
                if !progress.running || !progress.errors.is_empty() {
                    return Err(format!(
                        "background import finished or failed before the edit: {:?}",
                        progress.errors
                    ));
                }
                // The batch opens its photo once it has planned the batch,
                // so the edit waits for the copied original that opening
                // starts with: the photo's export is then under way.
                let copied = destination.join("x3f").join(paths[0].file_name().unwrap());
                if progress.decisions_saved && copied.exists() {
                    let observation = crate::automation::snapshot()
                        .ok_or("background edit control observation is missing")?;
                    let exposure = observation
                        .controls
                        .iter()
                        .find(|control| control.pointer.as_deref() == Some("/exposure"))
                        .ok_or("Exposure control is missing during background processing")?;
                    if !exposure.enabled || !exposure.visible {
                        return Err(
                            "Exposure control is unavailable during background processing".into(),
                        );
                    }
                    self.at_edit = Some(json!({
                        "running": progress.running,
                        "decisions_saved": progress.decisions_saved,
                        "total": progress.total,
                        "completed": progress.completed,
                        "errors": progress.errors,
                        "destination": progress.destination,
                        "processing":app.preferences.value.import_processing,
                        "exposure_control":exposure,
                        "expected_export_extent":app.photo_layers(&paths[0])[0]
                            .or_else(||app.active_image().filter(|frame|frame.request.path == paths[0]))
                            .map(|frame|frame.display_extent(false)),
                    }));
                    self.model.adjust_exposure(0.25);
                    foveonic::diagnostics::event(
                        foveonic::diagnostics::Category::Scenario,
                        "scenario.background_edit",
                        |fields| {
                            fields.bool("batch_started", true);
                        },
                    );
                    self.shown_at_edit = Some(
                        paths
                            .iter()
                            .map(|path| shown(app, path).map(|(request, _)| request))
                            .collect(),
                    );
                    super::scenarios::apply_exposure(app, 0.25);
                    crate::automation::reveal(None);
                    self.phase = Phase::Done;
                    return Ok(true);
                }
            }
            Phase::Done => return Ok(true),
        }
        ctx.request_repaint_after(std::time::Duration::from_millis(20));
        Ok(false)
    }

    /// Called every frame after the edit: records the frame that delivers
    /// the edit with the batch's progress then, and the batch's progress
    /// afterwards, which shows whether the two overlapped.
    pub(super) fn observe_delivery(&mut self, app: &App, paths: &[PathBuf]) {
        let Some(before) = &self.shown_at_edit else {
            return;
        };
        let progress = app.import.smoke_batch_progress();
        if self.delivery.is_some() {
            self.completed_after_delivery = Some(progress.completed);
            return;
        }
        let shown: Vec<_> = paths.iter().map(|path| shown(app, path)).collect();
        let delivered = shown.iter().zip(before).zip(self.model.exposures()).all(
            |((shown, before), expected)| {
                shown.is_some_and(|(request, exposure)| {
                    Some(request) != *before && (exposure - *expected).abs() < 1e-6
                })
            },
        );
        if delivered {
            self.delivery = Some(json!({
                "requests_at_edit": before,
                "requests": shown.iter().map(|s| s.map(|(request, _)| request)).collect::<Vec<_>>(),
                "exposures": shown.iter().map(|s| s.map(|(_, exposure)| exposure)).collect::<Vec<_>>(),
                "expected_exposures": self.model.exposures(),
                "batch_running": progress.running,
                "batch_completed": progress.completed,
            }));
            self.completed_after_delivery = Some(progress.completed);
        }
    }

    pub(super) fn evidence(&self) -> Value {
        json!({"initial_exposures": self.initial_exposures,"expected":self.model,
               "command": {"exposure_delta": 0.25},
               "background_at_edit": self.at_edit,
               "edit_delivery": self.delivery,
               "batch_completed_after_delivery": self.completed_after_delivery})
    }
}
