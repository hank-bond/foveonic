//! Checks family panel composition, shared widgets, and editing interactions.

use super::common::{adjustment, automatic_adjustment};
use super::merrill::{highlight_assignments, highlight_choice, HIGHLIGHT_METHODS};
use super::*;
use crate::help;
use crate::multi_edit_runtime::Runtime;
use crate::DiscardTextures as _;
use foveonic::render::{
    HighlightMode, MerrillBandingMethod, MerrillNoiseMethod, Rendering, RepairThreshold,
};
use std::ops::RangeInclusive;

thread_local! {
    static SIDECARS: std::cell::RefCell<crate::sidecars::Session> = {
        let mut session = crate::sidecars::Session::new(
            egui::Context::default(),
            false,
            std::sync::Arc::new(foveonic::disk_cache::Cache::new()),
        );
        session.set_memory_only(true);
        std::cell::RefCell::new(session)
    };
}

const PHOTO: &str = "photo.x3f";

/// The store holding `settings` as one editing photo with metadata and
/// the panel's collector started. Fixtures that name no camera are a Merrill
/// photo.
pub(super) fn begin(
    ctx: &egui::Context,
    settings: &Recipe,
    metadata: Option<&Metadata>,
) -> Runtime {
    let rendered = metadata.cloned().unwrap_or_else(|| {
        crate::metadata::test_metadata([("CAMMODEL".into(), "SIGMA DP2 Merrill".into())].into())
    });
    let numeric = foveonic::render::editing_defaults(settings, &rendered).map_or_else(
        // Without camera tables, a render's generic values.
        |_| Recipe {
            reconstruction: settings.reconstruction.or(Some(foveonic::noise::Controls {
                noise_enabled: false,
                detail_enabled: false,
                ..Default::default()
            })),
            highlight_threshold_ev: settings.highlight_threshold_ev.or(Some(0.)),
            highlight_amount: settings.highlight_amount.or(Some(1.)),
            monochrome_smooth_crisp: settings.monochrome_smooth_crisp.or(Some(0.5)),
            ..settings.clone()
        },
        |defaults| {
            foveonic::render::numeric_settings(settings, Some(&rendered.record), Some(&defaults))
        },
    );
    let runtime = Runtime::rendered([(
        PHOTO.into(),
        settings.clone(),
        numeric,
        Some(std::sync::Arc::new(rendered)),
    )]);
    runtime.begin_panel(ctx, Some(std::path::Path::new(PHOTO)), &|_| None);
    runtime
}

/// Draw controls for `settings` and apply their edits to it as the app does.
fn edited<R>(
    ui: &mut egui::Ui,
    settings: &mut Recipe,
    metadata: Option<&Metadata>,
    draw: impl FnOnce(&mut egui::Ui, &Recipe) -> R,
) -> R {
    let mut runtime = begin(ui.ctx(), settings, metadata);
    let result = draw(ui, settings);
    let edits = crate::multi_edit_controls::finish(ui.ctx());
    let change = crate::multi_edit_runtime::Change::Fields(edits);
    let path = std::path::PathBuf::from(PHOTO);
    SIDECARS.with_borrow_mut(|sidecars| {
        runtime.edit(
            std::slice::from_ref(&path),
            &change,
            &|_| metadata.map(|metadata| &metadata.record),
            sidecars,
        )
    });
    *settings = runtime.settings(&path).unwrap().clone();
    result
}

/// Draw controls for `settings` and check that drawing pushes no edit.
pub(super) fn unedited<R>(
    ui: &mut egui::Ui,
    settings: &Recipe,
    metadata: Option<&Metadata>,
    draw: impl FnOnce(&mut egui::Ui, &Recipe) -> R,
) -> R {
    begin(ui.ctx(), settings, metadata);
    let result = draw(ui, settings);
    let edits = crate::multi_edit_controls::finish(ui.ctx());
    assert!(edits.is_empty(), "drawing pushed {edits:?}");
    result
}

// The summary comes from the fixture's metadata, as in the app. Summary-only
// and unidentified states are checked separately.
fn processing(ui: &mut egui::Ui, settings: &mut Recipe, metadata: Option<&Metadata>) -> bool {
    let mut properties = metadata.map_or_else(Default::default, |m| m.record.properties.clone());
    properties
        .entry("CAMMODEL".into())
        .or_insert_with(|| "SIGMA DP2 Merrill".into());
    let summary = foveonic::source::MetadataSummary::new(properties, Default::default()).unwrap();
    edited(ui, settings, metadata, |ui, settings| {
        super::processing(
            ui,
            settings,
            &mut None,
            metadata,
            Some(Summary::Read(&summary)),
            &mut EditingSection::ALL.to_vec(),
            &mut crate::editor::Menus {
                prevent_color_clipping: true,
                exposure_auto_compensation: Default::default(),
                family: None,
                several_photos: false,
                library: &Default::default(),
                state: &mut Default::default(),
            },
        )
    })
}

fn processing_expanded(
    ui: &mut egui::Ui,
    settings: &mut Recipe,
    metadata: Option<&Metadata>,
) -> bool {
    // Use egui's test visibility switch for expanded control fixtures.
    // Disclosure clicks are checked separately with ordinary visibility.
    ui.ctx()
        .memory_mut(|memory| memory.set_everything_is_visible(true));
    processing(ui, settings, metadata)
}
fn text_centers(output: &egui::FullOutput, label: &str) -> Vec<egui::Pos2> {
    text_centers_in(output, label, false)
}

fn panel_text_centers(output: &egui::FullOutput, label: &str) -> Vec<egui::Pos2> {
    text_centers_in(output, label, true)
}

fn text_centers_in(output: &egui::FullOutput, label: &str, panel: bool) -> Vec<egui::Pos2> {
    output
        .shapes
        .iter()
        // Expanded fixtures open help popovers too. The main editing panel
        // has the screen clip rectangle. Menus are tested separately.
        .filter(|shape| !panel || shape.clip_rect.min == egui::Pos2::ZERO)
        .filter_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.job.text == label => {
                Some(text.pos + text.galley.size() * 0.5)
            }
            _ => None,
        })
        .collect()
}

fn pointer_button(pos: egui::Pos2, pressed: bool) -> egui::Event {
    egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    }
}

/// A press or release with Command on macOS, or Ctrl elsewhere.
fn command_button(pos: egui::Pos2, pressed: bool) -> egui::Event {
    egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::COMMAND,
    }
}

/// `events` after the platform reports the modifiers of their pointer button,
/// which egui keeps until they change.
fn held(mut events: Vec<egui::Event>) -> Vec<egui::Event> {
    let modifiers = events.iter().find_map(|event| match event {
        egui::Event::PointerButton { modifiers, .. } => Some(*modifiers),
        _ => None,
    });
    if let Some(modifiers) = modifiers {
        events.insert(0, egui::Event::ModifiersChanged(modifiers));
    }
    events
}

/// Centers of the automatic marks drawn on slider tracks.
fn automatic_marks(output: &egui::FullOutput) -> Vec<egui::Pos2> {
    output
        .shapes
        .iter()
        .filter_map(|shape| match &shape.shape {
            egui::Shape::LineSegment { points, stroke }
                if points[0].x == points[1].x
                    && stroke.width == crate::multi_edit_controls::AUTOMATIC_MARK_WIDTH =>
            {
                Some(points[0].lerp(points[1], 0.5))
            }
            _ => None,
        })
        .collect()
}

#[test]
fn directional_band_groups_follow_capture_orientation_and_preserve_saved_values() {
    for rotation in [0_u32, 90, 180, 270] {
        let ctx = egui::Context::default();
        let mut settings = Recipe::new("Sunlight", "Standard");
        settings.merrill_noise_method = MerrillNoiseMethod::MultiscaleRows;
        settings.reconstruction = Some(Default::default());
        settings.merrill_banding.enabled = true;
        settings.merrill_banding.method = MerrillBandingMethod::Directional;
        settings.merrill_banding.rows.bands[0].size = 17;
        settings.merrill_banding.columns.bands[0].size = 35;
        let before = settings.clone();
        let capture = foveonic::source::MetadataSummary::new(
            [("CAMMODEL".into(), "SIGMA DP2 Merrill".into())].into(),
            foveonic::source::Extent {
                orientation: rotation,
                ..Default::default()
            },
        )
        .unwrap();
        let output = ctx
            .run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(650., 2400.),
                    )),
                    ..Default::default()
                },
                |ui| {
                    ctx.memory_mut(|memory| memory.set_everything_is_visible(true));
                    egui::CentralPanel::default().show(ui, |ui| {
                        assert!(!unedited(ui, &settings, None, |ui, settings| {
                            super::processing(
                                ui,
                                settings,
                                &mut None,
                                None,
                                Some(Summary::Read(&capture)),
                                &mut EditingSection::ALL.to_vec(),
                                &mut crate::editor::Menus {
                                    prevent_color_clipping: true,
                                    exposure_auto_compensation: Default::default(),
                                    family: None,
                                    several_photos: false,
                                    library: &Default::default(),
                                    state: &mut Default::default(),
                                },
                            )
                        }));
                    });
                },
            )
            .discard_textures();
        assert_eq!(settings, before);
        let horizontal = panel_text_centers(&output, "Horizontal bands")[0].y;
        let vertical = panel_text_centers(&output, "Vertical bands")[0].y;
        let expected = if rotation.is_multiple_of(180) {
            "17"
        } else {
            "35"
        };
        let other = if rotation.is_multiple_of(180) {
            "35"
        } else {
            "17"
        };
        let size = text_centers(&output, expected)[0].y;
        let other_size = text_centers(&output, other)[0].y;
        assert!(horizontal < size && size < vertical, "rotation {rotation}");
        assert!(vertical < other_size, "rotation {rotation}");
    }
}

#[test]
fn banding_methods_are_independent_and_preserve_off_and_monochrome_edits() {
    for denoiser in [
        MerrillNoiseMethod::Reference,
        MerrillNoiseMethod::MultiscaleRows,
    ] {
        for rendering in [Rendering::Color, Rendering::Monochrome] {
            for (method, banding_enabled, noise_enabled) in [
                (MerrillBandingMethod::Reference, true, true),
                (MerrillBandingMethod::Directional, true, true),
                (MerrillBandingMethod::Directional, false, true),
                (MerrillBandingMethod::Directional, true, false),
            ] {
                let ctx = egui::Context::default();
                let mut settings = Recipe::new("Sunlight", "Standard");
                settings.merrill_noise_method = denoiser;
                settings.rendering = rendering;
                settings.reconstruction = Some(foveonic::noise::Controls {
                    noise_enabled,
                    ..Default::default()
                });
                settings.merrill_banding.enabled = banding_enabled;
                settings.merrill_banding.method = method;
                settings.merrill_banding.columns.bands[1].strength = 0.7;
                let before = settings.clone();
                let output = ctx
                    .run_ui(
                        egui::RawInput {
                            screen_rect: Some(egui::Rect::from_min_size(
                                egui::Pos2::ZERO,
                                egui::vec2(650., 2400.),
                            )),
                            ..Default::default()
                        },
                        |ui| {
                            egui::CentralPanel::default().show(ui, |ui| {
                                assert!(!processing_expanded(ui, &mut settings, None));
                            });
                        },
                    )
                    .discard_textures();
                assert_eq!(settings, before);
                assert!(!panel_text_centers(&output, "Banding").is_empty());
                assert_eq!(
                    !panel_text_centers(&output, "Horizontal bands").is_empty(),
                    method == MerrillBandingMethod::Directional
                );
                assert_eq!(
                    !panel_text_centers(&output, "Correct row offsets").is_empty(),
                    method == MerrillBandingMethod::Reference
                );
            }
        }
    }
    for label in [
        "Banding enabled",
        "Banding method",
        "Band strength",
        "Band size",
    ] {
        assert!(help::editing(label).is_some());
    }
}

#[test]
fn band_sizes_use_odd_steps_and_shared_double_click_reset() {
    let ctx = egui::Context::default();
    let mut size = 27_u32;
    let mut frame = |time, events| {
        let before = size;
        let mut changed = false;
        let _ = ctx
            .run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(400., 80.),
                    )),
                    time: Some(time),
                    events,
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        changed = super::common::adjustment_row(
                            ui,
                            "Band size",
                            &mut size,
                            3..=119,
                            27,
                            super::common::RowControls {
                                step: Some(2.),
                                step_origin: 1.,
                                ..Default::default()
                            },
                        );
                    });
                },
            )
            .discard_textures();
        assert_eq!(size % 2, 1);
        assert!((3..=119).contains(&size));
        assert_eq!(changed, size != before);
        size
    };
    assert_eq!(frame(0., vec![]), 27);
    for (index, x) in [120., 170., 220., 270., 330.].into_iter().enumerate() {
        let point = egui::pos2(x, 18.);
        frame(
            1. + index as f64,
            vec![
                egui::Event::PointerMoved(point),
                pointer_button(point, true),
            ],
        );
        frame(1.1 + index as f64, vec![pointer_button(point, false)]);
    }
    let point = egui::pos2(270., 18.);
    let mut reset = 0;
    for (time, pressed) in [(10., true), (10.05, false), (10.1, true), (10.15, false)] {
        reset = frame(
            time,
            vec![
                egui::Event::PointerMoved(point),
                pointer_button(point, pressed),
            ],
        );
    }
    assert_eq!(reset, 27);
}

#[test]
fn merrill_noise_methods_remain_saved_when_noise_is_disabled_or_rendering_changes() {
    for (method, label) in [
        (MerrillNoiseMethod::Reference, "Camera"),
        (MerrillNoiseMethod::MultiscaleRows, "Multiscale: Rows"),
        (
            MerrillNoiseMethod::MultiscaleRowsAndColumns,
            "Multiscale: Rows + Columns",
        ),
    ] {
        for noise_enabled in [false, true] {
            let mut settings = Recipe {
                merrill_noise_method: method,
                reconstruction: Some(foveonic::noise::Controls {
                    noise_enabled,
                    chroma: 3,
                    ..Default::default()
                }),
                ..Recipe::new("Sunlight", "Standard")
            };
            for rendering in [Rendering::Color, Rendering::Monochrome, Rendering::Color] {
                settings.rendering = rendering;
                let before = settings.clone();
                let ctx = egui::Context::default();
                let output = ctx
                    .run_ui(
                        egui::RawInput {
                            screen_rect: Some(egui::Rect::from_min_size(
                                egui::Pos2::ZERO,
                                egui::vec2(600., 2000.),
                            )),
                            ..Default::default()
                        },
                        |ui| {
                            egui::CentralPanel::default().show(ui, |ui| {
                                assert!(!processing_expanded(ui, &mut settings, None));
                            });
                        },
                    )
                    .discard_textures();
                assert_eq!(settings, before);
                assert!(!panel_text_centers(&output, label).is_empty());
            }
        }
    }
    assert!(help::editing("Merrill noise method").is_some());
}

#[test]
fn saved_reference_methods_load_unchanged_and_display_camera() {
    let stored = serde_json::to_value(Recipe::new("Sunlight", "Standard")).unwrap();
    for pointer in [
        "/photographic/tone_method",
        "/photographic/saturation_method",
        "/photographic/sharpening/method",
        "/merrill_noise_method",
        "/merrill_speckles/method",
        "/merrill_banding/method",
    ] {
        assert_eq!(stored.pointer(pointer).unwrap(), "reference", "{pointer}");
    }
    let mut settings: Recipe = serde_json::from_value(stored.clone()).unwrap();
    assert_eq!(serde_json::to_value(&settings).unwrap(), stored);
    let ctx = egui::Context::default();
    let output = ctx
        .run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(600., 2000.),
                )),
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    assert!(!processing_expanded(ui, &mut settings, None));
                });
            },
        )
        .discard_textures();
    assert_eq!(panel_text_centers(&output, "Camera").len(), 6);
    assert!(panel_text_centers(&output, "Reference").is_empty());
}

#[test]
fn editing_hides_export_controls_and_preserves_the_selected_tiff_space() {
    let ctx = egui::Context::default();
    let mut settings = foveonic::render::RenderRequest::new("Sunlight", "Standard");
    settings.parameters.tiff_color_space = Some(foveonic::render::TiffColorSpace::ProPhotoRgb);

    let before = settings.clone();
    let output = ctx
        .run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(400., 1600.),
                )),
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    assert!(!processing(ui, &mut settings.recipe, None));
                });
            },
        )
        .discard_textures();
    assert_eq!(settings, before);
    for label in ["Export", "TIFF space", "ProPhoto RGB"] {
        assert!(text_centers(&output, label).is_empty());
    }
}

#[test]
fn rendering_toggle_keeps_both_modes_and_hides_irrelevant_controls() {
    let ctx = egui::Context::default();
    let mut settings = Recipe::new("Sunlight", "Vivid");
    settings.saturation = 1.4;
    settings.reconstruction = Some(foveonic::noise::Controls {
        chroma: 4,
        luminance: 1,
        color_smooth_crisp: 1.3,
        ..Default::default()
    });
    let saved = settings.clone();
    let mut frame = |time, events| {
        let mut changed = false;
        let output = ctx
            .run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(600., 2000.),
                    )),
                    time: Some(time),
                    events,
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        changed = processing(ui, &mut settings, None);
                    });
                },
            )
            .discard_textures();
        (changed, output, settings.clone())
    };
    frame(0., vec![]);
    let (_, output, _) = frame(0.1, vec![]);
    let mono = text_centers(&output, "Monochrome")[0];
    frame(
        1.,
        vec![egui::Event::PointerMoved(mono), pointer_button(mono, true)],
    );
    let (changed, _, current) = frame(1.1, vec![pointer_button(mono, false)]);
    assert!(changed && current.is_monochrome());
    let (_, output, current) = frame(1.5, vec![]);
    assert_eq!(current.reconstruction, saved.reconstruction);
    assert_eq!(current.saturation, saved.saturation);
    for label in ["Color Mix", "Mono noise"] {
        assert_eq!(text_centers(&output, label).len(), 1);
    }
    for label in ["Color mode", "Chroma", "Luma", "ColorDQ gain"] {
        assert!(
            text_centers(&output, label).is_empty(),
            "{label} must be hidden in monochrome"
        );
    }
    let blue = text_centers(&output, "B")[0] - egui::vec2(12., 0.);
    frame(
        4.,
        vec![egui::Event::PointerMoved(blue), pointer_button(blue, true)],
    );
    let (changed, _, after) = frame(4.1, vec![pointer_button(blue, false)]);
    assert!(changed);
    assert_eq!(after.monochrome.mix, [0., 0., 1.]);
    let color = text_centers(&output, "Color")[0];
    frame(
        5.,
        vec![
            egui::Event::PointerMoved(color),
            pointer_button(color, true),
        ],
    );
    frame(5.1, vec![pointer_button(color, false)]);
    // The click's frame drew the settings before its edit.
    let (_, output, after) = frame(5.2, vec![]);
    assert!(!after.is_monochrome());
    assert_eq!(text_centers(&output, "Saturation").len(), 2);
    for label in ["Color mode", "Noise", "Detail"] {
        assert_eq!(text_centers(&output, label).len(), 1);
    }
    for label in ["Color Mix", "Mono noise"] {
        assert!(text_centers(&output, label).is_empty());
    }
    assert_eq!(after.monochrome.mix, [0., 0., 1.]);
    assert_eq!(after.reconstruction, saved.reconstruction);
    assert_eq!(after.color_mode, saved.color_mode);
    assert_eq!(after.saturation, saved.saturation);
    frame(
        6.,
        vec![egui::Event::PointerMoved(mono), pointer_button(mono, true)],
    );
    let (_, _, after) = frame(6.1, vec![pointer_button(mono, false)]);
    assert!(after.is_monochrome());
    assert_eq!(after.monochrome.mix, [0., 0., 1.]);
}

#[test]
fn expanded_editing_shows_only_the_active_modes_controls_without_resetting_values() {
    for rendering in [Rendering::Color, Rendering::Monochrome] {
        let ctx = egui::Context::default();
        let mut settings = Recipe::new("Sunlight", "Vivid");
        settings.rendering = rendering;
        settings.saturation = 1.4;
        settings.reconstruction = Some(Default::default());
        settings.reconstruction.as_mut().unwrap().texture.fine = 0.2;
        settings.color_dq_gain = Some(1.2);
        settings.monochrome.mix = [0.2, 0.3, 0.5];
        settings.monochrome.noise = 4;
        settings.monochrome.banding = 1;
        let before = settings.clone();
        let output = ctx
            .run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(600., 2500.),
                    )),
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        assert!(!processing_expanded(ui, &mut settings, None));
                    });
                },
            )
            .discard_textures();
        assert_eq!(settings, before);
        for label in ["Color mode", "Chroma", "Luma", "ColorDQ gain"] {
            assert_eq!(
                panel_text_centers(&output, label).len(),
                usize::from(rendering == Rendering::Color),
                "{rendering:?}: {label}"
            );
        }
        assert_eq!(panel_text_centers(&output, "Saturation").len(), 2);
        assert_eq!(panel_text_centers(&output, "Noise").len(), 1);
        assert_eq!(panel_text_centers(&output, "Banding").len(), 1);
        let detail = panel_text_centers(&output, "Detail")[0].y;
        let sharpening = panel_text_centers(&output, "Sharpening")[0].y;
        for (label, count) in [("Fine", 1), ("Coarse", 1), ("Size", 2)] {
            assert_eq!(
                panel_text_centers(&output, label)
                    .iter()
                    .filter(|point| point.y > detail && point.y < sharpening)
                    .count(),
                count
            );
        }
        for label in ["Color Mix", "Mono noise"] {
            assert_eq!(
                panel_text_centers(&output, label).len(),
                usize::from(rendering == Rendering::Monochrome),
                "{rendering:?}: {label}"
            );
        }
        for label in [
            "Mode",
            "Exposure",
            "Contrast",
            "Shadows",
            "Speckles",
            "Bad pixels",
            "Correct row offsets",
        ] {
            assert_eq!(
                panel_text_centers(&output, label).len(),
                1,
                "{rendering:?}: {label}"
            );
        }
        assert_eq!(panel_text_centers(&output, "Amount").len(), 2);
        assert_eq!(panel_text_centers(&output, "Highlights").len(), 2);
    }
}

