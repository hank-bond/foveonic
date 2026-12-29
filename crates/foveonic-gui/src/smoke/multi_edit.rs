//! Exercises bounded multi-photo selection, edits and retained image delivery.

use super::{choices, slider, App, Smoke};
use crate::{automation, preferences::Section};
use eframe::egui;
use foveonic::crop::Aspect;

pub(super) const TARGETS: &[&str] = &[
    "preview",
    "final",
    "multi-open",
    "multi-eight",
    "multi-replace",
    "multi-option",
    "multi-switch-a",
    "multi-switch-b",
    "multi-option-a",
    "multi-relative",
    "multi-remove",
    "multi-before",
    "multi-current",
    "multi-option-return",
    "multi-crop",
    "multi-crop-one",
    "multi-crop-turn",
    "multi-crop-rotation-reset",
    "multi-crop-square",
    "multi-crop-reset",
    "multi-crop-done",
    "multi-empty-crop",
    "multi-empty-rotate",
    "multi-shift",
    "multi-space",
    // Direct Color picks first: a white-balance pick on a photo filled by one
    // colour neutralizes that colour, leaving Direct Color nothing to select.
    "multi-color",
    "multi-white-balance",
    "multi-dehaze",
    "multi-choice",
];

const ADAPTIVE: &str = "/photographic/base_response";

/// Steps with one, two and eight editing photos and an unscrolled panel. The
/// editing controls must sit at the same height in all of them, although the
/// navigator and scopes above are unavailable with several photos.
const LAYOUT_TARGETS: [&str; 5] = [
    "multi-eight",
    "multi-replace",
    "multi-option",
    "multi-switch-b",
    "multi-option-return",
];
/// The first target starts turned with an off-center unconstrained crop.
const FIRST_CROP: [f64; 4] = [0.125, 0.25, 0.75, 0.875];
/// Drag the right edge into a portrait crop while the tile layout is held.
const RIGHT_EDGE: f32 = 0.4;
/// Steps that pick on an editing photo other than the active one.
const PICK_TARGETS: [&str; 3] = ["multi-color", "multi-white-balance", "multi-dehaze"];
/// Image points tried in order until a pick's sample is usable, since a photo's
/// centre can be neutral or dark.
const PICK_POINTS: [[f32; 2]; 5] = [[0.5, 0.5], [0.3, 0.3], [0.7, 0.3], [0.3, 0.7], [0.7, 0.7]];
/// Frames a finished gesture waits so its last input has been drawn.
const PICK_QUIET_FRAMES: u32 = 2;
const PICK_TOLERANCE: f32 = 1e-4;

/// A pick step's sample point, starting values and evidence.
pub(super) struct Pick {
    point: usize,
    photo: std::path::PathBuf,
    before: Vec<foveonic::render::Recipe>,
    error_before: Option<String>,
    quiet_frames: u32,
    reached: bool,
    attempts: Vec<serde_json::Value>,
}

/// The value a pick step sets.
fn pick_field(target: &str, settings: &foveonic::render::Recipe) -> serde_json::Value {
    match target {
        "multi-white-balance" => serde_json::json!(settings.white_balance_bias),
        "multi-dehaze" => serde_json::json!(settings.dehaze.shadow),
        _ => serde_json::json!(settings.photographic.color_editor.bands),
    }
}

/// Each band's hue, saturation and lightness change.
fn band_offsets(before: &foveonic::render::Recipe, after: &foveonic::render::Recipe) -> Vec<f32> {
    let [before, after] = [before, after].map(|settings| settings.photographic.color_editor.bands);
    before
        .iter()
        .zip(after)
        .flat_map(|(before, after)| {
            [
                after.hue - before.hue,
                after.saturation - before.saturation,
                after.lightness - before.lightness,
            ]
        })
        .collect()
}

