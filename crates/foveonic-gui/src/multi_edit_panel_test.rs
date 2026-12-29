//! Checks that the editing panel's controls reach every editing photo through edits.

use super::*;
use crate::preferences::EditingSection;
use crate::DiscardTextures as _;
use eframe::egui;

const PANEL_SIZE: egui::Vec2 = egui::vec2(600., 4000.);

/// The editing photos, drawn and edited the way the app does each frame.
struct Panel {
    ctx: egui::Context,
    runtime: Runtime,
    focus: usize,
    show_tiles: bool,
    records: BTreeMap<PathBuf, Arc<Metadata>>,
    sidecars: sidecars::Session,
    range_preview: Option<usize>,
    time: f64,
    output: egui::FullOutput,
    batches: Vec<Vec<PathBuf>>,
    kept: Vec<Kept>,
    actions: Vec<crate::editor::Action>,
    library: foveonic::shared_settings::Library,
}

fn path(index: usize) -> PathBuf {
    PathBuf::from(["a.x3f", "b.x3f", "c.x3f", "d.x3f"][index])
}

fn metadata(model: &str, compensation: &str) -> Metadata {
    use foveonic::source::PropertyList;
    let mut metadata = crate::metadata::test_metadata(
        [
            ("CAMMODEL".into(), model.into()),
            ("EXPCOMP".into(), compensation.into()),
        ]
        .into(),
    );
    if model == "SIGMA sd Quattro" {
        let supported = crate::controls::tests::quattro_panel_metadata();
        metadata.record.extent = supported.record.extent;
        metadata.calibration = supported.calibration;
    }
    for (list, names) in [
        ("WhiteBalanceGains", ["Sunlight", "Shade"]),
        ("ColorModeCompensations", ["Standard", "Vivid"]),
    ] {
        let entries = names.map(|name| (name.to_owned(), name.to_lowercase()));
        metadata
            .calibration
            .lists
            .insert(list.into(), PropertyList::new(entries.to_vec()).unwrap());
    }
    // The record names the camera's choices when the metadata is described.
    let calibration = std::mem::take(&mut metadata.calibration);
    metadata.calibrated(calibration)
}

/// Merrill photos with every switch and checkbox on, differing in unrelated values.
fn photos() -> [Recipe; 2] {
    let mut a = Recipe::new("Sunlight", "Standard");
    a.noise.enabled = true;
    a.detail.restoration.enabled = true;
    a.noise.speckles.enabled = true;
    a.highlight_restoration = true;

    a.noise.banding.row_correction = true;
    a.noise.banding.enabled = true;
    a.noise.banding.method = foveonic::render::MerrillBandingMethod::Reference;
    let mut b = a.clone();
    a.exposure = 0.5;
    b.exposure = -0.3;
    b.tone.contrast = 0.4;
    [a, b]
}

impl Panel {
    fn new(settings: [Recipe; 2]) -> Self {
        Self::with_models(settings, ["SIGMA DP2 Merrill"; 2])
    }
    fn with_models<const N: usize>(settings: [Recipe; N], models: [&str; N]) -> Self {
        let ctx = egui::Context::default();
        crate::widgets::install_style(&ctx);
        let mut sidecars = sidecars::Session::new(
            ctx.clone(),
            false,
            Arc::new(foveonic::disk_cache::Cache::new()),
        );
        sidecars.set_memory_only(true);
        let runtime = Runtime::rendered(settings.into_iter().zip(models).enumerate().map(
            |(index, (settings, model))| {
                let mut numeric = settings.clone();
                numeric.detail.sharpening.camera_amount =
                    numeric.detail.sharpening.camera_amount.or(Some(0.3));

                let metadata = Some(Arc::new(metadata(model, &format!("-{}", index + 1))));
                let numeric = foveonic::render::numeric_settings(
                    &numeric,
                    metadata.as_ref().map(|m| &m.record),
                    None,
                );
                (path(index), settings, numeric, metadata)
            },
        ));
        let mut panel = Self {
            focus: 0,
            show_tiles: false,
            records: runtime
                .editing_paths
                .iter()
                .map(|p| (p.clone(), runtime.metadata(p).unwrap()))
                .collect(),
            ctx,
            runtime,
            sidecars,
            range_preview: None,
            time: 0.,
            output: Default::default(),
            batches: Vec::new(),
            kept: Vec::new(),
            actions: Default::default(),
            library: Default::default(),
        };
        panel.frame(vec![]);
        panel
    }

    fn settings(&self, index: usize) -> Recipe {
        self.runtime.settings(&path(index)).unwrap().clone()
    }

    fn saved(&self, index: usize) -> Option<&Recipe> {
        self.sidecars.requested_settings(&path(index))
    }

    /// Draw one frame of the panel and apply its edits to the editing photos.
    fn frame(&mut self, events: Vec<egui::Event>) {
        self.window_frame(events, true);
    }