#[test]
fn advanced_disclosures_are_independent_and_preserve_corrections() {
    let ctx = egui::Context::default();
    let mut settings = Recipe::new("Sunlight", "Standard");
    settings.reconstruction = Some(Default::default());
    let defaults = settings.clone();
    let mut frame = |time, events| {
        let mut changed = false;
        let output = ctx
            .run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(600., 3000.),
                    )),
                    time: Some(time),
                    events,
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        changed = processing(ui, &mut settings, None);
                    });
                },
            )
            .discard_textures();
        (changed, output, settings.clone())
    };
    frame(0., vec![]);
    let (changed, output, initial) = frame(0.1, vec![]);
    assert!(!changed);
    assert_eq!(initial, defaults);
    assert!(initial.despeckle && initial.repair.is_some() && initial.row_correction);
    let headers = disclosure_centers(&output);
    assert_eq!(headers.len(), 2);
    assert_eq!(text_centers(&output, "Speckles").len(), 1);
    let noise_parameter = "Mean decay";
    assert!(text_centers(&output, noise_parameter).is_empty());
    assert!(text_centers(&output, "ColorDQ gain").is_empty());
    assert_eq!(text_centers(&output, "Tone").len(), 1);
    assert_eq!(text_centers(&output, "Noise").len(), 1);
    for pressed in [true, false] {
        assert!(
            !frame(
                if pressed { 1. } else { 1.1 },
                vec![
                    egui::Event::PointerMoved(headers[0]),
                    pointer_button(headers[0], pressed)
                ]
            )
            .0
        );
    }
    let (_, output, current) = frame(1.5, vec![egui::Event::PointerMoved(egui::Pos2::ZERO)]);
    assert_eq!(current, defaults);
    assert!(text_centers(&output, noise_parameter).is_empty());
    assert_eq!(text_centers(&output, "ColorDQ gain").len(), 1);
    assert_eq!(text_centers(&output, "Speckles").len(), 1);
    let corrections = disclosure_centers(&output)[1];
    for pressed in [true, false] {
        assert!(
            !frame(
                if pressed { 2. } else { 2.1 },
                vec![
                    egui::Event::PointerMoved(corrections),
                    pointer_button(corrections, pressed)
                ]
            )
            .0
        );
    }
    let (_, output, current) = frame(2.5, vec![egui::Event::PointerMoved(egui::Pos2::ZERO)]);
    assert_eq!(current, defaults);
    assert!(text_centers(&output, noise_parameter).is_empty());
    for label in ["Speckles", "Bad pixels", "Correct row offsets"] {
        assert_eq!(text_centers(&output, label).len(), 1);
    }
    let noise = disclosure_centers(&output)[0];
    for pressed in [true, false] {
        assert!(
            !frame(
                if pressed { 3. } else { 3.1 },
                vec![
                    egui::Event::PointerMoved(noise),
                    pointer_button(noise, pressed)
                ]
            )
            .0
        );
    }
    let (_, output, current) = frame(3.5, vec![egui::Event::PointerMoved(egui::Pos2::ZERO)]);
    assert_eq!(current, defaults);
    assert!(text_centers(&output, noise_parameter).is_empty());
    assert!(text_centers(&output, "ColorDQ gain").is_empty());
    let speckles = text_centers(&output, "Speckles")[0];
    frame(
        4.,
        vec![
            egui::Event::PointerMoved(speckles),
            pointer_button(speckles, true),
        ],
    );
    let (changed, _, edited) = frame(4.1, vec![pointer_button(speckles, false)]);
    assert!(changed && !edited.despeckle);
    assert!(edited.repair.is_some() && edited.row_correction && edited.highlight_restoration);
    let corrections = disclosure_centers(&output)[1];
    for pressed in [true, false] {
        assert!(
            !frame(
                if pressed { 5. } else { 5.1 },
                vec![
                    egui::Event::PointerMoved(corrections),
                    pointer_button(corrections, pressed)
                ]
            )
            .0
        );
    }
    let (_, output, closed) = frame(5.5, vec![egui::Event::PointerMoved(egui::Pos2::ZERO)]);
    assert_eq!(closed, edited);
    assert_eq!(text_centers(&output, "Speckles").len(), 1);
    let corrections = disclosure_centers(&output)[1];
    for pressed in [true, false] {
        assert!(
            !frame(
                if pressed { 6. } else { 6.1 },
                vec![
                    egui::Event::PointerMoved(corrections),
                    pointer_button(corrections, pressed)
                ]
            )
            .0
        );
    }
    let (_, output, reopened) = frame(6.5, vec![egui::Event::PointerMoved(egui::Pos2::ZERO)]);
    assert_eq!(reopened, edited);
    assert_eq!(text_centers(&output, "Speckles").len(), 1);
    let mut saved =
        foveonic::sidecar::decode(&foveonic::sidecar::encode(&edited).unwrap()).unwrap();
    let other = egui::Context::default();
    let _ = other
        .run_ui(egui::RawInput::default(), |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                assert!(!processing(ui, &mut saved, None));
            });
        })
        .discard_textures();
    assert_eq!(saved, edited, "collapsed controls reset a saved choice");
}

#[test]
fn classic_choices_use_profile_catalogues_and_fixed_standard_mode() {
    use foveonic::source::PropertyList;
    let metadata = Metadata::synthetic(
        foveonic::source::ProcessingFamily::Classic,
        [2688, 1792],
        [("CAMMODEL".into(), "SIGMA DP1S".into())].into(),
    )
    .calibrated(foveonic::source::Calibration {
        lists: [(
            "DP1_WhiteBalanceGains".into(),
            PropertyList::new(vec![
                ("Sunlight".into(), "sun".into()),
                ("Shade".into(), "shade".into()),
            ])
            .unwrap(),
        )]
        .into(),
        ..Default::default()
    });
    assert_eq!(metadata.record.offers.white_balances, ["Sunlight", "Shade"]);
    assert_eq!(metadata.record.offers.color_modes, ["Standard"]);
    let ctx = egui::Context::default();
    let mut settings = Recipe::new("Sunlight", "Standard");
    let before = settings.clone();
    let output = ctx
        .run_ui(egui::RawInput::default(), |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                assert!(!processing(ui, &mut settings, Some(&metadata)));
            });
        })
        .discard_textures();
    assert_eq!(settings, before);
    assert_eq!(text_centers(&output, "Sunlight").len(), 1);
    assert_eq!(text_centers(&output, "Standard").len(), 1);
}

#[test]
fn classic_metadata_restores_intrinsic_correction_contract() {
    for model in [
        "SIGMA SD9",
        "SIGMA SD10",
        "SIGMA SD14",
        "SIGMA SD15",
        "SIGMA DP1",
        "SIGMA DP1S",
        "SIGMA DP1X",
        "SIGMA DP2",
        "SIGMA DP2S",
        "SIGMA DP2X",
    ] {
        let metadata = Metadata::synthetic(
            foveonic::source::ProcessingFamily::from_camera_model(model).unwrap(),
            [1, 1],
            [("CAMMODEL".into(), model.into())].into(),
        );
        let mut settings = Recipe::new("Sunlight", "Standard");
        settings.row_correction = false;
        settings.highlight_restoration = false;
        settings.reconstruction = None;
        assert!(foveonic::render::family_of(&metadata)
            .unwrap()
            .normalize(&mut settings));
        assert!(settings.row_correction);
        assert!(!settings.highlight_restoration);
        assert!(settings.reconstruction.is_none());
        assert!(!foveonic::render::family_of(&metadata)
            .unwrap()
            .normalize(&mut settings));
    }
}

#[test]
fn camera_choices_keep_loading_layout_and_saved_values_until_metadata_arrives() {
    use foveonic::source::PropertyList;
    // A render's metadata names the camera.
    let metadata = Metadata::synthetic(
        foveonic::source::ProcessingFamily::Merrill,
        [1, 1],
        [("CAMMODEL".into(), "SIGMA DP2 Merrill".into())].into(),
    )
    .calibrated(foveonic::source::Calibration {
        lists: [
            (
                "WhiteBalanceGains".into(),
                PropertyList::new(vec![
                    ("Sunlight".into(), "sun".into()),
                    ("Shade".into(), "shade".into()),
                ])
                .unwrap(),
            ),
            (
                "ColorModeCompensations".into(),
                PropertyList::new(vec![
                    ("Standard".into(), "standard".into()),
                    ("Vivid".into(), "vivid".into()),
                ])
                .unwrap(),
            ),
        ]
        .into_iter()
        .collect(),
        ..Default::default()
    });
    let empty_metadata = metadata.clone().calibrated(Default::default());
    for initial in [
        Recipe::new("", ""),
        Recipe::new("Sunlight", "Standard"),
        Recipe {
            white_balance_bias: foveonic::render::WhiteBalanceBias {
                neutral: Some([1.1, 1., 0.7]),
                warmth: 0.3,
                tint: -0.2,
            },
            ..Recipe::new("Sunlight", "Standard")
        },
        Recipe {
            rendering: Rendering::Monochrome,
            ..Recipe::new("", "")
        },
        Recipe {
            rendering: Rendering::Monochrome,
            ..Recipe::new("Sunlight", "Standard")
        },
    ] {
        let ctx = egui::Context::default();
        let mut settings = initial.clone();
        let mut time = 0.;
        let mut frame = |metadata: Option<&Metadata>, events| {
            time += 0.05;
            let mut changed = false;
            let output = ctx
                .run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(600., 1500.),
                        )),
                        time: Some(time),
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        egui::CentralPanel::default().show(ui, |ui| {
                            changed = processing(ui, &mut settings, metadata);
                        });
                    },
                )
                .discard_textures();
            (changed, output, settings.clone())
        };
        let mut anchors = None;
        for available in [None, Some(&empty_metadata), Some(&metadata), None] {
            let (changed, output, current) = frame(available, vec![]);
            assert!(!changed);
            assert_eq!(current, initial);
            let labels: &[&str] = if initial.is_monochrome() {
                assert!(text_centers(&output, "Color mode").is_empty());
                &["Mode", "Exposure", "Sharpening"]
            } else {
                &["Mode", "Color mode", "Exposure", "Sharpening"]
            };
            let positions: Vec<_> = labels
                .iter()
                .map(|label| text_centers(&output, label)[0])
                .collect();
            assert_eq!(*anchors.get_or_insert(positions.clone()), positions);
        }
        let (_, output, _) = frame(None, vec![]);
        let value = if initial.white_balance_bias.neutral.is_some() {
            "Custom"
        } else {
            foveonic::render::option_label(&initial.white_balance)
        };
        let mode_y = text_centers(&output, "Mode")[0].y;
        let point = text_centers(&output, value)
            .into_iter()
            .find(|p| (p.y - mode_y).abs() < 2.)
            .unwrap();
        for pressed in [true, false] {
            let (changed, output, current) = frame(
                None,
                vec![
                    egui::Event::PointerMoved(point),
                    pointer_button(point, pressed),
                ],
            );
            assert!(!changed);
            assert_eq!(current, initial);
            assert!(text_centers(&output, "Shade").is_empty());
        }
        frame(Some(&metadata), vec![]);
        for pressed in [true, false] {
            frame(
                Some(&metadata),
                vec![
                    egui::Event::PointerMoved(point),
                    pointer_button(point, pressed),
                ],
            );
        }
        let (_, output, _) = frame(Some(&metadata), vec![]);
        let shade = text_centers(&output, "Shade")[0];
        frame(
            Some(&metadata),
            vec![
                egui::Event::PointerMoved(shade),
                pointer_button(shade, true),
            ],
        );
        let (changed, _, current) = frame(Some(&metadata), vec![pointer_button(shade, false)]);
        assert!(changed);
        assert_eq!(current.white_balance, "Shade");
        assert!(current.white_balance_bias.is_neutral());
        assert_eq!(current.color_mode, initial.color_mode);
    }
}

#[test]
fn all_visible_editing_controls_have_explanations() {
    let ctx = egui::Context::default();
    let mut settings = Recipe::new("Sunlight", "Standard");
    settings.reconstruction = Some(Default::default());
    settings.color_dq_gain = Some(1.);
    settings.repair = Some(RepairThreshold::Camera);
    let metadata = Metadata::synthetic(
        foveonic::source::ProcessingFamily::Merrill,
        [1, 1],
        Default::default(),
    );
    let output = ctx
        .run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(600., 2000.),
                )),
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    processing_expanded(ui, &mut settings, Some(&metadata));
                });
            },
        )
        .discard_textures();
    assert!(panel_text_centers(&output, "Sensor").is_empty());
    assert!(panel_text_centers(&output, "Sensor gain").is_empty());
    for key in [
        "Mode",
        "Color mode",
        "Exposure",
        "Saturation",
        "Contrast",
        "Shadows",
        "Highlights",
        "Noise",
        "Detail",
        "Chroma noise",
        "Luma noise",
        "Banding noise",
        "Fine detail",
        "Fine size",
        "Coarse detail",
        "Coarse size",
        "ColorDQ gain",
        "Sharpen",
        "Bad pixels",
        "Speckles",
        "Correct row offsets",
    ] {
        let label = match key {
            "Chroma noise" => "Chroma",
            "Luma noise" => "Luma",
            "Banding noise" => "Column strength",
            "Fine detail" => "Fine",
            "Coarse detail" => "Coarse",
            "Fine size" | "Coarse size" => "Size",
            "Sharpen" => "Amount",
            _ => key,
        };
        assert!(
            output.shapes.iter().any(|shape| matches!(
                &shape.shape, egui::Shape::Text(text) if text.galley.job.text == label
            )),
            "control missing: {label}"
        );
        assert!(
            help::editing(if key == "Mode" { "White balance" } else { key }).is_some(),
            "help missing: {label}"
        );
    }
    assert_eq!(panel_text_centers(&output, "Highlights").len(), 2);
    assert!(help::editing("Highlight correction").is_some());
}

#[test]
fn three_highlight_choices_preserve_selectivity_threshold_and_enable_state() {
    assert_eq!(
        HIGHLIGHT_METHODS.map(|(_, label)| label),
        ["Classic", "Color Field: Local", "Color Field: Global"]
    );
    let mut settings = Recipe::new("Sunlight", "Standard");
    settings.highlight_restoration = false;
    settings.highlight_threshold_ev = Some(1.25);
    settings.color_field.selectivity = 0.5;
    // The edits the highlight menu pushes.
    let highlight_edits = |choice| {
        highlight_assignments(choice).map(|(pointer, value)| {
            crate::multi_edit_controls::Edit::Assign {
                pointer: pointer.into(),
                value,
            }
        })
    };
    for index in [2, 1, 0, 1, 2] {
        let choice = HIGHLIGHT_METHODS[index].0;
        crate::multi_edit_controls::apply(&mut settings, &highlight_edits(choice));
        assert_eq!(highlight_choice(&settings), choice);
        assert_eq!(settings.highlight_threshold_ev, Some(1.25));
        assert!(!settings.highlight_restoration);
        assert_eq!(settings.color_field.selectivity, 0.5);
        if choice.0 == HighlightMode::ColorField {
            assert_eq!(settings.color_field.approach, choice.1);
        }
        assert!(!crate::multi_edit_controls::apply(
            &mut settings,
            &highlight_edits(choice)
        ));
    }
}

#[test]
fn color_field_controls_preserve_edits_and_remain_distinct_from_stock_threshold() {
    for mode in [HighlightMode::Classic, HighlightMode::ColorField] {
        for enabled in [false, true] {
            let ctx = egui::Context::default();
            let mut settings = Recipe::new("Sunlight", "Standard");
            settings.highlight_mode = mode;
            settings.highlight_restoration = enabled;
            settings.highlight_threshold_ev = Some(1.25);
            settings.color_field.selectivity = 0.54321;
            let before = settings.clone();
            let output = ctx
                .run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(600., 2000.),
                        )),
                        ..Default::default()
                    },
                    |ui| {
                        egui::CentralPanel::default().show(ui, |ui| {
                            assert!(!processing(ui, &mut settings, None));
                        });
                    },
                )
                .discard_textures();
            assert_eq!(settings, before);
            let shown = |label: &str| {
                output.shapes.iter().any(|shape| matches!(&shape.shape,egui::Shape::Text(text) if text.galley.job.text==label))
            };
            assert!(!shown("Color donation"));
            assert!(!shown("Color agreement"));
            assert!(!shown("Boundary EV"));
            assert!(!shown("Color-field tuning"));
            assert!(!shown("Color restraint"));
            assert!(shown("Highlights"));
            let y = text_centers(&output, "Threshold").last().unwrap().y;
            assert_eq!(
                automatic_marks(&output)
                    .iter()
                    .filter(|position| (position.y - y).abs() < 2.)
                    .count(),
                if mode == HighlightMode::Classic { 1 } else { 0 },
                "only Classic marks its automatic threshold"
            );
            assert!(
                text_centers(&output, "Highlights").last().unwrap().y
                    < text_centers(&output, "Threshold").last().unwrap().y
            );
            assert!(shown("Threshold"));
            for label in [
                "Highlight method",
                "Color-field highlights",
                "Highlight correction",
            ] {
                assert!(help::editing(label).is_some());
            }
        }
    }
}

#[test]
fn highlight_methods_restore_their_recipe_choice_and_respect_bypass() {
    for ((mode, approach), label) in HIGHLIGHT_METHODS {
        let ctx = egui::Context::default();
        let mut settings = Recipe::new("Sunlight", "Standard");
        settings.highlight_mode = mode;
        settings.color_field.approach = approach;
        settings.highlight_threshold_ev = (mode != HighlightMode::Classic).then_some(1.25);
        settings.color_field.selectivity = if mode == HighlightMode::Classic {
            0.5
        } else {
            0.
        };
        let amount = |s: &Recipe| {
            if mode == HighlightMode::Classic {
                s.highlight_threshold_ev
            } else {
                Some(s.color_field.selectivity)
            }
        };
        let reset = 0.;
        let frame = |time: f64, events: Vec<egui::Event>, settings: &mut Recipe| {
            let mut changed = false;
            let output = ctx
                .run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(600., 2000.),
                        )),
                        time: Some(time),
                        events: held(events),
                        ..Default::default()
                    },
                    |ui| {
                        egui::CentralPanel::default().show(ui, |ui| {
                            changed |= processing(ui, settings, None);
                        });
                    },
                )
                .discard_textures();
            (output, changed)
        };
        let (output, changed) = frame(0., Vec::new(), &mut settings);
        assert!(!changed);
        let y = text_centers(&output, "Threshold").last().unwrap().y;
        let auto = text_centers(&output, "auto")
            .into_iter()
            .find(|position| (position.y - y).abs() < 2.);
        if mode == HighlightMode::Classic {
            assert_eq!(amount(&settings), None, "Classic starts in Auto");
            let auto = auto.expect("Classic's value box reads auto");
            let mut requested = false;
            for (time, pressed) in [(0.1, true), (0.2, false)] {
                requested |= frame(
                    time,
                    vec![
                        egui::Event::PointerMoved(auto),
                        command_button(auto, pressed),
                    ],
                    &mut settings,
                )
                .1;
            }
            assert!(requested);
            assert_eq!(amount(&settings), Some(reset));
        } else {
            assert!(auto.is_none(), "{label} has no Auto");
            assert_eq!(amount(&settings), Some(0.), "Color Field starts at zero");
        }
        frame(0.6, Vec::new(), &mut settings);
        for (time, pos, pressed) in [
            (1., egui::pos2(420., y), Some(true)),
            (1.1, egui::pos2(250., y), None),
            (1.2, egui::pos2(250., y), Some(false)),
        ] {
            let before = settings.clone();
            let mut events = vec![egui::Event::PointerMoved(pos)];
            if let Some(pressed) = pressed {
                events.push(pointer_button(pos, pressed));
            }
            let (_, changed) = frame(time, events, &mut settings);
            if pressed != Some(false) {
                assert_ne!(
                    amount(&before),
                    amount(&settings),
                    "{label} must accept slider edits"
                );
                assert!(changed, "{label} must request rendering");
            }
            let mut expected = before;
            if mode == HighlightMode::Classic {
                expected.highlight_threshold_ev = settings.highlight_threshold_ev;
            } else {
                expected.color_field.selectivity = settings.color_field.selectivity;
            }
            assert_eq!(
                settings, expected,
                "only the current method's amount may change"
            );
        }
        let pos = egui::pos2(350., y);
        let expected = (mode != HighlightMode::Classic).then_some(reset);
        let mut reset_requested = false;
        for (time, pressed) in [(2., true), (2.1, false), (2.2, true), (2.3, false)] {
            let before = amount(&settings);
            frame(
                time,
                vec![egui::Event::PointerMoved(pos), pointer_button(pos, pressed)],
                &mut settings,
            );
            reset_requested |= before != expected && amount(&settings) == expected;
        }
        assert_eq!(
            amount(&settings),
            expected,
            "the camera threshold follows Auto, Color Field restores its manual value"
        );
        assert!(reset_requested);
        if let Some(auto) = auto {
            for (time, pressed) in [(3., true), (3.1, false)] {
                frame(
                    time,
                    vec![
                        egui::Event::PointerMoved(auto),
                        command_button(auto, pressed),
                    ],
                    &mut settings,
                );
            }
            assert_eq!(
                amount(&settings),
                Some(0.),
                "a modifier-click leaves the restored Auto at its current value"
            );
        }
        settings.highlight_restoration = false;
        if mode == HighlightMode::Classic {
            settings.highlight_threshold_ev = Some(0.5);
        } else {
            settings.color_field.selectivity = 0.5;
        }
        // Present disabled hit regions before the next pointer interaction.
        assert!(!frame(3.7, Vec::new(), &mut settings).1);
        let disabled = settings.clone();
        for (time, position, pressed) in [
            (4., pos, true),
            (4.1, pos, false),
            (5., auto.unwrap_or(pos), true),
            (5.1, auto.unwrap_or(pos), false),
        ] {
            assert!(
                !frame(
                    time,
                    vec![
                        egui::Event::PointerMoved(position),
                        pointer_button(position, pressed)
                    ],
                    &mut settings
                )
                .1
            );
            assert_eq!(settings, disabled);
        }
        let (output, _) = frame(5.5, Vec::new(), &mut settings);
        let checkbox = *text_centers(&output, "Highlights").last().unwrap();
        let mut requested = false;
        for (time, pressed) in [(6., true), (6.1, false)] {
            requested |= frame(
                time,
                vec![
                    egui::Event::PointerMoved(checkbox),
                    pointer_button(checkbox, pressed),
                ],
                &mut settings,
            )
            .1;
        }
        let mut enabled = disabled;
        enabled.highlight_restoration = true;
        assert_eq!(settings, enabled, "checkbox enables only reconstruction");
        assert!(requested, "checkbox must request rendering");
    }
}