impl App {
    /// The existing screenshot driver also exercises bounded multi-photo delivery.
    pub(super) fn smoke_multi_tick(&mut self, ctx: &egui::Context) {
        let mut smoke = self.smoke.take().unwrap();
        if let Some(close_at) = smoke.close_at {
            if web_time::Instant::now() >= close_at {
                smoke.capture.request_close(ctx);
            } else {
                ctx.request_repaint_after(std::time::Duration::from_millis(200));
            }
            self.smoke = Some(smoke);
            return;
        }
        if smoke.index >= smoke.targets.len() {
            smoke.capture.request_close(ctx);
            self.smoke = Some(smoke);
            return;
        }
        let target = smoke.targets[smoke.index];
        if let Some(drag) = &mut smoke.multi_drag {
            drag.observe(self);
            if smoke.direct_events.is_empty() {
                drag.check().expect("relative exposure drag");
                smoke.multi_drag = None;
                for (path, expected) in smoke.multi_paths.iter().zip(&mut smoke.multi_expected) {
                    let actual = self.multi_edit.settings(path).unwrap();
                    if self.edit_selection.contains(path) {
                        expected.exposure = actual.exposure;
                    }
                    assert_eq!(actual, expected);
                }
                if target == "multi-remove" {
                    self.smoke_multi_click(ctx, &mut smoke, 1, egui::Modifiers::ALT);
                }
            }
        }
        let unchanged_selection_count = match target {
            "multi-replace" | "multi-switch-a" | "multi-switch-b" => Some(1),
            "multi-option" | "multi-option-a" => Some(2),
            _ => None,
        };
        let unchanged_active = match target {
            "multi-replace" | "multi-switch-a" | "multi-option-a" => smoke.multi_paths.first(),
            "multi-option" | "multi-switch-b" => smoke.multi_paths.get(1),
            _ => None,
        };
        if unchanged_selection_count == Some(self.edit_selection.paths().len())
            && self.selected.as_ref() == unchanged_active
            && smoke.direct_events.is_empty()
        {
            // Check while work may still be pending, as well as at the settled screenshot.
            self.smoke_multi_assert(&smoke, target);
        }
        if PICK_TARGETS.contains(&target) && !smoke.awaiting {
            self.smoke_multi_pick_outcome(ctx, &mut smoke, target);
        }
        if target.starts_with("multi-crop")
            && automation::revealing()
            && smoke.direct_events.is_empty()
        {
            let snapshot = automation::snapshot().unwrap();
            let option = match target {
                "multi-crop-rotation-reset" => "Reset rotation",
                "multi-crop-square" => "Square",
                "multi-crop-reset" => "Reset crop",
                _ => unreachable!(),
            };
            if let Some(choice) = choices::observed(&snapshot, "menu", None, option)
                .filter(|c| c.visible && c.enabled)
            {
                if target != "multi-crop-rotation-reset" {
                    for label in ["Original", "Unconstrained", "Square"] {
                        let row = choices::observed(&snapshot, "menu", None, label).unwrap();
                        assert_eq!(
                            row.checked,
                            Some(target == "multi-crop-reset" && label == "Square"),
                            "{target} {label}"
                        );
                    }
                }
                automation::reveal(None);
                choices::click(&mut smoke, choice.rect);
            }
        }
        if target == "multi-choice" && automation::revealing() && smoke.direct_events.is_empty() {
            let snapshot = automation::snapshot().expect("multi smoke observes controls");
            // egui measures a disabled popup before placing it. Clicking the dropdown again would close it.
            let next = choices::observed(&snapshot, "menu", Some(ADAPTIVE), "Natural")
                .or_else(|| choices::observed(&snapshot, "dropdown", Some(ADAPTIVE), ""));
            if let Some(choice) = next.filter(|c| c.visible && c.enabled) {
                if choice.kind == "menu" {
                    assert_eq!(choice.checked, Some(false));
                    automation::reveal(None);
                } else {
                    assert!(choice.text.iter().any(|text| text.value == "Multi"));
                }
                choices::click(&mut smoke, choice.rect);
            }
        }
        let screenshot = smoke.screenshot("settled");
        if let Some(image) = screenshot {
            let progress = self.worker.progress.snapshot();
            if target != "preview" {
                assert!(
                    !self.worker.busy(),
                    "settled multi-edit capture still has pending renders"
                );
                assert!(
                    progress.is_none_or(|progress| !progress.running()),
                    "multi-edit progress is still running after all renders settled"
                );
            }
            if target == "multi-eight" {
                (smoke.multi_cached_textures, smoke.multi_cached_scales) = smoke
                    .multi_paths
                    .iter()
                    .take(2)
                    .map(|path| {
                        let frame = self
                            .active_image()
                            .filter(|frame| frame.request.path == *path)
                            .or_else(|| self.photo_layers(path)[0])
                            .unwrap();
                        (
                            std::sync::Arc::downgrade(&frame.texture),
                            frame.artifact.settings.parameters.working_scale,
                        )
                    })
                    .unzip();
            }
            self.smoke_multi_assert(&smoke, target);
            {
                let _artifact = foveonic::diagnostics::scope(
                    foveonic::diagnostics::Category::Scenario,
                    "smoke.artifact.png",
                );
                std::fs::create_dir_all(&smoke.directory).unwrap();
                let bytes: Vec<_> = image
                    .pixels
                    .iter()
                    .flat_map(|pixel| pixel.to_array())
                    .collect();
                image::save_buffer(
                    smoke.directory.join(format!("{target}.png")),
                    &bytes,
                    image.width() as u32,
                    image.height() as u32,
                    image::ColorType::Rgba8,
                )
                .unwrap();
            }
            let photos: Vec<_> = self
                .edit_selection
                .paths()
                .iter()
                .map(|path| {
                    let frame = self
                        .active_image()
                        .filter(|frame| frame.request.path == *path)
                        .or_else(|| self.photo_layers(path)[0]);
                    let cached = smoke.multi_paths.iter().position(|candidate| candidate == path)
                        .and_then(|index| smoke.multi_cached_textures.get(index))
                        .and_then(std::sync::Weak::upgrade);
                    serde_json::json!({"path":path,"requested":self.multi_edit.settings(path),
                    "delivered":frame.map(|frame| &frame.request.settings.recipe),
                    "revision":frame.map(|frame| frame.request.id),
                    "scale":frame.map(|frame| frame.artifact.settings.parameters.working_scale.divisor()),
                    "extent":frame.map(|frame| frame.texture.description().extent),
                    "same_cached_texture":frame.zip(cached.as_ref()).map(|(frame,cached)| std::sync::Arc::ptr_eq(&frame.texture,cached))})
                })
                .collect();
            // The worker publishes memory from the trim after a delivery, so this reading can be one trim early.
            let memory = self.worker.memory_status();
            std::fs::write(smoke.directory.join(format!("{target}.json")),
                serde_json::to_vec_pretty(&serde_json::json!({"target":target,
                    "process_id":std::process::id(),"browser_count":self.browser.processing_selection(self.selected.as_deref()).len(),
                    "active":self.selected,"request_revision":self.view_images.last_request_id(),"worker_busy":self.worker.busy(),
                    "progress_running":progress.map(|progress| progress.running()),"progress_fraction":progress.map(|progress| progress.fraction),
                    "photos":photos,"retained":memory.resources,
                    "over_target_bytes":memory.over_target_bytes,"sweep_group_ms":smoke.multi_sweep_ms,
                    "pick":PICK_TARGETS.contains(&target).then(|| smoke.multi_pick.as_ref().map(|pick| &pick.attempts))})).unwrap()).unwrap();
            smoke.diagnostic_checked(self.active_image(), self.worker.busy());
            smoke.index += 1;
            smoke.awaiting = false;
            smoke.settled_frames = 0;
            if smoke.index < smoke.targets.len() {
                smoke.diagnostic_begin();
                self.smoke_multi_enter(ctx, &mut smoke);
            } else if let Some(seconds) = std::env::var_os("FOVEONIC_GUI_SMOKE_HOLD_SECONDS")
                .and_then(|value| value.to_str().and_then(|value| value.parse::<u64>().ok()))
            {
                smoke.close_at =
                    Some(web_time::Instant::now() + std::time::Duration::from_secs(seconds));
            } else {
                smoke.capture.request_close(ctx);
            }
        } else if !smoke.awaiting && self.smoke_multi_ready(&smoke, target) {
            if target == "multi-choice" && self.smoke_multi_sweep(&mut smoke) {
                smoke.settled_frames = 0;
            } else if target == "multi-eight" && smoke.multi_expected.is_empty() {
                smoke.multi_paths = self.edit_selection.paths().to_vec();
                assert_eq!(
                    smoke.multi_paths.len(),
                    8,
                    "multi-edit smoke needs at least eight photographs"
                );
                for (index, path) in smoke.multi_paths.iter().enumerate() {
                    let mut settings = self.multi_edit.settings(path).unwrap().clone();
                    settings.exposure = index as f32 * 0.1;
                    settings.exposure_auto = false;
                    settings.tone_enabled = true;
                    settings.photographic.tone_method =
                        foveonic::render::PhotographicMethod::Universal;
                    settings.photographic.base_response = if index % 2 == 0 {
                        foveonic::render::BaseResponse::Camera
                    } else {
                        foveonic::render::BaseResponse::Natural
                    };
                    self.smoke_paste(std::slice::from_ref(path), &settings);
                    smoke
                        .multi_expected
                        .push(self.multi_edit.settings(path).unwrap().clone());
                }
                self.submit_photos();
            } else {
                // Let injected input, layout and the last accepted image reach the screen.
                smoke.settled_frames += 1;
                if smoke.settled_frames >= 3 {
                    if LAYOUT_TARGETS.contains(&target) {
                        self.smoke_multi_check_layout(&mut smoke, target);
                    }
                    smoke.awaiting = true;
                    smoke.request_screenshot(ctx, "settled");
                }
            }
        } else {
            smoke.settled_frames = 0;
        }
        ctx.request_repaint_after(std::time::Duration::from_millis(25));
        self.smoke = Some(smoke);
    }

