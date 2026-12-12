//! Checks the Finder preview group's recipe choices, the memory preference's description of Automatic and the display profile notice.

use super::*;
use crate::DiscardTextures as _;
use foveonic::shared_settings::{PreviewRecipe, SharedSettings};
use foveonic::source::ProcessingFamily::{Classic, Merrill, Quattro};

/// Draw one frame of the group with `events` and return each text with its position.
fn frame(
    ctx: &egui::Context,
    shared: &mut SharedSettings,
    events: Vec<egui::Event>,
) -> Vec<(String, egui::Pos2)> {
    let output = ctx
        .run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(600., 600.),
                )),
                events,
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| finder_previews(ui, shared));
            },
        )
        .discard_textures();
    output
        .shapes
        .iter()
        .filter_map(|shape| match &shape.shape {
            egui::Shape::Text(text) => Some((
                text.galley.job.text.clone(),
                text.visual_bounding_rect().center(),
            )),
            _ => None,
        })
        .collect()
}

fn context() -> egui::Context {
    let ctx = egui::Context::default();
    widgets::install_style(&ctx);
    ctx
}

fn labels(shared: &mut SharedSettings) -> Vec<String> {
    let texts = frame(&context(), shared, Vec::new());
    texts.into_iter().map(|(text, _)| text).collect()
}

/// Click the text `label`, taking the last one drawn: a popup draws over the window.
fn click(ctx: &egui::Context, shared: &mut SharedSettings, label: &str) {
    let texts = frame(ctx, shared, Vec::new());
    let at = texts
        .iter()
        .rev()
        .find(|(text, _)| text == label)
        .unwrap_or_else(|| panic!("{label} is not shown"))
        .1;
    let button = |pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };
    frame(ctx, shared, vec![egui::Event::PointerMoved(at)]);
    frame(ctx, shared, vec![button(true)]);
    frame(ctx, shared, vec![button(false)]);
}

#[test]
fn each_family_shows_the_recipe_its_previews_use() {
    let mut shared = SharedSettings::default();
    // It holds Merrill controls of two sections, so it is a whole-editor
    // preset and only Merrill's dropdown lists it.
    let merrill_only = [
        (
            "/merrill_noise_method".into(),
            serde_json::json!("multiscale_rows"),
        ),
        ("/highlight_mode".into(), serde_json::json!("color_field")),
    ];
    shared
        .editor
        .save("Muted", |_| true, merrill_only.into())
        .unwrap();
    let recipes = &mut shared.finder_preview.recipes;
    recipes.insert(Merrill, PreviewRecipe::Preset("Muted".into()));
    recipes.insert(Quattro, PreviewRecipe::FamilyDefault);
    // A preset that no longer exists leaves previews on camera defaults.
    recipes.insert(Classic, PreviewRecipe::Preset("Deleted".into()));
    let before = shared.clone();

    let shown = labels(&mut shared);
    let after = |label: &str| {
        let at = shown.iter().position(|text| text == label).unwrap();
        shown[at + 1].as_str()
    };
    assert!(shown.iter().any(|text| text == "Finder previews"));
    assert_eq!(after("Classic"), CAMERA_DEFAULTS);
    assert_eq!(after("Merrill"), "Muted");
    assert_eq!(after("Quattro"), FAMILY_DEFAULT);
    assert_eq!(shared, before, "drawing changes nothing");
}

#[test]
fn choosing_a_recipe_stores_it_for_that_family_only() {
    let ctx = context();
    let mut shared = SharedSettings::default();
    // It holds Merrill controls of two sections, so it is a whole-editor
    // preset and only Merrill's dropdown lists it.
    let merrill_only = [
        (
            "/merrill_noise_method".into(),
            serde_json::json!("multiscale_rows"),
        ),
        ("/highlight_mode".into(), serde_json::json!("color_field")),
    ];
    shared
        .editor
        .save("Muted", |_| true, merrill_only.into())
        .unwrap();
    let recipes = &mut shared.finder_preview.recipes;
    recipes.insert(Merrill, PreviewRecipe::FamilyDefault);
    click(&ctx, &mut shared, FAMILY_DEFAULT);
    click(&ctx, &mut shared, "Muted");
    assert_eq!(
        shared.finder_preview.recipes,
        [(Merrill, PreviewRecipe::Preset("Muted".into()))].into()
    );

    click(&ctx, &mut shared, "Full size");
    click(&ctx, &mut shared, "Quality");
    assert_eq!(
        shared.finder_preview.resolution,
        foveonic::shared_settings::PreviewResolution::Full
    );
    assert_eq!(
        shared.finder_preview.quality,
        foveonic::render::ProcessingQuality::Quality
    );
}

#[test]
fn memory_help_states_a_build_ceiling_where_there_is_one() {
    use foveonic::platform::{Capabilities, Threads};
    let browser = Capabilities {
        threads: Threads::Cooperative,
        gpu_memory_bytes: Some(2 << 30),
        cpu_memory_bytes: Some(3 << 30),
    };
    assert!(memory_help(&browser)
        .contains("Automatic uses 3.2 GB of system memory and 2.1 GB of graphics memory"));
    let native = Capabilities {
        threads: Threads::Native,
        gpu_memory_bytes: None,
        cpu_memory_bytes: None,
    };
    assert!(memory_help(&native).contains("Automatic keeps 4 GB of system memory"));
}