#[test]
fn colordq_stays_inside_collapsed_noise_advanced_and_repair_has_no_parameter_row() {
    for reconstruction in [false, true] {
        for manual_gain in [None, Some(1.2)] {
            let ctx = egui::Context::default();
            let mut settings = Recipe::new("Sunlight", "Standard");
            settings.reconstruction = reconstruction.then(Default::default);
            settings.color_dq_gain = manual_gain;
            let before = settings.clone();
            let output = ctx
                .run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(600., 2000.),
                        )),
                        ..Default::default()
                    },
                    |ui| {
                        egui::CentralPanel::default().show(ui, |ui| {
                            assert!(!processing(ui, &mut settings, None));
                        });
                    },
                )
                .discard_textures();
            assert_eq!(settings, before);
            let position = |label: &str| {
                output.shapes.iter().find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.job.text == label => Some(text.pos.y),
                    _ => None,
                })
            };
            assert!(position("Bad pixels").is_none());
            assert_eq!(
                output
                    .shapes
                    .iter()
                    .filter(|shape| matches!(
                        &shape.shape,
                        egui::Shape::Text(text) if text.galley.job.text == "Noise"
                    ))
                    .count(),
                1,
                "the section heading and enable toggle must share one label"
            );
            assert!(position("Reconstruction").is_none());
            assert!(position("Advanced reconstruction").is_none());
            assert!(
                position("Classic").is_some(),
                "the selected highlight method is explicit"
            );
            for removed in [
                "Camera-record repair",
                "Min. badness",
                "Waiting for camera cutoff",
                "ColorDQ inactive without reconstruction",
            ] {
                assert!(position(removed).is_none(), "obsolete control: {removed}");
            }
            assert!(position("ColorDQ gain").is_none());
            let auto_buttons = output
                .shapes
                .iter()
                .filter(|shape| {
                    matches!(
                        &shape.shape,
                        egui::Shape::Text(text) if text.galley.job.text == "A"
                    )
                })
                .count();
            assert_eq!(
                auto_buttons, 1,
                "only Dehaze's shadow tone keeps an A button"
            );
            let advanced_headers = disclosure_centers(&output).len();
            assert_eq!(advanced_headers, 2);
            if reconstruction {
                let y = disclosure_centers(&output)[0].y;
                assert!(y > position("Banding").unwrap());
                assert!(y < position("Detail").unwrap());
                assert!(y < position("Sharpening").unwrap());
            }
        }
    }
}

#[test]
fn automatic_rows_replace_checkboxes_and_noise_explanation_is_not_inline() {
    for manual in [false, true] {
        let ctx = egui::Context::default();
        let mut settings = Recipe::new("Sunlight", "Standard");
        settings.reconstruction = Some(Default::default());
        if manual {
            settings.color_dq_gain = Some(1.);
        }
        let before = settings.clone();
        let output = ctx
            .run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(600., 2000.),
                    )),
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        assert!(!processing_expanded(ui, &mut settings, None));
                    });
                },
            )
            .discard_textures();
        assert_eq!(settings, before);
        let texts: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Text(text) => Some(text.galley.job.text.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(
            texts.iter().filter(|text| **text == "A").count(),
            1,
            "only Dehaze's shadow tone keeps an A button"
        );
        assert!(!texts.contains(&"No estimate"));
        assert!(texts.contains(&"ColorDQ gain"));
        assert!(help::automatic("ColorDQ gain").is_some());
        assert!(texts.contains(&"Bad pixels"));
        assert!(!texts.contains(&"Min. badness"));
        assert!(!texts.iter().any(|text| text.contains("Noise preset 0")
            || *text == "Auto ColorDQ"
            || *text == "Manual cutoff"));
    }
}

/// Start the store for one editing photo whose `pointer` holds `manual`, or
/// is in Auto, with the automatic value `calculated`, as the runtime does.
fn automatic_store(
    ctx: &egui::Context,
    pointer: &str,
    manual: Option<f32>,
    calculated: Option<f32>,
) {
    let with = |value: Option<f32>| {
        let mut settings = serde_json::to_value(Recipe::new("Sunlight", "Standard")).unwrap();
        *settings.pointer_mut(pointer).unwrap() = serde_json::json!(value);
        serde_json::from_value(settings).unwrap()
    };
    let mut target = crate::multi_edit_controls::Target::new(
        "photo".into(),
        with(manual),
        &with(manual.or(calculated)),
    );
    target.automatic.insert(
        pointer.to_owned(),
        crate::multi_edit_controls::AutomaticValue {
            on: manual.is_none(),
            value: calculated.map(f64::from),
        },
    );
    crate::multi_edit_controls::begin(ctx, vec![std::sync::Arc::new(target)], None);
}

/// One automatic row drawn alone over a store holding one photo.
struct AutomaticRow {
    ctx: egui::Context,
    label: &'static str,
    manual: Option<f32>,
    default: f32,
    calculated: Option<f32>,
    time: f64,
}
impl AutomaticRow {
    /// The value box, at the right of the row.
    const FIELD: egui::Pos2 = egui::pos2(362., 18.);
    const RANGE: RangeInclusive<f32> = 0. ..=2.;

    fn new(label: &'static str, manual: Option<f32>, calculated: Option<f32>) -> Self {
        let ctx = egui::Context::default();
        crate::widgets::install_style(&ctx);
        let mut row = Self {
            ctx,
            label,
            manual,
            default: 1.,
            calculated,
            time: 0.,
        };
        row.frame(vec![]);
        row
    }
    fn frame(&mut self, events: Vec<egui::Event>) -> (bool, egui::FullOutput) {
        self.time += 0.1;
        let mut changed = false;
        let output = self
            .ctx
            .run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(400., 100.),
                    )),
                    time: Some(self.time),
                    events: held(events),
                    ..Default::default()
                },
                |ui| {
                    let pointer = match self.label {
                        "ColorDQ gain" => "/color_dq_gain",
                        "Sharpen" => "/sharpen_amount",
                        _ => unreachable!(),
                    };
                    automatic_store(ui.ctx(), pointer, self.manual, self.calculated);
                    egui::CentralPanel::default().show(ui, |ui| {
                        changed = crate::multi_edit_controls::field(ui, pointer, |ui| {
                            automatic_adjustment(
                                ui,
                                self.label,
                                &mut self.manual,
                                Self::RANGE,
                                self.default,
                                super::common::RowControls::default(),
                            )
                        });
                    });
                    crate::multi_edit_controls::finish(ui.ctx());
                },
            )
            .discard_textures();
        (changed, output)
    }
    /// Press and release at `pos`, with Command or Ctrl when `command`.
    fn click(&mut self, pos: egui::Pos2, command: bool) -> bool {
        let button = if command {
            command_button
        } else {
            pointer_button
        };
        let pressed = self.frame(vec![egui::Event::PointerMoved(pos), button(pos, true)]);
        let released = self.frame(vec![button(pos, false)]);
        pressed.0 || released.0
    }
    /// Type `text` into the value box and press Enter.
    fn type_text(&mut self, text: &str) -> bool {
        let mut changed = self.click(Self::FIELD, false);
        changed |= self.frame(vec![egui::Event::Text(text.into())]).0;
        changed |= self
            .frame(vec![egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Default::default(),
            }])
            .0;
        changed | self.frame(vec![]).0
    }
    /// What the value box reads, the slider's automatic marks, and whether its
    /// handle is drawn blue.
    fn shown(&mut self) -> (String, Vec<egui::Pos2>, bool) {
        let (_, output) = self.frame(vec![]);
        let text = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text)
                    if (text.pos.x..text.pos.x + text.galley.size().x).contains(&Self::FIELD.x) =>
                {
                    Some(text.galley.job.text.clone())
                }
                _ => None,
            })
            .unwrap();
        let selected = self.ctx.global_style().visuals.selection.bg_fill;
        let blue = output.shapes.iter().any(|shape| {
            matches!(&shape.shape, egui::Shape::Circle(circle)
                if circle.radius == crate::multi_edit_controls::HANDLE_RADIUS
                    && circle.fill == selected)
        });
        (text, automatic_marks(&output), blue)
    }
}

#[test]
fn automatic_rows_enter_and_leave_auto_by_each_route() {
    for label in ["ColorDQ gain", "Sharpen"] {
        let calculated = 1.4;
        let mut row = AutomaticRow::new(label, None, Some(calculated));
        let (text, marks, blue) = row.shown();
        assert_eq!(text, "auto", "{label}: Auto reads auto");
        assert!(blue, "{label}: the handle is blue in Auto");
        assert_eq!(marks.len(), 1, "{label}: Auto is marked");

        // A modifier-click in Auto keeps the exact automatic value.
        assert!(row.click(AutomaticRow::FIELD, true), "{label}");
        assert_eq!(row.manual, Some(calculated), "{label}: keeps the value");
        let (text, marks_after, blue) = row.shown();
        assert_eq!(text, "1.40");
        assert!(!blue, "{label}: a manual handle is not blue");
        assert_eq!(marks_after, marks, "{label}: the mark stays in manual");

        // Another modifier-click turns Auto back on.
        assert!(row.click(AutomaticRow::FIELD, true));
        assert_eq!(row.manual, None, "{label}: Auto is on again");

        // Typing a number makes it manual. Typing auto or a turns Auto on.
        assert!(row.type_text("1.7"));
        assert_eq!(row.manual, Some(1.7), "{label}: a typed number");
        assert!(row.type_text("A"));
        assert_eq!(row.manual, None, "{label}: typed A");
        assert!(row.type_text("0.5"));
        assert!(row.type_text(" Auto "));
        assert_eq!(row.manual, None, "{label}: typed auto");

        // Typing the automatic value itself still makes it manual.
        assert!(row.type_text("1.4"));
        assert_eq!(
            row.manual,
            Some(calculated),
            "{label}: a typed equal number"
        );
        assert!(row.type_text("auto"));
        assert_eq!(row.manual, None);

        // An ordinary click only starts text entry.
        row.click(AutomaticRow::FIELD, false);
        row.frame(vec![egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        }]);
        row.frame(vec![]);
        assert_eq!(row.manual, None, "{label}: a plain click keeps Auto");

        // Dragging the slider makes it manual.
        let slider = egui::pos2(150., 18.);
        let (changed, _) = row.frame(vec![
            egui::Event::PointerMoved(slider),
            pointer_button(slider, true),
        ]);
        row.frame(vec![pointer_button(slider, false)]);
        assert!(changed, "{label}: the slider is editable from Auto");
        assert!(row.manual.is_some());

        // Escape abandons typed text.
        row.click(AutomaticRow::FIELD, false);
        row.frame(vec![egui::Event::Text("a".into())]);
        row.frame(vec![egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        }]);
        row.frame(vec![]);
        row.frame(vec![]);
        assert!(row.manual.is_some(), "{label}: Escape keeps the value");

        // A nudge from Auto starts at the automatic value.
        assert!(row.click(AutomaticRow::FIELD, true));
        assert_eq!(row.manual, None);
        row.click(AutomaticRow::FIELD, false);
        let (changed, _) = row.frame(vec![arrow(egui::Key::ArrowUp, false)]);
        assert!(changed, "{label}: a nudge from Auto edits");
        assert!(row.manual.is_some_and(|value| value > calculated));
    }
}

#[test]
fn a_modifier_click_on_the_slider_toggles_auto_without_moving_the_value() {
    let calculated = 1.4;
    let mut row = AutomaticRow::new("Sharpen", None, Some(calculated));
    let handle = row.shown().1[0];
    let track = egui::pos2(handle.x - 60., handle.y);
    for (name, pos) in [("track", track), ("handle", handle)] {
        // In Auto, the click keeps the automatic value, wherever it lands.
        assert!(row.click(pos, true), "{name}");
        assert_eq!(row.manual, Some(calculated), "{name}: keeps the value");
        // From manual, it turns Auto on again without a drag.
        assert!(row.click(pos, true), "{name}");
        assert_eq!(row.manual, None, "{name}: Auto is on again");
    }
    // Moving with the button and modifier held does not drag the value.
    row.click(track, true);
    let held_drag = |row: &mut AutomaticRow, end: egui::Pos2| {
        row.frame(vec![
            egui::Event::PointerMoved(handle),
            command_button(handle, true),
        ]);
        row.frame(vec![egui::Event::PointerMoved(end)]);
        row.frame(vec![command_button(end, false)]);
    };
    held_drag(&mut row, track);
    assert_eq!(row.manual, None, "the modifier press only toggled");
    // A plain press on the track still sets a manual value there.
    row.click(track, false);
    assert!(row.manual.is_some_and(|value| value < calculated));
}

#[test]
fn automatic_mark_follows_the_value_on_the_slider_track() {
    let mut low = AutomaticRow::new("Sharpen", Some(1.), Some(0.5));
    let mut high = AutomaticRow::new("Sharpen", Some(1.), Some(1.5));
    let low = low.shown().1[0];
    let high = high.shown().1[0];
    assert!((low.y - high.y).abs() < 0.01);
    // Half the range apart on the same track.
    let mut middle = AutomaticRow::new("Sharpen", Some(1.), Some(1.));
    let middle = middle.shown().1[0];
    assert!((middle.x - (low.x + high.x) / 2.).abs() < 0.01);
    assert!(high.x > low.x);
}

#[test]
fn a_manual_value_equal_to_auto_stays_manual_and_unstyled() {
    let calculated = 1.4;
    let mut row = AutomaticRow::new("Sharpen", Some(calculated), Some(calculated));
    row.default = calculated;
    let (text, marks, blue) = row.shown();
    assert_eq!(text, "1.40", "the box shows the number, not auto");
    assert!(!blue, "blue reflects the Auto mode only");
    assert_eq!(marks.len(), 1);
    assert_eq!(row.manual, Some(calculated));
    // Typing the same number, dragging onto the mark or resetting to an equal
    // default all leave it manual.
    row.type_text("1.4");
    assert_eq!(row.manual, Some(calculated));
    let mark = marks[0];
    let slider = egui::pos2(100., 18.);
    row.frame(vec![
        egui::Event::PointerMoved(slider),
        pointer_button(slider, true),
    ]);
    row.frame(vec![egui::Event::PointerMoved(mark)]);
    row.frame(vec![pointer_button(mark, false)]);
    assert!(row
        .manual
        .is_some_and(|value| (value - calculated).abs() < 0.05));
    for pressed in [true, false, true, false] {
        row.frame(vec![
            egui::Event::PointerMoved(slider),
            pointer_button(slider, pressed),
        ]);
    }
    assert_eq!(row.manual, Some(calculated), "reset to the equal default");
    assert!(!row.shown().2);
}

#[test]
fn an_unknown_automatic_value_has_no_mark_and_auto_cannot_turn_on() {
    let mut row = AutomaticRow::new("Sharpen", Some(1.2), None);
    assert!(row.shown().1.is_empty(), "no mark without a value");
    row.click(AutomaticRow::FIELD, true);
    assert_eq!(row.manual, Some(1.2), "the modifier-click does nothing");
    row.type_text("auto");
    assert_eq!(row.manual, Some(1.2), "typing auto does nothing");
    // A saved Auto request still reads auto, and the click cannot leave it.
    let mut row = AutomaticRow::new("Sharpen", None, None);
    assert_eq!(row.shown().0, "auto");
    row.click(AutomaticRow::FIELD, true);
    assert_eq!(row.manual, None);
}

#[test]
fn automatic_rows_share_the_slider_width_of_ordinary_rows() {
    let ctx = egui::Context::default();
    crate::widgets::install_style(&ctx);
    let mut plain = 1_f32;
    let mut automatic = None;
    let output = ctx
        .run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(400., 100.),
                )),
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    adjustment(ui, "Contrast", &mut plain, 0. ..=2., 1.);
                    automatic_adjustment(
                        ui,
                        "Sharpen",
                        &mut automatic,
                        0. ..=2.,
                        1.,
                        super::common::RowControls::default(),
                    );
                });
            },
        )
        .discard_textures();
    let track = crate::widgets::slider_track_fill(&ctx.global_style().visuals);
    let tracks: Vec<_> = output
        .shapes
        .iter()
        .filter_map(|shape| match &shape.shape {
            egui::Shape::Rect(rect) if rect.fill == track => Some(rect.rect),
            _ => None,
        })
        .collect();
    assert_eq!(tracks.len(), 2);
    assert_eq!(tracks[0].x_range(), tracks[1].x_range());
    assert!(tracks[1].top() > tracks[0].bottom());
}

#[test]
fn correction_groups_align_checkboxes_and_keep_highlights_inline() {
    for width in [320., 600.] {
        let ctx = egui::Context::default();
        let mut settings = Recipe::new("Sunlight", "Standard");
        settings.highlight_threshold_ev = Some(1.25);
        let output = ctx
            .run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(width, 2400.),
                    )),
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        assert!(!processing_expanded(ui, &mut settings, None));
                    });
                },
            )
            .discard_textures();
        let bounds = |label: &str| {
            output
                .shapes
                .iter()
                .rev()
                .filter(|shape| shape.clip_rect.min == egui::Pos2::ZERO)
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.job.text == label => {
                        Some(egui::Rect::from_min_size(text.pos, text.galley.size()))
                    }
                    _ => None,
                })
                .unwrap()
        };
        let label = bounds("Threshold");
        assert!(label.left() < bounds("Bad pixels").left());
        assert_eq!(bounds("Banding").left(), bounds("Speckles").left());
        assert!(bounds("Noise").top() < bounds("Correct row offsets").top());
        assert!(bounds("Correct row offsets").top() < bounds("Detail").top());
        let ordered = [
            "Tone",
            "Noise",
            "Sharpening",
            "Amount",
            "Corrections",
            "Highlights",
            "Advanced",
            "Bad pixels",
        ];
        for pair in ordered.windows(2) {
            assert!(
                bounds(pair[0]).top() < bounds(pair[1]).top(),
                "incorrect group order: {pair:?}"
            );
        }
        {
            let item = bounds("1.25");
            assert!(
                (item.center().y - label.center().y).abs() < 2.,
                "control is not inline at width {width}"
            );
            assert!(
                item.left() > label.right(),
                "control overlaps label at width {width}"
            );
            assert!(
                item.right() <= width - 8.,
                "control exceeds pane at width {width}"
            );
        }
    }
}

#[test]
fn tone_and_correction_highlights_have_independent_controls() {
    let ctx = egui::Context::default();
    let mut settings = Recipe::new("Sunlight", "Standard");
    settings.photographic.tone_method = foveonic::render::PhotographicMethod::Universal;
    let mut frame = |time, events| {
        let mut changed = false;
        let output = ctx
            .run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(400., 1600.),
                    )),
                    time: Some(time),
                    events: held(events),
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        changed = processing(ui, &mut settings, None);
                    });
                },
            )
            .discard_textures();
        (changed, output, settings.clone())
    };
    frame(0., vec![]);
    let (_, output, _) = frame(0.1, vec![]);
    let highlights: Vec<_> = output
        .shapes
        .iter()
        .filter_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.job.text == "Highlights" => {
                Some(text.pos + text.galley.size() * 0.5)
            }
            _ => None,
        })
        .collect();
    assert_eq!(highlights.len(), 2);
    let auto = output
        .shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            egui::Shape::Text(text)
                if text.galley.job.text == "auto"
                    && (text.pos.y + text.galley.size().y * 0.5
                        - text_centers(&output, "Threshold").last().unwrap().y)
                        .abs()
                        < 2. =>
            {
                Some(text.pos + text.galley.size() * 0.5)
            }
            _ => None,
        })
        .unwrap();
    let event = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };
    let tone_slider = egui::pos2(280., highlights[0].y);
    frame(
        1.,
        vec![
            egui::Event::PointerMoved(tone_slider),
            event(tone_slider, true),
        ],
    );
    let (_, _, tone) = frame(1.1, vec![event(tone_slider, false)]);
    assert_ne!(tone.tonal_ranges.highlights, 0.);
    assert_eq!(tone.tone.highlights, 0.);
    assert_eq!(tone.highlight_threshold_ev, None);
    assert!(tone.highlight_restoration);
    frame(
        2.,
        vec![egui::Event::PointerMoved(auto), command_button(auto, true)],
    );
    let (changed, _, manual) = frame(2.1, vec![command_button(auto, false)]);
    assert!(changed);
    assert_eq!(manual.highlight_threshold_ev, Some(0.));
    assert_eq!(manual.tone, tone.tone);
    frame(2.2, vec![]);
    let correction_slider = egui::pos2(280., text_centers(&output, "Threshold").last().unwrap().y);
    frame(
        3.,
        vec![
            egui::Event::PointerMoved(correction_slider),
            event(correction_slider, true),
        ],
    );
    let (_, _, edited) = frame(3.1, vec![event(correction_slider, false)]);
    assert!(edited.highlight_threshold_ev.unwrap() > 0.);
    assert_eq!(edited.tone, tone.tone);
    assert_eq!(edited.tonal_ranges, tone.tonal_ranges);
    frame(
        4.,
        vec![
            egui::Event::PointerMoved(highlights[1]),
            event(highlights[1], true),
        ],
    );
    let (changed, _, disabled) = frame(4.1, vec![event(highlights[1], false)]);
    assert!(changed && !disabled.highlight_restoration);
    assert_eq!(disabled.tone, tone.tone);
    assert_eq!(
        disabled.highlight_threshold_ev,
        edited.highlight_threshold_ev
    );
}