    fn smoke_multi_check_layout(&self, smoke: &mut Smoke, target: &str) {
        let snapshot = crate::automation::snapshot().expect("multi smoke observes controls");
        let top = snapshot
            .controls
            .iter()
            .find(|control| control.label == "Exposure" && control.visible)
            .unwrap_or_else(|| panic!("{target}: the Exposure row is not visible"))
            .slider[1];
        let first = *smoke.multi_exposure_top.get_or_insert(top);
        assert_eq!(
            top,
            first,
            "{target}: the editing controls moved with {} editing photos",
            self.edit_selection.paths().len()
        );
    }

    fn smoke_multi_ready(&mut self, smoke: &Smoke, target: &str) -> bool {
        if target == "preview" {
            return self
                .selected
                .as_ref()
                .is_some_and(|path| self.browser.thumbnail(path).is_some());
        }
        if target == "multi-open" {
            return !self.folder_loader.loading()
                && self.browser.import_mode
                && self.selection_loaded()
                && !self.worker.busy();
        }
        if !smoke.direct_events.is_empty() || self.worker.busy() {
            return false;
        }
        if PICK_TARGETS.contains(&target)
            && !smoke.multi_pick.as_ref().is_some_and(|pick| pick.reached)
        {
            return false;
        }
        if target == "final" {
            return self
                .active_image()
                .is_some_and(|frame| self.selected.as_ref() == Some(&frame.request.path));
        }
        if target == "multi-crop-reset" {
            // egui counts the preceding menu click towards a triple click across widgets.
            let delay = self
                .context
                .options(|o| o.input_options.max_double_click_delay);
            if self
                .context
                .input(|i| f64::from(i.pointer.time_since_last_click()))
                < 2. * delay
            {
                return false;
            }
        }
        if target.starts_with("multi-empty") {
            return self.edit_selection.paths().is_empty();
        }
        if target.starts_with("multi-crop") {
            let framed = target != "multi-crop-done";
            return !automation::revealing()
                && self.edit_selection.paths().len() == 2
                && self.viewport_selection.iter().all(|path| {
                    self.photo_layers(path)[0].is_some_and(|frame| {
                        frame.request.framing_preview == framed
                            && self.multi_edit.settings(path).is_some_and(|settings| {
                                frame.request.settings.recipe.crop == settings.crop
                                    && frame.request.settings.recipe.rotation == settings.rotation
                            })
                    })
                });
        }
        let count = match target {
            "multi-replace" | "multi-switch-a" | "multi-switch-b" | "multi-remove"
            | "multi-before" | "multi-current" => 1,
            "multi-option" | "multi-option-a" | "multi-relative" | "multi-option-return" => 2,
            _ => 8,
        };
        if self.edit_selection.paths().len() != count {
            return false;
        }
        if target == "multi-before" {
            return self
                .active_image()
                .is_some_and(|frame| frame.request.rendition == crate::editor::Rendition::Camera);
        }
        if !self.multi_edit.defaults_prepared() {
            return false;
        }
        self.edit_selection.paths().iter().all(|path| {
            let frame = self
                .active_image()
                .filter(|frame| {
                    frame.request.path == *path
                        && frame.request.rendition == crate::editor::Rendition::Current
                })
                .or_else(|| self.photo_layers(path)[0]);
            let expected = if PICK_TARGETS.contains(&target) {
                self.multi_edit.settings(path)
            } else {
                smoke
                    .multi_paths
                    .iter()
                    .position(|candidate| candidate == path)
                    .map(|index| &smoke.multi_expected[index])
            };
            frame.is_some_and(|frame| {
                expected.is_none_or(|expected| {
                    self.preferences
                        .value
                        .renders_edits(&frame.request.settings, expected)
                }) && frame.processing_quality() == self.preferences.value.processing_quality
                    && frame.artifact.settings.parameters.working_scale.divisor()
                        <= self
                            .preview_scale_for(path, self.preferences.value.processing_quality)
                            .map_or(0, |scale| scale.divisor())
            })
        })
    }