    fn window_frame(&mut self, events: Vec<egui::Event>, focused: bool) {
        self.time += 0.1;
        let Self {
            focus,
            show_tiles,
            records,
            ctx,
            runtime,
            sidecars,
            range_preview,
            time,
            kept,
            batches,
            actions,
            library,
            ..
        } = self;
        let mut input = egui::RawInput {
            focused,
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, PANEL_SIZE)),
            time: Some(*time),
            events,
            ..Default::default()
        };
        runtime.begin_input(ctx, &mut input, sidecars);
        for key in crate::shortcuts::capture(
            ctx,
            &mut input,
            crate::shortcuts::Availability {
                browser: true,
                import: false,
                settings: runtime.ready(),
                viewport_hovered: false,
                framing_active: false,
            },
        ) {
            if matches!(key.action, crate::shortcuts::Action::ExitTool) {
                crate::photo_tools::escape(ctx);
            }
        }
        self.output = ctx
            .run_ui(input, |ui| {
                crate::automation::begin_frame(ctx);
                let focused = path(*focus);
                let metadata = runtime.metadata(&focused);
                let summary = records.get(&focused).map(|m| &m.record);
                runtime.begin_panel(ctx, &|p| records.get(p).map(|m| &m.record));
                egui::CentralPanel::default().show(ui, |ui| {
                    crate::controls::processing(
                        ui,
                        range_preview,
                        metadata.as_deref(),
                        Some(summary.map_or(Summary::Unreadable, Summary::Read)),
                        &mut EditingSection::ALL.to_vec(),
                        library,
                    );
                });
                batches.clear();
                actions.clear();
                for action in multi_edit_controls::finish_panel(ctx) {
                    actions.push(action.clone());
                    let crate::editor::Action::Fields {
                        paths,
                        edits,
                        interaction,
                    } = action
                    else {
                        continue;
                    };
                    batches.push(paths.clone());
                    kept.extend(
                        runtime
                            .change(
                                interaction,
                                &paths,
                                &Change::Fields(edits),
                                &|path| records.get(path).map(|m| &m.record),
                                sidecars,
                            )
                            .kept,
                    );
                }
                if *show_tiles || crate::mixer::response(ctx).is_some() {
                    adjustment_reset::paint_tiles(ui, runtime);
                }
            })
            .discard_textures();
        runtime.end_input(ctx, sidecars);
    }

    fn texts(&self, label: &str) -> Vec<egui::Pos2> {
        self.output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.job.text == label => {
                    Some(text.pos + text.galley.size() * 0.5)
                }
                _ => None,
            })
            .collect()
    }

    fn sharpening_tracks(&self) -> Vec<egui::Pos2> {
        let header = self.texts("Sharpening")[0];
        let next = self.texts("Dehaze").first().map_or(PANEL_SIZE.y, |p| p.y);
        self.texts("Amount")
            .into_iter()
            .filter(|p| p.y > header.y && p.y < next)
            .map(|p| egui::pos2(PANEL_SIZE.x - 150., p.y))
            .collect()
    }

    fn click(&mut self, pos: egui::Pos2) {
        // A second apart, so consecutive clicks are never a double-click.
        self.time += 1.;
        let button = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        self.frame(vec![egui::Event::PointerMoved(pos), button(true)]);
        self.frame(vec![button(false)]);
    }

    /// Click with Command on macOS, or Ctrl elsewhere, held.
    fn command_click(&mut self, pos: egui::Pos2) {
        self.time += 1.;
        let button = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::COMMAND,
        };
        self.frame(vec![
            egui::Event::ModifiersChanged(egui::Modifiers::COMMAND),
            egui::Event::PointerMoved(pos),
            button(true),
        ]);
        self.frame(vec![button(false)]);
        self.frame(vec![egui::Event::ModifiersChanged(egui::Modifiers::NONE)]);
    }

    /// Automatic marks drawn on the row at height `y`.
    fn marks(&self, y: f32) -> usize {
        self.output
            .shapes
            .iter()
            .filter(|shape| {
                matches!(&shape.shape, egui::Shape::LineSegment { points, stroke }
                    if points[0].x == points[1].x
                        && stroke.width == foveonic_widgets::AUTOMATIC_MARK_WIDTH
                        && (points[0].lerp(points[1], 0.5).y - y).abs() < 3.)
            })
            .count()
    }
}

