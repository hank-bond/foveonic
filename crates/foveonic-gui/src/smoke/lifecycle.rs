//! Exercises recipe persistence and import review in the running application.

use super::scenarios::number_edit;
use super::{App, Smoke};
use crate::multi_edit_controls::NumberChange;
use eframe::egui::{self, Modifiers};
use foveonic::platform::sync::mpsc;
use foveonic::render::Recipe;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::time::Duration;
use web_time::Instant;

const SATURATION_PRESET: &str = "Half saturation";

enum Phase {
    OpenBrowse,
    Browse,
    Edit,
    SwitchAway,
    SwitchBack,
    Saved,
    ReopenImport,
    Import,
    ImportAway,
    ImportBack,
    NoDestination,
    CopyAndDefault,
    SaveDefault,
    ResetToCamera,
    CheckCameraReset,
    CheckDefaultReset,
    Paste,
    PasteHighlighted,
    PastedHighlighted,
    ResetHighlighted,
    CheckResetHighlighted(Vec<(f32, bool, f32)>),
    ClickClipping { multiple: bool },
    TurnHighlighted,
    OpenSaturationMenu,
    ApplyPreset,
    MenuActions,
    MenuApplied,
    InvalidPaste,
    AcknowledgePaste,
    ImportDisk,
    PrepareOutput,
    OutputScan,
    Unpicked,
    Repicked,
    ProcessClicked,
    OutputWait,
    OutputVerify,
    Damaged,
    MissingOpen,
    AcknowledgeOpen,
    ReopenBrowse,
    Restored,
    SelectAll,
    Done,
}

