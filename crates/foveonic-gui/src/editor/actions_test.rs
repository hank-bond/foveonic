//! Checks what each photo receives from a menu reset, preset or default.

use super::*;
use foveonic::render::{camera_settings, Recipe, RecipeDefaults};
use foveonic::source::{MetadataSummary, ProcessingFamily};
use std::sync::Arc;

type Photo = (
    PathBuf,
    Recipe,
    Recipe,
    Option<Arc<foveonic::source::Metadata>>,
);

/// Each photo's summary, as the browser reads it.
fn records(photos: &[Photo]) -> std::collections::HashMap<PathBuf, MetadataSummary> {
    photos
        .iter()
        .filter_map(|(path, _, _, metadata)| {
            Some((path.clone(), metadata.as_deref()?.record.clone()))
        })
        .collect()
}

fn photo(
    name: &str,
    model: &str,
    compensation: &str,
) -> (
    PathBuf,
    Recipe,
    Recipe,
    Option<Arc<foveonic::source::Metadata>>,
) {
    let metadata = crate::metadata::test_metadata(
        [
            ("CAMMODEL".into(), model.into()),
            ("EXPCOMP".into(), compensation.into()),
            ("X3F_ADJUSTMENT_CHROMA_NOISE".into(), "0.75".into()),
        ]
        .into(),
    );
    let mut settings = camera_settings(&metadata.record, None).unwrap();
    settings.exposure += 0.75;
    settings.exposure_auto = false;
    settings.saturation = 0.6;
    (
        PathBuf::from(name),
        settings.clone(),
        settings,
        Some(Arc::new(metadata)),
    )
}

#[test]
fn a_reset_gives_each_photo_its_own_camera_values() {
    let photos = [
        photo("a.x3f", "SIGMA DP2 Merrill", "-1"),
        photo("b.x3f", "SIGMA sd Quattro H", "1"),
    ];
    let paths = photos.clone().map(|photo| photo.0);
    let cameras = photos
        .clone()
        .map(|photo| camera_settings(&photo.3.as_deref().unwrap().record, None).unwrap());
    assert_ne!(
        cameras[0].noise, cameras[1].noise,
        "the photos need different camera values for this check to mean anything"
    );
    let records = records(&photos);
    let mut runtime = Runtime::rendered(photos);

    let baselines = reset_baselines(&runtime, &|_| None, None, &paths, Scope::All).unwrap();
    for (path, entries) in paths.iter().zip(baselines) {
        let change = Change::Apply {
            entries,
            within: Some(Scope::All),
        };
        runtime.edit_rendered(std::slice::from_ref(path), &change, &|path| {
            records.get(path)
        });
    }

    for (path, camera) in paths.iter().zip(&cameras) {
        let settings = runtime.settings(path).unwrap();
        assert_eq!(
            (settings.noise, settings.exposure, settings.saturation),
            (camera.noise, camera.exposure, camera.saturation),
            "{} takes its own camera values",
            path.display()
        );
    }
}

#[test]
fn a_reset_keeps_and_reports_an_unavailable_family_default() {
    use crate::editor::Section;
    use crate::multi_edit_runtime::apply_within;
    use foveonic::render::controls::Why;
    use foveonic::source::Calibration;
    let photos = [["Sunlight", "Shade"], ["Sunlight", "Flash"]]
        .into_iter()
        .enumerate()
        .map(|(i, balances)| {
            let metadata = crate::metadata::test_metadata(
                [("CAMMODEL".into(), "SIGMA DP2 Merrill".into())].into(),
            )
            .calibrated(Calibration::offering(&balances, &["Standard"]));
            let mut settings = Recipe::new("Sunlight", "Standard");
            settings.white_balance_bias.warmth = 0.4;
            (
                PathBuf::from(format!("{i}.x3f")),
                settings.clone(),
                settings,
                Some(Arc::new(metadata)),
            )
        })
        .collect::<Vec<Photo>>();
    let paths: Vec<_> = photos.iter().map(|photo| photo.0.clone()).collect();
    let runtime = Runtime::rendered(photos);
    let mut defaults = RecipeDefaults::default();
    defaults.0.insert(
        ProcessingFamily::Merrill,
        [("/white_balance".into(), "Shade".into())].into(),
    );
    for scope in [Scope::All, Scope::Tool(Section::WhiteBalance)] {
        let baselines =
            reset_baselines(&runtime, &|_| None, Some(&defaults), &paths, scope).unwrap();
        assert_eq!(baselines.len(), paths.len());
        for (index, (path, entries)) in paths.iter().zip(baselines).enumerate() {
            let (settings, skipped) = apply_within(
                &entries,
                Some(scope),
                runtime.settings(path).unwrap(),
                &runtime.metadata(path).unwrap().record,
            );
            assert_eq!(settings.white_balance_bias.warmth, 0.);
            if index == 0 {
                assert_eq!(settings.white_balance, "Shade");
                assert!(skipped.is_empty());
            } else {
                assert_eq!(settings.white_balance, "Sunlight");
                assert_eq!(skipped.len(), 1);
                assert_eq!(skipped[0].id, "/white_balance");
                assert_eq!(skipped[0].why, Why::CameraDoesNotOffer);
            }
        }
    }
}

#[test]
fn a_reset_needs_a_camera_record_for_each_recipient() {
    let ready = photo("a.x3f", "SIGMA DP2 Merrill", "0");
    let (waiting, settings, numeric, _) = photo("b.x3f", "SIGMA DP2 Merrill", "0");
    let paths = [ready.0.clone(), waiting.clone()];
    let photos = [ready, (waiting, settings, numeric, None)];
    let runtime = Runtime::rendered(photos);

    assert!(
        reset_baselines(&runtime, &|_| None, None, &paths, Scope::All)
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        reset_baselines(&runtime, &|_| None, None, &paths[..1], Scope::All)
            .unwrap()
            .len(),
        1
    );
}