#[test]
fn switches_and_checkboxes_reach_every_editing_photo() {
    type Toggle = fn(&mut Recipe);
    let cases: [(&str, bool, Toggle); 10] = [
        ("Tone", false, |s| s.tone_enabled = !s.tone_enabled),
        ("Saturation", false, |s| {
            s.saturation_enabled = !s.saturation_enabled
        }),
        ("Color Range", false, |s| {
            s.color_editor_enabled = !s.color_editor_enabled
        }),
        ("Sharpening", false, |s| {
            s.detail.sharpening.enabled = !s.detail.sharpening.enabled
        }),
        ("Noise", false, |s| s.noise.enabled = !s.noise.enabled),
        ("Detail", false, |s| {
            s.detail.restoration.enabled = !s.detail.restoration.enabled
        }),
        ("Speckles", false, |s| {
            s.noise.speckles.enabled = !s.noise.speckles.enabled
        }),
        // The Tone section's Highlights row comes first.
        ("Highlights", true, |s| {
            s.highlight_restoration = !s.highlight_restoration
        }),
        ("Correct row offsets", false, |s| {
            s.noise.banding.row_correction = !s.noise.banding.row_correction
        }),
        ("Banding", false, |s| {
            s.noise.banding.enabled = !s.noise.banding.enabled
        }),
    ];
    for (label, last, toggle) in cases {
        let original = photos();
        let mut panel = Panel::new(original.clone());
        let texts = panel.texts(label);
        let point = if last { texts.last() } else { texts.first() };
        panel.click(*point.unwrap_or_else(|| panic!("{label} is drawn")));
        for (index, mut expected) in original.into_iter().enumerate() {
            toggle(&mut expected);
            assert_eq!(panel.settings(index), expected, "{label}, photo {index}");
            assert_eq!(
                panel.saved(index),
                Some(&expected),
                "{label}, photo {index}"
            );
        }
    }
}

#[test]
fn a_white_balance_choice_keeps_each_photos_offsets() {
    let mut original = photos();
    original[1].white_balance_bias.warmth = 0.4;
    original[1].white_balance_bias.tint = -0.2;
    let mut panel = Panel::new(original.clone());
    let mode = panel.texts("Mode")[0];
    let current = *panel
        .texts("Sunlight")
        .iter()
        .find(|point| (point.y - mode.y).abs() < 2.)
        .unwrap();
    panel.click(current);
    panel.frame(vec![]);
    let shade = panel.texts("Shade")[0];
    panel.click(shade);
    for (index, mut expected) in original.into_iter().enumerate() {
        expected.white_balance = "Shade".into();
        assert_eq!(panel.settings(index), expected);
    }
}

/// The Exposure row's value box.
fn exposure_value(panel: &Panel) -> egui::Pos2 {
    let row = panel.texts("Exposure")[0].y;
    ["Multi", "auto"]
        .into_iter()
        .flat_map(|text| panel.texts(text))
        .find(|point| (point.y - row).abs() < 2.)
        .unwrap()
}

#[test]
fn auto_exposure_turns_on_and_off_for_every_photo_with_its_own_value() {
    let mut panel = Panel::new(photos());
    let row = panel.texts("Exposure")[0].y;
    // The photos' automatic exposures differ, so neither is marked.
    assert_eq!(panel.marks(row), 0);
    // Every photo's automatic highlight threshold is the same, so it is marked.
    let highlights = *panel.texts("Threshold").last().unwrap();
    assert_eq!(panel.marks(highlights.y), 1);
    panel.command_click(exposure_value(&panel));
    for index in 0..2 {
        assert!(panel.settings(index).exposure_auto, "photo {index}");
    }
    panel.frame(vec![]);
    assert_eq!(
        panel
            .texts("auto")
            .iter()
            .filter(|p| (p.y - row).abs() < 2.)
            .count(),
        1
    );
    assert_eq!(
        panel.marks(row),
        0,
        "differing values stay unmarked in Auto"
    );
    panel.command_click(exposure_value(&panel));
    // Each photo's capture compensation gives its own automatic exposure.
    for (index, calculated) in [1., 2.].into_iter().enumerate() {
        let settings = panel.settings(index);
        assert!(!settings.exposure_auto, "photo {index}");
        assert_eq!(settings.exposure, calculated, "photo {index}");
    }
}

#[test]
fn a_modifier_click_on_the_slider_toggles_auto_for_every_photo() {
    let mut panel = Panel::new(photos());
    let row = panel.texts("Exposure")[0].y;
    let field = exposure_value(&panel);
    // On the track, well left of both photos' values.
    let track = egui::pos2(field.x - 150., row);
    panel.command_click(track);
    for index in 0..2 {
        assert!(panel.settings(index).exposure_auto, "photo {index}");
    }
    panel.frame(vec![]);
    panel.command_click(track);
    for (index, calculated) in [1., 2.].into_iter().enumerate() {
        let settings = panel.settings(index);
        assert!(!settings.exposure_auto, "photo {index}");
        assert_eq!(
            settings.exposure, calculated,
            "photo {index} keeps its own value"
        );
    }
}

#[test]
fn a_selection_partly_in_auto_turns_auto_on_for_every_photo() {
    let type_auto = |panel: &mut Panel| {
        panel.click(exposure_value(panel));
        panel.frame(vec![egui::Event::Text("auto".into())]);
        panel.frame(vec![egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        }]);
        panel.frame(vec![]);
    };
    let command_click = |panel: &mut Panel| panel.command_click(exposure_value(panel));
    for (route, turn_on) in [
        ("typing auto", &type_auto as &dyn Fn(&mut Panel)),
        ("a modifier-click", &command_click),
    ] {
        for primary_in_auto in [true, false] {
            let mut settings = photos();
            settings[usize::from(!primary_in_auto)].exposure_auto = true;
            let mut panel = Panel::new(settings);
            let row = panel.texts("Exposure")[0].y;
            assert!(
                panel.texts("Multi").iter().any(|p| (p.y - row).abs() < 2.),
                "a partly automatic selection reads Multi"
            );
            turn_on(&mut panel);
            for index in 0..2 {
                assert!(
                    panel.settings(index).exposure_auto,
                    "{route}, primary in Auto {primary_in_auto}: photo {index}"
                );
            }
        }
    }
}