#[test]
fn tone_methods_show_only_their_active_controls_and_preserve_edits() {
    use foveonic::render::PhotographicMethod;
    let ctx = egui::Context::default();
    let mut settings = Recipe::new("Sunlight", "Standard");
    settings.tone.shadows = 0.4;
    settings.tone.highlights = -0.3;
    settings.tonal_ranges.shadows = 0.6;
    settings.photographic.local_contrast = 0.2;
    settings.photographic.base_response = foveonic::render::BaseResponse::Strong;
    for method in [
        PhotographicMethod::Reference,
        PhotographicMethod::Universal,
        PhotographicMethod::Reference,
    ] {
        settings.photographic.tone_method = method;
        let before = settings.clone();
        let output = ctx
            .run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(400., 900.),
                    )),
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        assert!(!unedited(ui, &settings, None, |ui, s| common::tone(
                            ui,
                            s,
                            foveonic::render::family(ProcessingFamily::Merrill),
                        )));
                    });
                },
            )
            .discard_textures();
        for label in ["Exposure", "Contrast", "Shadows", "Highlights"] {
            assert_eq!(text_centers(&output, label).len(), 1, "{method:?}: {label}");
        }
        for label in ["Blacks", "Whites", "Brightness", "Clarity", "Adaptive"] {
            assert_eq!(
                !text_centers(&output, label).is_empty(),
                method == PhotographicMethod::Universal,
                "{method:?}: {label}"
            );
        }
        assert!(text_centers(&output, "Camera curve").is_empty());
        assert!(text_centers(&output, "DNG | TIFF").is_empty());
        assert!(text_centers(&output, "TIFF").is_empty());
        assert_eq!(settings, before);
    }
}

#[test]
fn tone_and_saturation_have_separate_rows_and_visible_tonal_group() {
    let mut settings = Recipe::new("Sunlight", "Standard");
    settings.photographic.tone_method = foveonic::render::PhotographicMethod::Universal;
    settings.photographic.saturation_method = foveonic::render::PhotographicMethod::Universal;
    settings.photographic.perceptual.saturation = 0.014;
    settings.photographic.perceptual.contrast = 0.123456;
    let before = settings.clone();
    let draw = |settings: &mut Recipe, saturation: bool| {
        egui::Context::default()
            .run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(400., 1500.),
                    )),
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        let changed = unedited(ui, settings, None, |ui, settings| {
                            if saturation {
                                super::saturation::show(ui, settings)
                            } else {
                                common::tone(
                                    ui,
                                    settings,
                                    foveonic::render::family(ProcessingFamily::Merrill),
                                )
                            }
                        });
                        assert!(!changed);
                    });
                },
            )
            .discard_textures()
    };
    let tone = draw(&mut settings, false);
    for label in [
        "Exposure",
        "Shadows",
        "Highlights",
        "Blacks",
        "Whites",
        "Brightness",
        "Contrast",
    ] {
        assert_eq!(text_centers(&tone, label).len(), 1, "{label}");
    }
    for label in ["Saturation", "Amount", "Midtones", "Perceptual saturation"] {
        assert!(text_centers(&tone, label).is_empty());
    }
    let sat = draw(&mut settings, true);
    for label in ["Amount", "Contrast", "Shadows", "Midtones", "Highlights"] {
        assert_eq!(text_centers(&sat, label).len(), 1, "{label}");
    }
    let column_x = text_centers(&sat, "Amount")[0].x;
    for (output, labels) in [
        (
            &tone,
            &[
                "Method",
                "Exposure",
                "Brightness",
                "Contrast",
                "Clarity",
                "Shadows",
                "Highlights",
                "Blacks",
                "Whites",
            ][..],
        ),
        (
            &sat,
            &[
                "Method",
                "Amount",
                "Contrast",
                "Shadows",
                "Midtones",
                "Highlights",
            ][..],
        ),
    ] {
        for label in labels {
            assert!(
                (text_centers(output, label)[0].x - column_x).abs() < 0.1,
                "{label} must share Tone/Saturation's column"
            );
        }
        for old in [
            "Tone method",
            "Saturation method",
            "Local contrast",
            "Invert lightness",
        ] {
            assert!(text_centers(output, old).is_empty());
        }
    }
    assert!(text_centers(&sat, "Saturation by tone").is_empty());
    assert_eq!(text_centers(&sat, "0.01").len(), 1);
    assert_eq!(text_centers(&sat, "0.12").len(), 1);
    assert_eq!(settings, before);
}

#[test]
fn highlight_row_keeps_inline_enable_auto_manual_value_and_reset() {
    for initial in [None, Some(1_f32)] {
        let ctx = egui::Context::default();
        let mut manual = initial;
        let mut enabled = true;
        let mut frame = |time, events| {
            let mut changed = false;
            let output = ctx
                .run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(400., 100.),
                        )),
                        time: Some(time),
                        events: held(events),
                        ..Default::default()
                    },
                    |ui| {
                        let pointer = "/highlight_threshold_ev";
                        automatic_store(ui.ctx(), pointer, manual, Some(0.));
                        egui::CentralPanel::default().show(ui, |ui| {
                            changed = crate::multi_edit_controls::field(ui, pointer, |ui| {
                                automatic_adjustment(
                                    ui,
                                    "Highlight correction",
                                    &mut manual,
                                    -2. ..=2.,
                                    0.,
                                    super::common::RowControls {
                                        enabled: Some(&mut enabled),
                                        ..Default::default()
                                    },
                                )
                            });
                        });
                        let edits = crate::multi_edit_controls::finish(ui.ctx());
                        if edits
                            .iter()
                            .any(|e| matches!(e, crate::multi_edit_controls::Edit::Reset { .. }))
                        {
                            let mut settings = Recipe {
                                highlight_threshold_ev: manual,
                                ..Default::default()
                            };
                            crate::multi_edit_controls::apply(&mut settings, &edits);
                            manual = settings.highlight_threshold_ev;
                        }
                    },
                )
                .discard_textures();
            (changed, output, enabled, manual)
        };
        frame(0., vec![]);
        let (_, output, _, _) = frame(0.1, vec![]);
        let center = |label: &str| {
            output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.job.text == label => {
                        Some(text.pos + text.galley.size() * 0.5)
                    }
                    _ => None,
                })
                .unwrap()
        };
        let checkbox = center("Threshold");
        let mark = automatic_marks(&output)[0];
        assert!(
            (checkbox.y - mark.y).abs() < 2.,
            "enable and Auto must be inline"
        );
        let auto = egui::pos2(362., 18.);
        let event = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        frame(
            1.,
            vec![egui::Event::PointerMoved(checkbox), event(checkbox, true)],
        );
        let (changed, _, enabled, value) = frame(1.1, vec![event(checkbox, false)]);
        assert!(changed && !enabled);
        assert_eq!(value, initial);
        for (i, (pos, command)) in [(auto, true), (egui::pos2(220., 18.), false), (auto, false)]
            .into_iter()
            .enumerate()
        {
            let time = 2. + i as f64;
            let event = if command { command_button } else { event };
            assert!(!frame(time, vec![egui::Event::PointerMoved(pos), event(pos, true)]).0);
            let (changed, _, enabled, value) = frame(time + 0.1, vec![event(pos, false)]);
            assert!(!changed && !enabled);
            assert_eq!(value, initial);
        }
        frame(
            5.,
            vec![egui::Event::PointerMoved(checkbox), event(checkbox, true)],
        );
        let (changed, _, enabled, value) = frame(5.1, vec![event(checkbox, false)]);
        assert!(changed && enabled);
        assert_eq!(value, initial);
        frame(
            6.,
            vec![egui::Event::PointerMoved(auto), command_button(auto, true)],
        );
        let (changed, _, _, value) = frame(6.1, vec![command_button(auto, false)]);
        assert!(changed);
        assert_eq!(value, if initial.is_none() { Some(0.) } else { None });
        if initial.is_some() {
            frame(
                7.,
                vec![egui::Event::PointerMoved(auto), command_button(auto, true)],
            );
            assert_eq!(frame(7.1, vec![command_button(auto, false)]).3, Some(0.));
        }
        frame(8., vec![]);
        let slider = egui::pos2(290., 18.);
        let (changed, _, _, value) = frame(
            9.,
            vec![egui::Event::PointerMoved(slider), event(slider, true)],
        );
        assert!(changed);
        assert!(value.unwrap() > 0.);
        frame(9.1, vec![event(slider, false)]);
        let mut value = None;
        for (time, pressed) in [(10., true), (10.05, false), (10.1, true), (10.15, false)] {
            value = frame(
                time,
                vec![egui::Event::PointerMoved(slider), event(slider, pressed)],
            )
            .3;
        }
        assert_eq!(value, None, "the default recipe follows Auto");
        let field = egui::pos2(362., 18.);
        frame(
            11.,
            vec![egui::Event::PointerMoved(field), event(field, true)],
        );
        frame(11.1, vec![event(field, false)]);
        frame(11.2, vec![egui::Event::Text("1.25".into())]);
        let enter = egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        };
        assert_eq!(frame(11.3, vec![enter]).3, Some(1.25));
        frame(
            12.,
            vec![egui::Event::PointerMoved(field), event(field, true)],
        );
        frame(12.1, vec![event(field, false)]);
        let (changed, _, _, value) = frame(12.2, vec![arrow(egui::Key::ArrowUp, false)]);
        assert!(changed);
        assert!((value.unwrap() - 1.35).abs() < 0.000001);
    }
}

#[test]
fn bad_pixel_repair_checkbox_disables_and_restores_camera_selection() {
    let ctx = egui::Context::default();
    let mut settings = Recipe::new("Sunlight", "Standard");
    let mut time = 0.;
    let mut render = |events| {
        time += 0.25;
        let mut changed = false;
        let output = ctx
            .run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(600., 2000.),
                    )),
                    time: Some(time),
                    events,
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        changed = processing(ui, &mut settings, None);
                    });
                },
            )
            .discard_textures();
        (changed, output, settings.repair, settings.color_dq_gain)
    };
    render(vec![]);
    let (_, output, repair, _) = render(vec![]);
    assert_eq!(repair, Some(RepairThreshold::Camera));
    let advanced = *text_centers(&output, "Advanced").last().unwrap();
    for pressed in [true, false] {
        assert!(
            !render(vec![
                egui::Event::PointerMoved(advanced),
                pointer_button(advanced, pressed)
            ])
            .0
        );
    }
    let (_, output, _, _) = render(vec![egui::Event::PointerMoved(egui::Pos2::ZERO)]);
    let point = output
        .shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.job.text == "Bad pixels" => {
                Some(text.pos + text.galley.size() * 0.5)
            }
            _ => None,
        })
        .unwrap();
    for expected in [None, Some(RepairThreshold::Camera)] {
        let event = |pressed| egui::Event::PointerButton {
            pos: point,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        render(vec![egui::Event::PointerMoved(point), event(true)]);
        let (changed, _, repair, color_dq) = render(vec![event(false)]);
        assert!(changed);
        assert_eq!(repair, expected);
        assert_eq!(color_dq, None);
    }
}

#[test]
fn exposure_help_opens_on_label_slider_and_value_without_changing_settings() {
    for point in [
        egui::pos2(45., 18.),
        egui::pos2(220., 18.),
        egui::pos2(362., 18.),
    ] {
        let ctx = egui::Context::default();
        let mut value = 0_f32;
        let mut output = None;
        for time in [0., 1., 2.] {
            output = Some(
                ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(600., 400.),
                        )),
                        time: Some(time),
                        events: if time == 0. {
                            vec![egui::Event::PointerMoved(point)]
                        } else {
                            vec![]
                        },
                        ..Default::default()
                    },
                    |ui| {
                        egui::CentralPanel::default().show(ui, |ui| {
                            ui.set_width(384.);
                            assert!(!adjustment(ui, "Exposure", &mut value, -4. ..=4., 0.));
                        });
                    },
                )
                .discard_textures(),
            );
        }
        assert_eq!(value, 0.);
        assert!(output.unwrap().shapes.iter().any(|shape| matches!(
            &shape.shape, egui::Shape::Text(text) if text.galley.job.text.contains("Makes the photo brighter or darker")
        )), "help did not open at {point:?}");
    }
}

#[test]
fn highlight_popover_opens_on_all_row_parts_and_switches_without_editing() {
    for initial in [None, Some(0.8_f32)] {
        for initially_enabled in [true, false] {
            for point in [
                egui::pos2(45., 18.),
                egui::pos2(220., 18.),
                egui::pos2(362., 18.),
            ] {
                let ctx = egui::Context::default();
                let mut manual = initial;
                let mut enabled = initially_enabled;
                let mut time = 0.;
                let mut frame = |events| {
                    time += 0.5;
                    ctx.run_ui(
                        egui::RawInput {
                            screen_rect: Some(egui::Rect::from_min_size(
                                egui::Pos2::ZERO,
                                egui::vec2(800., 1000.),
                            )),
                            time: Some(time),
                            events,
                            ..Default::default()
                        },
                        |ui| {
                            egui::CentralPanel::default().show(ui, |ui| {
                                ui.allocate_ui(egui::vec2(384., 20.), |ui| {
                                    assert!(!automatic_adjustment(
                                        ui,
                                        "Highlight correction",
                                        &mut manual,
                                        -2_f32..=2.,
                                        0.,
                                        super::common::RowControls {
                                            enabled: Some(&mut enabled),
                                            ..Default::default()
                                        }
                                    ));
                                });
                            });
                            assert_eq!(manual, initial);
                            assert_eq!(enabled, initially_enabled);
                        },
                    )
                    .discard_textures()
                };
                frame(vec![]);
                let mut output = frame(vec![egui::Event::PointerMoved(point)]);
                for _ in 0..4 {
                    output = frame(vec![]);
                }
                let button = output.shapes.iter().find_map(|shape| match &shape.shape {
                    egui::Shape::Text(text) if text.galley.text() == "+0.8" =>
                        Some(text.pos + text.galley.size() * 0.5),
                    _ => None,
                }).unwrap_or_else(|| panic!("No comparison at {point:?}, manual {initial:?}, enabled {initially_enabled}"));
                for pressed in [true, false] {
                    frame(vec![
                        egui::Event::PointerMoved(button),
                        egui::Event::PointerButton {
                            pos: button,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: Default::default(),
                        },
                    ]);
                }
                let output = frame(vec![egui::Event::PointerMoved(button)]);
                assert!(output.shapes.iter().any(|shape| matches!(&shape.shape,
                    egui::Shape::Text(text) if text.galley.text().starts_with("Flower color is largely preserved"))),
                    "popover lost selection at {point:?}, manual {initial:?}, enabled {initially_enabled}");
            }
        }
    }
}

#[test]
fn correction_comparisons_open_and_switch_without_editing_even_on_disabled_controls() {
    for (label, caption) in [
        ("Bad pixels", "Bad pixels removes the magenta patch."),
        ("Speckles", "Speckles removes the magenta dot."),
        (
            "Correct row offsets",
            "The stripes are reduced. The grain remains.",
        ),
    ] {
        for initially_enabled in [true, false] {
            for interactive in [true, false] {
                let ctx = egui::Context::default();
                let mut settings = Recipe::new("Sunlight", "Standard");
                match label {
                    "Bad pixels" => {
                        settings.repair = initially_enabled.then_some(RepairThreshold::Camera)
                    }
                    "Speckles" => settings.despeckle = initially_enabled,
                    "Correct row offsets" => settings.row_correction = initially_enabled,
                    _ => unreachable!(),
                }
                let initial = settings.clone();
                let mut time = 0.;
                let mut frame = |events, interactive| {
                    // egui needs closely spaced samples to recognize movement
                    // after the disclosure click before allowing hover help.
                    time += 0.025;
                    ctx.run_ui(
                        egui::RawInput {
                            screen_rect: Some(egui::Rect::from_min_size(
                                egui::Pos2::ZERO,
                                egui::vec2(1000., 1600.),
                            )),
                            time: Some(time),
                            events,
                            ..Default::default()
                        },
                        |ui| {
                            egui::CentralPanel::default().show(ui, |ui| {
                                ui.set_width(384.);
                                ui.add_enabled_ui(interactive, |ui| {
                                    assert!(!processing(ui, &mut settings, None));
                                });
                            });
                            assert_eq!(settings, initial);
                        },
                    )
                    .discard_textures()
                };
                frame(vec![], true);
                let output = frame(vec![], true);
                let advanced = *text_centers(&output, "Advanced").last().unwrap();
                for pressed in [true, false] {
                    frame(
                        vec![
                            egui::Event::PointerMoved(advanced),
                            pointer_button(advanced, pressed),
                        ],
                        true,
                    );
                }
                let mut output = frame(vec![], true);
                for _ in 0..8 {
                    output = frame(vec![egui::Event::PointerMoved(egui::Pos2::ZERO)], true);
                }
                let point = text_centers(&output, label)[0];
                output = frame(vec![egui::Event::PointerMoved(point)], interactive);
                for _ in 0..32 {
                    output = frame(vec![], interactive);
                }
                let button = *text_centers(&output, "On").first().unwrap_or_else(|| {
                    panic!("No {label} comparison, enabled {initially_enabled}, interactive {interactive}")
                });
                for pressed in [true, false] {
                    frame(
                        vec![
                            egui::Event::PointerMoved(button),
                            pointer_button(button, pressed),
                        ],
                        interactive,
                    );
                }
                let output = frame(vec![egui::Event::PointerMoved(button)], interactive);
                assert!(
                    output.shapes.iter().any(|shape| matches!(&shape.shape,
                    egui::Shape::Text(text) if text.galley.text() == caption)),
                    "{label} comparison lost selection, enabled {initially_enabled}, interactive {interactive}"
                );
            }
        }
    }
}

#[test]
fn correction_checkboxes_start_enabled_and_toggle_independently() {
    for label in [
        "Bad pixels",
        "Highlights",
        "Speckles",
        "Correct row offsets",
    ] {
        let ctx = egui::Context::default();
        let mut settings = Recipe::new("Sunlight", "Standard");
        settings.reconstruction = Some(Default::default());
        let mut time = 0.;
        let mut render = |events| {
            time += 0.25;
            let mut changed = false;
            let output = ctx
                .run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(600., 2000.),
                        )),
                        time: Some(time),
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        egui::CentralPanel::default().show(ui, |ui| {
                            changed = processing(ui, &mut settings, None);
                        });
                    },
                )
                .discard_textures();
            (
                changed,
                output,
                settings.repair.is_some(),
                settings.highlight_restoration,
                settings.despeckle,
                settings.row_correction,
            )
        };
        let (_, output, repair, highlights, despeckle, rows) = render(vec![]);
        assert!(repair && highlights && despeckle && rows);
        if label != "Highlights" {
            let advanced = *text_centers(&output, "Advanced").last().unwrap();
            for pressed in [true, false] {
                assert!(
                    !render(vec![
                        egui::Event::PointerMoved(advanced),
                        pointer_button(advanced, pressed)
                    ])
                    .0
                );
            }
        }
        let (_, output, _, _, _, _) = render(vec![egui::Event::PointerMoved(egui::Pos2::ZERO)]);
        let point = output
            .shapes
            .iter()
            .rev()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.job.text == label => {
                    Some(t.pos + t.galley.size() * 0.5)
                }
                _ => None,
            })
            .unwrap();
        let event = |pressed| egui::Event::PointerButton {
            pos: point,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        render(vec![egui::Event::PointerMoved(point), event(true)]);
        let (changed, _, repair, highlights, despeckle, rows) = render(vec![event(false)]);
        assert!(changed);
        assert_eq!(
            (repair, highlights, despeckle, rows),
            match label {
                "Speckles" => (true, true, false, true),
                "Highlights" => (true, false, true, true),
                "Correct row offsets" => (true, true, true, false),
                _ => (false, true, true, true),
            }
        );
    }
}