/// A preset reaches every edited photo, and each takes the entries its
/// family holds in the menu's scope.
#[test]
fn a_preset_gives_each_photo_what_its_family_holds_in_the_scope() {
    use crate::editor::Section;
    let photos = [
        photo("a.x3f", "SIGMA DP2 Merrill", "0"),
        photo("b.x3f", "SIGMA sd Quattro H", "0"),
    ];
    let paths = photos.clone().map(|photo| photo.0);
    let records = records(&photos);
    let mut runtime = Runtime::rendered(photos);
    let entries: Entries = [
        ("/noise/chroma".into(), serde_json::json!(4)),
        ("/noise/speckles/enabled".into(), serde_json::json!(false)),
        ("/exposure".into(), serde_json::json!(-1)),
    ]
    .into();
    let change = Change::Apply {
        entries,
        within: Some(Scope::Tool(Section::Noise)),
    };
    runtime.edit_rendered(&paths, &change, &|path| records.get(path));
    let [merrill, quattro] = [&paths[0], &paths[1]].map(|path| runtime.settings(path).unwrap());
    assert_eq!(merrill.noise.chroma, 4);
    assert_eq!(quattro.noise.chroma, 4);
    assert!(
        !merrill.noise.speckles.enabled,
        "Merrill's Noise section holds Despeckle"
    );
    assert!(
        quattro.noise.speckles.enabled,
        "Quattro offers no Despeckle"
    );
    assert_ne!(merrill.exposure, -1., "exposure is not a Noise control");
}

/// A section default replaces only that section's controls of the family's
/// defaults, and a whole-editor default replaces them all.
#[test]
fn defaults_merge_a_section_and_replace_for_the_whole_editor() {
    let family = ProcessingFamily::Merrill;
    let mut settings = Recipe::new("Sunlight", "Standard");
    settings.exposure = 0.5;
    settings.saturation = 0.6;
    let mut defaults = Entries::new();
    set_default(
        &mut defaults,
        Scope::Tool(crate::editor::Section::Tone),
        &settings,
        family,
    );
    assert_eq!(defaults["/exposure"], 0.5);
    assert!(!defaults.contains_key("/saturation"));
    settings.exposure = 0.;
    set_default(
        &mut defaults,
        Scope::Tool(crate::editor::Section::Saturation),
        &settings,
        family,
    );
    assert_eq!(
        defaults["/exposure"], 0.5,
        "another section's default stays"
    );
    assert_eq!(defaults["/saturation"], serde_json::json!(0.6));
    set_default(&mut defaults, Scope::All, &settings, family);
    assert_eq!(defaults["/exposure"], 0.);
    assert!(!defaults.contains_key("/crop"));
}

/// A reset under defaults that choose a rendering starts from the camera
/// values of that rendering, as a photo opening with those defaults does.
#[test]
fn a_reset_to_defaults_starts_from_the_rendering_they_choose() {
    // The prefix core reads recorded camera adjustments under.
    let prefix = "X3F_ADJUSTMENT_";
    let metadata = crate::metadata::test_metadata(
        [
            ("CAMMODEL".into(), "SIGMA sd Quattro H".into()),
            (format!("{prefix}CONTRAST"), "0.5".into()),
            (format!("{prefix}MONO_CONTRAST"), "-0.5".into()),
        ]
        .into(),
    );
    let record = metadata.record.clone();
    let settings = camera_settings(&record, None).unwrap();
    let path = PathBuf::from("a.x3f");
    let runtime = Runtime::rendered([(
        path.clone(),
        settings.clone(),
        settings,
        Some(Arc::new(metadata)),
    )]);
    let mut defaults = RecipeDefaults::default();
    defaults.0.insert(
        record.family,
        [("/rendering".into(), "monochrome".into())].into(),
    );
    let opened = defaults.open(None, &record).unwrap().0;
    assert_eq!(opened.tone.contrast, -0.5);

    let baselines =
        reset_baselines(&runtime, &|_| None, Some(&defaults), &[path], Scope::All).unwrap();

    assert_eq!(baselines, [Scope::All.entries(&opened, record.family)]);
}

#[test]
fn resetting_edited_quattro_noise_restores_capture_values() {
    let mut edited = photo("q.x3f", "SIGMA sd Quattro H", "0");
    let camera = edited.1.noise;
    edited.1.noise.chroma = 4;
    let photos = [edited];
    let records = records(&photos);
    let paths = [photos[0].0.clone()];
    let mut runtime = Runtime::rendered(photos);
    let entries = reset_baselines(&runtime, &|_| None, None, &paths, Scope::All)
        .unwrap()
        .pop()
        .unwrap();
    runtime.edit_rendered(
        &paths,
        &Change::Apply {
            entries,
            within: Some(Scope::All),
        },
        &|p| records.get(p),
    );
    assert_eq!(
        runtime.settings(&paths[0]).unwrap().noise.chroma,
        camera.chroma
    );
}

#[test]
fn mixer_header_leaves_inactive_mix_alone() {
    let photos = [photo("color.x3f", "SIGMA DP2 Merrill", "0")];
    let paths = [photos[0].0.clone()];
    let runtime = Runtime::rendered(photos);
    let entries = reset_baselines(
        &runtime,
        &|_| None,
        None,
        &paths,
        Scope::Tool(super::super::Section::Mix),
    )
    .unwrap();
    assert!(entries[0].is_empty());
}
