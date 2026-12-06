//! Checks the Finder preview group's recipe choices and the memory preference's description of Automatic.

use super::*;
use crate::DiscardTextures as _;
use foveonic::render::Settings;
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
    shared
        .editor
        .save(
            Merrill,
            crate::editor::Scope::All,
            "Muted",
            &Settings::default(),
        )
        .unwrap();
    let recipes = &mut shared.finder_preview.recipes;
    recipes.insert(Merrill, PreviewRecipe::Preset("Muted".into()));
    recipes.insert(Quattro, PreviewRecipe::FamilyDefault);
    // Classic has no such preset, so its previews use camera defaults.
    recipes.insert(Classic, PreviewRecipe::Preset("Muted".into()));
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
    shared
        .editor
        .save(
            Merrill,
            crate::editor::Scope::All,
            "Muted",
            &Settings::default(),
        )
        .unwrap();
    // Only Merrill's dropdown lists the Merrill preset, so its entry is unambiguous.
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
        export_format: foveonic::output::Format::Jpeg,
    };
    assert!(memory_help(&browser)
        .contains("Automatic uses 3.2 GB of system memory and 2.1 GB of graphics memory"));
    let native = Capabilities {
        threads: Threads::Native,
        gpu_memory_bytes: None,
        cpu_memory_bytes: None,
        export_format: foveonic::output::Format::Dng,
    };
    assert!(memory_help(&native).contains("Automatic keeps 4 GB of system memory"));
}