/// Show the Advanced color list, as its mode button does.
fn advanced(panel: &mut Panel) {
    let mut state = crate::editor::advanced_color::state(&panel.ctx);
    state.advanced = true;
    crate::editor::advanced_color::store(&panel.ctx, state);
    panel.frame(vec![]);
}

#[test]
fn advanced_ranges_are_added_and_removed_on_one_photo() {
    let mut panel = Panel::new(photos());
    panel.runtime.editing_paths = vec![path(0)];
    advanced(&mut panel);
    panel.click(panel.texts("+")[0]);
    assert_eq!(
        panel.settings(0).photographic.color_editor.advanced.count,
        1
    );
    assert_eq!(panel.saved(0), Some(&panel.settings(0)));
    panel.frame(vec![]);
    panel.click(panel.texts("−")[0]);
    assert_eq!(
        panel.settings(0).photographic.color_editor.advanced.count,
        0
    );
    assert_eq!(panel.saved(0), Some(&panel.settings(0)));
    assert!(panel.saved(1).is_none());
}

#[test]
fn the_range_preview_is_view_state_and_never_an_edit() {
    let mut original = photos();
    for settings in &mut original {
        settings
            .photographic
            .color_editor
            .advanced
            .push(Default::default())
            .unwrap();
    }
    let mut panel = Panel::new(original.clone());
    panel.runtime.editing_paths = vec![path(0)];
    advanced(&mut panel);
    // The eye sits one gap before the range's swatch.
    let hue = foveonic::render::AdvancedColorRange::default().hue;
    let color: egui::Color32 = egui::ecolor::Hsva::new(hue / 360., 0.65, 0.8, 1.).into();
    let swatch = panel
        .output
        .shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            egui::Shape::Rect(rect) if rect.fill == color => Some(rect.rect),
            _ => None,
        })
        .expect("range swatch");
    let side = crate::widgets::ControlSize::Medium.side();
    let eye = egui::pos2(
        swatch.left() - crate::widgets::MEDIUM_CONTROL_GAP - side * 0.5,
        swatch.center().y,
    );
    panel.click(eye);
    assert_eq!(panel.range_preview, Some(0));
    // Basic mode shows no range, so it stops viewing one.
    let mut state = crate::editor::advanced_color::state(&panel.ctx);
    state.advanced = false;
    crate::editor::advanced_color::store(&panel.ctx, state);
    panel.frame(vec![]);
    assert_eq!(panel.range_preview, None);
    for (index, expected) in original.iter().enumerate() {
        assert_eq!(&panel.settings(index), expected, "photo {index}");
        assert_eq!(panel.saved(index), None, "photo {index}");
    }
}

#[test]
fn drawing_a_stored_out_of_range_value_saves_nothing() {
    let mut original = photos();
    original[0].tone.contrast = 2.5;
    let mut panel = Panel::new(original.clone());
    panel.frame(vec![]);
    for (index, expected) in original.iter().enumerate() {
        assert_eq!(&panel.settings(index), expected, "photo {index}");
        assert_eq!(panel.saved(index), None, "photo {index}");
    }
}

#[test]
fn a_value_that_differs_between_photos_reads_multi() {
    let [a, _] = photos();
    let same = Panel::new([a.clone(), a]);
    assert!(same.texts("Multi").is_empty());
    let mixed = Panel::new(photos());
    assert!(!mixed.texts("Multi").is_empty());
}

#[test]
fn a_collapsed_range_expands_until_release_then_starts_together() {
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };
    for sign in [-1., 1.] {
        let mut settings = photos();
        settings[0].exposure = -2.;
        settings[1].exposure = 2.;
        let mut panel = Panel::new(settings);
        let row = panel.texts("Exposure")[0].y;
        let mut handles = panel
            .output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Circle(handle) if (handle.center.y - row).abs() < 2. => {
                    Some(handle.center)
                }
                _ => None,
            });
        let low = handles.next().unwrap();
        let high = handles.next().unwrap();
        let center = low.lerp(high, 0.5);
        let start = if sign < 0. { high } else { low };
        let end = center + (high - low) * sign;
        let values = |panel: &Panel| [panel.settings(0).exposure, panel.settings(1).exposure];
        panel.frame(vec![egui::Event::PointerMoved(start), button(start, true)]);
        panel.frame(vec![egui::Event::PointerMoved(end)]);
        assert_eq!(values(&panel), [sign * 4.; 2]);
        panel.frame(vec![egui::Event::PointerMoved(center)]);
        assert_eq!(values(&panel), [-2. + sign * 2., 2. + sign * 2.]);
        panel.frame(vec![egui::Event::PointerMoved(start)]);
        assert_eq!(values(&panel), [-2., 2.]);
        panel.frame(vec![egui::Event::PointerMoved(end)]);
        panel.frame(vec![button(end, false)]);
        panel.time += 1.;
        panel.frame(vec![egui::Event::PointerMoved(end), button(end, true)]);
        panel.frame(vec![egui::Event::PointerMoved(center)]);
        assert_eq!(values(&panel), [0.; 2]);
    }
}

