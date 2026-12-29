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
        Path::new("/Users/someone/Library/Application Support/foveonic/settings.v4.json")
    );
}

/// Saving under a name replaces the entries the save covers and keeps the
/// rest, such as another family's own controls.
#[test]
fn saving_merges_into_a_preset_of_the_same_name() {
    let mut library = Library::default();
    let merrill = entries(&[
        ("/exposure", json!(1.)),
        ("/noise/method", json!("multiscale_rows")),
    ]);
    library.save("Portrait", |_| true, merrill).unwrap();
    let quattro = entries(&[
        ("/exposure", json!(0.5)),
        ("/detail/restoration/monochrome_smooth_crisp", json!(0.25)),
    ]);
    let quattro_covers =
        |id: &str| id == "/exposure" || id == "/detail/restoration/monochrome_smooth_crisp";
    library.save(" Portrait ", quattro_covers, quattro).unwrap();
    assert_eq!(library.presets.len(), 1);
    assert_eq!(
        library.presets[0].entries,
        entries(&[
            ("/exposure", json!(0.5)),
            ("/noise/method", json!("multiscale_rows")),
            ("/detail/restoration/monochrome_smooth_crisp", json!(0.25)),
        ])
    );
    assert!(library.save(" ", |_| true, Entries::new()).is_err());
    let stored = serde_json::to_vec(&library).unwrap();
    assert_eq!(serde_json::from_slice::<Library>(&stored).unwrap(), library);
}

#[test]
fn each_recipe_source_opens_the_expected_recipe() {
    let library = settings_with_two_looks().editor;
    let record = merrill().record;
    let saturation = |source: &RecipeSource, saved: Option<&Recipe>| {
        library
            .recipe_for(source, &record, saved, &Entries::new())
            .unwrap()
            .0
            .saturation
    };
    let camera = camera_settings(&record, None).unwrap();
    assert_eq!(saturation(&RecipeSource::Camera, None), camera.saturation);
    assert_eq!(saturation(&RecipeSource::Defaults, None), 1.3);
    assert_eq!(saturation(&RecipeSource::Preset("Muted".into()), None), 0.4);
    let saved = Recipe {
        saturation: 0.8,
        ..camera.clone()
    };
    assert_eq!(saturation(&RecipeSource::Sidecar, Some(&saved)), 0.8);
    // A photo without a saved recipe opens with the app's defaults.
    assert_eq!(saturation(&RecipeSource::Sidecar, None), 1.3);
    let missing = library.recipe_for(
        &RecipeSource::Preset("Vivid".into()),
        &record,
        None,
        &Entries::new(),
    );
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
    let preset = RecipeSource::Preset("Muted".into());
    let (opened, _) = library
        .recipe_for(&preset, &merrill().record, None, &Entries::new())
        .unwrap();
    assert_eq!(opened.exposure, 0.5);
    assert_eq!(opened.saturation, 0.4);
    let record = Metadata::synthetic(ProcessingFamily::Quattro, [1, 1], Default::default()).record;
    let (defaults, _) = library
        .recipe_for(&RecipeSource::Defaults, &record, None, &Entries::new())
        .unwrap();
    assert_eq!(defaults, camera_settings(&record, None).unwrap());
    let (opened, _) = library
        .recipe_for(&preset, &record, None, &Entries::new())
        .unwrap();
    assert_eq!(opened.saturation, 0.4);
    assert_eq!(opened.exposure, defaults.exposure);
}

#[test]
fn a_refused_preset_choice_preserves_the_opened_value_in_every_host() {
    let mut shared = settings_with_two_looks();
    let metadata = merrill();
    let record = &metadata.record;
    let preset = entries(&[
        ("/white_balance", json!("AutoLSP")),
        ("/saturation", json!(0.8)),
    ]);
    let name = "Other camera";
    shared.editor.save(name, |_| true, preset.clone()).unwrap();
    shared
        .finder_preview
        .recipes
        .insert(record.family, PreviewRecipe::Preset(name.into()));
    let (opened, _) = shared.editor.defaults.open(None, record).unwrap();
    let (expected, refused) = crate::render::controls::apply(&preset, &opened, record);
    assert_eq!(expected.white_balance, "Sunlight");
    assert_eq!(expected.saturation, 0.8);
    assert_eq!(refused.len(), 1);
    assert_eq!(shared.preview_recipe(&metadata).unwrap(), expected);
    let (converted, skipped) = shared
        .editor
        .recipe_for(
            &RecipeSource::Preset(name.into()),
            record,
            None,
            &Entries::new(),
        )
        .unwrap();
    assert_eq!(converted, expected);
    assert_eq!(skipped, refused);
}
