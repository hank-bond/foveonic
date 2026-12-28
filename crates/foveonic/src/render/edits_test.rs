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
    let mut settings = Recipe {
        exposure_auto: true,
        exposure: 0.123,
        ..Default::default()
    };
    settings.noise.enabled = false;
    settings.detail.sharpening.enabled = false;
    let before = settings.clone();
    let metadata = classic_metadata();
    let reset = editing_defaults(&settings, &metadata).unwrap();
    let numeric = numeric_settings(&settings, Some(&metadata.record), Some(&reset));
    assert_eq!(settings, before);
    assert_eq!(numeric.exposure, 1.5);
    assert!(numeric.exposure_auto);
    assert_eq!(numeric.detail.sharpening.camera_amount, Some(1.));
    assert!(!numeric.noise.enabled, "Classic stays off");
    assert_eq!(reset.detail.sharpening.camera_amount, Some(1.));
    assert!(settings.detail.sharpening.camera_amount.is_none());
    assert!(!settings.noise.enabled);
}

#[test]
fn explicit_numeric_values_do_not_become_reset_values() {
    let mut settings = Recipe {
        exposure: -0.712345,
        highlight_threshold_ev: Some(0.8),
        highlight_amount: Some(0.42),
        ..Default::default()
    };
    settings.detail.sharpening.camera_amount = Some(0.37);
    settings.detail.restoration.monochrome_smooth_crisp = Some(0.23);
    settings.dehaze.shadow = Some([0.1, 0.2, 0.3]);
    let metadata = classic_metadata();
    let reset = editing_defaults(&settings, &metadata).unwrap();
    let numeric = numeric_settings(&settings, Some(&metadata.record), Some(&reset));
    assert_eq!(numeric, settings);
    assert_eq!(reset.detail.sharpening.camera_amount, Some(1.));
    assert_eq!(reset.highlight_threshold_ev, Some(0.));
    assert_eq!(reset.highlight_amount, Some(1.));
    assert_eq!(reset.detail.restoration.monochrome_smooth_crisp, Some(0.5));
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
    // Defaults that choose a rendering start from that rendering's camera values.
    defaults.0.insert(
        ProcessingFamily::Merrill,
        [("/rendering".into(), json!("monochrome"))].into(),
    );
    assert_eq!(
        defaults.open(None, &metadata.record).unwrap().0,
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
    let mut saved = Recipe {
        white_balance: "Tungsten".into(),
        exposure: 0.5,
        ..camera.clone()
    };
    saved.detail.restoration.monochrome_smooth_crisp = Some(0.25);
    assert!(saved.validate_for_camera(&metadata).is_err());
    let (taken, skipped) = RecipeDefaults::default()
        .open(Some(&saved), &metadata.record)
        .unwrap();
    taken.validate_for_camera(&metadata).unwrap();
    assert_eq!(taken.exposure, 0.5);
    assert_eq!(taken.white_balance, camera.white_balance);
    assert_eq!(
        taken.detail.restoration.monochrome_smooth_crisp,
        camera.detail.restoration.monochrome_smooth_crisp
    );
    assert_eq!(skipped.len(), 1, "{skipped:?}");
    assert_eq!(
        RecipeDefaults::default()
            .open(Some(&taken), &metadata.record)
            .unwrap(),
        (taken, vec![])
    );
}

#[test]
fn recommendations_wait_only_for_their_own_inputs() {
    let record = classic_metadata().record;
    let recipe = Recipe::default();
    let recommendation = |id| {
        super::super::controls::find(id)
            .unwrap()
            .automatic_number(&recipe, &record, None)
    };
    assert_eq!(
        recommendation("/exposure"),
        Some((recipe.exposure_auto, Some(1.5)))
    );
    assert_eq!(
        recommendation("/detail/sharpening/camera_amount"),
        Some((recipe.detail.sharpening.camera_amount.is_none(), None))
    );
}

#[test]
fn recommendations_follow_camera_support_and_remain_visible_in_manual_mode() {
    let metadata = classic_metadata();
    let mut settings = Recipe::default();
    settings.detail.sharpening.camera_amount = Some(0.37);
    let defaults = editing_defaults(&settings, &metadata).unwrap();
    let recommendation = |id| {
        super::super::controls::find(id).unwrap().automatic_number(
            &settings,
            &metadata.record,
            Some(&defaults),
        )
    };
    assert_eq!(
        recommendation("/detail/sharpening/camera_amount"),
        Some((false, Some(1.)))
    );
    assert_eq!(recommendation("/highlight_threshold_ev"), None);
    assert!(super::super::controls::find("/color_dq_gain").is_none());
}

#[test]
fn control_sources_cover_implicit_numbers_and_the_requested_graph_output() {
    use crate::render::controls::{self, Automatic, Value};
    for control in controls::CONTROLS {
        if control
            .offers
            .iter()
            .any(|(_, value)| matches!(value, Value::Automatic(..)))
        {
            assert!(
                matches!(control.automatic, Some(Automatic::Metadata { .. })),
                "{}",
                control.id
            );
        }
    }
    let shadow = controls::find("/dehaze/shadow").unwrap();
    assert!(matches!(
        shadow.automatic,
        Some(Automatic::Graph("dehaze.analysis"))
    ));
    let mut settings = crate::render::RenderRequest::default();
    settings.request_editing_feedback();
    assert!(!settings.parameters.dehaze_estimate);
    settings.recipe.dehaze.shadow = None;
    settings.request_editing_feedback();
    assert!(settings.parameters.dehaze_estimate);
    settings.parameters.processing_sections.corrections = false;
    settings.request_editing_feedback();
    assert!(!settings.parameters.dehaze_estimate);
}