pub(super) struct LifecycleJourney {
    phase: Phase,
    initial_exposure: f32,
    saved: Option<Recipe>,
    review: Option<Recipe>,
    clipboard: Option<String>,
    /// The photo's settings before the menu actions.
    expected_menu: Option<Recipe>,
    read: Option<mpsc::Receiver<Result<Option<Recipe>, String>>>,
    io: Option<mpsc::Receiver<Result<Value, String>>>,
    last_read: Option<Instant>,
    checks: Vec<Value>,
    damaged: super::damaged::DamagedRecovery,
}
impl LifecycleJourney {
    pub(super) fn expects_failure(&self, path: &std::path::Path) -> bool {
        matches!(self.phase, Phase::Damaged) && self.damaged.expects_failure(path)
    }
    pub(super) fn new(initial_exposure: f32) -> Self {
        Self {
            phase: Phase::OpenBrowse,
            initial_exposure,
            saved: None,
            review: None,
            clipboard: None,
            expected_menu: None,
            read: None,
            io: None,
            last_read: None,
            checks: Vec::new(),
            damaged: super::damaged::DamagedRecovery::new(),
        }
    }
    fn check(&mut self, name: &str, passed: bool, detail: Value) -> Result<(), String> {
        self.checks
            .push(json!({"check":name,"passed":passed,"detail":detail}));
        if passed {
            Ok(())
        } else {
            Err(format!("lifecycle check failed: {name}"))
        }
    }
    fn ready(app: &App, path: &PathBuf) -> bool {
        !app.folder_loader.loading()
            && app.selection_loaded()
            && !app.view_busy()
            && app.selected.as_ref() == Some(path)
    }
    fn matches(a: &Recipe, b: &Recipe) -> bool {
        crate::rendering::matching::same_recipe(a, b)
    }
    // Disk inspection belongs to a worker, including retries while a queued save completes.
    fn read_disk(&mut self, path: PathBuf) -> Option<Result<Option<Recipe>, String>> {
        if let Some(rx) = &self.read {
            match rx.try_recv() {
                Ok(value) => {
                    self.read = None;
                    return Some(value);
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.read = None;
                    return Some(Err("recipe inspection worker stopped".into()));
                }
                Err(mpsc::TryRecvError::Empty) => return None,
            }
        }
        if self
            .last_read
            .is_some_and(|t| t.elapsed() < Duration::from_millis(50))
        {
            return None;
        }
        self.last_read = Some(Instant::now());
        let (tx, rx) = mpsc::channel();
        foveonic::platform::thread::spawn(move || {
            let _ = tx.send(
                foveonic::sidecar::load(&path)
                    .map(foveonic::sidecar::Saved::recipe)
                    .map_err(|e| e.to_string()),
            );
        });
        self.read = Some(rx);
        None
    }
    pub(super) fn advance(
        &mut self,
        app: &mut App,
        ctx: &egui::Context,
        smoke: &mut Smoke,
        paths: &[PathBuf],
        trial: &std::path::Path,
        expected: &mut std::collections::BTreeMap<PathBuf, Recipe>,
    ) -> Result<bool, String> {
        let directory = paths[0]
            .parent()
            .ok_or("missing lifecycle input directory")?;
        let destination = trial.join("lifecycle-output");
        let destination = destination.as_path();
        let first = &paths[0];
        if !smoke.direct_events.is_empty() {
            return Ok(false);
        }
        match self.phase {
            Phase::OpenBrowse => {
                app.open(directory.to_owned(), crate::preferences::FolderMode::Browse);
                self.phase = Phase::Browse;
            }
            Phase::Browse => {
                if app.folder_loader.loading()
                    || app.browser.import_mode
                    || !app.selection_loaded()
                    || app.view_busy()
                {
                    return Ok(false);
                }
                app.browser.set_actions(vec![(
                    crate::shortcuts::BrowserAction::Arrow(egui::Key::ArrowLeft),
                    egui::Modifiers::NONE,
                )]);
                self.phase = Phase::Edit;
            }
            Phase::Edit => {
                if !Self::ready(app, first) || app.edit_selection.paths() != [first.clone()] {
                    return Ok(false);
                }
                let baseline = expected
                    .get(first)
                    .ok_or("missing declared starting settings")?
                    .clone();
                self.check("browse-start", Self::matches(app.smoke_recipe(), &baseline) && baseline.exposure == self.initial_exposure && !baseline.exposure_auto && baseline.exposure <= 3.5, json!({"source":first,"expected_exposure":self.initial_exposure,"actual_exposure":app.smoke_recipe().exposure}))?;
                let mut saved = baseline.clone();
                saved.exposure += 0.125;
                saved.saturation = 0.75;
                self.saved = Some(saved);
                super::scenarios::apply_edits(
                    app,
                    &[
                        number_edit(
                            "/exposure",
                            NumberChange::Relative(0.125),
                            super::scenarios::EXPOSURE_RANGE,
                        ),
                        number_edit(
                            "/saturation",
                            NumberChange::Set(0.75),
                            reference_saturation_range(),
                        ),
                    ],
                );
                app.browser.set_actions(vec![(
                    crate::shortcuts::BrowserAction::Arrow(egui::Key::ArrowRight),
                    egui::Modifiers::NONE,
                )]);
                self.phase = Phase::SwitchAway;
            }
            Phase::SwitchAway => {
                if !Self::ready(app, &paths[1]) {
                    return Ok(false);
                }
                app.browser.set_actions(vec![(
                    crate::shortcuts::BrowserAction::Arrow(egui::Key::ArrowLeft),
                    egui::Modifiers::NONE,
                )]);
                self.phase = Phase::SwitchBack;
            }
            Phase::SwitchBack => {
                if !Self::ready(app, first) {
                    return Ok(false);
                }
                self.check("browse-switch-restores-latest", Self::matches(app.smoke_recipe(), self.saved.as_ref().unwrap()), json!({"actual_exposure":app.smoke_recipe().exposure,"expected_exposure":self.saved.as_ref().unwrap().exposure}))?;
                self.phase = Phase::Saved;
            }
            Phase::Saved => {
                let Some(result) = self.read_disk(first.clone()) else {
                    return Ok(false);
                };
                match result {
                    Ok(Some(settings))
                        if Self::matches(&settings, self.saved.as_ref().unwrap()) =>
                    {
                        self.check(
                            "browse-sidecar-saved",
                            true,
                            json!({"source":first,"exposure":settings.exposure}),
                        )?
                    }
                    Ok(_) => return Ok(false),
                    Err(error) => return Err(format!("read saved sidecar: {error}")),
                }
                app.open(directory.to_owned(), crate::preferences::FolderMode::Import);
                self.phase = Phase::ReopenImport;
            }
            Phase::ReopenImport => {
                if app.folder_loader.loading()
                    || !app.browser.import_mode
                    || !app.selection_loaded()
                    || app.view_busy()
                {
                    return Ok(false);
                }
                app.browser.set_actions(vec![(
                    crate::shortcuts::BrowserAction::Arrow(egui::Key::ArrowLeft),
                    egui::Modifiers::NONE,
                )]);
                self.phase = Phase::Import;
            }
            Phase::Import => {
                if !Self::ready(app, first) || app.edit_selection.paths() != [first.clone()] {
                    return Ok(false);
                }
                self.check("import-restores-saved", Self::matches(app.smoke_recipe(), self.saved.as_ref().unwrap()), json!({"actual_exposure":app.smoke_recipe().exposure,"expected_exposure":self.saved.as_ref().unwrap().exposure}))?;
                let mut review = self.saved.as_ref().unwrap().clone();
                review.exposure += 0.25;
                self.review = Some(review);
                super::scenarios::apply_exposure(app, 0.25);
                app.browser.set_actions(vec![(
                    crate::shortcuts::BrowserAction::Arrow(egui::Key::ArrowRight),
                    egui::Modifiers::NONE,
                )]);
                self.phase = Phase::ImportAway;
            }
            Phase::ImportAway => {
                if !Self::ready(app, &paths[1]) {
                    return Ok(false);
                }
                app.browser.set_actions(vec![(
                    crate::shortcuts::BrowserAction::Arrow(egui::Key::ArrowLeft),
                    egui::Modifiers::NONE,
                )]);
                self.phase = Phase::ImportBack;
            }
            Phase::ImportBack => {
                if !Self::ready(app, first) {
                    return Ok(false);
                }
                self.check("import-switch-retains-review", Self::matches(app.smoke_recipe(), self.review.as_ref().unwrap()), json!({"actual_exposure":app.smoke_recipe().exposure,"expected_exposure":self.review.as_ref().unwrap().exposure}))?;
                app.preferences.value.processing_destination = None;
                app.import.rescan(&mut app.browser, None);
                self.phase = Phase::NoDestination;
            }
            Phase::NoDestination => {
                let Some(button) = process_button() else {
                    return Ok(false);
                };
                self.check(
                    "process-button-disabled-without-destination",
                    !button.enabled,
                    json!(button),
                )?;
                self.phase = Phase::CopyAndDefault;
            }
            Phase::CopyAndDefault => {
                let blocker = app.import.process_blocker(&app.browser, &app.sidecars);
                self.check(
                    "process-requires-destination",
                    blocker == Some("Choose a destination folder first."),
                    json!({"blocker":blocker}),
                )?;
                app.process();
                self.check(
                    "blocked-process-does-not-start-batch",
                    !app.import.smoke_batch_progress().running,
                    json!({"running":app.import.smoke_batch_progress().running}),
                )?;
                app.actions.push(crate::actions::Edit::CopySettings);
                app.dispatch_actions(ctx);
                let copied = ctx.output(|output| {
                    output.commands.iter().rev().find_map(|command| {
                        if let egui::OutputCommand::CopyText(text) = command {
                            Some(text.clone())
                        } else {
                            None
                        }
                    })
                });
                ctx.output_mut(|output| {
                    output
                        .commands
                        .retain(|command| !matches!(command, egui::OutputCommand::CopyText(_)))
                });
                let decoded = copied
                    .as_ref()
                    .and_then(|text| crate::actions::clipboard_entries(text).ok());
                let expected = app.selected_family().map(|family| {
                    foveonic::render::controls::entries(self.review.as_ref().unwrap(), family)
                });
                self.check(
                    "copy-requested-settings",
                    decoded.is_some() && decoded == expected,
                    json!({"clipboard_output":copied.is_some()}),
                )?;
                self.clipboard = copied;
                click_button(smoke, "Tone menu", Modifiers::NONE)?;
                self.phase = Phase::SaveDefault;
            }
            Phase::SaveDefault => {
                let family = app.selected_family().ok_or("missing family for default")?;
                let title = format!(
                    "Set as default for {}",
                    foveonic::render::family(family).name()
                );
                if let Some(rect) = button_rect(&title) {
                    super::choices::click(smoke, rect);
                    self.phase = Phase::ResetToCamera;
                }
            }
            Phase::ResetToCamera => {
                let snapshot =
                    crate::automation::snapshot().ok_or("missing editor observations")?;
                let exposure = snapshot
                    .controls
                    .iter()
                    .find(|c| c.pointer.as_deref() == Some("/exposure") && c.enabled && c.visible)
                    .ok_or("missing Exposure box before reset")?;
                super::choices::click(smoke, exposure.readout);
                smoke
                    .direct_events
                    .push_back(vec![egui::Event::Text("1.7".into())]);
                // A quick click commits the draft and resets Tone in the same frame.
                let [x, y, right, bottom] =
                    button_rect("Reset Tone").ok_or("missing Tone reset")?;
                let pos = egui::pos2((x + right) * 0.5, (y + bottom) * 0.5);
                let press = |pressed| egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Modifiers::ALT,
                };
                smoke.direct_events.push_back(vec![
                    egui::Event::PointerMoved(pos),
                    press(true),
                    press(false),
                ]);
                smoke.direct_events.push_back(vec![]);
                self.phase = Phase::CheckCameraReset;
            }
            Phase::CheckCameraReset => {
                if !Self::ready(app, first) {
                    return Ok(false);
                }
                let metadata = app
                    .selected_metadata()
                    .ok_or("missing metadata for reset")?;
                let camera = foveonic::render::camera_settings(
                    &metadata.record,
                    Some(self.review.as_ref().unwrap().rendering),
                )
                .map_err(|e| e.to_string())?;
                self.check("camera-reset", app.smoke_recipe().exposure == camera.exposure && app.smoke_recipe().exposure_auto == camera.exposure_auto, json!({"expected_exposure":camera.exposure,"actual_exposure":app.smoke_recipe().exposure}))?;
                self.check(
                    "tone-camera-reset-preserves-saturation",
                    app.smoke_recipe().saturation == 0.75,
                    json!({"expected":0.75,"actual":app.smoke_recipe().saturation}),
                )?;
                click_button(smoke, "Reset Tone", Modifiers::NONE)?;
                self.phase = Phase::CheckDefaultReset;
            }
            Phase::CheckDefaultReset => {
                if !Self::ready(app, first) {
                    return Ok(false);
                }
                self.check("user-default-reset", app.smoke_recipe().exposure == self.review.as_ref().unwrap().exposure && app.smoke_recipe().exposure_auto == self.review.as_ref().unwrap().exposure_auto, json!({"expected_exposure":self.review.as_ref().unwrap().exposure,"actual_exposure":app.smoke_recipe().exposure}))?;
                self.check(
                    "tone-user-reset-preserves-saturation",
                    app.smoke_recipe().saturation == 0.75,
                    json!({"expected":0.75,"actual":app.smoke_recipe().saturation}),
                )?;
                self.phase = Phase::Paste;
            }
            Phase::Paste => {
                if !Self::ready(app, first) {
                    return Ok(false);
                }
                super::scenarios::apply_exposure(app, 0.125);
                app.actions.push(crate::actions::Edit::PasteSettings(
                    self.clipboard.clone().unwrap(),
                ));
                let changed = app.dispatch_actions(ctx);
                self.check("paste-copied-settings", changed && Self::matches(app.smoke_recipe(), self.review.as_ref().unwrap()), json!({"actual_exposure":app.smoke_recipe().exposure,"expected_exposure":self.review.as_ref().unwrap().exposure}))?;
                app.submit_photos();
                self.phase = Phase::PasteHighlighted;
            }
            Phase::PasteHighlighted => {
                if !Self::ready(app, first) {
                    return Ok(false);
                }
                // Highlighting every photo pastes to loaded and unloaded photos alike.
                app.browser.highlight_paths(paths);
                app.actions.push(crate::actions::Edit::PasteSettings(
                    self.clipboard.clone().unwrap(),
                ));
                app.dispatch_actions(ctx);
                self.phase = Phase::PastedHighlighted;
            }
            Phase::PastedHighlighted => {
                // The writer applies the recipe to each photo whose settings are not loaded.
                if app.sidecars.applying() {
                    return Ok(false);
                }
                let copied = crate::actions::clipboard_entries(self.clipboard.as_ref().unwrap())
                    .map_err(|error| error.to_string())?;
                let mut photos = Vec::new();
                for path in paths {
                    let family = app
                        .browser
                        .record(path)
                        .ok_or("paste needs read photos")?
                        .family;
                    // Each photo holds every copied entry its family offers.
                    let differing = |settings: &Recipe| {
                        let held = foveonic::render::controls::entries(settings, family);
                        copied
                            .iter()
                            .filter(|(id, value)| {
                                foveonic::render::controls::offers_control(family, id)
                                    && held.get(*id) != Some(*value)
                            })
                            .map(|(id, _)| id.clone())
                            .collect::<Vec<_>>()
                    };
                    let loaded = app.multi_edit.settings(path).map(differing);
                    let recorded = app.sidecars.requested_settings(path).map(differing);
                    // An unloaded photo's paste reaches only its recorded recipe.
                    photos.push(json!({"source":path,
                        "took":loaded.as_ref().is_none_or(Vec::is_empty)
                            && recorded.as_ref().is_some_and(Vec::is_empty),
                        "loaded_differing":loaded,"recorded_differing":recorded}));
                }
                self.check(
                    "paste-reaches-every-highlighted-photo",
                    photos.iter().all(|photo| photo["took"] == true),
                    json!({"photos":photos}),
                )?;
                self.phase = Phase::ResetHighlighted;
            }
            Phase::ResetHighlighted => {
                if app.edit_selection.paths() != paths
                    || !app.multi_edit.editable_ready()
                    || app.view_busy()
                {
                    return Ok(false);
                }
                // A menu reset reaches every editing photo, each to its own camera values.
                let mut expected = Vec::new();
                for path in paths {
                    let settings = app
                        .multi_edit
                        .settings(path)
                        .ok_or("reset needs settings")?;
                    let metadata = app
                        .multi_edit
                        .metadata(path)
                        .ok_or("reset needs metadata")?;
                    let camera = foveonic::render::camera_settings(
                        &metadata.record,
                        Some(settings.rendering),
                    )
                    .map_err(|e| e.to_string())?;
                    if (settings.exposure, settings.exposure_auto)
                        == (camera.exposure, camera.exposure_auto)
                    {
                        return Err(
                            "reset step needs exposure edited away from camera values".into()
                        );
                    }
                    expected.push((camera.exposure, camera.exposure_auto, settings.saturation));
                }
                click_button(smoke, "Reset Tone", Modifiers::ALT)?;
                self.phase = Phase::CheckResetHighlighted(expected);
            }
            Phase::CheckResetHighlighted(ref expected) => {
                let photos = paths
                    .iter()
                    .zip(expected)
                    .map(|(path, (exposure, auto, saturation))| {
                        let settings = app.multi_edit.settings(path);
                        json!({"source":path,"camera_exposure":exposure,
                            "exposure":settings.map(|settings| settings.exposure),
                            "reset":settings.is_some_and(|settings| settings.exposure == *exposure
                                && settings.exposure_auto == *auto
                                && settings.saturation == *saturation)})
                    })
                    .collect::<Vec<_>>();
                self.check(
                    "reset-reaches-every-editing-photo",
                    photos.iter().all(|photo| photo["reset"] == true),
                    json!({"photos":photos}),
                )?;
                click_button(smoke, "Editing menu", Modifiers::NONE)?;
                self.phase = Phase::ClickClipping { multiple: true };
            }
            Phase::ClickClipping { multiple } => {
                let snapshot =
                    crate::automation::snapshot().ok_or("missing editor observations")?;
                let Some(item) = super::choices::observed(
                    &snapshot,
                    "checkbox",
                    Some("/prevent_color_clipping"),
                    "Prevent saturation clipping",
                )
                .filter(|c| c.visible && c.enabled) else {
                    return Ok(false);
                };
                super::choices::click(smoke, item.rect);
                self.phase = if multiple {
                    Phase::TurnHighlighted
                } else {
                    Phase::OpenSaturationMenu
                };
            }
            Phase::TurnHighlighted => {
                let before: Vec<_> = paths
                    .iter()
                    .map(|path| app.multi_edit.settings(path).cloned().unwrap())
                    .collect();
                let clipping = !self.review.as_ref().unwrap().prevent_color_clipping;
                app.actions.push(crate::actions::Edit::QuarterTurn(true));
                app.dispatch_actions(ctx);
                let photos = paths
                    .iter()
                    .zip(&before)
                    .map(|(path, before)| {
                        let settings = app.multi_edit.settings(path).unwrap();
                        json!({"source":path,
                            "clipping":settings.prevent_color_clipping == clipping,
                            "turned":settings.rotation.turns == (before.rotation.turns + 1) % 4})
                    })
                    .collect::<Vec<_>>();
                self.check(
                    "menu-choices-and-quarter-turn-reach-every-editing-photo",
                    photos
                        .iter()
                        .all(|photo| photo["clipping"] == true && photo["turned"] == true),
                    json!({"photos":photos}),
                )?;
                // Several edited photos have no one recipe to copy.
                let copies = |ctx: &egui::Context| {
                    ctx.output(|output| {
                        output
                            .commands
                            .iter()
                            .filter(|command| matches!(command, egui::OutputCommand::CopyText(_)))
                            .count()
                    })
                };
                let copied = copies(ctx);
                app.actions.push(crate::actions::Edit::CopySettings);
                app.dispatch_actions(ctx);
                self.check(
                    "copy-settings-needs-one-editing-photo",
                    copies(ctx) == copied,
                    json!({"editing":paths.len()}),
                )?;
                // Later steps expect the review recipe on every photo.
                app.actions.push(crate::actions::Edit::PasteSettings(
                    self.clipboard.clone().unwrap(),
                ));
                app.dispatch_actions(ctx);
                app.browser.highlight_paths(std::slice::from_ref(first));
                self.phase = Phase::MenuActions;
            }
            Phase::MenuActions => {
                if !Self::ready(app, first)
                    || app.edit_selection.paths() != std::slice::from_ref(first)
                {
                    return Ok(false);
                }
                app.toggle_before(crate::editor::Rendition::Camera);
                self.expected_menu = Some(app.smoke_recipe().clone());
                click_button(smoke, "Editing menu", Modifiers::NONE)?;
                self.phase = Phase::ClickClipping { multiple: false };
            }
            Phase::OpenSaturationMenu => {
                self.check(
                    "menu-edit-leaves-before",
                    app.before.active == crate::editor::Rendition::Current,
                    json!({"rendition":format!("{:?}",app.before.active)}),
                )?;
                let mut preset = app.smoke_recipe().clone();
                preset.saturation_enabled = true;
                preset.saturation = 0.5;
                let scope = crate::editor::Scope::Tool(crate::editor::Section::Saturation);
                let family = app.selected_family().ok_or("missing family for preset")?;
                let library = &mut app.preferences.value.shared.editor;
                library
                    .save(
                        SATURATION_PRESET,
                        |id| scope.holds(id, family),
                        scope.entries(&preset, family),
                    )
                    .map_err(|error| error.to_string())?;
                click_button(smoke, "Saturation menu", Modifiers::NONE)?;
                self.phase = Phase::ApplyPreset;
            }
            Phase::ApplyPreset => {
                if let Some(rect) = button_rect(SATURATION_PRESET) {
                    super::choices::click(smoke, rect);
                    self.phase = Phase::MenuApplied;
                }
            }
            Phase::MenuApplied => {
                if !Self::ready(app, first) {
                    return Ok(false);
                }
                let before = self.expected_menu.take().unwrap();
                let settings = app.smoke_recipe();
                self.check(
                    "menu-actions-edit-the-photo",
                    settings.prevent_color_clipping != before.prevent_color_clipping
                        && settings.saturation == 0.5
                        && settings.crop == before.crop
                        && settings.rotation == before.rotation,
                    json!({"prevent_color_clipping":settings.prevent_color_clipping,
                        "exposure_auto_compensation":format!("{:?}",settings.exposure_auto_compensation),
                        "saturation":settings.saturation}),
                )?;
                // Pasting the copied review recipe restores it for the steps after.
                app.actions.push(crate::actions::Edit::PasteSettings(
                    self.clipboard.clone().unwrap(),
                ));
                app.dispatch_actions(ctx);
                app.submit_photos();
                self.phase = Phase::InvalidPaste;
            }
            Phase::InvalidPaste => {
                if !Self::ready(app, first) {
                    return Ok(false);
                }
                let before = app.smoke_recipe().clone();
                app.actions
                    .push(crate::actions::Edit::PasteSettings("not a recipe".into()));
                let changed = app.dispatch_actions(ctx);
                self.check(
                    "invalid-paste-reports-error",
                    !changed
                        && Self::matches(app.smoke_recipe(), &before)
                        && app.activity.unread_errors(),
                    json!({"changed":changed,"unread_errors":app.activity.unread_errors()}),
                )?;
                app.activity.open();
                self.check(
                    "log-acknowledges-paste-error",
                    !app.activity.unread_errors() && app.activity.is_open(),
                    json!({"unread_errors":app.activity.unread_errors()}),
                )?;
                smoke.direct_events.push_back(vec![egui::Event::Key {
                    key: egui::Key::Escape,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }]);
                self.phase = Phase::AcknowledgePaste;
            }
            Phase::AcknowledgePaste => {
                if app.activity.is_open() {
                    return Ok(false);
                }
                self.phase = Phase::ImportDisk;
            }
            Phase::ImportDisk => {
                let Some(result) = self.read_disk(first.clone()) else {
                    return Ok(false);
                };
                let actual = result.map_err(|error| format!("read source sidecar: {error}"))?;
                self.check("import-does-not-write-source", actual.as_ref().is_some_and(|s| Self::matches(s, self.saved.as_ref().unwrap())), json!({"source":first,"actual_exposure":actual.as_ref().map(|s| s.exposure),"expected_exposure":self.saved.as_ref().unwrap().exposure}))?;
                let destination = destination.to_owned();
                let (tx, rx) = mpsc::channel();
                foveonic::platform::thread::spawn(move || {
                    let result = std::fs::create_dir_all(destination)
                        .map(|_| json!({}))
                        .map_err(|e| e.to_string());
                    let _ = tx.send(result);
                });
                self.io = Some(rx);
                self.phase = Phase::PrepareOutput;
            }
            Phase::PrepareOutput => {
                let Some(result) = self.poll_io()? else {
                    return Ok(false);
                };
                self.check("destination-created", true, result)?;
                app.browser.hide_reviewed = false;
                app.browser
                    .marks
                    .insert(first.clone(), crate::browser::Mark::Pick);
                app.browser.refresh_filter();
                app.preferences.value.processing_destination = Some(destination.to_owned());
                app.preferences.value.import_processing.copy_only = true;
                app.import.rescan(&mut app.browser, Some(destination));
                self.phase = Phase::OutputScan;
            }
            Phase::OutputScan => {
                if !app.import.ready(&app.browser, &app.sidecars) {
                    return Ok(false);
                }
                let Some(button) = process_button().filter(|button| button.enabled) else {
                    return Ok(false);
                };
                self.check("process-button-enabled-with-pick", true, json!(button))?;
                app.browser.set_actions(vec![(
                    crate::shortcuts::BrowserAction::TogglePick,
                    egui::Modifiers::NONE,
                )]);
                self.phase = Phase::Unpicked;
            }
            Phase::Unpicked => {
                if app.browser.mark(first) != crate::browser::Mark::Unmarked {
                    return Ok(false);
                }
                let Some(button) = process_button().filter(|button| !button.enabled) else {
                    return Ok(false);
                };
                self.check("unpick-disables-process-button", true, json!(button))?;
                app.browser.set_actions(vec![(
                    crate::shortcuts::BrowserAction::TogglePick,
                    egui::Modifiers::NONE,
                )]);
                self.phase = Phase::Repicked;
            }
            Phase::Repicked => {
                if app.browser.mark(first) != crate::browser::Mark::Pick {
                    return Ok(false);
                }
                let Some(button) = process_button().filter(|button| button.enabled) else {
                    return Ok(false);
                };
                self.check("repick-enables-process-button", true, json!(button))?;
                super::choices::click(smoke, button.rect);
                self.phase = Phase::ProcessClicked;
            }
            Phase::ProcessClicked => {
                let progress = app.import.smoke_batch_progress();
                self.check("process-button-click-starts-batch", (progress.running || progress.completed == 1) && progress.total == 1 && progress.errors.is_empty(), json!({"running":progress.running,"completed":progress.completed,"total":progress.total,"errors":progress.errors}))?;
                // A later edit must not change the already submitted copy recipe.
                super::scenarios::apply_exposure(app, 0.125);
                self.phase = Phase::OutputWait;
            }
            Phase::OutputWait => {
                let progress = app.import.smoke_batch_progress();
                if progress.running {
                    return Ok(false);
                }
                self.check(
                    "copy-batch-completed",
                    progress.completed == 1 && progress.errors.is_empty(),
                    json!({"completed":progress.completed,"errors":progress.errors}),
                )?;
                let source = first.clone();
                let output = destination.join(first.file_name().ok_or("source has no filename")?);
                let expected = self.review.as_ref().unwrap().clone();
                let (tx, rx) = mpsc::channel();
                foveonic::platform::thread::spawn(move || {
                    let result = (|| -> Result<Value, String> {
                        use std::io::Read;
                        let mut original = std::io::BufReader::new(
                            std::fs::File::open(&source).map_err(|e| e.to_string())?,
                        );
                        let mut copy = std::io::BufReader::new(
                            std::fs::File::open(&output).map_err(|e| e.to_string())?,
                        );
                        let mut a = [0; 65536];
                        let mut b = [0; 65536];
                        let bytes_equal = loop {
                            let n = original.read(&mut a).map_err(|e| e.to_string())?;
                            let m = copy.read(&mut b).map_err(|e| e.to_string())?;
                            if n != m || a[..n] != b[..m] {
                                break false;
                            }
                            if n == 0 {
                                break true;
                            }
                        };
                        let recipe = foveonic::sidecar::load(&output)
                            .map(foveonic::sidecar::Saved::recipe)
                            .map_err(|e| e.to_string())?;
                        Ok(
                            json!({"source":source,"output":output,"bytes_equal":bytes_equal,"recipe_equal":recipe.as_ref().is_some_and(|s| Self::matches(s, &expected)),"expected_exposure":expected.exposure,"copied_exposure":recipe.as_ref().map(|s| s.exposure)}),
                        )
                    })();
                    let _ = tx.send(result);
                });
                self.io = Some(rx);
                self.phase = Phase::OutputVerify;
            }
            Phase::OutputVerify => {
                let Some(result) = self.poll_io()? else {
                    return Ok(false);
                };
                self.check(
                    "copied-original-and-frozen-recipe",
                    result["bytes_equal"] == true && result["recipe_equal"] == true,
                    result,
                )?;
                self.phase = Phase::Damaged;
            }
            Phase::Damaged => {
                if !self.damaged.advance(
                    app,
                    smoke,
                    first,
                    &destination.parent().unwrap().join("lifecycle-damaged"),
                    self.saved.as_ref().unwrap(),
                )? {
                    return Ok(false);
                }
                app.open(
                    directory.join("missing-lifecycle-folder"),
                    crate::preferences::FolderMode::Browse,
                );
                self.phase = Phase::MissingOpen;
            }
            Phase::MissingOpen => {
                if app.folder_loader.loading() {
                    return Ok(false);
                }
                self.check(
                    "missing-folder-reports-error",
                    app.activity.unread_errors(),
                    json!({"unread_errors":app.activity.unread_errors()}),
                )?;
                app.activity.open();
                self.check(
                    "log-acknowledges-open-error",
                    !app.activity.unread_errors() && app.activity.is_open(),
                    json!({"unread_errors":app.activity.unread_errors()}),
                )?;
                smoke.direct_events.push_back(vec![egui::Event::Key {
                    key: egui::Key::Escape,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }]);
                self.phase = Phase::AcknowledgeOpen;
            }
            Phase::AcknowledgeOpen => {
                if app.activity.is_open() {
                    return Ok(false);
                }
                app.open(directory.to_owned(), crate::preferences::FolderMode::Browse);
                self.phase = Phase::ReopenBrowse;
            }
            Phase::ReopenBrowse => {
                if app.folder_loader.loading()
                    || app.browser.import_mode
                    || !app.selection_loaded()
                    || app.view_busy()
                {
                    return Ok(false);
                }
                app.browser.set_actions(vec![(
                    crate::shortcuts::BrowserAction::Arrow(egui::Key::ArrowLeft),
                    egui::Modifiers::NONE,
                )]);
                self.phase = Phase::Restored;
            }
            Phase::Restored => {
                if !Self::ready(app, first) {
                    return Ok(false);
                }
                self.check("browse-reopen-restores-saved", Self::matches(app.smoke_recipe(), self.saved.as_ref().unwrap()), json!({"actual_exposure":app.smoke_recipe().exposure,"expected_exposure":self.saved.as_ref().unwrap().exposure}))?;
                expected.insert(first.clone(), self.saved.as_ref().unwrap().clone());
                app.browser.set_actions(vec![(
                    crate::shortcuts::BrowserAction::SelectAll,
                    egui::Modifiers::COMMAND,
                )]);
                self.phase = Phase::SelectAll;
            }
            Phase::SelectAll => {
                if app.edit_selection.paths() != paths {
                    return Ok(false);
                }
                self.phase = Phase::Done;
            }
            Phase::Done => return Ok(true),
        }
        Ok(false)
    }
    fn poll_io(&mut self) -> Result<Option<Value>, String> {
        let Some(rx) = &self.io else {
            return Err("missing lifecycle file worker".into());
        };
        match rx.try_recv() {
            Ok(result) => {
                self.io = None;
                result.map(Some)
            }
            Err(mpsc::TryRecvError::Empty) => Ok(None),
            Err(mpsc::TryRecvError::Disconnected) => Err("lifecycle file worker stopped".into()),
        }
    }
    pub(super) fn evidence(&self) -> Value {
        json!({"checks":self.checks,"damaged":self.damaged.evidence(),"actions":["open-browse","edit-exposure:+0.125","switch-away","switch-back","read-sidecar","open-import","edit-exposure:+0.25","switch-away","switch-back","process-without-destination","copy-settings","save-tone-default","reset-camera-tone","reset-user-tone","edit-and-paste","paste-to-highlighted","reset-highlighted-to-camera","menu-actions-during-before","paste-invalid","acknowledge-log","read-sidecar","pick-and-copy-original","edit-after-submission","verify-copy-and-frozen-recipe","open-damaged-raw","recover-valid-raw","open-missing-folder","acknowledge-log","open-browse","select-all"],"scope":"recipe persistence, import review, clipboard handlers, scoped resets, copied originals and file error recovery; processed image encoding is not exercised"})
    }
}

fn button_rect(label: &str) -> Option<[f32; 4]> {
    crate::automation::snapshot()
        .and_then(|s| {
            s.buttons
                .into_iter()
                .find(|b| b.label == label && b.enabled)
        })
        .map(|button| button.rect)
}

fn click_button(smoke: &mut Smoke, label: &str, modifiers: Modifiers) -> Result<(), String> {
    let rect = button_rect(label).ok_or_else(|| format!("missing enabled button {label}"))?;
    super::choices::click_with_modifiers(smoke, rect, modifiers);
    Ok(())
}

fn process_button() -> Option<crate::automation::Button> {
    crate::automation::snapshot()?
        .buttons
        .into_iter()
        .find(|button| button.label == "Process")
}

fn reference_saturation_range() -> [f64; 2] {
    let range = crate::controls::saturation::REFERENCE_SATURATION_RANGE;
    [f64::from(*range.start()), f64::from(*range.end())]
}