    fn smoke_multi_assert(&self, smoke: &Smoke, target: &str) {
        if target == "multi-eight" {
            for path in &smoke.multi_paths {
                let frame = self
                    .active_image()
                    .filter(|frame| frame.request.path == *path)
                    .or_else(|| self.photo_layers(path)[0])
                    .unwrap();
                assert_eq!(
                    frame.processing_quality(),
                    self.preferences.value.processing_quality
                );
                let bound = super::automatic_scale_bound(
                    frame,
                    self.viewports.view(Some(path)),
                    self.preferences.value.processing_quality,
                    self.context.pixels_per_point(),
                )
                .unwrap();
                assert!(
                    frame.artifact.settings.parameters.working_scale.divisor() <= bound.divisor(),
                    "multi-photo preview is coarser than physical display demand"
                );
            }
        }
        if target.starts_with("multi-empty") {
            assert!(self.edit_selection.paths().is_empty());
            let expected = if target == "multi-empty-crop" {
                crate::photo_tools::Tool::Crop
            } else {
                crate::photo_tools::Tool::Rotate
            };
            assert_eq!(crate::photo_tools::selected(&self.context), expected);
            for (path, recipe) in smoke.multi_paths.iter().zip(&smoke.multi_expected) {
                assert!(self.frames(path));
                assert_eq!(self.multi_edit.settings(path), Some(recipe));
            }
        }
        if target.starts_with("multi-crop") {
            assert_eq!(self.edit_selection.paths(), &smoke.multi_paths[..2]);
            assert_eq!(self.selected.as_ref(), smoke.multi_paths.get(1));
            assert_eq!(self.viewport_selection.len(), 8);
            if target != "multi-crop" && target != "multi-crop-done" {
                assert_eq!(self.comparison_layout.tile_rects(), smoke.multi_tiles);
            }
            let outside = &smoke.multi_paths[2];
            for (index, path) in smoke.multi_paths.iter().enumerate() {
                assert_eq!(self.frames(path), target != "multi-crop-done");
                let mut expected = smoke.multi_expected[index].clone();
                let actual = self.multi_edit.settings(path).unwrap();
                if path == outside && target != "multi-crop-done" {
                    expected.crop.aspect = Aspect::Unconstrained;
                    if target != "multi-crop" {
                        let [width, _] = self.camera_extent(path).unwrap();
                        let right = actual.crop.bounds[2];
                        assert!((right - f64::from(RIGHT_EDGE)).abs() <= 1. / f64::from(width));
                        expected.crop.bounds[2] = right;
                    }
                }
                if index < 2 {
                    match target {
                        "multi-crop" | "multi-crop-one" if index == 0 => {
                            expected.rotation.turns = 1;
                            expected.crop.bounds = FIRST_CROP;
                            expected.crop.aspect = Aspect::Unconstrained;
                        }
                        "multi-crop-turn" => {
                            expected.rotation.turns = if index == 0 { 2 } else { 1 };
                            if index == 0 {
                                expected.crop.bounds = [0.125, 0.125, 0.75, 0.75];
                                expected.crop.aspect = Aspect::Unconstrained;
                            }
                        }
                        "multi-crop-rotation-reset" if index == 0 => {
                            expected.crop.bounds = [0.25, 0.25, 0.875, 0.875];
                            expected.crop.aspect = Aspect::Unconstrained;
                        }
                        "multi-crop-square" => {
                            let [l, t, r, b] =
                                actual.crop.pixels(self.camera_extent(path).unwrap());
                            assert!((r - l).abs_diff(b - t) <= 1);
                            expected.crop.aspect = Aspect::Ratio([1., 1.]);
                            expected.crop.bounds = actual.crop.bounds;
                        }
                        _ => {}
                    }
                }
                assert_eq!(actual, &expected, "{target} {}", path.display());
            }
        }
        if target.starts_with("multi-") && target != "multi-open" {
            assert!(
                self.browser.import_mode,
                "multi-edit smoke must keep Import's memory-only policy"
            );
        }
        if matches!(
            target,
            "multi-replace" | "multi-switch-a" | "multi-remove" | "multi-before" | "multi-current"
        ) {
            assert_eq!(self.edit_selection.paths(), &smoke.multi_paths[..1]);
            assert_eq!(self.selected.as_ref(), smoke.multi_paths.first());
        }
        if target == "multi-switch-b" {
            assert_eq!(self.edit_selection.paths(), &smoke.multi_paths[1..2]);
            assert_eq!(self.selected.as_ref(), smoke.multi_paths.get(1));
        }
        if matches!(
            target,
            "multi-option" | "multi-option-a" | "multi-relative" | "multi-option-return"
        ) {
            assert_eq!(self.edit_selection.paths(), &smoke.multi_paths[..2]);
        }
        if matches!(
            target,
            "multi-replace"
                | "multi-option"
                | "multi-switch-a"
                | "multi-switch-b"
                | "multi-option-a"
        ) {
            for path in self.edit_selection.paths() {
                let index = smoke
                    .multi_paths
                    .iter()
                    .position(|candidate| candidate == path)
                    .unwrap();
                let cached = &smoke.multi_cached_textures[index];
                let cached = cached
                    .upgrade()
                    .expect("unchanged overview texture was discarded");
                let frame = self
                    .active_image()
                    .filter(|frame| frame.request.path == *path)
                    .or_else(|| self.photo_layers(path)[0])
                    .unwrap();
                assert_eq!(
                    frame.artifact.settings.parameters.working_scale, smoke.multi_cached_scales[index],
                    "selecting an unchanged overview photo changed its working scale: target={target}, path={}, scale={:?}, zoom={:?}, explicit_zoom={}, rectangles={:?}, task={}, task_revision={}, purpose={}, app_revision={}, requested_scale={:?}",
                    path.display(),
                    self.preview_scale_for(path, self.preferences.value.processing_quality),
                    self.viewports.view(Some(path)).zoom_percent(self.context.pixels_per_point()),
                    self.viewports.view(Some(path)).explicit_zoom(),
                    self.viewports.view(Some(path)).image_rectangles(),
                    frame.diagnostic_task.id,
                    frame.diagnostic_task.revision,
                    frame.diagnostic_task.purpose,
                    self.view_images.last_request_id(),
                    frame.request.settings.parameters.working_scale,
                );
                assert!(
                    std::sync::Arc::ptr_eq(&cached, &frame.texture),
                    "selecting an unchanged overview photo replaced its cached image"
                );
            }
        }
        if matches!(target, "multi-shift" | "multi-space" | "multi-choice")
            || PICK_TARGETS.contains(&target)
        {
            assert_eq!(self.edit_selection.paths(), smoke.multi_paths);
        }
        if PICK_TARGETS.contains(&target) {
            assert!(
                smoke.multi_pick.as_ref().is_some_and(|pick| pick.reached),
                "{target} did not reach every editing photo"
            );
        }
        if matches!(target, "multi-remove" | "multi-before" | "multi-current") {
            assert_eq!(
                self.sidecars.requested_settings(&smoke.multi_paths[1]),
                Some(&smoke.multi_expected[1]),
                "removing another target or showing Before lost its latest edits"
            );
        }
        if target == "multi-choice" {
            for path in &smoke.multi_paths {
                assert_eq!(
                    self.multi_edit
                        .settings(path)
                        .unwrap()
                        .photographic
                        .base_response,
                    foveonic::render::BaseResponse::Natural
                );
            }
        }
        if target == "multi-space" {
            assert_eq!(
                crate::photo_tools::selected(&self.context),
                crate::photo_tools::Tool::Pointer
            );
        }
    }

