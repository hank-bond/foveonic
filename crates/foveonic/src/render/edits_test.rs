//! Checks camera-derived numeric values and family defaults over camera settings.

use super::*;
use crate::render::PhotographicMethod;
use serde_json::json;

fn classic_metadata() -> Metadata {
    Metadata::synthetic(
        crate::source::ProcessingFamily::Classic,
        [1, 1],
        [
            ("CAMMODEL".into(), "SIGMA SD14".into()),
            ("EXPCOMP".into(), "-1.5".into()),
        ]
        .into(),
    )
}

#[test]
fn numeric_snapshots_leave_authored_automatic_choices_unchanged() {
    let settings = Settings {
        exposure_auto: true,
        exposure: 0.123,
        sharpening_enabled: false,
        ..Default::default()
    };
    let before = settings.clone();
    let (numeric, reset) = numeric_settings(&settings, &classic_metadata()).unwrap();
    assert_eq!(settings, before);
    assert_eq!(numeric.exposure, 1.5);
    assert!(numeric.exposure_auto);
    assert_eq!(numeric.sharpen_amount, Some(1.));
    assert!(numeric.reconstruction.is_some());
    assert_eq!(reset.sharpen_amount, Some(1.));
    assert!(settings.sharpen_amount.is_none());
    assert!(settings.reconstruction.is_none());
}

#[test]
fn explicit_numeric_values_do_not_become_reset_values() {
    let mut settings = Settings {
        exposure: -0.712345,
        reconstruction: Some(Default::default()),
        sharpen_amount: Some(0.37),
        highlight_threshold_ev: Some(0.8),
        highlight_amount: Some(0.42),
        monochrome_smoothness: Some(0.23),
        ..Default::default()
    };
    settings.dehaze.shadow = Some([0.1, 0.2, 0.3]);
    let (numeric, reset) = numeric_settings(&settings, &classic_metadata()).unwrap();
    assert_eq!(numeric, settings);
    assert_eq!(reset.sharpen_amount, Some(1.));
    assert_eq!(reset.highlight_threshold_ev, Some(0.));
    assert_eq!(reset.highlight_amount, Some(1.));
    assert_eq!(reset.monochrome_smoothness, Some(0.5));
    assert!(reset.dehaze.shadow.is_none());
}

#[test]
fn family_defaults_overlay_capture_settings_and_other_families_keep_theirs() {
    let metadata = Metadata::synthetic(
        ProcessingFamily::Merrill,
        [1, 1],
        [("CAMMODEL".into(), "SIGMA DP2 Merrill".into())].into(),
    );
    let camera = camera_settings(&metadata.record, None).unwrap();
    let mut defaults = RecipeDefaults::default();
    assert_eq!(defaults.open(None, &metadata.record).unwrap().0, camera);
    defaults.0.insert(
        ProcessingFamily::Merrill,
        [
            ("/photographic/tone_method".into(), json!("universal")),
            ("/exposure".into(), json!(0.5)),
        ]
        .into(),
    );
    defaults.0.insert(
        ProcessingFamily::Quattro,
        [("/exposure".into(), json!(-0.5))].into(),
    );
    let applied = defaults.open(None, &metadata.record).unwrap().0;
    assert_eq!(applied.exposure, 0.5);
    assert_eq!(
        applied.photographic.tone_method,
        PhotographicMethod::Universal
    );
    assert_eq!(
        applied.highlight_threshold_ev,
        camera.highlight_threshold_ev
    );
    assert!(defaults.configured(ProcessingFamily::Merrill));
    assert!(!defaults.configured(ProcessingFamily::Classic));
}

/// A family default naming a choice the photo's camera does not offer
/// leaves that choice As Shot, so the photo still renders, and says so.
#[test]
fn a_default_choice_the_camera_does_not_offer_stays_as_shot() {
    let metadata = Metadata::synthetic(
        ProcessingFamily::Merrill,
        [1, 1],
        [("CAMMODEL".into(), "SIGMA DP2 Merrill".into())].into(),
    )
    .calibrated(crate::source::Calibration::offering(
        &["Sunlight", "Shade"],
        &["Standard", "Vivid"],
    ));
    let mut defaults = RecipeDefaults::default();
    defaults.0.insert(
        ProcessingFamily::Merrill,
        [
            ("/white_balance".into(), json!("AutoLSP")),
            ("/color_mode".into(), json!("Vivid")),
            ("/exposure".into(), json!(0.5)),
        ]
        .into(),
    );
    let (applied, skipped) = camera_settings_with(
        &defaults.opening(None, ProcessingFamily::Merrill),
        &metadata.record,
    )
    .unwrap();
    assert_eq!(applied.white_balance, crate::render::AS_SHOT);
    assert_eq!(applied.color_mode, "Vivid");
    assert_eq!(applied.exposure, 0.5);
    assert_eq!(skipped.len(), 1);
    assert_eq!(skipped[0].id, "/white_balance");
}

/// The entries' rendering chooses the camera defaults they apply over.
#[test]
fn entries_choose_the_rendering_of_the_camera_defaults() {
    let metadata = Metadata::synthetic(
        ProcessingFamily::Merrill,
        [1, 1],
        [("CAMMODEL".into(), "SIGMA DP2 Merrill".into())].into(),
    );
    let entries = [("/rendering".into(), json!("monochrome"))].into();
    let (settings, _) = camera_settings_with(&entries, &metadata.record).unwrap();
    assert_eq!(
        settings,
        camera_settings(&metadata.record, Some(crate::render::Rendering::Monochrome)).unwrap()
    );
}

/// A saved recipe the editor never opened exports as the editor would open
/// it: what the camera refuses stays the camera's, so validation passes,
/// and a recipe the photo's own editing built comes back unchanged.
#[test]
fn a_photo_takes_what_its_camera_offers_of_a_saved_recipe_and_keeps_its_own() {
    let metadata = Metadata::synthetic(
        ProcessingFamily::Merrill,
        [1, 1],
        [
            ("CAMMODEL".into(), "SIGMA DP2 Merrill".into()),
            ("WB_DESC".into(), "Sunlight".into()),
        ]
        .into(),
    )
    .calibrated(crate::source::Calibration::offering(
        &["Sunlight", "Shade"],
        &["Standard", "Vivid"],
    ));
    let camera = camera_settings(&metadata.record, None).unwrap();
    let saved = Settings {
        white_balance: "Tungsten".into(),
        exposure: 0.5,
        monochrome_smoothness: Some(0.25),
        ..camera.clone()
    };
    assert!(saved.validate_for_camera(&metadata).is_err());
    let (taken, skipped) = RecipeDefaults::default()
        .open(Some(&saved), &metadata.record)
        .unwrap();
    taken.validate_for_camera(&metadata).unwrap();
    assert_eq!(taken.exposure, 0.5);
    assert_eq!(taken.white_balance, camera.white_balance);
    assert_eq!(taken.monochrome_smoothness, camera.monochrome_smoothness);
    assert_eq!(skipped.len(), 1, "{skipped:?}");
    assert_eq!(
        RecipeDefaults::default()
            .open(Some(&taken), &metadata.record)
            .unwrap(),
        (taken, vec![])
    );
}
