//! Checks named-preset replacement and scopes, the preview recipe each choice gives, the fallback for a missing preset, and reading the shared part of a larger settings file.

use super::*;
use crate::render::Scale;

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

/// A saved recipe with named choices. As Shot needs the file's recorded
/// presets, which this photograph does not carry.
fn named_choices() -> Settings {
    Settings {
        white_balance: "Sunlight".into(),
        color_mode: "Standard".into(),
        ..camera_settings(&merrill().record, None).unwrap()
    }
}

fn settings_with_three_looks() -> SharedSettings {
    let camera = named_choices();
    let mut shared = SharedSettings::default();
    shared.editor.defaults.set(
        ProcessingFamily::Merrill,
        EditScope::All,
        &Settings {
            saturation: 1.3,
            ..camera.clone()
        },
    );
    let preset = Settings {
        saturation: 0.4,
        ..camera
    };
    for (family, scope, name) in [
        (ProcessingFamily::Merrill, EditScope::All, "Muted"),
        // Neither may serve a Merrill preview: one is another family's, one is a single section.
        (ProcessingFamily::Quattro, EditScope::All, "Other family"),
        (
            ProcessingFamily::Merrill,
            EditScope::Tool(EditSection::Saturation),
            "Section",
        ),
    ] {
        shared.editor.save(family, scope, name, &preset).unwrap();
    }
    shared
}

#[test]
fn each_choice_gives_its_own_recipe_and_only_for_its_family() {
    let mut shared = settings_with_three_looks();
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
fn a_preset_that_is_missing_or_not_a_whole_family_recipe_gives_camera_defaults() {
    let mut shared = settings_with_three_looks();
    let camera = camera_settings(&merrill().record, None).unwrap();
    for name in ["Deleted", "Other family", "Section"] {
        shared.finder_preview.recipes.insert(
            ProcessingFamily::Merrill,
            PreviewRecipe::Preset(name.into()),
        );
        assert_eq!(
            shared.preview_choice(ProcessingFamily::Merrill),
            PreviewRecipe::CameraDefaults,
            "{name}"
        );
        assert_eq!(shared.preview_recipe(&merrill()).unwrap(), camera, "{name}");
    }
}

#[test]
fn a_recipe_the_camera_cannot_use_is_an_error_for_the_caller_to_replace() {
    let mut shared = SharedSettings::default();
    let mut unusable = named_choices();
    unusable.saturation = -1.;
    shared.editor.presets.push(Preset {
        name: "Broken".into(),
        family: ProcessingFamily::Merrill,
        scope: EditScope::All,
        settings: unusable,
    });
    shared.finder_preview.recipes.insert(
        ProcessingFamily::Merrill,
        PreviewRecipe::Preset("Broken".into()),
    );
    assert!(shared.preview_recipe(&merrill()).is_err());

    // As Shot in a saved recipe needs a choice the photograph recorded.
    shared.editor.presets[0].settings = camera_settings(&merrill().record, None).unwrap();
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

    let mut shared = settings_with_three_looks();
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
        Path::new("/Users/someone/Library/Application Support/foveonic/settings.v1.json")
    );
}

#[test]
fn library_replaces_named_scopes_and_shares_universal_tools_only() {
    let mut library = Library::default();
    let mut source = Settings {
        exposure: 1.,
        parameters: crate::render::RenderParameters {
            working_scale: Scale::new(2).unwrap(),
            ..Default::default()
        },
        ..Default::default()
    };
    library
        .save(
            ProcessingFamily::Merrill,
            EditScope::Tool(EditSection::Tone),
            "Portrait",
            &source,
        )
        .unwrap();
    source.exposure = 0.5;
    library
        .save(
            ProcessingFamily::Merrill,
            EditScope::Tool(EditSection::Tone),
            " Portrait ",
            &source,
        )
        .unwrap();
    assert_eq!(library.presets.len(), 1);
    assert_eq!(
        library
            .choices(
                ProcessingFamily::Quattro,
                EditScope::Tool(EditSection::Tone)
            )
            .count(),
        1
    );
    assert_eq!(
        library.presets[0].settings.parameters.working_scale,
        Scale::NATIVE
    );
    library
        .save(ProcessingFamily::Merrill, EditScope::All, "All", &source)
        .unwrap();
    assert_eq!(
        library
            .choices(ProcessingFamily::Quattro, EditScope::All)
            .count(),
        0
    );
    assert!(library
        .save(ProcessingFamily::Merrill, EditScope::All, " ", &source)
        .is_err());
    let stored = serde_json::to_vec(&library).unwrap();
    assert_eq!(serde_json::from_slice::<Library>(&stored).unwrap(), library);
}