    fn smoke_multi_enter(&mut self, ctx: &egui::Context, smoke: &mut Smoke) {
        let target = smoke.targets[smoke.index];
        match target {
            "final" => {}
            "multi-open" => {
                let folder = self.selected.as_ref().unwrap().parent().unwrap().to_owned();
                self.open(folder, crate::preferences::FolderMode::Import);
            }
            "multi-eight" => {
                self.preferences.value.multi_edit_limit = 8;
                // The navigator and scopes stay open: the layout check needs them.
                self.preferences.value.collapsed = [Section::Metadata].into();
                self.preferences
                    .value
                    .editing_sections
                    .retain(|section| *section != crate::preferences::EditingSection::Tone);
                self.preferences
                    .value
                    .editing_sections
                    .insert(0, crate::preferences::EditingSection::Tone);
                crate::photo_tools::pointer(ctx);
                self.browser.set_actions(vec![(
                    crate::shortcuts::BrowserAction::SelectAll,
                    egui::Modifiers::COMMAND,
                )]);
            }
            "multi-replace" | "multi-switch-a" => {
                self.smoke_multi_click(ctx, smoke, 0, egui::Modifiers::NONE)
            }
            "multi-switch-b" => self.smoke_multi_click(ctx, smoke, 1, egui::Modifiers::NONE),
            "multi-option-a" => self.smoke_multi_click(ctx, smoke, 0, egui::Modifiers::ALT),
            "multi-option" | "multi-option-return" => {
                self.smoke_multi_click(ctx, smoke, 1, egui::Modifiers::ALT)
            }
            "multi-relative" | "multi-remove" => {
                let direction = if target == "multi-relative" {
                    slider::Direction::Forward
                } else {
                    slider::Direction::Backward
                };
                smoke.multi_drag = Some(
                    slider::Drag::start(
                        self,
                        "/exposure",
                        6,
                        0.1,
                        true,
                        slider::Pattern::Forward,
                        direction,
                        &mut smoke.direct_events,
                    )
                    .expect("Exposure is visible for both editing targets"),
                );
            }
            "multi-crop" => {
                let first = &smoke.multi_paths[0];
                let outside = &smoke.multi_paths[2];
                for path in [first, outside] {
                    let mut recipe = self.multi_edit.settings(path).unwrap().clone();
                    recipe.crop.aspect = Aspect::Unconstrained;
                    if path == first {
                        recipe.crop.bounds = FIRST_CROP;
                        recipe.rotation.turns = 1;
                    }
                    self.smoke_paste(std::slice::from_ref(path), &recipe);
                }
                smoke
                    .direct_events
                    .push_back(key(egui::Key::C, egui::Modifiers::NONE));
            }
            "multi-crop-one" => {
                smoke.multi_tiles = self.comparison_layout.tile_rects();
                let outside = &smoke.multi_paths[2];
                let view = self.viewports.view(Some(outside));
                let start = view.image_rectangles().unwrap().1.right_center() - egui::vec2(2., 0.);
                let end = view.position_at_uv([RIGHT_EDGE, 0.5]).unwrap();
                smoke.direct_events.extend([
                    vec![egui::Event::PointerMoved(start), pointer(start, true)],
                    vec![egui::Event::PointerMoved(end)],
                    vec![pointer(end, false)],
                ]);
            }
            "multi-crop-turn" => smoke
                .direct_events
                .push_back(key(egui::Key::ArrowRight, egui::Modifiers::COMMAND)),
            "multi-crop-rotation-reset" | "multi-crop-square" | "multi-crop-reset" => {
                let label = if target == "multi-crop-rotation-reset" {
                    "Rotate options"
                } else {
                    "Crop options"
                };
                let snapshot = automation::snapshot().unwrap();
                let button = snapshot
                    .buttons
                    .iter()
                    .find(|b| b.label == label && b.enabled)
                    .unwrap();
                automation::reveal(Some(label));
                choices::click(smoke, button.rect);
            }
            "multi-crop-done" => {
                let outside = &smoke.multi_paths[2];
                let point = self
                    .viewports
                    .view(Some(outside))
                    .position_at_uv([0.2, 0.5])
                    .unwrap();
                for pressed in [true, false, true, false] {
                    smoke.direct_events.push_back(vec![
                        egui::Event::PointerMoved(point),
                        pointer(point, pressed),
                    ]);
                }
                smoke
                    .direct_events
                    .push_back(key(egui::Key::V, egui::Modifiers::NONE));
            }
            "multi-before" => self.toggle_before(crate::editor::Rendition::Camera),
            "multi-current" => self.toggle_before(crate::editor::Rendition::Camera),
            "multi-empty-crop" => {
                for index in [0, 1] {
                    self.smoke_multi_click(ctx, smoke, index, egui::Modifiers::ALT);
                }
                // The click applies at the start of the next frame, after shortcut capture.
                smoke.direct_events.push_back(vec![]);
                smoke
                    .direct_events
                    .push_back(key(egui::Key::C, egui::Modifiers::NONE));
            }
            "multi-empty-rotate" => {
                smoke
                    .direct_events
                    .push_back(key(egui::Key::R, egui::Modifiers::NONE));
                smoke
                    .direct_events
                    .push_back(key(egui::Key::ArrowLeft, egui::Modifiers::COMMAND));
                smoke
                    .direct_events
                    .push_back(key(egui::Key::D, egui::Modifiers::NONE));
            }
            "multi-shift" => {
                smoke
                    .direct_events
                    .push_back(key(egui::Key::V, egui::Modifiers::NONE));
                // Shift follows the drawn tile order, which can differ from
                // browser order when photographs have different aspect ratios.
                assert_eq!(smoke.multi_paths.len(), 8);
                let (first, last) = self.smoke_visual_range(&smoke.multi_paths);
                self.smoke_multi_click(ctx, smoke, first, egui::Modifiers::NONE);
                self.smoke_multi_click(ctx, smoke, last, egui::Modifiers::SHIFT);
            }
            "multi-space" => {
                crate::photo_tools::pointer(ctx);
                let pos = self
                    .viewports
                    .view(Some(&smoke.multi_paths[1]))
                    .response()
                    .expect("Space-click tile is drawn")
                    .rect
                    .center();
                smoke
                    .direct_events
                    .push_back(vec![egui::Event::PointerMoved(pos), space_key(true)]);
                self.smoke_multi_click(ctx, smoke, 1, egui::Modifiers::NONE);
                smoke.direct_events.push_back(vec![space_key(false)]);
            }
            "multi-white-balance" | "multi-dehaze" | "multi-color" => {
                self.smoke_multi_pick(ctx, smoke, target, 0)
            }
            "multi-choice" => {
                crate::photo_tools::pointer(ctx);
                for (expected, path) in smoke.multi_expected.iter_mut().zip(&smoke.multi_paths) {
                    *expected = self.multi_edit.settings(path).unwrap().clone();
                    expected.photographic.base_response = foveonic::render::BaseResponse::Natural;
                }
                automation::reveal(Some(ADAPTIVE));
            }
            _ => unreachable!("unknown multi-edit smoke step"),
        }
    }