#[test]
fn noise_checkbox_enables_only_noise_and_preserves_inactive_settings() {
    let ctx = egui::Context::default();
    let mut settings = Recipe::new("Sunlight", "Standard");
    // Noise and detail switched off, as the app saves them.
    settings.reconstruction = Some(foveonic::noise::Controls {
        noise_enabled: false,
        detail_enabled: false,
        ..Default::default()
    });
    let initial = settings.reconstruction;
    let mut frame = |time, events| {
        let mut changed = false;
        let output = ctx
            .run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(600., 1000.),
                    )),
                    time: Some(time),
                    events,
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        changed = processing(ui, &mut settings, None);
                    });
                },
            )
            .discard_textures();
        (changed, output, settings.reconstruction)
    };
    let (changed, output, reconstruction) = frame(0., vec![]);
    assert_eq!(reconstruction, initial);
    assert!(!changed);
    let point = output
        .shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.job.text == "Noise" => {
                Some(text.pos + text.galley.size() * 0.5)
            }
            _ => None,
        })
        .unwrap();
    for (time, enabled) in [(1., true), (2., false)] {
        let event = |pressed| egui::Event::PointerButton {
            pos: point,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        assert!(!frame(time, vec![egui::Event::PointerMoved(point), event(true)]).0);
        let (changed, _, controls) = frame(time + 0.1, vec![event(false)]);
        assert!(changed);
        assert_eq!(
            controls,
            Some(foveonic::noise::Controls {
                noise_enabled: enabled,
                detail_enabled: false,
                ..Default::default()
            })
        );
    }
    assert!(settings.reconstruction.is_some());
    assert_eq!(settings.exposure, 0.);
}

/// Draws one adjustment row with these events and returns whether it changed.
fn row_frame<T>(
    ctx: &egui::Context,
    value: &mut T,
    time: f64,
    events: Vec<egui::Event>,
    row: impl Fn(&mut egui::Ui, &mut T) -> bool,
) -> bool {
    let mut changed = false;
    let _ = ctx
        .run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(400., 100.),
                )),
                time: Some(time),
                events,
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| changed = row(ui, value));
            },
        )
        .discard_textures();
    changed
}
/// Clicks the row's value box so it has keyboard focus.
fn focus_row<T>(ctx: &egui::Context, value: &mut T, row: impl Fn(&mut egui::Ui, &mut T) -> bool) {
    row_frame(ctx, value, 0., vec![], &row);
    let pos = egui::pos2(362., 18.);
    for (time, pressed) in [(0.1, true), (0.2, false)] {
        let click = vec![
            egui::Event::PointerMoved(pos),
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            },
        ];
        row_frame(ctx, value, time, click, &row);
    }
}
fn nudge_frame<T: egui::emath::Numeric>(
    ctx: &egui::Context,
    value: &mut T,
    range: RangeInclusive<T>,
    time: f64,
    events: Vec<egui::Event>,
) -> bool {
    row_frame(ctx, value, time, events, |ui, value| {
        adjustment(ui, "Value", value, range.clone(), T::from_f64(1.))
    })
}
fn focus_nudge<T: egui::emath::Numeric>(
    ctx: &egui::Context,
    value: &mut T,
    range: RangeInclusive<T>,
) {
    focus_row(ctx, value, |ui, value| {
        adjustment(ui, "Value", value, range.clone(), T::from_f64(1.))
    });
}
fn arrow(key: egui::Key, repeat: bool) -> egui::Event {
    egui::Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat,
        modifiers: Default::default(),
    }
}
fn option_arrow(key: egui::Key) -> egui::Event {
    egui::Event::Key {
        key,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::ALT,
    }
}
#[test]
fn nudges_apply_only_to_a_focused_value_and_stop_at_bounds() {
    let ctx = egui::Context::default();
    let mut value = 1.05_f32;
    assert!(!nudge_frame(
        &ctx,
        &mut value,
        0. ..=2.,
        0.,
        vec![arrow(egui::Key::ArrowUp, false)]
    ));
    assert_eq!(value, 1.05); // unfocused value stays unchanged
    focus_nudge(&ctx, &mut value, 0. ..=2.);
    assert!(nudge_frame(
        &ctx,
        &mut value,
        0. ..=2.,
        0.3,
        vec![arrow(egui::Key::ArrowUp, false)]
    ));
    assert!((value - 1.15).abs() < 0.00001);
    assert!(nudge_frame(
        &ctx,
        &mut value,
        0. ..=2.,
        0.4,
        vec![arrow(egui::Key::ArrowDown, false)]
    ));
    assert!((value - 1.05).abs() < 0.00001);
    assert!(nudge_frame(
        &ctx,
        &mut value,
        0. ..=2.,
        0.5,
        vec![arrow(egui::Key::ArrowDown, true)]
    ));
    assert!((value - 0.95).abs() < 0.00001);
    value = 2.;
    assert!(!nudge_frame(
        &ctx,
        &mut value,
        0. ..=2.,
        0.6,
        vec![arrow(egui::Key::ArrowUp, true)]
    ));
    assert_eq!(value, 2.);
    assert!(nudge_frame(
        &ctx,
        &mut value,
        0. ..=2.,
        0.7,
        vec![arrow(egui::Key::ArrowDown, false)]
    ));
    assert_eq!(value, 1.9);
    value = 0.;
    assert!(!nudge_frame(
        &ctx,
        &mut value,
        0. ..=2.,
        0.8,
        vec![arrow(egui::Key::ArrowDown, true)]
    ));
    assert_eq!(value, 0.);
}
#[test]
fn option_arrows_nudge_a_focused_value_by_its_last_shown_digit() {
    let ctx = egui::Context::default();
    let mut value = 1.05_f32;
    let frame = |value: &mut f32, time, key| {
        nudge_frame(&ctx, value, 0. ..=2., time, vec![option_arrow(key)])
    };
    focus_nudge(&ctx, &mut value, 0. ..=2.);
    assert!(frame(&mut value, 0.3, egui::Key::ArrowUp));
    assert!((value - 1.06).abs() < 0.00001, "{value}");
    assert!(frame(&mut value, 0.4, egui::Key::ArrowDown));
    assert!((value - 1.05).abs() < 0.00001, "{value}");
    value = 2.;
    assert!(
        !frame(&mut value, 0.5, egui::Key::ArrowUp),
        "a nudge at the bound changes nothing"
    );
    assert_eq!(value, 2.);
}
#[test]
fn option_arrows_on_a_stepped_value_move_by_whole_steps() {
    let ctx = egui::Context::default();
    let mut value = 0.5_f32;
    let row = |ui: &mut egui::Ui, value: &mut f32| {
        super::common::stepped_adjustment(ui, "Value", value, 0. ..=1., 0.5, 0.25)
    };
    focus_row(&ctx, &mut value, row);
    let changed = row_frame(
        &ctx,
        &mut value,
        0.3,
        vec![option_arrow(egui::Key::ArrowUp)],
        row,
    );
    assert!(changed && value == 0.75, "{changed} {value}");
}
#[test]
fn nudges_start_from_the_shown_digits_and_land_on_them() {
    let bounds = [-10_000., 10_000.];
    let float =
        |value, coarse, fine| super::common::nudged(value, coarse, fine, None, false, bounds);
    for (value, coarse, fine, expected) in [
        (10.04, 0., -1., 9.9), // shown "10.0": hidden digits stay hidden
        (10.04, -1., 0., 9.0),
        (100.4, -1., 0., 90.),
        (9.96, 1., 0., 10.1),
        (0., -1., 0., -0.1),
        (-0.05, 1., 0., 0.05),
        (-25., 0., 1., -24.9),
        (1234., 1., 0., 1330.), // shown "1.23e3"
    ] {
        let next = float(value, coarse, fine);
        assert!(
            (next - expected).abs() < 1e-9,
            "{value} {coarse} {fine} -> {next}, expected {expected}"
        );
    }
    let integer = |value, coarse| super::common::nudged(value, coarse, 0., None, true, bounds);
    assert_eq!(integer(1000., -1.), 999.);
    assert_eq!(integer(8., 1.), 9.);
    assert_eq!(
        super::common::nudged(0.5, 1., 0., Some(0.25), false, bounds),
        0.75
    );
    assert_eq!(super::common::nudged(2., 1., 0., None, false, [0., 2.]), 2.);
}

#[test]
fn nudges_follow_the_shown_digits_and_integers_move_by_one() {
    for (start, event, expected) in [
        (25.0_f32, arrow(egui::Key::ArrowUp, false), 26.),
        (25.0, option_arrow(egui::Key::ArrowUp), 25.1),
        (0.012, arrow(egui::Key::ArrowUp, false), 0.11),
        (9.96, arrow(egui::Key::ArrowUp, false), 10.1),
    ] {
        let ctx = egui::Context::default();
        let mut value = start;
        focus_nudge(&ctx, &mut value, -100. ..=100.);
        assert!(nudge_frame(
            &ctx,
            &mut value,
            -100. ..=100.,
            0.3,
            vec![event]
        ));
        assert!(
            (value - expected).abs() < 1e-4,
            "{start} -> {value}, expected {expected}"
        );
    }
    let ctx = egui::Context::default();
    let mut value = 8_u32;
    focus_nudge(&ctx, &mut value, 0..=15);
    assert!(nudge_frame(
        &ctx,
        &mut value,
        0..=15,
        0.3,
        vec![arrow(egui::Key::ArrowUp, false)]
    ));
    assert_eq!(value, 9);
    assert!(nudge_frame(
        &ctx,
        &mut value,
        0..=15,
        0.4,
        vec![option_arrow(egui::Key::ArrowDown)]
    ));
    assert_eq!(value, 8);
}

#[test]
fn banding_slider_snaps_to_five_choices_and_double_click_resets() {
    let ctx = egui::Context::default();
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(400., 100.),
        )),
        ..Default::default()
    };
    let mut value = 2_u32;
    let mut frame = |time, events| {
        let before = value;
        let mut event = input.clone();
        event.time = Some(time);
        event.events = events;
        let mut changed = false;
        let _ = ctx
            .run_ui(event, |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    changed = adjustment(ui, "Banding noise", &mut value, 0..=4, 2);
                });
            })
            .discard_textures();
        assert!(value <= 4);
        assert_eq!(changed, value != before);
        value
    };
    frame(0., vec![]);
    let mut seen = std::collections::BTreeSet::new();
    for (i, x) in [112., 140., 170., 195., 215., 240., 260., 285., 310., 330.]
        .into_iter()
        .enumerate()
    {
        let point = egui::pos2(x, 18.);
        for (offset, pressed) in [(0., true), (0.1, false)] {
            let current = frame(
                1. + i as f64 * 0.5 + offset,
                vec![
                    egui::Event::PointerMoved(point),
                    egui::Event::PointerButton {
                        pos: point,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: Default::default(),
                    },
                ],
            );
            seen.insert(current);
        }
    }
    assert_eq!(seen, (0..=4).collect());
    let point = egui::pos2(330., 18.);
    let mut reset = 4;
    for (time, pressed) in [(10., true), (10.05, false), (10.1, true), (10.15, false)] {
        reset = frame(
            time,
            vec![
                egui::Event::PointerMoved(point),
                egui::Event::PointerButton {
                    pos: point,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                },
            ],
        );
    }
    assert_eq!(reset, 2);
}

#[test]
fn slider_drag_reports_value_changes_for_rerender() {
    let ctx = egui::Context::default();
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(400., 100.),
        )),
        ..Default::default()
    };
    let mut value = 0_f32;
    let _ = ctx
        .run_ui(input.clone(), |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                adjustment(ui, "Exposure", &mut value, -4. ..=4., 0.);
            });
        })
        .discard_textures();
    for (time, events) in [
        (
            1.,
            vec![
                egui::Event::PointerMoved(egui::pos2(290., 18.)),
                egui::Event::PointerButton {
                    pos: egui::pos2(290., 18.),
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: Default::default(),
                },
            ],
        ),
        (1.1, vec![egui::Event::PointerMoved(egui::pos2(260., 18.))]),
    ] {
        let before = value;
        let mut input = input.clone();
        input.time = Some(time);
        input.events = events;
        let mut changed = false;
        let _ = ctx
            .run_ui(input, |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    changed |= adjustment(ui, "Exposure", &mut value, -4. ..=4., 0.);
                });
            })
            .discard_textures();
        assert_ne!(value, before, "pointer input must actually move the slider");
        assert!(changed, "a changed value must request a rerender");
    }
}

#[test]
fn double_click_resets_the_slider_and_value_remains_editable() {
    let ctx = egui::Context::default();
    let mut value = 0.7_f32;
    let mut slider = egui::Rect::NOTHING;
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(400., 100.),
        )),
        ..Default::default()
    };
    let _ = ctx
        .run_ui(input.clone(), |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                adjustment(ui, "Exposure", &mut value, -4. ..=4., 0.);
            });
        })
        .discard_textures();
    // Click inside the slider, between the font-sized label and the value field.
    slider.min = egui::pos2(108., 8.);
    slider.max = egui::pos2(320., 28.);
    let point = slider.center();
    for (time, pressed) in [(1., true), (1.05, false), (1.1, true), (1.15, false)] {
        let mut event = input.clone();
        event.time = Some(time);
        event.events = vec![
            egui::Event::PointerMoved(point),
            egui::Event::PointerButton {
                pos: point,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            },
        ];
        let _ = ctx
            .run_ui(event, |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    adjustment(ui, "Exposure", &mut value, -4. ..=4., 0.);
                });
            })
            .discard_textures();
    }
    assert_eq!(value, 0.);
    // Click the separate value field, then type a numeric value and accept it.
    let field = egui::pos2(362., 18.);
    for (time, events) in [
        (
            2.,
            vec![
                egui::Event::PointerMoved(field),
                egui::Event::PointerButton {
                    pos: field,
                    button: egui::PointerButton::Primary,
                    pressed: true,
                    modifiers: Default::default(),
                },
            ],
        ),
        (
            2.1,
            vec![egui::Event::PointerButton {
                pos: field,
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: Default::default(),
            }],
        ),
        (2.2, vec![egui::Event::Text("1.25".into())]),
        (
            2.3,
            vec![egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Default::default(),
            }],
        ),
    ] {
        let mut event = input.clone();
        event.time = Some(time);
        event.events = events;
        let _ = ctx
            .run_ui(event, |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    adjustment(ui, "Exposure", &mut value, -4. ..=4., 0.);
                });
            })
            .discard_textures();
    }
    assert_eq!(value, 1.25);
}

/// The metadata as its family describes it, after a test completed its calibration.
fn described(metadata: Metadata) -> Metadata {
    let calibration = metadata.calibration.clone();
    metadata.calibrated(calibration)
}

fn family_metadata(model: &str) -> Metadata {
    Metadata::synthetic(
        foveonic::source::ProcessingFamily::from_camera_model(model).unwrap(),
        [2688, 1792],
        [("CAMMODEL".into(), model.into())].into(),
    )
}

#[test]
fn family_panels_show_supported_controls_without_mutating_edits() {
    for model in [
        "SIGMA SD14",
        "SIGMA DP1S",
        "SIGMA DP2X",
        "SIGMA DP2 Merrill",
    ] {
        let metadata = family_metadata(model);
        let mut settings = Recipe::new("Sunlight", "Standard");
        settings.reconstruction = Some(Default::default());
        settings.exposure = 0.7;
        let before = settings.clone();
        let context = egui::Context::default();
        let output = context
            .run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(600., 2400.),
                    )),
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        assert!(!processing_expanded(ui, &mut settings, Some(&metadata)));
                    });
                },
            )
            .discard_textures();
        assert_eq!(settings, before);
        let classic = metadata.record.family == ProcessingFamily::Classic;
        for label in [
            "Mode",
            "Color mode",
            "Exposure",
            if classic { "Noise and Detail" } else { "Noise" },
            "Amount",
            "Speckles",
            "Bad pixels",
        ] {
            assert!(
                !panel_text_centers(&output, label).is_empty(),
                "{model}: missing {label}"
            );
        }
        for label in [
            "Chroma",
            "Luma",
            "Banding",
            "Fine",
            "Size",
            "Coarse",
            "Size",
            "Threshold",
            "Correct row offsets",
        ] {
            assert_eq!(
                panel_text_centers(&output, label).is_empty(),
                classic,
                "{model}: {label}"
            );
        }
        assert_eq!(
            panel_text_centers(&output, "Highlights").len(),
            2,
            "tone and correction remain separate"
        );
    }
}

#[test]
fn classic_reconstruction_toggle_preserves_other_edits() {
    let metadata = family_metadata("SIGMA SD14");
    let context = egui::Context::default();
    let mut settings = Recipe::new("Sunlight", "Standard");
    settings.reconstruction = Some(Default::default());
    settings.exposure = 0.7;
    settings.sharpen_amount = Some(0.4);
    let initial = settings.clone();
    let mut frame = |time, events| {
        let mut changed = false;
        let output = context
            .run_ui(
                egui::RawInput {
                    time: Some(time),
                    events,
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(600., 1600.),
                    )),
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        changed = processing(ui, &mut settings, Some(&metadata));
                    });
                },
            )
            .discard_textures();
        (changed, output, settings.clone())
    };
    let (_, output, _) = frame(0., vec![]);
    let position = text_centers(&output, "Noise and Detail")[0];
    frame(
        1.,
        vec![
            egui::Event::PointerMoved(position),
            pointer_button(position, true),
        ],
    );
    let (changed, _, disabled) = frame(1.1, vec![pointer_button(position, false)]);
    assert!(changed);
    let mut expected = initial.clone();
    expected.reconstruction = None;
    assert_eq!(disabled, expected);
    frame(
        2.,
        vec![
            egui::Event::PointerMoved(position),
            pointer_button(position, true),
        ],
    );
    let (changed, _, enabled) = frame(2.1, vec![pointer_button(position, false)]);
    assert!(changed);
    assert_eq!(enabled, initial);
}

#[test]
fn family_metadata_changes_normalize_only_incompatible_settings() {
    let classic = family_metadata("SIGMA SD14");
    let merrill = family_metadata("SIGMA DP2 Merrill");
    let mut settings = Recipe::new("Shade", "Standard");
    settings.rendering = Rendering::Monochrome;
    settings.exposure = 1.2;
    settings.highlight_restoration = false;
    settings.reconstruction = Some(Default::default());
    assert!(!foveonic::render::family_of(&merrill)
        .unwrap()
        .normalize(&mut settings));
    assert!(!foveonic::render::family_of(&classic)
        .unwrap()
        .normalize(&mut settings));
    assert_eq!(settings.rendering, Rendering::Monochrome);
    assert_eq!(settings.exposure, 1.2);
    assert_eq!(settings.white_balance, "Shade");
    assert!(!settings.highlight_restoration && settings.reconstruction.is_some());
    let compatible = settings.clone();
    assert!(!foveonic::render::family_of(&merrill)
        .unwrap()
        .normalize(&mut settings));
    assert_eq!(settings, compatible);
}

#[test]
fn a_read_summary_selects_the_family_panel_and_anything_else_gives_a_notice() {
    let capture = foveonic::source::MetadataSummary::new(
        [("CAMMODEL".into(), "SIGMA SD14".into())].into(),
        Default::default(),
    )
    .unwrap();
    let mut settings = Recipe::new("Sunlight", "Standard");
    settings.rendering = Rendering::Monochrome;
    assert!(!foveonic::render::family(capture.family).normalize(&mut settings));
    assert_eq!(settings.rendering, Rendering::Monochrome);
    for capture in [
        None,
        Some(Summary::Pending),
        Some(Summary::Unreadable),
        Some(Summary::Read(&capture)),
    ] {
        let read = matches!(capture, Some(Summary::Read(_)));
        let ctx = egui::Context::default();
        let output = ctx
            .run_ui(egui::RawInput::default(), |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    assert!(!unedited(ui, &settings, None, |ui, settings| {
                        super::processing(
                            ui,
                            settings,
                            &mut None,
                            None,
                            capture,
                            &mut EditingSection::ALL.to_vec(),
                            &mut crate::editor::Menus {
                                prevent_color_clipping: true,
                                exposure_auto_compensation: Default::default(),
                                family: None,
                                several_photos: false,
                                library: &Default::default(),
                                state: &mut Default::default(),
                            },
                        )
                    }));
                });
            })
            .discard_textures();
        assert_eq!(text_centers(&output, "Rendering").len(), usize::from(read));
        assert_eq!(text_centers(&output, "Monochrome").len(), usize::from(read));
        assert_eq!(
            text_centers(&output, "Noise and Detail").len(),
            usize::from(read)
        );
        let notice = match capture {
            None => Some(super::NO_SELECTION_NOTICE),
            Some(Summary::Pending) => Some(super::READING_NOTICE),
            Some(Summary::Unreadable) => Some(super::UNREADABLE_NOTICE),
            Some(Summary::Read(_)) => None,
        };
        if let Some(notice) = notice {
            assert_eq!(text_centers(&output, notice).len(), 1);
        }
    }
}

#[test]
fn classic_monochrome_keeps_color_modes_and_preserves_disabled_preferences() {
    use foveonic::source::PropertyList;
    let mut metadata = family_metadata("SIGMA DP2");
    metadata.calibration.lists.insert(
        "WhiteBalanceGains".into(),
        PropertyList::new(vec![
            ("Sunlight".into(), "sun".into()),
            ("Shade".into(), "shade".into()),
        ])
        .unwrap(),
    );
    metadata.calibration.lists.insert(
        "ColorModeCompensations".into(),
        PropertyList::new(vec![
            ("Standard".into(), "standard".into()),
            ("Vivid".into(), "vivid".into()),
        ])
        .unwrap(),
    );
    let metadata = described(metadata);
    let ctx = egui::Context::default();
    let mut settings = Recipe::new("Sunlight", "Standard");
    settings.rendering = Rendering::Monochrome;
    let initial = settings.clone();
    let mut frame = |events| {
        let mut changed = false;
        let output = ctx
            .run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(600., 2000.),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        changed = processing(ui, &mut settings, Some(&metadata));
                    });
                },
            )
            .discard_textures();
        (changed, output, settings.clone())
    };
    let (_, output, _) = frame(vec![]);
    for hidden in ["Mono noise", "Mono banding", "Sensor mix"] {
        assert!(text_centers(&output, hidden).is_empty());
    }
    for visible in ["Monochrome", "Mode", "Color mode", "Noise and Detail"] {
        assert_eq!(text_centers(&output, visible).len(), 1);
    }
    let wb = text_centers(&output, "Sunlight")[0];
    let highlight = *text_centers(&output, "Highlights").last().unwrap();
    for position in [wb, highlight] {
        frame(vec![
            egui::Event::PointerMoved(position),
            pointer_button(position, true),
        ]);
        let (changed, output, current) = frame(vec![pointer_button(position, false)]);
        assert!(!changed);
        assert_eq!(current, initial);
        assert!(text_centers(&output, "Shade").is_empty());
    }
    let (_, output, _) = frame(vec![]);
    let mode = text_centers(&output, "Standard")[0];
    frame(vec![
        egui::Event::PointerMoved(mode),
        pointer_button(mode, true),
    ]);
    frame(vec![pointer_button(mode, false)]);
    let (_, output, _) = frame(vec![]);
    let vivid = text_centers(&output, "Vivid")[0];
    frame(vec![
        egui::Event::PointerMoved(vivid),
        pointer_button(vivid, true),
    ]);
    let (changed, _, current) = frame(vec![pointer_button(vivid, false)]);
    assert!(changed);
    let mut expected = initial;
    expected.color_mode = "Vivid".into();
    assert_eq!(current, expected);
}