/// What the display reports when the host does not convert and cannot say
/// which profile the monitor has.
fn profile_unknown() -> crate::display::Status {
    crate::display::Status {
        presentation: crate::display::Presentation {
            format: eframe::wgpu::TextureFormat::Rgba16Float,
            color_space: eframe::wgpu::SurfaceColorSpace::ExtendedSrgbLinear,
        },
        evaluation: Some(crate::display::Evaluation {
            system_converts: Some(false),
            error: Some("the desktop names no profile".into()),
            ..Default::default()
        }),
    }
}

/// Draw one frame of `draw` with `events` and return each text with its
/// position and color.
fn texts(
    ctx: &egui::Context,
    events: Vec<egui::Event>,
    mut draw: impl FnMut(&mut egui::Ui),
) -> Vec<(String, egui::Pos2, egui::Color32)> {
    let output = ctx
        .run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(600., 600.),
                )),
                events,
                ..Default::default()
            },
            |ui| {
                egui::CentralPanel::default().show(ui, |ui| draw(ui));
            },
        )
        .discard_textures();
    output
        .shapes
        .iter()
        .filter_map(|shape| match &shape.shape {
            egui::Shape::Text(text) => Some((
                text.galley.job.text.clone(),
                text.visual_bounding_rect().center(),
                text.galley
                    .job
                    .sections
                    .first()
                    .map_or(text.fallback_color, |section| section.format.color),
            )),
            _ => None,
        })
        .collect()
}

#[test]
fn the_display_profile_notice_shows_only_when_the_monitors_profile_is_unknown() {
    let preferences = preferences::Preferences::default();
    let pending = |preferences: &preferences::Preferences, display: &crate::display::Status| {
        Notice::DisplayProfile.pending(preferences, display)
    };
    let display = profile_unknown();
    assert!(pending(&preferences, &display));
    let answered = |evaluation| crate::display::Status {
        evaluation,
        ..profile_unknown()
    };
    assert!(
        !pending(&preferences, &answered(None)),
        "the host has not answered yet"
    );
    let converting = answered(Some(crate::display::Evaluation {
        system_converts: Some(true),
        ..Default::default()
    }));
    assert!(!pending(&preferences, &converting), "the host converts");
    let unassigned = answered(Some(crate::display::Evaluation {
        system_converts: Some(false),
        ..Default::default()
    }));
    assert!(
        !pending(&preferences, &unassigned),
        "a monitor without an assigned profile is sRGB"
    );
    let unknown = answered(Some(crate::display::Evaluation {
        system_converts: None,
        error: Some("the monitor's state is unavailable".into()),
        ..Default::default()
    }));
    assert!(
        !pending(&preferences, &unknown),
        "the host may convert, so a profile might convert twice"
    );
    let srgb = moxcms::ColorProfile::new_srgb().encode().unwrap();
    let found = answered(Some(crate::display::Evaluation {
        system_converts: Some(false),
        convert_to: Some(std::sync::Arc::new(
            crate::display::Profile::from_icc(&srgb).unwrap(),
        )),
        ..Default::default()
    }));
    assert!(
        !pending(&preferences, &found),
        "the host reported a profile"
    );
    let chosen = preferences::Preferences {
        display_profile: Some("display.icc".into()),
        ..Default::default()
    };
    assert!(!pending(&chosen, &display), "the setting names a profile");
    let dismissed = preferences::Preferences {
        dismissed_notices: [Notice::DisplayProfile].into(),
        ..Default::default()
    };
    assert!(!pending(&dismissed, &display), "the person dismissed it");
}

#[test]
fn got_it_dismisses_the_notice_and_the_settings_tint_follows() {
    let ctx = context();
    let display = profile_unknown();
    let mut preferences = preferences::Preferences::default();
    let attention = widgets::Tint::Attention.color(&ctx.global_style().visuals);
    let settings_color = |preferences: &preferences::Preferences| {
        texts(&ctx, Vec::new(), |ui| {
            button(ui, false, preferences, &display);
        })
        .into_iter()
        .find(|(text, ..)| text == "Settings")
        .unwrap()
        .2
    };
    assert_eq!(settings_color(&preferences), attention);

    let frame = |preferences: &mut preferences::Preferences, events| {
        texts(&ctx, events, |ui| {
            display_profile(ui, preferences, &display)
        })
    };
    let shown = frame(&mut preferences, Vec::new());
    assert!(shown
        .iter()
        .any(|(text, ..)| text == DISPLAY_PROFILE_NOTICE_TITLE));
    let at = shown.iter().find(|(text, ..)| text == "Got it").unwrap().1;
    let click = |pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    };
    frame(&mut preferences, vec![egui::Event::PointerMoved(at)]);
    frame(&mut preferences, vec![click(true)]);
    frame(&mut preferences, vec![click(false)]);
    assert!(preferences
        .dismissed_notices
        .contains(&Notice::DisplayProfile));
    let hidden = frame(&mut preferences, Vec::new());
    assert!(!hidden
        .iter()
        .any(|(text, ..)| text == DISPLAY_PROFILE_NOTICE_TITLE));
    assert_ne!(settings_color(&preferences), attention);
}