#[test]
fn a_typed_exposure_outside_quattro_keeps_auto() {
    let mut panel = Panel::with_models(
        photos().map(|mut s| {
            s.exposure_auto = true;
            s.exposure = 0.25;
            s
        }),
        ["SIGMA DP2 Merrill", "SIGMA sd Quattro"],
    );
    panel.click(exposure_value(&panel));
    panel.frame(vec![egui::Event::Text("5".into())]);
    panel.frame(vec![egui::Event::Key {
        key: egui::Key::Enter,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: Default::default(),
    }]);
    panel.frame(vec![]);
    assert!(panel.settings(1).exposure_auto);
    assert_eq!(panel.settings(1).exposure, 0.25);
    assert!(panel.saved(1).is_none());
    assert!(panel
        .kept
        .iter()
        .any(|(p, s)| p == &path(1) && s.id == "/exposure" && s.value == 5.));
    assert!(!panel.settings(0).exposure_auto);
    assert_eq!(panel.settings(0).exposure, 5.);
}

#[test]
fn a_pending_typed_amount_does_not_follow_the_selection() {
    let mut panel = Panel::new(photos());
    panel.click(exposure_value(&panel));
    panel.frame(vec![egui::Event::Text("2".into())]);
    panel.runtime.editing_paths.remove(0);
    panel.focus = 1;
    let pos = egui::pos2(590., 3900.);
    panel.frame(vec![
        egui::Event::PointerMoved(pos),
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: Default::default(),
        },
    ]);
    panel.frame(vec![]);
    assert_eq!(panel.settings(1).exposure, -0.3);
    assert!(panel.saved(1).is_none());
}

#[test]
fn one_fine_slider_edits_both_merrill_renderings() {
    for mono in 0..2 {
        let mut original = photos();
        original[mono].rendering = foveonic::render::Rendering::Monochrome;
        original[mono].detail.restoration.texture.coarse = 1.5;
        let mut panel = Panel::new(original.clone());
        let labels = panel.texts("Fine");
        assert_eq!(labels.len(), 1);
        panel.click(egui::pos2(PANEL_SIZE.x - 150., labels[0].y));
        for (index, mut expected) in original.into_iter().enumerate() {
            let edited = panel.settings(index);
            let fine = edited.detail.restoration.texture.fine;
            assert_ne!(fine, expected.detail.restoration.texture.fine);
            expected.detail.restoration.texture.fine = fine;
            assert_eq!(edited, expected);
            assert_eq!(panel.saved(index), Some(&expected));
        }
    }
}

#[test]
fn mixed_sharpening_edits_only_the_visible_method_in_either_order() {
    for camera in [0, 1] {
        let universal = 1 - camera;
        let mut original = photos();
        original[camera].detail.sharpening.camera_amount = Some(0.5);
        original[universal].detail.sharpening.camera_amount = Some(0.75);
        original[universal].detail.sharpening.method =
            foveonic::render::PhotographicMethod::Universal;
        original[universal].detail.sharpening.universal.amount = 1.25;
        for (row, target) in [camera, universal].into_iter().enumerate() {
            let mut panel = Panel::new(original.clone());
            panel.focus = 1;
            panel.frame(vec![]);
            let amounts = panel.sharpening_tracks();
            assert_eq!(amounts.len(), 2);
            panel.click(amounts[row]);
            assert_ne!(panel.settings(target), original[target]);
            assert_eq!(panel.saved(target), Some(&panel.settings(target)));
            assert_eq!(panel.settings(1 - target), original[1 - target]);
            assert_eq!(panel.saved(1 - target), None);
        }
    }
}

#[test]
fn bypassed_sharpening_keeps_its_settings_and_mixed_click_enables_everyone() {
    for off in [0, 1] {
        let mut original = photos();
        original[off].detail.sharpening.enabled = false;
        original[off].detail.sharpening.camera_amount = Some(3.);
        original[1 - off].detail.sharpening.camera_amount = Some(0.5);
        let mut panel = Panel::new(original.clone());
        panel.click(panel.sharpening_tracks()[0]);
        assert_eq!(panel.settings(off), original[off]);
        assert!(panel.saved(off).is_none());
        let amount = panel
            .settings(1 - off)
            .detail
            .sharpening
            .camera_amount
            .unwrap();
        assert!(amount > 0.5 && amount < 4., "{amount}");
        panel.click(panel.texts("Sharpening")[0]);
        original[off].detail.sharpening.enabled = true;
        assert_eq!(panel.settings(off), original[off]);
        assert!(panel.settings(1 - off).detail.sharpening.enabled);
        assert_eq!(
            panel.settings(1 - off).detail.sharpening.camera_amount,
            Some(amount)
        );
    }
}