#[test]
fn unsupported_tiger_geometry_keeps_inspection_without_photographic_controls() {
    let ctx = egui::Context::default();
    let settings = Recipe::new("Sunlight", "Standard");
    let expected = settings.clone();
    let capture: std::collections::BTreeMap<String, String> =
        [("CAMMODEL".into(), "SIGMA sd Quattro H".into())].into();
    let metadata = Metadata::synthetic(
        foveonic::source::ProcessingFamily::Quattro,
        [0, 0],
        capture.clone(),
    )
    .calibrated(foveonic::source::Calibration {
        processing_version: Some([4, 0, 1, 0]),
        ..Default::default()
    });
    let output = ctx
        .run_ui(egui::RawInput::default(), |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                assert!(!unedited(ui, &settings, Some(&metadata), |ui, settings| {
                    super::processing(
                        ui,
                        settings,
                        &mut None,
                        Some(&metadata),
                        Some(Summary::Read(
                            &foveonic::source::MetadataSummary::new(
                                capture.clone(),
                                Default::default(),
                            )
                            .unwrap(),
                        )),
                        &mut EditingSection::ALL.to_vec(),
                        &mut crate::editor::Menus {
                            prevent_color_clipping: true,
                            exposure_auto_compensation: Default::default(),
                            family: None,
                            several_photos: false,
                            library: &Default::default(),
                            state: &mut Default::default(),
                        },
                    )
                }));
            });
        })
        .discard_textures();
    assert_eq!(settings, expected);
    assert_eq!(
        text_centers(&output, "Rendering for this camera is not available yet.").len(),
        1
    );
    for label in [
        "Mode",
        "Color mode",
        "Exposure",
        "Noise and Detail",
        "Monochrome",
    ] {
        assert!(text_centers(&output, label).is_empty());
    }
}

#[test]
fn ordinary_quattro_controls_arrive_with_capture_before_processing_metadata() {
    for model in [
        "SIGMA dp0 Quattro",
        "SIGMA dp1 Quattro",
        "SIGMA dp2 Quattro",
        "SIGMA dp3 Quattro",
        "SIGMA sd Quattro",
        "SIGMA sd Quattro H",
    ] {
        for rendering in [Rendering::Color, Rendering::Monochrome] {
            let ctx = egui::Context::default();
            let capture = foveonic::source::MetadataSummary::new(
                [("CAMMODEL".into(), model.into())].into(),
                Default::default(),
            )
            .unwrap();
            let settings = foveonic::render::camera_settings(&capture, Some(rendering)).unwrap();
            let before = settings.clone();
            let output = ctx
                .run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(400., 1800.),
                        )),
                        ..Default::default()
                    },
                    |ui| {
                        egui::CentralPanel::default().show(ui, |ui| {
                            assert!(!unedited(ui, &settings, None, |ui, settings| {
                                super::processing(
                                    ui,
                                    settings,
                                    &mut None,
                                    None,
                                    Some(Summary::Read(&capture)),
                                    &mut EditingSection::ALL.to_vec(),
                                    &mut crate::editor::Menus {
                                        prevent_color_clipping: true,
                                        exposure_auto_compensation: Default::default(),
                                        family: None,
                                        several_photos: false,
                                        library: &Default::default(),
                                        state: &mut Default::default(),
                                    },
                                )
                            }));
                        });
                    },
                )
                .discard_textures();
            assert_eq!(settings, before);
            assert_eq!(text_centers(&output, "Amount").len(), 2);
            for label in [
                "Color",
                "Monochrome",
                "Exposure",
                "Smooth / Crisp",
                "Highlight recovery",
            ] {
                assert_eq!(text_centers(&output, label).len(), 1, "{model}: {label}");
            }
            assert!(
                text_centers(&output, "Rendering for this camera is not available yet.").is_empty()
            );
            let labels: &[&str] = if rendering == Rendering::Monochrome {
                &["Color Mix", "Mono noise"]
            } else {
                &["Chroma noise", "Luma noise"]
            };
            for label in labels {
                assert_eq!(text_centers(&output, label).len(), 1, "{model}: {label}");
            }
        }
    }
}

pub(crate) fn quattro_panel_metadata() -> Metadata {
    use foveonic::source::{Matrix, MatrixEncoding, PropertyList};
    let mut metadata = family_metadata("SIGMA sd Quattro");
    metadata.calibration.processing_version = Some([3, 1, 2, 0]);
    metadata.record.extent.stored[0] = 5888;
    metadata.record.extent.stored[1] = 3776;
    for (name, value) in [("CAMERAID", 40.), ("CaptureISO", 100.)] {
        metadata.calibration.matrices.insert(
            name.into(),
            Matrix {
                encoding: MatrixEncoding::Float32,
                representation: "test",
                dimensions: vec![1],
                values: vec![value],
            },
        );
    }
    metadata.calibration.lists.insert(
        "WhiteBalanceGains".into(),
        PropertyList::new(vec![
            ("Sunlight".into(), "sun".into()),
            ("Shade".into(), "shade".into()),
        ])
        .unwrap(),
    );
    described(metadata)
}

#[test]
fn quattro_panel_shows_white_balance_and_tone_without_unsupported_controls() {
    let metadata = quattro_panel_metadata();
    let ctx = egui::Context::default();
    let mut settings = foveonic::render::camera_settings(&metadata.record, None).unwrap();
    settings.white_balance = "Shade".into();
    settings.color_mode = "Standard".into();
    settings.exposure = 0.7;
    settings.tone.shadows = -0.4;
    let before = settings.clone();
    let output = ctx
        .run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(400., 1600.),
                )),
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    assert!(!unedited(ui, &settings, Some(&metadata), |ui, settings| {
                        super::processing(
                            ui,
                            settings,
                            &mut None,
                            Some(&metadata),
                            Some(Summary::Read(
                                &foveonic::source::MetadataSummary::new(
                                    metadata.record.properties.clone(),
                                    Default::default(),
                                )
                                .unwrap(),
                            )),
                            &mut EditingSection::ALL.to_vec(),
                            &mut crate::editor::Menus {
                                prevent_color_clipping: true,
                                exposure_auto_compensation: Default::default(),
                                family: None,
                                several_photos: false,
                                library: &Default::default(),
                                state: &mut Default::default(),
                            },
                        )
                    }));
                });
            },
        )
        .discard_textures();
    assert_eq!(settings, before);
    assert_eq!(text_centers(&output, "Amount").len(), 2);
    for label in [
        "Mode",
        "Color mode",
        "Exposure",
        "Contrast",
        "Shadows",
        "Highlights",
        "Noise and Detail",
        "Chroma noise",
        "Luma noise",
        "Smooth / Crisp",
        "Highlight recovery",
        "Monochrome",
    ] {
        assert_eq!(text_centers(&output, label).len(), 1, "{label}");
    }
    assert!(text_centers(&output, "Banding noise").is_empty());

    assert_eq!(text_centers(&output, "Saturation").len(), 2);
    settings.rendering = Rendering::Monochrome;
    settings.monochrome_smooth_crisp = Some(1. / 6.);
    settings.reconstruction = Some(foveonic::noise::Controls {
        chroma: 4,
        color_smooth_crisp: 1.,
        ..Default::default()
    });
    let before = settings.clone();
    let output = ctx
        .run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(400., 1600.),
                )),
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    assert!(!unedited(ui, &settings, Some(&metadata), |ui, settings| {
                        super::processing(
                            ui,
                            settings,
                            &mut None,
                            Some(&metadata),
                            Some(Summary::Read(
                                &foveonic::source::MetadataSummary::new(
                                    metadata.record.properties.clone(),
                                    Default::default(),
                                )
                                .unwrap(),
                            )),
                            &mut EditingSection::ALL.to_vec(),
                            &mut crate::editor::Menus {
                                prevent_color_clipping: true,
                                exposure_auto_compensation: Default::default(),
                                family: None,
                                several_photos: false,
                                library: &Default::default(),
                                state: &mut Default::default(),
                            },
                        )
                    }));
                });
            },
        )
        .discard_textures();
    assert_eq!(settings, before);
    assert_eq!(text_centers(&output, "Amount").len(), 2);
    for label in ["Color Mix", "Mono noise", "Smooth / Crisp"] {
        assert_eq!(text_centers(&output, label).len(), 1, "{label}");
    }
    for label in ["Chroma noise", "Luma noise", "Mono banding"] {
        assert!(text_centers(&output, label).is_empty(), "{label}");
    }
}

#[test]
fn quattro_saved_slider_values_are_stable_when_full_metadata_arrives() {
    use foveonic::source::{Matrix, MatrixEncoding};
    let capture: std::collections::BTreeMap<String, String> = [
        ("CAMMODEL", "SIGMA sd Quattro"),
        ("X3F_ADJUSTMENT_CHROMA_NOISE", "0.75"),
        ("X3F_ADJUSTMENT_LUMINANCE_NOISE", "0.25"),
        ("X3F_ADJUSTMENT_SMOOTHNESS", "0.6666667"),
        ("X3F_ADJUSTMENT_MONO_SMOOTHNESS", "0.16666667"),
        ("X3F_ADJUSTMENT_SHARPNESS", "-1"),
        ("X3F_ADJUSTMENT_MONO_SHARPNESS", "0.8"),
    ]
    .into_iter()
    .map(|(key, value)| (key.into(), value.into()))
    .collect();
    let mut metadata = crate::metadata::test_metadata(capture.clone());
    metadata.calibration.processing_version = Some([3, 1, 2, 0]);
    metadata.record.extent.stored[0] = 5888;
    metadata.record.extent.stored[1] = 3776;
    for (name, value) in [("CAMERAID", 40.), ("CaptureISO", 100.)] {
        metadata.calibration.matrices.insert(
            name.into(),
            Matrix {
                encoding: MatrixEncoding::Float32,
                representation: "test",
                dimensions: vec![1],
                values: vec![value],
            },
        );
    }
    let metadata = described(metadata);
    for rendering in [Rendering::Color, Rendering::Monochrome] {
        let summary =
            foveonic::source::MetadataSummary::new(capture.clone(), Default::default()).unwrap();
        let saved = Recipe {
            rendering,
            ..Recipe::new("Sunlight", "Standard")
        };
        let (mut settings, _) = foveonic::render::RecipeDefaults::default()
            .open(Some(&saved), &summary)
            .unwrap();
        // Beyond Quattro's exposure range, so drawing must not clamp it.
        settings.exposure = 5.;
        let before = settings.clone();
        let mut values = Vec::new();
        for full in [None, Some(&metadata)] {
            let ctx = egui::Context::default();
            let path = std::path::Path::new(PHOTO);
            let mut runtime =
                Runtime::rendered([(path.into(), settings.clone(), settings.clone(), None)]);
            runtime.unrendered(path);
            if let Some(full) = full {
                runtime.set_metadata(path, std::sync::Arc::new(full.clone()), Default::default());
            }
            let output = ctx
                .run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(400., 1800.),
                        )),
                        ..Default::default()
                    },
                    |ui| {
                        egui::CentralPanel::default().show(ui, |ui| {
                            runtime.begin_panel(ui.ctx(), Some(path), &|_| Some(&summary));
                            assert!(!super::processing(
                                ui,
                                &settings,
                                &mut None,
                                full,
                                Some(Summary::Read(&summary)),
                                &mut EditingSection::ALL.to_vec(),
                                &mut crate::editor::Menus {
                                    prevent_color_clipping: true,
                                    exposure_auto_compensation: Default::default(),
                                    family: None,
                                    several_photos: false,
                                    library: &Default::default(),
                                    state: &mut Default::default(),
                                },
                            ));
                            assert!(crate::multi_edit_controls::finish_panel(ui.ctx()).is_empty());
                        });
                    },
                )
                .discard_textures();
            values.push(
                output
                    .shapes
                    .iter()
                    .filter_map(|shape| {
                        if let egui::Shape::Text(text) = &shape.shape {
                            let label = &text.galley.job.text;
                            label.parse::<f64>().ok().map(|_| label.clone())
                        } else {
                            None
                        }
                    })
                    .collect::<Vec<_>>(),
            );
            assert_eq!(settings, before);
        }
        assert!(!values[0].is_empty());
        if rendering == Rendering::Color {
            assert!(
                values[0].windows(2).any(|pair| pair == ["3", "1"]),
                "{values:?}"
            );
        }
        assert_eq!(values[0], values[1], "{rendering:?}");
    }
}

#[test]
fn merrill_texture_controls_are_always_visible_and_keep_their_values() {
    let ctx = egui::Context::default();
    crate::widgets::install_style(&ctx);
    let mut settings = Recipe::new("Sunlight", "Standard");
    settings.reconstruction = Some(foveonic::noise::Controls {
        texture: foveonic::noise::TextureControls {
            fine: 0.8,
            coarse: 0.2,
            fine_size: 0.75,
            coarse_size: 1.75,
        },
        ..Default::default()
    });
    let before = settings.clone();
    let output = ctx
        .run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(440., 1400.),
                )),
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    assert!(!processing(ui, &mut settings, None));
                });
            },
        )
        .discard_textures();
    assert_eq!(settings, before);
    for label in ["Fine", "Size", "Coarse"] {
        assert!(!text_centers(&output, label).is_empty(), "{label}");
    }
    for label in [
        "Separate texture (experimental)",
        "Mean decay",
        "Base filter blend",
    ] {
        assert!(text_centers(&output, label).is_empty(), "{label}");
    }
}

#[test]
fn label_alignment_preserves_controls_across_fonts_and_scales() {
    for font_size in [11., 13.] {
        for density in [1., 2.] {
            let ctx = egui::Context::default();
            crate::widgets::install_style(&ctx);
            ctx.set_pixels_per_point(density);
            ctx.global_style_mut(|style| {
                style
                    .text_styles
                    .insert(egui::TextStyle::Body, egui::FontId::proportional(font_size));
            });
            let mut output = None;
            for time in [0., 0.1] {
                output = Some(
                    ctx.run_ui(
                        egui::RawInput {
                            screen_rect: Some(egui::Rect::from_min_size(
                                egui::Pos2::ZERO,
                                egui::vec2(600., 300.),
                            )),
                            time: Some(time),
                            ..Default::default()
                        },
                        |ui| {
                            egui::CentralPanel::default().show(ui, |ui| {
                                for row in 0..3 {
                                    ui.push_id(row, |ui| {
                                        let mut value = 1_f32;
                                        let changed = super::common::LabelColumn::new(ui)
                                            .adjustment(
                                                ui,
                                                if row == 2 {
                                                    ("ggg", "ggg")
                                                } else {
                                                    ("xxx", "xxx")
                                                },
                                                &mut value,
                                                0. ..=2.,
                                                1.,
                                            );
                                        assert!(!changed);
                                        assert_eq!(value, 1.);
                                    });
                                }
                            });
                        },
                    )
                    .discard_textures(),
                );
            }
            let output = output.unwrap();
            let labels: Vec<_> = output
                .shapes
                .iter()
                .filter_map(|s| match &s.shape {
                    egui::Shape::Text(t) if matches!(t.galley.text(), "xxx" | "ggg") => Some(t),
                    _ => None,
                })
                .collect();
            let knobs: Vec<_> = output
                .shapes
                .iter()
                .filter_map(|s| match &s.shape {
                    egui::Shape::Circle(c) => Some(c.center),
                    _ => None,
                })
                .collect();
            let values: Vec<_> = output
                .shapes
                .iter()
                .filter_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.text() == "1.00" => Some(t),
                    _ => None,
                })
                .collect();
            assert_eq!(labels.len(), 3);
            assert_eq!(knobs.len(), 3);
            assert_eq!(values.len(), 3);
            let ink_left =
                |t: &egui::epaint::TextShape| t.pos.x + t.galley.rows[0].visuals.mesh_bounds.left();
            assert!((ink_left(labels[1]) - ink_left(labels[0])).abs() <= 1. / density);
            for row in 0..3 {
                assert!(
                    (knobs[row].x - knobs[0].x).abs() < 0.1,
                    "child shifted its slider: font {font_size}, density {density}, knobs {knobs:?}"
                );
                let text = values[row];
                let middle = text.pos + text.galley.size() * 0.5;
                let input = output
                    .shapes
                    .iter()
                    .filter_map(|s| match &s.shape {
                        egui::Shape::Rect(r)
                            if r.rect.contains(middle) && r.rect.width() < 100. =>
                        {
                            Some(r.rect)
                        }
                        _ => None,
                    })
                    .min_by(|a, b| a.area().total_cmp(&b.area()))
                    .unwrap();
                assert!(
                    (input.center().y - knobs[row].y).abs() < 0.1,
                    "font {font_size} density {density}: input {input:?}, slider {:?}",
                    knobs[row]
                );
                let baseline = labels[row].pos.y + labels[row].galley.rows[0].glyphs[0].pos.y;
                let reference_baseline = labels[0].pos.y + labels[0].galley.rows[0].glyphs[0].pos.y;
                assert!(
                    ((baseline - knobs[row].y) - (reference_baseline - knobs[0].y)).abs() < 0.1,
                    "descender changed the baseline"
                );
                if row < 2 {
                    let body_center = labels[row].pos.y
                        + labels[row].galley.rows[0].visuals.mesh_bounds.center().y;
                    assert!(
                        (body_center - knobs[row].y).abs() <= 0.5 / density,
                        "font {font_size} density {density}: lowercase body {body_center}, slider {}",
                        knobs[row].y
                    );
                }
            }
        }
    }
}

#[test]
fn independent_noise_and_detail_toggles_preserve_all_inactive_values() {
    let ctx = egui::Context::default();
    crate::widgets::install_style(&ctx);
    let mut settings = Recipe::new("Sunlight", "Standard");
    settings.reconstruction = Some(foveonic::noise::Controls {
        chroma: 4,
        luminance: 1,
        banding: 3,
        texture: foveonic::noise::TextureControls {
            fine: 1.3,
            coarse: 0.4,
            fine_size: 0.8,
            coarse_size: 1.7,
        },
        ..Default::default()
    });
    let original = settings.clone();
    let mut frame = |time, events| {
        let mut changed = false;
        let output = ctx
            .run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(400., 1800.),
                    )),
                    time: Some(time),
                    events,
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        changed = processing(ui, &mut settings, None);
                    });
                },
            )
            .discard_textures();
        (changed, output, settings.clone())
    };
    let (_, mut output, _) = frame(0., vec![]);
    for (index, label) in ["Detail", "Noise"].into_iter().enumerate() {
        let point = text_centers(&output, label)[0];
        for (iteration, enabled) in [false, true].into_iter().enumerate() {
            let time = 1. + (index * 4 + iteration * 2) as f64;
            frame(
                time,
                vec![
                    egui::Event::PointerMoved(point),
                    pointer_button(point, true),
                ],
            );
            let (changed, next, current) = frame(time + 0.1, vec![pointer_button(point, false)]);
            assert!(changed);
            let mut expected = original.clone();
            let controls = expected.reconstruction.as_mut().unwrap();
            if label == "Detail" {
                controls.detail_enabled = enabled;
            } else {
                controls.noise_enabled = enabled;
            }
            assert_eq!(current, expected);
            assert_eq!(current.color_dq_selected(), label == "Detail" || enabled);
            output = next;
        }
    }
}

