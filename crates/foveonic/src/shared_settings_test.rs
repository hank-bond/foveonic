//! Checks how saving merges into a named preset, the preview recipe each choice gives, the fallback for a missing preset, and reading the shared part of a larger settings file.

use super::*;
use crate::render::camera_settings;
use serde_json::json;

/// A Merrill offering Sunlight and Standard.
fn merrill() -> Metadata {
    let list = |name: &str| crate::source::PropertyList::new(vec![(name.into(), name.into())]);
    Metadata::synthetic(
        crate::source::ProcessingFamily::Merrill,
        [0, 0],
        [("CAMMODEL".into(), "SIGMA DP2 Merrill".into())].into(),
    )
    .calibrated(crate::source::Calibration {
        lists: [
            ("WhiteBalanceGains".into(), list("Sunlight").unwrap()),
            ("ColorModeCompensations".into(), list("Standard").unwrap()),
        ]
        .into(),
        ..Default::default()
    })
}

fn entries(pairs: &[(&str, serde_json::Value)]) -> Entries {
    pairs
        .iter()
        .map(|(id, value)| ((*id).to_owned(), value.clone()))
        .collect()
}

fn settings_with_two_looks() -> SharedSettings {
    let mut shared = SharedSettings::default();
    shared.editor.defaults.0.insert(
        ProcessingFamily::Merrill,
        entries(&[
            ("/white_balance", json!("Sunlight")),
            ("/color_mode", json!("Standard")),
            ("/saturation", json!(1.3)),
        ]),
    );
    let muted = entries(&[
        ("/white_balance", json!("Sunlight")),
        ("/color_mode", json!("Standard")),
        ("/saturation", json!(0.4)),
    ]);
    shared.editor.save("Muted", |_| true, muted).unwrap();
    shared
}

#[test]
fn each_choice_gives_its_own_recipe_and_only_for_its_family() {
    let mut shared = settings_with_two_looks();
    let camera = camera_settings(&merrill().record, None).unwrap();
    assert_eq!(shared.preview_recipe(&merrill()).unwrap(), camera);

    let recipes = &mut shared.finder_preview.recipes;
    recipes.insert(ProcessingFamily::Quattro, PreviewRecipe::FamilyDefault);
    assert_eq!(
        shared.preview_recipe(&merrill()).unwrap(),
        camera,
        "another family's choice leaves Merrill on camera defaults"
    );

    for (choice, saturation) in [
        (PreviewRecipe::CameraDefaults, camera.saturation),
        (PreviewRecipe::FamilyDefault, 1.3),
        (PreviewRecipe::Preset("Muted".into()), 0.4),
    ] {
        shared
            .finder_preview
            .recipes
            .insert(ProcessingFamily::Merrill, choice.clone());
        assert_eq!(shared.preview_choice(ProcessingFamily::Merrill), choice);
        assert_eq!(
            shared.preview_recipe(&merrill()).unwrap().saturation,
            saturation,
            "{choice:?}"
        );
    }
}

#[test]
fn a_preset_that_is_missing_gives_camera_defaults() {
    let mut shared = settings_with_two_looks();
    let camera = camera_settings(&merrill().record, None).unwrap();
    shared.finder_preview.recipes.insert(
        ProcessingFamily::Merrill,
        PreviewRecipe::Preset("Deleted".into()),
    );
    assert_eq!(
        shared.preview_choice(ProcessingFamily::Merrill),
        PreviewRecipe::CameraDefaults
    );
    assert_eq!(shared.preview_recipe(&merrill()).unwrap(), camera);
}

#[test]
fn a_recipe_the_camera_cannot_use_is_an_error_for_the_caller_to_replace() {
    let mut shared = SharedSettings::default();
    // As Shot in a recipe needs a choice the photograph recorded.
    shared
        .editor
        .save("As Shot", |_| true, entries(&[("/saturation", json!(0.5))]))
        .unwrap();
    shared.finder_preview.recipes.insert(
        ProcessingFamily::Merrill,
        PreviewRecipe::Preset("As Shot".into()),
    );
    let error = shared.preview_recipe(&merrill()).unwrap_err().to_string();
    assert!(error.contains("As Shot is unavailable"), "{error}");
}

#[test]
fn previews_default_to_the_reduced_size_speed_and_camera_defaults() {
    let preview = FinderPreview::default();
    assert_eq!(preview.resolution, PreviewResolution::Reduced);
    assert_eq!(preview.quality, ProcessingQuality::Speed);
    assert!(preview.recipes.is_empty());
}