#[test]
fn pending_camera_auto_waits_without_blocking_universal_then_joins() {
    let mut original = photos();
    original[0].detail.sharpening.camera_amount = None;
    original[1].detail.sharpening.method = foveonic::render::PhotographicMethod::Universal;
    let mut panel = Panel::with_models(original.clone(), ["SIGMA sd Quattro"; 2]);
    let camera = panel.runtime.photos.get_mut(&path(0)).unwrap();
    camera.metadata = None;
    camera.defaults = None;
    panel.frame(vec![]);
    let tracks = panel.sharpening_tracks();
    assert_eq!(tracks.len(), 2);
    panel.click(tracks[0]);
    assert_eq!(panel.settings(0), original[0]);
    panel.click(tracks[1]);
    assert_ne!(
        panel.settings(1).detail.sharpening.universal.amount,
        original[1].detail.sharpening.universal.amount
    );
    assert!(panel.saved(0).is_none());
    panel.runtime.set_metadata(
        &path(0),
        panel.records[&path(0)].clone(),
        Default::default(),
    );
    panel.frame(vec![]);
    panel.click(panel.sharpening_tracks()[0]);
    assert!(panel.settings(0).detail.sharpening.camera_amount.is_some());
}

#[test]
fn only_edited_previews_are_invalidated_when_one_amount_is_already_set() {
    let mut original = photos();
    original[0].detail.sharpening.camera_amount = Some(1.);
    original[1].detail.sharpening.camera_amount = Some(0.5);
    let mut panel = Panel::new(original);
    let result = panel.runtime.edit(
        &[path(0), path(1)],
        &Change::Fields(vec![multi_edit_controls::Edit::Number {
            pointer: SHARPEN_AMOUNT.into(),
            change: multi_edit_controls::NumberChange::Set(1.),
            range: [0., 2.],
            mapping: Default::default(),
        }]),
        &|p| Some(&panel.records[p].record),
        &mut panel.sidecars,
    );
    assert_eq!(result.changed_previews, [path(1)]);
    assert!(panel.saved(0).is_none());
}

#[test]
fn a_camera_drag_keeps_the_press_scale_after_clipping_across_families() {
    let mut original = photos();
    original[0].detail.sharpening.camera_amount = Some(3.);
    original[1].detail.sharpening.camera_amount = Some(0.);
    let mut panel = Panel::with_models(original, ["SIGMA DP2 Merrill", "SIGMA sd Quattro"]);
    let row = panel.sharpening_tracks()[0].y;
    let handles: Vec<_> = panel
        .output
        .shapes
        .iter()
        .filter_map(|shape| match &shape.shape {
            egui::Shape::Circle(h) if (h.center.y - row).abs() < 2. => Some(h.center),
            _ => None,
        })
        .collect();
    assert_eq!(handles.len(), 2);
    let low = handles[0];
    let high = handles[1];
    let button = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };
    panel.frame(vec![egui::Event::PointerMoved(high), button(high, true)]);
    panel.frame(vec![egui::Event::PointerMoved(low)]);
    assert_eq!(panel.settings(0).detail.sharpening.camera_amount, Some(0.));
    assert_eq!(panel.settings(1).detail.sharpening.camera_amount, Some(0.));
    panel.frame(vec![egui::Event::PointerMoved(low.lerp(high, 0.9))]);
    assert_eq!(panel.settings(0).detail.sharpening.camera_amount, Some(2.7));
    assert_eq!(panel.settings(1).detail.sharpening.camera_amount, Some(0.));
    panel.frame(vec![egui::Event::PointerMoved(high)]);
    panel.frame(vec![button(high, false)]);
    assert_eq!(panel.settings(0).detail.sharpening.camera_amount, Some(3.));
}

#[test]
fn mixed_sharpening_has_one_selector_and_preserves_inactive_values_on_switch() {
    use foveonic::render::PhotographicMethod;
    crate::automation::enable();
    let mut original = photos();
    original[0].detail.sharpening.camera_amount = Some(0.7);
    original[1].detail.sharpening.camera_amount = Some(0.3);
    original[1].detail.sharpening.method = PhotographicMethod::Universal;
    let mut panel = Panel::new(original.clone());
    let header = panel.texts("Sharpening")[0];
    let tracks = panel.sharpening_tracks();
    let row = tracks[0];
    let selector: Vec<_> = panel
        .texts("Multi")
        .into_iter()
        .filter(|p| p.y > header.y && p.y < row.y)
        .collect();
    assert_eq!(selector.len(), 1);
    assert!(panel
        .texts("Camera")
        .iter()
        .any(|p| p.y > selector[0].y && p.y < row.y));
    assert!(panel
        .texts("Universal")
        .iter()
        .any(|p| p.y > row.y && p.y < tracks[1].y));
    panel.click(selector[0]);
    panel.frame(vec![]);
    let camera = crate::automation::snapshot()
        .unwrap()
        .choices
        .into_iter()
        .find(|option| option.kind == "menu" && option.label == "Camera")
        .unwrap();
    let [left, top, right, bottom] = camera.rect;
    panel.click(egui::pos2((left + right) / 2., (top + bottom) / 2.));
    panel.frame(vec![]);
    assert_eq!(panel.sharpening_tracks().len(), 1);
    let row = panel.sharpening_tracks()[0];
    assert_eq!(
        panel
            .texts("Camera")
            .iter()
            .filter(|p| p.y > header.y && p.y < row.y)
            .count(),
        1
    );
    original[1].detail.sharpening.method = PhotographicMethod::Reference;
    assert_eq!(panel.settings(0), original[0]);
    assert!(panel.saved(0).is_none());
    assert_eq!(panel.settings(1), original[1]);
}

