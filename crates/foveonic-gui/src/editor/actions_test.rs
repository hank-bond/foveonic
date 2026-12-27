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

fn sidecars() -> crate::sidecars::Session {
    let mut sidecars = crate::sidecars::Session::new(
        eframe::egui::Context::default(),
        false,
        Arc::new(foveonic::disk_cache::Cache::new()),
    );
    sidecars.set_memory_only(true);
    sidecars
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
        cameras[0].reconstruction, cameras[1].reconstruction,
        "the photos need different camera values for this check to mean anything"
    );
    let records = records(&photos);
    let mut runtime = Runtime::rendered(photos);
    let mut sidecars = sidecars();

    let baselines = reset_baselines(&runtime, None, &paths, Scope::All).unwrap();
    for (path, entries) in paths.iter().zip(baselines) {
        let change = Change::Apply {
            entries,
            within: Some(Scope::All),
        };
        runtime.edit(
            std::slice::from_ref(path),
            &change,
            &|path| records.get(path),
            &mut sidecars,
        );
    }

    for (path, camera) in paths.iter().zip(&cameras) {
        let settings = runtime.settings(path).unwrap();
        assert_eq!(
            (
                settings.reconstruction,
                settings.exposure,
                settings.saturation
            ),
            (camera.reconstruction, camera.exposure, camera.saturation),
            "{} takes its own camera values",
            path.display()
        );
    }
}

#[test]
fn a_reset_waits_for_every_photo_to_be_rendered() {
    let ready = photo("a.x3f", "SIGMA DP2 Merrill", "0");
    let (waiting, settings, numeric, _) = photo("b.x3f", "SIGMA DP2 Merrill", "0");
    let paths = [ready.0.clone(), waiting.clone()];
    let photos = [ready, (waiting, settings, numeric, None)];
    let runtime = Runtime::rendered(photos);

    assert!(reset_baselines(&runtime, None, &paths, Scope::All)
        .unwrap()
        .is_empty());
    assert_eq!(
        reset_baselines(&runtime, None, &paths[..1], Scope::All)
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
    let mut sidecars = sidecars();
    let entries: Entries = [
        ("/reconstruction/chroma".into(), serde_json::json!(4)),
        ("/despeckle".into(), serde_json::json!(false)),
        ("/exposure".into(), serde_json::json!(-1)),
    ]
    .into();
    let change = Change::Apply {
        entries,
        within: Some(Scope::Tool(Section::Noise)),
    };
    runtime.edit(&paths, &change, &|path| records.get(path), &mut sidecars);
    let [merrill, quattro] = [&paths[0], &paths[1]].map(|path| runtime.settings(path).unwrap());
    assert_eq!(merrill.reconstruction.unwrap().chroma, 4);
    assert_eq!(quattro.reconstruction.unwrap().chroma, 4);
    assert!(
        !merrill.despeckle,
        "Merrill's Noise section holds Despeckle"
    );
    assert!(quattro.despeckle, "Quattro offers no Despeckle");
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

    let baselines = reset_baselines(&runtime, Some(&defaults), &[path], Scope::All).unwrap();

    assert_eq!(baselines, [Scope::All.entries(&opened, record.family)]);
}

#[test]
fn resetting_edited_quattro_noise_restores_capture_values() {
    let mut edited = photo("q.x3f", "SIGMA sd Quattro H", "0");
    let camera = edited.1.reconstruction.unwrap();
    edited.1.reconstruction.as_mut().unwrap().chroma = 4;
    let photos = [edited];
    let records = records(&photos);
    let paths = [photos[0].0.clone()];
    let mut runtime = Runtime::rendered(photos);
    let entries = reset_baselines(&runtime, None, &paths, Scope::All)
        .unwrap()
        .pop()
        .unwrap();
    runtime.edit(
        &paths,
        &Change::Apply {
            entries,
            within: Some(Scope::All),
        },
        &|p| records.get(p),
        &mut sidecars(),
    );
    assert_eq!(
        runtime
            .settings(&paths[0])
            .unwrap()
            .reconstruction
            .unwrap()
            .chroma,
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
        None,
        &paths,
        Scope::Tool(super::super::Section::Mix),
    )
    .unwrap();
    assert!(entries[0].is_empty());
}