#[test]
fn section_bypasses_keep_controls_visible_fixed_and_disabled_without_losing_edits() {
    let ctx = egui::Context::default();
    crate::widgets::install_style(&ctx);
    let mut settings = Recipe::new("Sunlight", "Standard");
    settings.exposure = 0.7;
    settings.tone.contrast = 0.3;
    settings.saturation = 1.2;
    settings.sharpen_amount = Some(0.4);
    settings.reconstruction = Some(Default::default());
    let original = settings.clone();
    let mut frame = |time, events| {
        let mut changed = false;
        let output = ctx
            .run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(400., 2000.),
                    )),
                    time: Some(time),
                    events,
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        changed = processing(ui, &mut settings, None);
                    });
                },
            )
            .discard_textures();
        (changed, output, settings.clone())
    };
    let (_, mut output, _) = frame(0., vec![]);
    let labels = [
        "Tone",
        "Exposure",
        "Saturation",
        "Noise",
        "Chroma",
        "Detail",
        "Fine",
        "Size",
        "Coarse",
        "Sharpening",
        "Amount",
        "Corrections",
        "Threshold",
    ];
    let positions = |out: &egui::FullOutput| {
        labels
            .iter()
            .map(|label| text_centers(out, label))
            .collect::<Vec<_>>()
    };
    let baseline = positions(&output);
    for (index, (label, parameter)) in [
        ("Tone", "Exposure"),
        ("Saturation", "Amount"),
        ("Noise", "Chroma"),
        ("Detail", "Fine"),
        ("Sharpening", "Amount"),
    ]
    .into_iter()
    .enumerate()
    {
        let time = 1. + 4. * index as f64;
        let point = text_centers(&output, label)[0];
        frame(
            time,
            vec![
                egui::Event::PointerMoved(point),
                pointer_button(point, true),
            ],
        );
        let (changed, off, current) = frame(time + 0.1, vec![pointer_button(point, false)]);
        assert!(changed);
        assert_eq!(positions(&off), baseline, "{label} shifted controls");
        let mut expected = original.clone();
        match label {
            "Tone" => expected.tone_enabled = false,
            "Saturation" => expected.saturation_enabled = false,
            "Sharpening" => expected.sharpening_enabled = false,
            "Noise" => expected.reconstruction.as_mut().unwrap().noise_enabled = false,
            "Detail" => expected.reconstruction.as_mut().unwrap().detail_enabled = false,
            _ => unreachable!(),
        }
        assert_eq!(current, expected);
        let slider = egui::pos2(
            240.,
            if label == "Sharpening" {
                text_centers(&off, parameter).last().unwrap().y
            } else {
                text_centers(&off, parameter)[0].y
            },
        );
        frame(
            time + 1.,
            vec![
                egui::Event::PointerMoved(slider),
                pointer_button(slider, true),
            ],
        );
        let (changed, _, current) = frame(time + 1.1, vec![pointer_button(slider, false)]);
        assert!(!changed, "disabled {parameter} changed");
        assert_eq!(current, expected);
        frame(
            time + 2.,
            vec![
                egui::Event::PointerMoved(point),
                pointer_button(point, true),
            ],
        );
        let (changed, next, current) = frame(time + 2.1, vec![pointer_button(point, false)]);
        assert!(changed);
        assert_eq!(current, original);
        assert_eq!(positions(&next), baseline);
        output = next;
    }
}

#[test]
fn parameter_groups_extend_backgrounds_without_moving_controls() {
    let ctx = egui::Context::default();
    crate::widgets::install_style(&ctx);
    let mut group = egui::Rect::NOTHING;
    let output = ctx
        .run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(400., 180.),
                )),
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    let column = super::common::LabelColumn::new(ui);
                    group = crate::widgets::parameter_group(ui, |ui| {
                        column.adjustment(
                            ui,
                            ("Coarse detail", "Coarse"),
                            &mut 1_f32,
                            0. ..=2.,
                            1.,
                        );
                        column.adjustment(ui, ("Coarse size", "Size"), &mut 1_f32, 0.5..=2., 1.);
                    })
                    .response
                    .rect;
                });
            },
        )
        .discard_textures();
    let text = |label: &str| {
        output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(t) if t.galley.text() == label => Some(t),
                _ => None,
            })
            .unwrap()
    };
    assert_eq!(text("Size").pos.x, text("Coarse").pos.x);
    assert_eq!(text("Coarse").pos.x, group.left());
    let background = output
        .shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            egui::Shape::Rect(rect)
                if rect.fill == ctx.global_style().visuals.widgets.inactive.bg_fill =>
            {
                Some(rect.rect)
            }
            _ => None,
        })
        .unwrap();
    let padding = f32::from(crate::widgets::BUTTON_GROUP_MARGIN);
    assert_eq!(background.left(), group.left() - padding);
    assert_eq!(background.right(), group.right() + padding);
    for value in output.shapes.iter().filter_map(|shape| match &shape.shape {
        egui::Shape::Text(t) if t.galley.text() == "1.00" => Some(t),
        _ => None,
    }) {
        let center = value.pos + value.galley.size() * 0.5;
        let field = output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::Shape::Rect(r) if r.rect.contains(center) => Some(r.rect),
                _ => None,
            })
            .min_by(|a, b| a.area().total_cmp(&b.area()))
            .unwrap();
        assert_eq!(group.right(), field.right());
    }
}

#[test]
fn hdr_edits_and_pointer_hover_keep_the_editor_panel_width_stable() {
    let ctx = egui::Context::default();
    crate::widgets::install_style(&ctx);
    let mut settings = Recipe::new("Sunlight", "Standard");
    settings.photographic.tone_method = foveonic::render::PhotographicMethod::Universal;
    let mut frame = |time, amount, pointer| {
        settings.tonal_ranges.highlights = amount;
        let mut width = 0.;
        let _ = ctx
            .run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1400., 800.),
                    )),
                    time: Some(time),
                    events: vec![egui::Event::PointerMoved(pointer)],
                    ..Default::default()
                },
                |ui| {
                    egui::Panel::left("organizer")
                        .default_size(300.)
                        .show(ui, |ui| {
                            ui.label("Photos");
                        });
                    width = egui::Panel::right("settings")
                        .default_size(330.)
                        .size_range(300. ..=600.)
                        .resizable(true)
                        .show(ui, |ui| {
                            egui::ScrollArea::vertical().show(ui, |ui| {
                                processing(ui, &mut settings, None);
                            });
                        })
                        .response
                        .rect
                        .width();
                    egui::CentralPanel::default().show(ui, |ui| {
                        ui.label("Image");
                    });
                },
            )
            .discard_textures();
        width
    };
    for i in 0..5 {
        frame(i as f64 * 0.1, 0., egui::pos2(500., 100.));
    }
    let expected = frame(0.5, 0., egui::pos2(500., 100.));
    for (i, amount) in [0.1, -0.1, 0.5, -0.5, 1., -1., 0.].into_iter().enumerate() {
        for j in 0..12 {
            let pointer = egui::pos2(1100. + j as f32 * 23., 180. + (j % 4) as f32 * 100.);
            let width = frame(1. + (i * 12 + j) as f64 * 0.1, amount, pointer);
            assert!(
                (width - expected).abs() < 1.,
                "amount {amount}, hover {pointer:?}: editor width {width}, expected {expected}"
            );
        }
    }
}

#[test]
fn universal_sharpening_values_fit_the_reserved_field_and_keep_panel_width_stable() {
    let ctx = egui::Context::default();
    crate::widgets::install_style(&ctx);
    ctx.memory_mut(|m| m.set_everything_is_visible(true));
    let mut settings = Recipe::new("Sunlight", "Standard");
    settings.photographic.sharpening.method = foveonic::render::PhotographicMethod::Universal;
    for (i, threshold) in [0.01, 0.123, 0.2, 0.001, 0.00123456, 1.23456e-10, 0.]
        .into_iter()
        .enumerate()
    {
        settings.photographic.sharpening.threshold = threshold;
        settings.photographic.sharpening.radius = 0.3123456;
        let mut width = 0.;
        let output = ctx
            .run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1400., 800.),
                    )),
                    time: Some(i as f64 * 0.1),
                    events: vec![egui::Event::PointerMoved(egui::pos2(
                        1100. + i as f32 * 20.,
                        110.,
                    ))],
                    ..Default::default()
                },
                |ui| {
                    width = egui::Panel::right("settings")
                        .default_size(330.)
                        .size_range(300. ..=600.)
                        .show(ui, |ui| {
                            unedited(ui, &settings, None, common::sharpening);
                        })
                        .response
                        .rect
                        .width();
                    egui::CentralPanel::default().show(ui, |ui| {
                        ui.label("Image");
                    });
                },
            )
            .discard_textures();
        assert!(
            (width - 330.).abs() < 1.,
            "threshold {threshold}: panel grew to {width}"
        );
        assert_eq!(
            text_centers(&output, "0.31").len(),
            1,
            "radius readout should use three significant digits"
        );
        assert_eq!(
            settings.photographic.sharpening.radius, 0.3123456,
            "formatting should preserve the stored setting"
        );
    }
}

#[test]
fn photographic_value_readouts_limit_significant_digits_and_round_carries() {
    for (value, expected) in [
        (0., "0.00"),
        (-0., "0.00"),
        (1., "1.00"),
        (1.23456, "1.23"),
        (-1.23456, "-1.23"),
        (12.3456, "12.3"),
        (123.456, "123"),
        (0.123456, "0.12"),
        (0.0123456, "0.01"),
        (0.00123456, "0.00"),
        (-0.000785, "0.00"),
        (0.007, "0.01"),
        (-0.007, "-0.01"),
        (0.01, "0.01"),
        (0.8, "0.80"),
        (9.999, "10.0"),
        (0.9999, "1.00"),
        (999.9, "1e3"),
        (1.23456e-10, "0.00"),
        (-1.23456e10, "-1.23e10"),
    ] {
        assert_eq!(
            crate::widgets::format_parameter_value(value),
            expected,
            "{value}"
        );
    }
}

#[test]
fn scrubbing_through_tiny_values_keeps_the_editor_width_stable() {
    for theme in [egui::Theme::Dark, egui::Theme::Light] {
        let ctx = egui::Context::default();
        crate::widgets::install_style(&ctx);
        ctx.set_theme(theme);
        let mut value = 0.12_f32;
        let mut frame = |time, events| {
            let mut width = 0.;
            let output = ctx
                .run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(1400., 800.),
                        )),
                        time: Some(time),
                        events,
                        ..Default::default()
                    },
                    |ui| {
                        width = egui::Panel::right("settings")
                            .default_size(330.)
                            .size_range(300. ..=600.)
                            .show(ui, |ui| {
                                let mut settings = Recipe::new("Sunlight", "Standard");
                                settings.exposure = value;
                                let photos = vec![settings.clone(), settings];
                                crate::multi_edit_controls::begin_with_numeric(
                                    &ctx,
                                    photos.clone(),
                                    photos,
                                );
                                crate::multi_edit_controls::field(ui, "/exposure", |ui| {
                                    adjustment(ui, "Exposure", &mut value, -1. ..=1., 0.);
                                });
                                crate::multi_edit_controls::finish(&ctx);
                            })
                            .response
                            .rect
                            .width();
                        egui::CentralPanel::default().show(ui, |_| {});
                    },
                )
                .discard_textures();
            (output, width, value)
        };
        frame(0., vec![]);
        let (output, expected, _) = frame(0.1, vec![]);
        let start = output
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Circle(c) => Some(c.center),
                _ => None,
            })
            .unwrap();
        let track = output
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Rect(r) if r.rect.height() == 6. && r.rect.width() > 20. => {
                    Some(r.rect)
                }
                _ => None,
            })
            .unwrap();
        frame(
            1.,
            vec![
                egui::Event::PointerMoved(start),
                pointer_button(start, true),
            ],
        );
        let end = start - egui::vec2(track.width() * 0.0603925, 0.);
        let (output, width, actual) = frame(1.1, vec![egui::Event::PointerMoved(end)]);
        assert!(actual.abs() < 0.005 && actual != 0., "scrub value {actual}");
        assert!(
            (width - expected).abs() < 1.,
            "{theme:?}: scrubbing grew the panel from {expected} to {width}"
        );
        let expected_text = crate::widgets::format_numeric_value(f64::from(actual), false);
        assert_eq!(expected_text, "0.00");
        assert_eq!(text_centers(&output, &expected_text).len(), 1);
        for i in 0..4 {
            let (_, width, _) = frame(1.2 + i as f64 * 0.1, vec![pointer_button(end, false)]);
            assert!(
                (width - expected).abs() < 1.,
                "{theme:?}: panel stayed expanded at {width}"
            );
        }
    }
}

#[test]
fn merrill_color_sensitivity_is_shared_without_changing_values_on_mode_switch() {
    use foveonic::render::Rendering;
    let context = egui::Context::default();
    let mut settings = Recipe::new("Sunlight", "Standard");
    settings.photographic.color_editor = foveonic::render::ColorEditorControls::from_lightness([
        0.2,
        (0.2 + 0.) * 0.5,
        0.,
        -0.3,
        0.,
        0.,
        (0. + 0.1) * 0.5,
        0.1,
    ]);
    for rendering in [Rendering::Color, Rendering::Monochrome, Rendering::Color] {
        settings.rendering = rendering;
        let before = settings.clone();
        let output = context
            .run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(450., 2400.),
                    )),
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        processing_expanded(ui, &mut settings, None);
                    });
                },
            )
            .discard_textures();
        assert_eq!(panel_text_centers(&output, "Color Range").len(), 1);
        assert_eq!(settings.photographic, before.photographic);
    }
}

#[test]
fn sensitivity_readouts_and_slider_tooltips_share_three_significant_digits() {
    let ctx = egui::Context::default();
    crate::widgets::install_style(&ctx);
    ctx.memory_mut(|memory| memory.set_everything_is_visible(true));
    let mut settings = Recipe::new("Sunlight", "Standard");
    settings.photographic.color_editor.bands[0].hue = 0.123456;
    settings.photographic.color_editor.bands[0].saturation = -0.234567;
    settings.photographic.color_editor.bands[0].lightness = 0.345678;
    let saved = settings.clone();
    let output = ctx
        .run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(350., 800.),
                )),
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    unedited(ui, &settings, None, |ui, s| {
                        super::color_editor::show(ui, s, &mut None)
                    });
                });
            },
        )
        .discard_textures();
    let band = saved.photographic.color_editor.bands[0];
    for value in [band.hue, band.saturation, band.lightness] {
        let text = crate::widgets::format_parameter_value(f64::from(value));
        assert_eq!(text_centers(&output, &text).len(), 1, "{value}: {text}");
        assert_eq!(
            ctx.global_style()
                .number_formatter
                .format(f64::from(value), 0..=15),
            text
        );
    }
    assert_eq!(settings, saved);
}

#[test]
fn color_swatch_selection_changes_visible_values_without_editing_or_rendering() {
    let ctx = egui::Context::default();
    crate::widgets::install_style(&ctx);
    let mut settings = Recipe::new("Sunlight", "Standard");
    settings.photographic.color_editor.bands[0].lightness = 0.11;
    settings.photographic.color_editor.bands[5].lightness = 0.22;
    let saved = settings.clone();
    let frame = |events| {
        ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(350., 800.),
                )),
                events,
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    assert!(!unedited(ui, &settings, None, |ui, s| {
                        super::color_editor::show(ui, s, &mut None)
                    }));
                });
            },
        )
        .discard_textures()
    };
    frame(vec![]);
    let first = frame(vec![]);
    assert_eq!(text_centers(&first, "0.11").len(), 1);
    let blue = first
        .shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            egui::Shape::Rect(rect) if rect.fill == egui::Color32::from_rgb(66, 105, 178) => {
                Some(rect.rect.center())
            }
            _ => None,
        })
        .expect("blue swatch");
    frame(vec![egui::Event::PointerMoved(blue)]);
    frame(vec![
        egui::Event::PointerMoved(blue),
        egui::Event::PointerButton {
            pos: blue,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: Default::default(),
        },
    ]);
    let selected = frame(vec![egui::Event::PointerButton {
        pos: blue,
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: Default::default(),
    }]);
    assert_eq!(text_centers(&selected, "0.22").len(), 1);
    assert!(text_centers(&selected, "0.11").is_empty());
    assert_eq!(settings, saved);
}

#[test]
fn shadow_neutralization_is_in_color_noise_and_retained_in_monochrome() {
    let context = egui::Context::default();
    let mut settings = Recipe::new("Sunlight", "Standard");
    settings.neutralize_shadows.strength = 0.8;
    let controls = settings.neutralize_shadows;
    for rendering in [Rendering::Color, Rendering::Monochrome, Rendering::Color] {
        settings.rendering = rendering;
        let output = context
            .run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(500., 3200.),
                    )),
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        assert!(!processing_expanded(ui, &mut settings, None));
                    });
                },
            )
            .discard_textures();
        assert_eq!(
            text_centers(&output, "Neutralize").len(),
            usize::from(rendering == Rendering::Color)
        );
        assert_eq!(settings.neutralize_shadows, controls);
    }
}

// These default-order fixtures exercise the Noise and Corrections disclosures.
// Color Range's Advanced tab is a separate control above Noise.
fn disclosure_centers(output: &egui::FullOutput) -> Vec<egui::Pos2> {
    let noise = text_centers(output, "Noise")[0].y;
    text_centers(output, "Advanced")
        .into_iter()
        .filter(|p| p.y > noise)
        .collect()
}

#[test]
fn saturation_panel_leaves_shared_clipping_policy_to_the_editing_menu() {
    for method in [
        foveonic::render::PhotographicMethod::Reference,
        foveonic::render::PhotographicMethod::Universal,
    ] {
        let ctx = egui::Context::default();
        let mut settings = Recipe::default();
        settings.photographic.saturation_method = method;
        let before = settings.clone();
        let output = ctx
            .run_ui(egui::RawInput::default(), |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    assert!(!unedited(ui, &settings, None, |ui, s| {
                        super::saturation::show(ui, s)
                    }));
                });
            })
            .discard_textures();
        assert!(text_centers(&output, "Prevent color clipping").is_empty());
        assert!(text_centers(&output, "Prevent saturation clipping").is_empty());
        assert_eq!(settings, before);
    }
}

#[test]
fn exposure_auto_is_editable_and_leaving_it_keeps_the_automatic_value() {
    for method in [
        foveonic::render::PhotographicMethod::Reference,
        foveonic::render::PhotographicMethod::Universal,
    ] {
        let ctx = egui::Context::default();
        let mut settings = Recipe::new("Sunlight", "Standard");
        settings.photographic.tone_method = method;
        settings.exposure = 0.6;
        let mut frame = |time, events, calculated: Option<f32>| {
            let mut changed = false;
            let output = ctx
                .run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(440., 1000.),
                        )),
                        time: Some(time),
                        events: held(events),
                        ..Default::default()
                    },
                    |ui| {
                        // The capture's compensation, which the store's calculation reads.
                        let capture = calculated.map(|v| {
                            crate::metadata::test_metadata(
                                [
                                    ("CAMMODEL".into(), "SIGMA DP2 Merrill".into()),
                                    ("EXPCOMP".into(), (-v).to_string()),
                                ]
                                .into(),
                            )
                        });
                        egui::CentralPanel::default().show(ui, |ui| {
                            changed =
                                edited(ui, &mut settings, capture.as_ref(), |ui, settings| {
                                    common::tone(
                                        ui,
                                        settings,
                                        foveonic::render::family(ProcessingFamily::Merrill),
                                    )
                                });
                        });
                    },
                )
                .discard_textures();
            (changed, output, settings.clone())
        };
        let (_, output, _) = frame(0., vec![], Some(-1.));
        // The value box, which a modifier-click toggles.
        let a = text_centers(&output, "0.60")[0];
        frame(
            1.,
            vec![egui::Event::PointerMoved(a), command_button(a, true)],
            Some(-1.),
        );
        let (changed, _, auto) = frame(1.05, vec![command_button(a, false)], Some(-1.));
        assert!(changed && auto.exposure_auto);
        assert_eq!(
            auto.exposure, 0.6,
            "Auto must retain its choice without freezing the calculated EV"
        );
        let (changed, output, _) = frame(1.1, vec![], Some(-0.3));
        assert!(
            !changed,
            "a new photo's calculation must not rewrite the recipe"
        );
        assert_eq!(text_centers(&output, "auto").len(), 1);
        assert_eq!(automatic_marks(&output).len(), 1, "the new value is marked");
        frame(
            1.11,
            vec![egui::Event::PointerMoved(a), command_button(a, true)],
            Some(-0.3),
        );
        let (changed, _, manual) = frame(1.16, vec![command_button(a, false)], Some(-0.3));
        assert!(changed && !manual.exposure_auto);
        assert_eq!(
            manual.exposure, -0.3,
            "leaving Auto keeps the automatic value"
        );
        let (_, output, _) = frame(1.165, vec![], Some(-0.3));
        assert!(!text_centers(&output, "-0.30").is_empty());
        assert!(text_centers(&output, "auto").is_empty());
        frame(
            1.17,
            vec![egui::Event::PointerMoved(a), command_button(a, true)],
            Some(-0.3),
        );
        let (_, _, auto) = frame(1.19, vec![command_button(a, false)], Some(-0.3));
        assert!(auto.exposure_auto);
        let field = a;
        frame(
            1.2,
            vec![
                egui::Event::PointerMoved(field),
                pointer_button(field, true),
            ],
            Some(-0.3),
        );
        frame(
            1.3,
            vec![egui::Event::PointerMoved(field + egui::vec2(40., 0.))],
            Some(-0.3),
        );
        let (_, _, manual) = frame(
            1.4,
            vec![pointer_button(field + egui::vec2(40., 0.), false)],
            Some(-0.3),
        );
        assert!(!manual.exposure_auto, "the numeric field stayed locked");
        assert_ne!(manual.exposure, -0.3);
        frame(
            2.,
            vec![egui::Event::PointerMoved(a), command_button(a, true)],
            Some(-1.),
        );
        let (_, output, auto) = frame(2.05, vec![command_button(a, false)], Some(-1.));
        assert!(auto.exposure_auto);
        let row_y = text_centers(&output, "Exposure")[0].y;
        let slider = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Rect(r)
                    if r.fill == crate::widgets::slider_track_fill(&ctx.global_style().visuals)
                        && r.rect.height() < 12.
                        && r.rect.width() > 35.
                        && (r.rect.center().y - row_y).abs() < 3. =>
                {
                    Some(r.rect.right_center() - egui::vec2(2., 0.))
                }
                _ => None,
            })
            .expect("Exposure slider track");
        frame(
            3.,
            vec![
                egui::Event::PointerMoved(slider),
                pointer_button(slider, true),
            ],
            Some(-1.),
        );
        let (_, _, manual) = frame(3.05, vec![pointer_button(slider, false)], Some(-1.));
        assert!(!manual.exposure_auto, "the slider stayed locked");
        frame(
            4.,
            vec![egui::Event::PointerMoved(a), command_button(a, true)],
            Some(-1.),
        );
        frame(4.05, vec![command_button(a, false)], Some(-1.));
        for (time, pressed) in [(5., true), (5.05, false), (5.1, true), (5.15, false)] {
            frame(
                time,
                vec![
                    egui::Event::PointerMoved(slider),
                    pointer_button(slider, pressed),
                ],
                Some(-1.),
            );
        }
        let (_, _, reset) = frame(5.2, vec![], Some(-1.));
        assert!(!reset.exposure_auto);
        assert_eq!(reset.exposure, 0.);
    }
}