#[test]
fn a_bypassed_photo_still_counts_toward_the_advanced_single_photo_limit() {
    let mut original = photos();
    original[0].color_editor_enabled = true;
    original[1].color_editor_enabled = false;
    let mut panel = Panel::new(original);
    let header = panel.texts("Color Range")[0];
    let advanced = panel
        .texts("Advanced")
        .into_iter()
        .find(|p| (p.y - header.y).abs() < 3.)
        .unwrap();
    panel.click(advanced);
    assert!(!crate::editor::advanced_color::state(&panel.ctx).advanced);
}

#[test]
fn unavailable_cameras_do_not_block_or_receive_sharpening_on_either_focus() {
    for unreadable in [true, false] {
        for focus in [0, 1] {
            let mut original = photos();
            original[0].detail.sharpening.camera_amount = Some(0.5);
            original[1].detail.sharpening.camera_amount = Some(0.8);
            let mut panel =
                Panel::with_models(original.clone(), ["SIGMA DP2 Merrill", "SIGMA dp2 Quattro"]);
            if unreadable {
                panel.records.remove(&path(1));
                let photo = panel.runtime.photos.get_mut(&path(1)).unwrap();
                photo.metadata = None;
                photo.defaults = None;
            }
            panel.focus = focus;
            panel.frame(vec![]);
            panel.click(panel.sharpening_tracks()[0]);
            assert_ne!(
                panel.settings(0).detail.sharpening.camera_amount,
                original[0].detail.sharpening.camera_amount
            );
            assert!(panel.saved(1).is_none());
            assert_eq!(panel.settings(1), original[1]);
        }
    }
}

#[test]
fn manual_highlight_thresholds_do_not_wait_for_unrelated_defaults() {
    let mut original = photos();
    original[0].highlight_threshold = Some(0.2);
    original[1].highlight_threshold = Some(0.6);
    let mut panel = Panel::with_models(original, ["SIGMA sd Quattro"; 2]);
    panel.runtime.without_metadata(&path(1));
    panel.frame(vec![]);
    let row = panel.texts("Threshold").last().unwrap().y;
    panel.click(egui::pos2(PANEL_SIZE.x - 150., row));
    for (i, before) in [0.2, 0.6].into_iter().enumerate() {
        assert_ne!(panel.saved(i).unwrap().highlight_threshold, Some(before));
    }
}

#[test]
fn sharpening_reset_needs_no_automatic_amount() {
    for pending in [false, true] {
        let mut panel = Panel::new(photos());
        if pending {
            panel.runtime.without_metadata(&path(1));
            panel.frame(vec![]);
        }
        let arrow = egui::pos2(PANEL_SIZE.x - 65., panel.texts("Sharpening")[0].y);
        panel.click(arrow);
        assert_eq!(panel.actions.len(), 1);
    }
}

#[test]
fn estimate_survives_rename_and_workspace_changes_and_rejects_late_replies() {
    let mut photos = photos();
    photos[0].dehaze.shadow = None;
    photos[0]
        .photographic
        .color_editor
        .advanced
        .push(Default::default());
    let mut panel = Panel::new(photos.clone());
    let rgb = [0.15, 0.22, 0.34];
    let mut reply = photos[0].clone().into_request();
    reply.parameters.adaptive_tone_tuning.natural.shadows += 0.01;
    reply.parameters.working_scale = foveonic::render::Scale::new(2).unwrap();
    panel
        .runtime
        .receive_estimate(&path(0), &reply.recipe, Some(rgb));
    assert_eq!(panel.runtime.estimate(&path(0)), Some(rgb));
    let rename = Change::Fields(vec![multi_edit_controls::Edit::Assign {
        pointer: "/photographic/color_editor/advanced/0/name".into(),
        value: serde_json::json!("Petals"),
    }]);
    let renamed = panel.runtime.edit(
        &[path(0)],
        &rename,
        &|p| panel.records.get(p).map(|m| &m.record),
        &mut panel.sidecars,
    );
    assert!(!renamed.render_changed());
    assert_eq!(panel.runtime.estimate(&path(0)), Some(rgb));
    reply.recipe.white_balance = "Shade".into();
    panel
        .runtime
        .receive_estimate(&path(0), &reply.recipe, Some([0.92; 3]));
    assert_eq!(panel.runtime.estimate(&path(0)), Some(rgb));
}