#[test]
fn the_shared_part_loads_from_a_larger_file_and_bad_files_give_defaults() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join(FILE);
    assert_eq!(SharedSettings::load(&path), SharedSettings::default());

    let mut shared = settings_with_two_looks();
    shared.finder_preview.resolution = PreviewResolution::Full;
    shared.finder_preview.quality = ProcessingQuality::Quality;
    shared.finder_preview.recipes.insert(
        ProcessingFamily::Merrill,
        PreviewRecipe::Preset("Muted".into()),
    );
    let mut file = serde_json::to_value(&shared).unwrap();
    file["organizer"] = "List".into();
    file["disk_cache"] = serde_json::json!({"max_bytes": 5});
    std::fs::write(&path, serde_json::to_vec(&file).unwrap()).unwrap();
    assert_eq!(SharedSettings::load(&path), shared);

    std::fs::write(&path, b"not json").unwrap();
    assert_eq!(SharedSettings::load(&path), SharedSettings::default());
}

#[test]
fn the_macos_file_sits_in_the_applications_storage_folder() {
    assert_eq!(
        macos_file(Path::new("/Users/someone"), "foveonic"),
        Path::new("/Users/someone/Library/Application Support/foveonic/settings.v2.json")
    );
}

/// Saving under a name replaces the entries the save covers and keeps the
/// rest, such as another family's own controls.
#[test]
fn saving_merges_into_a_preset_of_the_same_name() {
    let mut library = Library::default();
    let merrill = entries(&[
        ("/exposure", json!(1.)),
        ("/merrill_noise_method", json!("multiscale_rows")),
    ]);
    library.save("Portrait", |_| true, merrill).unwrap();
    let quattro = entries(&[
        ("/exposure", json!(0.5)),
        ("/monochrome_smoothness", json!(0.25)),
    ]);
    let quattro_covers = |id: &str| id == "/exposure" || id == "/monochrome_smoothness";
    library.save(" Portrait ", quattro_covers, quattro).unwrap();
    assert_eq!(library.presets.len(), 1);
    assert_eq!(
        library.presets[0].entries,
        entries(&[
            ("/exposure", json!(0.5)),
            ("/merrill_noise_method", json!("multiscale_rows")),
            ("/monochrome_smoothness", json!(0.25)),
        ])
    );
    assert!(library.save(" ", |_| true, Entries::new()).is_err());
    let stored = serde_json::to_vec(&library).unwrap();
    assert_eq!(serde_json::from_slice::<Library>(&stored).unwrap(), library);
}

/// Each conversion recipe gives the entries the app would start the photo from.
#[test]
fn each_recipe_source_gives_its_own_entries() {
    let library = settings_with_two_looks().editor;
    let family = ProcessingFamily::Merrill;
    let saturation = |source: &RecipeSource, saved: Option<&Settings>| {
        let entries = library.entries(source, family, saved).unwrap();
        camera_settings_with(&entries, &merrill().record)
            .unwrap()
            .0
            .saturation
    };
    let camera = camera_settings(&merrill().record, None).unwrap();
    assert!(library
        .entries(&RecipeSource::Camera, family, None)
        .unwrap()
        .is_empty());
    assert_eq!(saturation(&RecipeSource::Defaults, None), 1.3);
    assert_eq!(saturation(&RecipeSource::Preset("Muted".into()), None), 0.4);
    let saved = Settings {
        saturation: 0.8,
        ..camera.clone()
    };
    assert_eq!(saturation(&RecipeSource::Sidecar, Some(&saved)), 0.8);
    // A photo without a saved recipe opens with the app's defaults.
    assert_eq!(saturation(&RecipeSource::Sidecar, None), 1.3);
    // Another family has no defaults here, so it starts from its camera's.
    assert!(library
        .entries(&RecipeSource::Defaults, ProcessingFamily::Quattro, None)
        .unwrap()
        .is_empty());
    let missing = library.entries(&RecipeSource::Preset("Vivid".into()), family, None);
    assert!(missing.unwrap_err().to_string().contains("Vivid"));
}

/// A preset applies over the family's defaults, as the app applies it to a
/// photo opened without edits: what the preset does not name keeps them.
#[test]
fn a_preset_applies_over_the_familys_defaults() {
    let mut library = settings_with_two_looks().editor;
    let family = ProcessingFamily::Merrill;
    library
        .defaults
        .0
        .get_mut(&family)
        .unwrap()
        .insert("/exposure".into(), json!(0.5));
    let entries = library
        .entries(&RecipeSource::Preset("Muted".into()), family, None)
        .unwrap();
    assert_eq!(entries["/exposure"], json!(0.5));
    assert_eq!(entries["/saturation"], json!(0.4));
    // Another family has no defaults here, so the preset alone applies.
    let quattro = library
        .entries(
            &RecipeSource::Preset("Muted".into()),
            ProcessingFamily::Quattro,
            None,
        )
        .unwrap();
    assert_eq!(
        quattro.into_owned(),
        library.preset("Muted").unwrap().entries
    );
}
