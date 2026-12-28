//! Checks partial edits, shared preset choices, family defaults and panel order after migration.

use super::*;
use crate::migrations::{tests::Storage, Earlier};
use foveonic::render::controls;
use serde_json::json;

#[test]
fn settings_keep_presets_finder_choices_and_family_scales() {
    let directory = tempfile::tempdir().unwrap();
    (STEP.place)(STEP.fixture, &mut Storage::default(), directory.path());
    let earlier = Earlier::find(None, Some(directory.path()));
    let saved = earlier.bring_over(&earlier.sources(), None).unwrap();
    let original: Value = serde_json::from_str(STEP.fixture).unwrap();
    assert_eq!(saved["finder_preview"], original["finder_preview"]);
    let editor = &saved["editor"];
    let camera = "/detail/sharpening/camera_amount";
    for family in ["Merrill", "Classic", "Quattro"] {
        let entries = &editor["defaults"][family];
        assert_eq!(entries[camera], if family == "Quattro" { 2. } else { 0. });
        let family = serde_json::from_value(json!(family)).unwrap();
        for key in entries.as_object().unwrap().keys() {
            assert!(controls::offers_control(family, key), "{family:?} {key}");
        }
    }
    let presets = editor["presets"].as_array().unwrap();
    assert_eq!(presets.len(), 5);
    for (preset, before) in presets
        .iter()
        .zip(original["editor"]["presets"].as_array().unwrap())
    {
        assert_eq!(preset["name"], before["name"]);
        let entries = &preset["entries"];
        let amount = &before["entries"]["/sharpen_amount"];
        if amount == -1. {
            assert!(entries.get(camera).is_none());
        } else {
            assert_eq!(entries.get(camera), Some(amount));
        }
        assert_eq!(entries["/exposure"], 0.4);
        assert_eq!(entries["/detail/restoration/texture/fine"], 2.3);
        assert_eq!(entries["/noise/enabled"], false);
        assert!(entries.get("/rendering").is_none());
    }
    assert_eq!(
        std::fs::read_to_string(directory.path().join(FILE)).unwrap(),
        STEP.fixture
    );
}

#[test]
fn only_the_removed_section_changes_position_in_a_custom_order() {
    let old = json!(["Noise", "Corrections", "Tone"]);
    assert_eq!(
        sections(old),
        json!(["Noise", "Dehaze", "HighlightRecovery", "Tone"])
    );
}

#[test]
fn earlier_presets_and_defaults_never_replace_newer_edits() {
    let current = json!({
        "editor": {
            "defaults":{"Quattro":{"/detail/sharpening/camera_amount":0.}},
            "presets":[{"name":"Soft","entries":{"/noise/enabled":true}}]
        },
        "editing_sections":["Tone"]
    });
    let earlier = serde_json::from_str(STEP.fixture).unwrap();
    let merged = bring(Some(earlier), Some(current.clone())).unwrap();
    assert_eq!(
        merged["editor"]["defaults"]["Quattro"],
        current["editor"]["defaults"]["Quattro"]
    );
    assert_eq!(
        merged["editor"]["presets"][0],
        current["editor"]["presets"][0]
    );
    assert_eq!(merged["editor"]["presets"].as_array().unwrap().len(), 5);
    assert_eq!(merged["editing_sections"], current["editing_sections"]);
}

#[test]
fn every_preset_opens_and_applies_on_all_three_camera_scales() {
    use foveonic::{
        render::Recipe,
        shared_settings::{RecipeSource, SharedSettings},
        source::{Metadata, ProcessingFamily::*},
    };
    let earlier = serde_json::from_str(STEP.fixture).unwrap();
    let shared: SharedSettings =
        serde_json::from_value(bring(Some(earlier), None).unwrap()).unwrap();
    let library = shared.editor;
    for family in [Classic, Merrill, Quattro] {
        let record = Metadata::synthetic(family, [1, 1], Default::default()).record;
        let mut edited = Recipe::default();
        edited.detail.sharpening.camera_amount = Some(3.5);
        let family_default = if family == Quattro { 2. } else { 0. };
        for (name, amount) in [
            ("Soft", Some(0.)),
            ("Soft (Quattro)", Some(1.)),
            ("Light", None),
            ("Crisp", Some(3.)),
            ("Auto", None),
        ] {
            let (opened, _) = library
                .recipe_for(
                    &RecipeSource::Preset(name.into()),
                    &record,
                    None,
                    &controls::Entries::new(),
                )
                .unwrap();
            let preset = library.existing_preset(name).unwrap();
            let (applied, _) = controls::apply(&preset.entries, &edited, &record);
            // Light's old negative amount can no longer apply to any family.
            let expected = |fallback| {
                if name == "Light" {
                    Some(fallback)
                } else {
                    amount
                }
            };
            assert_eq!(
                opened.detail.sharpening.camera_amount,
                expected(family_default),
                "{family:?} {name}"
            );
            assert_eq!(
                applied.detail.sharpening.camera_amount,
                expected(3.5),
                "{family:?} {name}"
            );
            for recipe in [opened, applied] {
                assert_eq!(recipe.exposure, 0.4);
                assert!(!recipe.noise.enabled);
            }
        }
    }
}