#[test]
fn retained_estimate_returns_when_an_edit_is_reverted_before_the_next_frame() {
    let mut photos = photos();
    photos[0].dehaze.shadow = None;
    let mut panel = Panel::new(photos.clone());
    let rgb = [0.12, 0.34, 0.56];
    panel
        .runtime
        .receive_estimate(&path(0), &photos[0], Some(rgb));
    let mut other = photos[0].clone();
    other.white_balance = "Shade".into();
    let photo = panel.runtime.photos.get_mut(&path(0)).unwrap();
    photo.set_settings(other);
    assert_eq!(photo.estimate(), None);
    photo.set_settings(photos[0].clone());
    assert_eq!(photo.estimate(), Some(rgb));
}

#[test]
fn reopening_hides_metadata_until_the_sidecar_is_ready() {
    let mut panel = Panel::new(photos());
    panel.runtime.forget_settings(&mut panel.sidecars);
    assert!(panel.runtime.metadata(&path(0)).is_none());
}

#[test]
fn freezing_shadow_preserves_manual_colors() {
    let mut photos = photos();
    photos[0].dehaze.shadow = None;
    photos[1].dehaze.shadow = Some([0.2; 3]);
    let mut panel = Panel::new(photos.clone());
    let rgb = [0.13, 0.24, 0.35];
    panel
        .runtime
        .receive_estimate(&path(0), &photos[0], Some(rgb));
    let freeze = Change::Fields(vec![multi_edit_controls::Edit::Optional {
        pointer: "/dehaze/shadow".into(),
        enabled: true,
    }]);
    panel.runtime.edit(
        &[path(0), path(1)],
        &freeze,
        &|p| panel.records.get(p).map(|m| &m.record),
        &mut panel.sidecars,
    );
    assert_eq!(panel.settings(0).dehaze.shadow, Some(rgb));
    assert_eq!(panel.settings(1).dehaze.shadow, Some([0.2; 3]));
}

#[test]
fn reopening_can_reuse_metadata_without_a_successful_frame_until_the_source_changes() {
    let mut panel = Panel::new(photos());
    let source = SourceOrigin::default();
    let path = path(0);
    let metadata = panel.records[&path].clone();
    panel
        .runtime
        .set_metadata(&path, metadata.clone(), source.clone());
    let settings = panel.settings(0);
    panel.runtime.forget_settings(&mut panel.sidecars);
    let photo = panel.runtime.photos.get_mut(&path).unwrap();
    photo.set_settings(settings);
    for origin in [None, Some(&source)] {
        photo.check_source(origin);
        assert!(photo.defaults.is_some());
        assert!(Arc::ptr_eq(&metadata, photo.metadata.as_ref().unwrap()));
    }
    photo.check_source(Some(&SourceOrigin::default()));
    assert!(photo.metadata.is_none());
    assert!(photo.defaults.is_none());
    assert!(photo.settings.is_some());
}

#[test]
fn an_estimate_arriving_during_sidecar_reload_waits_for_the_matching_recipe() {
    let mut photos = photos();
    photos[0].dehaze.shadow = None;
    let mut panel = Panel::new(photos.clone());
    let path = path(0);
    panel
        .runtime
        .set_metadata(&path, panel.records[&path].clone(), SourceOrigin::default());
    panel.runtime.forget_settings(&mut panel.sidecars);
    let rgb = [0.41, 0.52, 0.63];
    panel.runtime.receive_estimate(&path, &photos[0], Some(rgb));
    assert_eq!(panel.runtime.estimate(&path), None);
    let photo = panel.runtime.photos.get_mut(&path).unwrap();
    photo.set_settings(photos[1].clone());
    assert_eq!(photo.estimate(), None);
    photo.set_settings(photos[0].clone());
    assert_eq!(photo.estimate(), Some(rgb));
}

#[test]
fn pending_shadow_is_blank_until_leaving_auto_uses_the_manual_default() {
    let mut photos = photos();
    for settings in &mut photos {
        settings.dehaze.shadow = None;
    }
    let mut panel = Panel::new(photos.clone());
    let rgb = [0.11, 0.22, 0.33];
    panel
        .runtime
        .receive_estimate(&path(0), &photos[0], Some(rgb));
    assert_eq!(panel.runtime.estimate(&path(1)), None);
    let freeze = Change::Fields(vec![multi_edit_controls::Edit::Optional {
        pointer: "/dehaze/shadow".into(),
        enabled: true,
    }]);
    panel.runtime.edit(
        &[path(0), path(1)],
        &freeze,
        &|p| panel.records.get(p).map(|m| &m.record),
        &mut panel.sidecars,
    );
    assert_eq!(panel.settings(0).dehaze.shadow, Some(rgb));
    assert_eq!(panel.settings(1).dehaze.shadow, Some([0.5; 3]));
}

#[path = "adjustment_reset_test.rs"]
mod adjustment_reset;

#[path = "participation_test.rs"]
mod participation;