    /// Arm the step's pick tool and hover a displayed editing photo that is not
    /// the active one at the `point`th sample point. The press and release follow
    /// once the cursor is checked.
    fn smoke_multi_pick(
        &mut self,
        ctx: &egui::Context,
        smoke: &mut Smoke,
        target: &str,
        point: usize,
    ) {
        crate::photo_tools::pointer(ctx);
        match target {
            "multi-white-balance" => crate::editor::white_balance::toggle(ctx),
            "multi-dehaze" => crate::editor::dehaze::toggle(ctx),
            _ => crate::editor::direct_color::toggle(ctx),
        }
        let path = self
            .viewport_selection
            .iter()
            .find(|path| {
                self.edit_selection.contains(path) && self.selected.as_ref() != Some(*path)
            })
            .expect("a pick step needs a displayed editing photo besides the active one")
            .clone();
        let position = self
            .viewports
            .view(Some(&path))
            .position_at_uv(PICK_POINTS[point])
            .unwrap();
        let attempts = smoke
            .multi_pick
            .take()
            .map(|pick| pick.attempts)
            .unwrap_or_default();
        smoke.multi_pick = Some(Pick {
            point,
            photo: path,
            before: smoke
                .multi_paths
                .iter()
                .map(|path| self.multi_edit.settings(path).unwrap().clone())
                .collect(),
            error_before: self.activity.last_error().map(ToOwned::to_owned),
            quiet_frames: 0,
            reached: false,
            attempts,
        });
        let button = |pos, pressed| {
            vec![egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            }]
        };
        smoke
            .direct_events
            .push_back(vec![egui::Event::PointerMoved(position)]);
        smoke.multi_pick_events = Some(if target == "multi-color" {
            let end = position + egui::vec2(60., -60.);
            vec![
                button(position, true),
                vec![egui::Event::PointerMoved(end)],
                button(end, false),
            ]
        } else {
            vec![button(position, true), button(position, false)]
        });
    }

    /// After the hover frame draws, check it shows the pick cursor over the
    /// photo, then send the press and release.
    pub(crate) fn smoke_multi_check_pick_cursor(&mut self, ctx: &egui::Context) {
        let Some(smoke) = self.smoke.as_mut() else {
            return;
        };
        if !smoke.direct_events.is_empty() {
            return;
        }
        let Some(events) = smoke.multi_pick_events.take() else {
            return;
        };
        assert_eq!(
            ctx.output(|output| output.cursor_icon),
            egui::CursorIcon::Crosshair,
            "an armed pick tool shows its cursor over an editing photo that is not active"
        );
        smoke.direct_events.extend(events);
    }

    /// Once a pick's gesture and sample have finished, decide its outcome: it
    /// reached every editing photo, or its sample was unusable and the next
    /// sample point is tried, or it failed with its evidence.
    fn smoke_multi_pick_outcome(&mut self, ctx: &egui::Context, smoke: &mut Smoke, target: &str) {
        let busy = crate::editor::white_balance::pending(ctx)
            || crate::editor::dehaze::pending(ctx)
            || crate::editor::direct_color::dragging(ctx);
        let Some(pick) = smoke.multi_pick.as_mut() else {
            return;
        };
        if pick.reached
            || smoke.multi_pick_events.is_some()
            || !smoke.direct_events.is_empty()
            || busy
        {
            pick.quiet_frames = 0;
            return;
        }
        // The last event arrives in this frame's input and is drawn after this check.
        pick.quiet_frames += 1;
        if pick.quiet_frames < PICK_QUIET_FRAMES {
            return;
        }
        let after: Vec<_> = smoke
            .multi_paths
            .iter()
            .map(|path| self.multi_edit.settings(path).unwrap().clone())
            .collect();
        let clicked = smoke
            .multi_paths
            .iter()
            .position(|path| *path == pick.photo)
            .unwrap();
        let error = self
            .activity
            .last_error()
            .filter(|error| Some(*error) != pick.error_before.as_deref());
        let evidence = serde_json::json!({
            "point": PICK_POINTS[pick.point],
            "photo": pick.photo,
            "error": error,
            "tool": format!("{:?}", crate::photo_tools::selected(ctx)),
            "weights": (target == "multi-color")
                .then(|| crate::editor::direct_color::selection(ctx).1),
            "photos": smoke.multi_paths.iter().zip(&pick.before).zip(&after)
                .map(|((path, before), after)| serde_json::json!({
                    "path": path,
                    "before": pick_field(target, before),
                    "after": pick_field(target, after),
                }))
                .collect::<Vec<_>>(),
        });
        pick.attempts.push(evidence.clone());
        if pick_field(target, &pick.before[clicked]) == pick_field(target, &after[clicked]) {
            let next = pick.point + 1;
            assert!(
                next < PICK_POINTS.len(),
                "{target}: no sample point changed the clicked photo, so the samples were unusable. Attempts: {:#}",
                serde_json::Value::from(pick.attempts.clone())
            );
            self.smoke_multi_pick(ctx, smoke, target, next);
            return;
        }
        let reached = if target == "multi-color" {
            // A short drag from these photos' values stays inside the limits, so
            // each photo moves by the clicked photo's offset.
            let offset = |index: usize| band_offsets(&pick.before[index], &after[index]);
            (0..after.len()).all(|index| {
                offset(index)
                    .iter()
                    .zip(offset(clicked))
                    .all(|(value, clicked)| (value - clicked).abs() < PICK_TOLERANCE)
            })
        } else {
            let picked = pick_field(target, &after[clicked]);
            after
                .iter()
                .all(|settings| pick_field(target, settings) == picked)
        };
        assert!(
            reached,
            "{target}: the pick changed {} but not every editing photo by the same amount: {evidence:#}",
            pick.photo.display()
        );
        assert_eq!(
            crate::photo_tools::selected(ctx),
            crate::photo_tools::Tool::Pointer,
            "{target}: the tool stays armed after its pick: {evidence:#}"
        );
        pick.reached = true;
    }

    pub(super) fn smoke_visual_range(&self, paths: &[std::path::PathBuf]) -> (usize, usize) {
        let mut tiles: Vec<_> = paths
            .iter()
            .enumerate()
            .map(|(index, path)| {
                let rect = self
                    .viewports
                    .view(Some(path))
                    .response()
                    .expect("range-selection tile is drawn")
                    .rect;
                (index, rect)
            })
            .collect();
        tiles.sort_by(|(_, a), (_, b)| {
            a.top()
                .total_cmp(&b.top())
                .then_with(|| a.left().total_cmp(&b.left()))
        });
        (tiles.first().unwrap().0, tiles.last().unwrap().0)
    }

    pub(super) fn smoke_multi_click(
        &self,
        ctx: &egui::Context,
        smoke: &mut Smoke,
        index: usize,
        modifiers: egui::Modifiers,
    ) {
        let path = &smoke.multi_paths[index];
        let response = ctx
            .read_response(self.viewports.view(Some(path)).id())
            .unwrap_or_else(|| panic!("comparison tile is not visible: {}", path.display()));
        let pos = response.rect.center();
        foveonic::diagnostics::event(
            foveonic::diagnostics::Category::Scenario,
            "scenario.pointer_click",
            |fields| {
                fields
                    .str("source", &path.to_string_lossy())
                    .u64("photo", foveonic::diagnostics::photo_id(path))
                    .f64("x", pos.x as f64)
                    .f64("y", pos.y as f64)
                    .bool("alt", modifiers.alt)
                    .bool("shift", modifiers.shift);
            },
        );
        smoke.direct_events.extend([true, false].map(|pressed| {
            vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers,
                },
            ]
        }));
    }

    fn smoke_multi_sweep(&mut self, smoke: &mut Smoke) -> bool {
        if let Some(started) = smoke.multi_sweep_started.take() {
            smoke
                .multi_sweep_ms
                .push(started.elapsed().as_secs_f64() * 1000.);
        }
        if smoke.multi_sweep_ms.len() >= smoke.multi_sweep_groups {
            return false;
        }
        use crate::multi_edit_controls::{Edit, Mapping, NumberChange};
        let started = web_time::Instant::now();
        let edit = Edit::Number {
            pointer: "/exposure".into(),
            change: NumberChange::Relative(0.01),
            range: [-4., 4.],
            mapping: Mapping::Identity,
        };
        assert!(
            self.edit_editing(&crate::multi_edit_runtime::Change::Fields(vec![edit])),
            "multi-edit sweep reached the exposure limit"
        );
        for (index, path) in smoke.multi_paths.iter().enumerate() {
            smoke.multi_expected[index] = self.multi_edit.settings(path).unwrap().clone();
        }
        self.submit_photos();
        smoke.multi_sweep_started = Some(started);
        true
    }
}

fn pointer(pos: egui::Pos2, pressed: bool) -> egui::Event {
    egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    }
}

fn key(key: egui::Key, modifiers: egui::Modifiers) -> Vec<egui::Event> {
    [true, false]
        .map(|pressed| egui::Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers,
        })
        .into()
}

fn space_key(pressed: bool) -> egui::Event {
    egui::Event::Key {
        key: egui::Key::Space,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers: Default::default(),
    }
}