#[test]
fn tone_menu_selects_auto_exposure_source_without_a_value_context_menu() {
    use foveonic::{
        render::{AutoExposureCompensation, PhotographicMethod},
        source::ProcessingFamily,
    };
    for family in [
        ProcessingFamily::Classic,
        ProcessingFamily::Merrill,
        ProcessingFamily::Quattro,
    ] {
        for method in [PhotographicMethod::Reference, PhotographicMethod::Universal] {
            let ctx = egui::Context::default();
            let mut settings = Recipe::new("Sunlight", "Standard");
            settings.photographic.tone_method = method;
            settings.exposure_auto = true;
            settings.exposure = 0.6;
            let frame = |time, events, settings: &mut Recipe| {
                let mut state = crate::editor::State::default();
                let mut menu_position = egui::Pos2::ZERO;
                let output = ctx
                    .run_ui(
                        egui::RawInput {
                            screen_rect: Some(egui::Rect::from_min_size(
                                egui::Pos2::ZERO,
                                egui::vec2(600., 1000.),
                            )),
                            time: Some(time),
                            events,
                            ..Default::default()
                        },
                        |ui| {
                            egui::CentralPanel::default().show(ui, |ui| {
                                let response = ui.scope(|ui| {
                                    assert!(!unedited(ui, settings, None, |ui, s| {
                                        common::tone(
                                            ui,
                                            s,
                                            foveonic::render::family(ProcessingFamily::Merrill),
                                        )
                                    }));
                                });
                                menu_position = egui::pos2(
                                    response.response.rect.right() - 38.,
                                    response.response.rect.top() + 10.,
                                );
                                crate::editor::Menus {
                                    prevent_color_clipping: settings.prevent_color_clipping,
                                    exposure_auto_compensation: settings.exposure_auto_compensation,
                                    family: Some(family),
                                    several_photos: false,
                                    library: &Default::default(),
                                    state: &mut state,
                                }
                                .header(
                                    ui,
                                    crate::editor::Scope::Tool(EditingSection::Tone),
                                    response.response.rect,
                                );
                            });
                        },
                    )
                    .discard_textures();
                (output, state.actions, menu_position)
            };
            let (output, _, menu) = frame(0., vec![], &mut settings);
            // The Auto value box has no context menu.
            let a = text_centers(&output, "auto")[0];
            for (time, pressed) in [(1., true), (1.05, false)] {
                frame(
                    time,
                    vec![
                        egui::Event::PointerMoved(a),
                        egui::Event::PointerButton {
                            pos: a,
                            button: egui::PointerButton::Secondary,
                            pressed,
                            modifiers: Default::default(),
                        },
                    ],
                    &mut settings,
                );
            }
            let (output, actions, _) = frame(1.1, vec![], &mut settings);
            assert!(text_centers(&output, "Auto exposure source").is_empty());
            assert!(actions.is_empty());
            frame(
                2.,
                vec![egui::Event::PointerMoved(menu), pointer_button(menu, true)],
                &mut settings,
            );
            frame(2.05, vec![pointer_button(menu, false)], &mut settings);
            let (output, _, _) = frame(2.1, vec![], &mut settings);
            let heading = text_centers(&output, "Auto exposure source")[0];
            frame(
                2.2,
                vec![
                    egui::Event::PointerMoved(heading),
                    pointer_button(heading, true),
                ],
                &mut settings,
            );
            let (output, actions, _) =
                frame(2.25, vec![pointer_button(heading, false)], &mut settings);
            assert!(actions.is_empty(), "heading must not be selectable");
            for label in ["Bracket", "Dial", "Both"] {
                assert_eq!(text_centers(&output, label).len(), 1);
            }
            let dial = text_centers(&output, "Dial")[0];
            frame(
                3.1,
                vec![egui::Event::PointerMoved(dial), pointer_button(dial, true)],
                &mut settings,
            );
            let (_, actions, _) = frame(3.15, vec![pointer_button(dial, false)], &mut settings);
            let [crate::editor::Action::ExposureAutoCompensation(choice)] = actions.as_slice()
            else {
                panic!("Tone menu did not queue exactly one source selection");
            };
            assert_eq!(*choice, AutoExposureCompensation::Dial);
            // The header queues edits through the editor action handler.
            settings.exposure_auto_compensation = *choice;
            assert!(settings.exposure_auto);
            assert_eq!(settings.exposure, 0.6);
            let (output, _, _) = frame(3.2, vec![], &mut settings);
            assert_eq!(text_centers(&output, "auto").len(), 1, "Auto stays on");
        }
    }
}

#[test]
fn perceptual_saturation_panels_show_balanced_values_without_rewriting_saved_looks() {
    for panel in 0..3 {
        let ctx = egui::Context::default();
        let mut settings = Recipe::new("Sunlight", "Standard");
        settings.photographic.saturation_method = foveonic::render::PhotographicMethod::Universal;
        settings.photographic.perceptual.saturation = 1.;
        settings.photographic.color_editor.bands[0].saturation = 1.;
        let mut range = foveonic::render::AdvancedColorRange::default();
        range.adjustment.saturation = 1.;
        settings.photographic.color_editor.advanced.push(range);
        crate::editor::direct_color::select(&ctx, 0);
        if panel == 2 {
            let mut state = crate::editor::advanced_color::state(&ctx);
            state.advanced = true;
            crate::editor::advanced_color::store(&ctx, state);
        }
        let before = settings.clone();
        let saved = foveonic::sidecar::encode(&settings).unwrap();
        let output = ctx
            .run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(500., 1400.),
                    )),
                    ..Default::default()
                },
                |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        let changed = unedited(ui, &settings, None, |ui, settings| {
                            if panel == 0 {
                                super::saturation::show(ui, settings)
                            } else {
                                super::color_editor::show(ui, settings, &mut None)
                            }
                        });
                        assert!(!changed);
                    });
                },
            )
            .discard_textures();
        assert!(
            !text_centers(&output, "0.50").is_empty(),
            "panel {panel} did not map stored +1 to control +0.5"
        );
        assert_eq!(settings, before);
        assert_eq!(foveonic::sidecar::encode(&settings).unwrap(), saved);
    }
}

#[test]
fn empty_advanced_panel_keeps_wheel_and_right_aligned_actions_without_authoring_edits() {
    let ctx = egui::Context::default();
    crate::widgets::install_style(&ctx);
    let mut state = crate::editor::advanced_color::state(&ctx);
    state.advanced = true;
    crate::editor::advanced_color::store(&ctx, state);
    let mut settings = Recipe::default();
    let before = settings.clone();
    let output = ctx
        .run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(380., 850.),
                )),
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    assert!(!unedited(ui, &settings, None, |ui, s| color_editor::show(
                        ui, s, &mut None
                    )));
                });
            },
        )
        .discard_textures();
    assert_eq!(settings, before);
    assert!(
        output
            .shapes
            .iter()
            .any(|s| matches!(&s.shape, egui::Shape::Mesh(m) if m.vertices.len() > 4000)),
        "empty selection must still show the wheel"
    );
    let plus = text_centers(&output, "+")[0];
    let minus = text_centers(&output, "−")[0];
    assert!(plus.x < minus.x && minus.x > 250.);
    assert!(text_centers(&output, "Invert lightness").is_empty());
    let title = text_centers(&output, "Color Range")[0];
    for label in ["Basic", "Advanced"] {
        let button = text_centers(&output, label)[0];
        assert!(button.x > title.x);
        assert!((button.y - title.y).abs() < 0.5);
    }
    let labels = ["Smoothness", "Hue", "Saturation", "Lightness", "+", "−"];
    let positions: Vec<_> = labels
        .iter()
        .map(|label| text_centers(&output, label)[0])
        .collect();
    let hint = text_centers(&output, "Pick a color in the photograph to create a range.")[0];
    assert!(hint.y > positions[3].y && hint.y < positions[4].y);
    let center = output
        .shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            egui::Shape::Mesh(mesh) if mesh.vertices.len() > 4000 => {
                let min = mesh
                    .vertices
                    .iter()
                    .map(|v| v.pos.x)
                    .fold(f32::INFINITY, f32::min);
                let max = mesh
                    .vertices
                    .iter()
                    .map(|v| v.pos.x)
                    .fold(f32::NEG_INFINITY, f32::max);
                Some((min + max) * 0.5)
            }
            _ => None,
        })
        .unwrap();
    assert!(
        (center - 190.).abs() < 1.,
        "wheel must be centered in the pane"
    );
    settings
        .photographic
        .color_editor
        .advanced
        .push(Default::default());
    let selected = settings.clone();
    let populated = ctx
        .run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(380., 850.),
                )),
                time: Some(1.),
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    assert!(!unedited(ui, &settings, None, |ui, s| color_editor::show(
                        ui, s, &mut None
                    )));
                });
            },
        )
        .discard_textures();
    for (label, original) in labels.into_iter().zip(positions) {
        let current = text_centers(&populated, label)[0];
        assert!(
            current.distance(original) < 1.,
            "{label} moved after creating the first range"
        );
    }
    assert_eq!(settings, selected);
}

#[test]
fn form_rows_use_a_responsive_column_and_keep_dropdowns_inside_the_pane() {
    for em in [14., 20.] {
        for dark in [false, true] {
            let ctx = egui::Context::default();
            crate::widgets::install_style(&ctx);
            ctx.set_visuals(if dark {
                egui::Visuals::dark()
            } else {
                egui::Visuals::light()
            });
            ctx.global_style_mut(|s| {
                s.text_styles
                    .insert(egui::TextStyle::Body, egui::FontId::proportional(em));
            });
            let mut values = [0_f32; 4];
            let method = foveonic::render::PhotographicMethod::Universal;
            let mut right = 0.;
            let mut widths = Vec::new();
            let _ = ctx
                .run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(480., 800.),
                        )),
                        ..Default::default()
                    },
                    |ui| {
                        egui::CentralPanel::default().show(ui, |ui| {
                            right = ui.max_rect().right();
                            for (label, value) in
                                ["Hue", "Lightness", "Local contrast", "Saturation method"]
                                    .into_iter()
                                    .zip(&mut values)
                            {
                                let width = crate::widgets::form_label_width(ui, &[label], None);
                                let font = egui::TextStyle::Body.resolve(ui.style());
                                let text = ui
                                    .painter()
                                    .layout_no_wrap(label.into(), font, egui::Color32::PLACEHOLDER)
                                    .size()
                                    .x;
                                assert!(
                                    (width - (ui.available_width() / 4.).max(text).ceil()).abs()
                                        < 1.
                                );
                                widths.push(width);
                                common::adjustment(ui, label, value, -1. ..=1., 0.);
                                common::LabelColumn::new(ui).method_choice(
                                    ui,
                                    "/photographic/saturation_method",
                                    label,
                                    label,
                                    method,
                                );
                            }
                            assert!(ui.min_rect().right() <= right + 1., "form widened the pane");
                        });
                    },
                )
                .discard_textures();
            assert!(widths.windows(2).all(|pair| pair[0] <= pair[1]));
            assert_eq!(values, [0.; 4]);
            assert_eq!(method, foveonic::render::PhotographicMethod::Universal);
        }
    }
}

#[test]
fn resizing_only_shortens_rows_that_need_more_label_space_and_restores_them() {
    for em in [13., 18.] {
        let ctx = egui::Context::default();
        crate::widgets::install_style(&ctx);
        ctx.global_style_mut(|s| {
            s.text_styles
                .insert(egui::TextStyle::Body, egui::FontId::proportional(em));
        });
        let mut values = [0_f32; 3];
        let mut frames = Vec::new();
        for (index, width) in [600., 300., 600.].into_iter().enumerate() {
            let output = ctx
                .run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(width, 800.),
                        )),
                        time: Some(index as f64),
                        ..Default::default()
                    },
                    |ui| {
                        egui::CentralPanel::default().show(ui, |ui| {
                            let column = common::LabelColumn::new(ui);
                            let right = ui.max_rect().right();
                            for (label, value) in ["Hue", "Tint", "Column strength"]
                                .into_iter()
                                .zip(&mut values)
                            {
                                column.adjustment(ui, (label, label), value, -1. ..=1., 0.);
                            }
                            assert!(ui.min_rect().right() <= right + 1.);
                        });
                    },
                )
                .discard_textures();
            let tracks: Vec<_> = output
                .shapes
                .iter()
                .filter_map(|s| match &s.shape {
                    egui::Shape::Rect(r)
                        if r.fill
                            == crate::widgets::slider_track_fill(&ctx.global_style().visuals)
                            && r.rect.width() > 35.
                            && r.rect.height() < 12. =>
                    {
                        Some(r.rect)
                    }
                    _ => None,
                })
                .collect();
            assert_eq!(tracks.len(), 3);
            frames.push(tracks);
        }
        assert!((frames[0][0].left() - frames[0][2].left()).abs() < 1.);
        assert!((frames[1][0].left() - frames[1][1].left()).abs() < 1.);
        assert!(frames[1][2].left() > frames[1][0].left() + 1.);
        assert_eq!(frames[0], frames[2]);
        assert_eq!(values, [0.; 3]);
    }
}

#[test]
fn every_family_tone_panel_offers_adaptive_only_for_universal() {
    for family in [
        foveonic::source::ProcessingFamily::Classic,
        foveonic::source::ProcessingFamily::Merrill,
        foveonic::source::ProcessingFamily::Quattro,
    ] {
        for method in [
            foveonic::render::PhotographicMethod::Reference,
            foveonic::render::PhotographicMethod::Universal,
        ] {
            let ctx = egui::Context::default();
            let mut settings = Recipe::default();
            settings.photographic.tone_method = method;
            settings.photographic.base_response = foveonic::render::BaseResponse::Natural;
            let before = settings.clone();
            let output = ctx
                .run_ui(egui::RawInput::default(), |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        let range = if family == foveonic::source::ProcessingFamily::Quattro {
                            -2. ..=2.
                        } else {
                            -4. ..=4.
                        };
                        assert!(!unedited(ui, &settings, None, |ui, settings| {
                            common::tone_rows(ui, settings, range)
                        }));
                    });
                })
                .discard_textures();
            assert_eq!(
                text_centers(&output, "Adaptive").len(),
                usize::from(method == foveonic::render::PhotographicMethod::Universal)
            );
            assert_eq!(settings, before);
        }
    }
}

/// The panels and the engine's table agree, family by family. Every field a
/// family's panels edit is a control it offers, a part of one, or on a short
/// list of groups and roots. Every control a family offers is edited by a panel
/// drawn for it. Presets,
/// pastes, defaults and the command line apply the table, so a panel field
/// missing from it, or a control no panel edits, fails here.
#[test]
fn panels_and_the_engines_table_agree_for_each_family() {
    use foveonic::render::controls::{offers_control, CONTROLS};
    use foveonic::source::ProcessingFamily::{self, Classic, Merrill, Quattro};
    // Fields holding several controls that a panel edits together: the
    // bias tool sets warmth, tint and the picked neutral at once.
    const GROUPS: &[&str] = &["/white_balance_bias"];
    // Roots Merrill's detail panel builds its color and monochrome pointers
    // on. They name no edit themselves.
    const ROOTS: &[&str] = &["/monochrome", "/reconstruction"];
    let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files: Vec<_> = std::fs::read_dir(source.join("controls"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            let name = path.file_name().unwrap().to_string_lossy();
            name.ends_with(".rs") && !name.contains("test")
        })
        .collect();
    for shared in ["multi_edit_controls.rs", "mixer.rs", "photo_tools.rs"] {
        files.push(source.join(shared));
    }
    // A family's own panels are its files. The rest are drawn for every family.
    let families_of = |file: &std::path::Path| -> Vec<ProcessingFamily> {
        let name = file.file_stem().unwrap().to_string_lossy();
        match () {
            _ if name.starts_with("merrill") => vec![Merrill],
            _ if name.starts_with("quattro") => vec![Quattro],
            _ if name.starts_with("classic") => vec![Classic],
            _ => ProcessingFamily::ALL.to_vec(),
        }
    };
    // Whether the field `pointer` lies within the field `id`. A formatted
    // part, such as `{index}` or a root `{pointer}`, stands for any one part.
    let within = |pointer: &str, id: &str| {
        let pointer: Vec<_> = pointer.trim_start_matches('/').split('/').collect();
        let id: Vec<_> = id.trim_start_matches('/').split('/').collect();
        pointer.len() >= id.len()
            && id
                .iter()
                .zip(&pointer)
                .all(|(id, part)| id == part || part.starts_with('{'))
    };
    let mut edited: Vec<(ProcessingFamily, String)> = Vec::new();
    // Observe bindings without a literal in the source, including choices
    // that share a slider but edit different fields in each rendering.
    for metadata in [
        family_metadata("SIGMA SD14"),
        family_metadata("SIGMA DP2 Merrill"),
        quattro_panel_metadata(),
    ] {
        let family = metadata.record.family;
        for rendering in [Rendering::Color, Rendering::Monochrome] {
            let ctx = egui::Context::default();
            let mut settings =
                foveonic::render::camera_settings(&metadata.record, Some(rendering)).unwrap();
            for method in [
                foveonic::render::PhotographicMethod::Reference,
                foveonic::render::PhotographicMethod::Universal,
            ] {
                settings.photographic.sharpening.method = method;
                ctx.run_ui(egui::RawInput::default(), |ui| {
                    egui::CentralPanel::default().show(ui, |ui| {
                        assert!(!processing_expanded(ui, &mut settings, Some(&metadata)));
                    });
                })
                .discard_textures();
            }
            let bindings = crate::multi_edit_controls::bindings(&ctx);
            if family == Quattro {
                use foveonic::render::controls::{COLOR_SMOOTH_CRISP, MONOCHROME_SMOOTH_CRISP};
                assert_eq!(
                    bindings.contains(COLOR_SMOOTH_CRISP),
                    rendering == Rendering::Color
                );
                assert_eq!(
                    bindings.contains(MONOCHROME_SMOOTH_CRISP),
                    rendering == Rendering::Monochrome
                );
            }
            for pointer in bindings {
                assert!(
                    foveonic::render::controls::offers(family, &pointer),
                    "{family:?} panel bound {pointer}"
                );
                edited.push((family, pointer));
            }
        }
    }
    let mut problems = Vec::new();
    for file in files {
        let text = std::fs::read_to_string(&file).unwrap();
        // Inline tests name fields that do not exist on purpose.
        let text = text.replace("\r\n", "\n");
        let text = text.split("#[cfg(test)]\nmod ").next().unwrap();
        let families = families_of(&file);
        for literal in text.split('"').skip(1).step_by(2) {
            // A count such as "{}/{total}" would match every two-part ID.
            let formatted_root = literal.starts_with("{pointer}/");
            if !(literal.starts_with('/') || formatted_root)
                || literal.len() == 1
                || literal.contains(' ')
                || ROOTS.contains(&literal)
            {
                continue;
            }
            let offering: Vec<_> = families
                .iter()
                .copied()
                .filter(|family| {
                    GROUPS.contains(&literal)
                        || CONTROLS.iter().any(|control| {
                            offers_control(*family, control.id) && within(literal, control.id)
                        })
                })
                .collect();
            if offering.is_empty() {
                problems.push(format!("{} edits {literal}", file.display()));
            }
            edited.extend(
                offering
                    .into_iter()
                    .map(|family| (family, literal.to_owned())),
            );
        }
    }
    for family in ProcessingFamily::ALL {
        for control in CONTROLS {
            let shown = edited.iter().any(|(edited_for, pointer)| {
                *edited_for == family
                    && (within(pointer, control.id)
                        || GROUPS.contains(&pointer.as_str()) && within(control.id, pointer))
            });
            if offers_control(family, control.id) && !shown {
                problems.push(format!("no {family:?} panel edits {}", control.id));
            }
        }
    }
    assert!(problems.is_empty(), "{problems:#?}");
}

#[test]
fn sliders_span_each_familys_own_limits_within_their_widest_span() {
    use foveonic::source::ProcessingFamily::{Classic, Merrill, Quattro};
    for (family, exposure, sharpening) in [
        (Merrill, [-4., 4.], [0., 2.]),
        (Classic, [-4., 4.], [0., 2.]),
        (Quattro, [-4., 4.], [-2., 2.]),
    ] {
        assert_eq!(slider_span(family, "/exposure", EXPOSURE_SPAN), exposure);
        assert_eq!(
            slider_span(family, "/sharpen_amount", CAMERA_SHARPENING_SPAN),
            sharpening
        );
    }
}

#[test]
fn a_nudge_after_a_typed_amount_survives_enter() {
    let mut row = AutomaticRow::new("Sharpen", Some(0.5), Some(1.4));
    row.click(AutomaticRow::FIELD, false);
    row.frame(vec![egui::Event::Text("1".into())]);
    row.frame(vec![arrow(egui::Key::ArrowUp, false)]);
    let nudged = row.manual;
    row.frame(vec![arrow(egui::Key::Enter, false)]);
    row.frame(vec![]);
    assert_eq!(row.manual, nudged);
    assert!(nudged.unwrap() > 1.);
}
