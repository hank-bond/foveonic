//! Checks that each family's validation and saved-setting normalization agree.

use super::*;
use crate::render::{HighlightMode, MerrillNoiseMethod};

#[test]
fn directional_banding_is_merrill_only_and_merrill_keeps_its_inactive_choices() {
    for model in ["SIGMA SD14", "SIGMA dp2 Quattro"] {
        let family = camera(model);
        let mut settings = Recipe::new("Sunlight", "Standard");
        settings.noise.banding.method = crate::render::MerrillBandingMethod::Directional;
        settings.exposure = 0.5;
        assert!(validate(family, &settings).is_err());
        let entries = crate::render::controls::entries(&settings, family.id());
        assert!(!entries.contains_key("/noise/banding/method"));
        assert_eq!(entries["/exposure"], serde_json::json!(0.5));
        settings.noise.banding = Default::default();
        assert!(validate(family, &settings).is_ok());
    }
    let family = camera("SIGMA DP2 Merrill");
    for rendering in [Rendering::Color, Rendering::Monochrome] {
        let mut settings = Recipe::new("Sunlight", "Standard");
        settings.rendering = rendering;
        settings.noise.banding.rows.bands[1].strength = 0.7;
        let before = settings.clone();
        assert!(validate(family, &settings).is_ok());
        assert!(!family.normalize(&mut settings));
        assert_eq!(settings, before);
    }
}

#[test]
fn merrill_monochrome_capture_starts_mono_with_a_normal_inactive_color_look() {
    let properties = [
        ("CAMMODEL".into(), "SIGMA DP2 Merrill".into()),
        ("CM_DESC".into(), " Monochrome ".into()),
    ];
    let metadata = Metadata::synthetic(
        crate::source::ProcessingFamily::Merrill,
        [1, 1],
        properties.into(),
    );
    let family = crate::render::family_of(&metadata).unwrap();
    assert_eq!(
        family.default_rendering(&metadata.record).unwrap(),
        Rendering::Monochrome
    );
    // As Shot names Standard, the normal look, for a Monochrome capture.
    assert_eq!(family.default_color_mode(&metadata), "Standard");
    let mut settings = crate::render::camera_settings(&metadata.record, None).unwrap();
    assert!(settings.is_monochrome());
    assert_eq!(settings.color_mode, crate::render::AS_SHOT);
    assert_eq!(settings.saturation, 1.);
    settings.rendering = Rendering::Color;
    assert!(!family.normalize(&mut settings));
    assert_eq!(settings.color_mode, crate::render::AS_SHOT);
    assert_eq!(settings.saturation, 1.);
    settings.color_mode = "Vivid".into();
    settings.saturation = 1.4;
    settings.rendering = Rendering::Monochrome;
    assert!(!family.normalize(&mut settings));
    settings.rendering = Rendering::Color;
    assert!(!family.normalize(&mut settings));
    assert_eq!(settings.color_mode, "Vivid");
    assert_eq!(settings.saturation, 1.4);
    let explicit =
        crate::render::camera_settings(&metadata.record, Some(Rendering::Color)).unwrap();
    assert_eq!(explicit.rendering, Rendering::Color);
    assert_eq!(explicit.color_mode, crate::render::AS_SHOT);
    assert_eq!(explicit.saturation, 1.);
    let mut authored = Recipe::new("Sunlight", "Vivid");
    family
        .apply_capture_defaults(&mut authored, &metadata.record)
        .unwrap();
    assert_eq!(authored.color_mode, "Vivid");
}

/// Check `settings` the way a photo of `family`'s camera checks them, but
/// for the camera options, which these made-up cameras do not offer.
fn validate(family: &dyn Family, settings: &Recipe) -> Result<()> {
    let model = match family.id() {
        crate::source::ProcessingFamily::Classic => "SIGMA SD14",
        crate::source::ProcessingFamily::Merrill => "SIGMA DP2 Merrill",
        crate::source::ProcessingFamily::Quattro => "SIGMA dp2 Quattro",
    };
    let metadata = Metadata::synthetic(
        family.id(),
        [1, 1],
        [("CAMMODEL".into(), model.into())].into(),
    );
    settings.validate_values()?;
    validate_shared(&settings.clone().into_request())?;
    crate::render::controls::validate(settings, &metadata.record)
}

fn camera(model: &str) -> &'static dyn Family {
    crate::render::family_of(&Metadata::synthetic(
        crate::source::ProcessingFamily::from_camera_model(model).unwrap(),
        [1, 1],
        [("CAMMODEL".into(), model.into())].into(),
    ))
    .unwrap()
}

#[test]
fn multiscale_methods_are_merrill_only() {
    for model in ["SIGMA SD14", "SIGMA dp2 Quattro"] {
        let family = camera(model);
        for method in [
            MerrillNoiseMethod::MultiscaleRows,
            MerrillNoiseMethod::MultiscaleRowsAndColumns,
        ] {
            let mut settings = Recipe {
                noise: crate::render::Noise {
                    method,
                    ..Default::default()
                },
                exposure: 0.5,
                ..Recipe::new("Sunlight", "Standard")
            };
            assert!(validate(family, &settings).is_err());
            let entries = crate::render::controls::entries(&settings, family.id());
            assert!(!entries.contains_key("/noise/method"));
            settings.noise.method = MerrillNoiseMethod::Reference;
            assert!(validate(family, &settings).is_ok());
        }
    }
    let family = camera("SIGMA DP2 Merrill");
    for rendering in [Rendering::Color, Rendering::Monochrome] {
        let mut settings = Recipe {
            rendering,
            noise: crate::render::Noise {
                method: MerrillNoiseMethod::MultiscaleRowsAndColumns,
                ..Default::default()
            },
            ..Recipe::new("Sunlight", "Standard")
        };
        assert!(validate(family, &settings).is_ok());
        assert!(!family.normalize(&mut settings));
        assert_eq!(
            settings.noise.method,
            MerrillNoiseMethod::MultiscaleRowsAndColumns
        );
    }
}

#[test]
fn merrill_texture_defaults_keep_manual_sharpening_independent() {
    let mut s = Recipe::new("Sunlight", "Standard");
    s.set_layer_controls(Default::default());
    assert!(validate(camera("SIGMA DP2 Merrill"), &s).is_ok());
    let metadata = Metadata::synthetic(
        crate::source::ProcessingFamily::Merrill,
        [4928, 3264],
        [("CAMMODEL".into(), "SIGMA DP2 Merrill".into())].into(),
    );
    s.detail.sharpening.camera_amount = Some(0.75);
    assert_eq!(s.effective_sharpen_amount(&metadata).unwrap(), 0.75);
}

#[test]
fn classic_models_share_supported_controls_and_preserve_effect_selections() {
    for model in [
        "SIGMA SD9",
        "SIGMA SD10",
        "SIGMA SD14",
        "SIGMA SD15",
        "SIGMA DP1",
        "SIGMA DP1S",
        "SIGMA DP1X",
        "SIGMA DP2",
        "SIGMA DP2S",
        "SIGMA DP2X",
    ] {
        let family = camera(model);
        assert_eq!(family.id(), ProcessingFamily::Classic);
        let mut settings = Recipe::new("Sunlight", "Standard");
        settings.rendering = Rendering::Monochrome;
        settings.noise.banding.row_correction = false;
        settings.highlight_restoration = false;
        settings.highlight_threshold = Some(0.75);
        settings.noise.enabled = false;
        settings.exposure = 0.7;
        assert!(validate(family, &settings).is_err());
        assert!(family.normalize(&mut settings));
        assert!(validate(family, &settings).is_ok());
        assert!(!family.normalize(&mut settings));
        assert!(!settings.highlight_restoration);
        assert!(!settings.noise.enabled);
        assert_eq!(settings.exposure, 0.7);
    }
}

#[test]
fn classic_resets_noise_adjustments_without_disabling_reconstruction() {
    let family = camera("SIGMA SD14");
    let mut settings = Recipe::new("Sunlight", "Standard");
    let noise = crate::noise::Controls {
        chroma: 4,
        ..Default::default()
    };
    settings.set_layer_controls(noise);
    assert!(validate(family, &settings).is_err());
    assert!(family.normalize(&mut settings));
    assert_eq!(settings.noise, Default::default());
    assert!(validate(family, &settings).is_ok());
}

#[test]
fn classic_camera_defaults_reconstruct_in_color_and_monochrome() {
    let metadata = Metadata::synthetic(
        crate::source::ProcessingFamily::Classic,
        [2640, 1760],
        [("CAMMODEL".into(), "SIGMA SD14".into())].into(),
    );
    let family = family_of(&metadata).unwrap();
    for rendering in [Rendering::Color, Rendering::Monochrome] {
        let fresh = crate::render::camera_settings(&metadata.record, Some(rendering)).unwrap();
        assert_eq!(fresh.noise, Default::default(), "{rendering:?}");
        assert!(validate(family, &fresh).is_ok(), "{rendering:?}");
    }
}

#[test]
fn merrill_recipes_get_the_camera_default_and_keep_an_explicit_off() {
    let metadata = Metadata::synthetic(
        crate::source::ProcessingFamily::Merrill,
        [4928, 3264],
        [("CAMMODEL".into(), "SIGMA DP2 Merrill".into())].into(),
    );
    let family = crate::render::family_of(&metadata).unwrap();
    let mut fresh = Recipe::default();
    family
        .apply_capture_defaults(&mut fresh, &metadata.record)
        .unwrap();
    assert_eq!(fresh.noise, Default::default());
    assert_eq!(fresh.highlight_threshold, None);
    fresh.highlight_threshold = Some(0.5);
    assert_eq!(
        family
            .editing_defaults(&metadata.record, Rendering::Color)
            .unwrap(),
        fresh
    );
    let mut off = fresh.clone();
    off.noise.enabled = false;
    let before = off.clone();
    assert!(!family.normalize(&mut off));
    assert_eq!(off, before);
}

#[test]
fn merrill_retains_its_supported_adjustments() {
    let family = camera("SIGMA DP2 Merrill");
    let mut settings = Recipe::new("Sunlight", "Standard");
    settings.rendering = Rendering::Monochrome;
    settings.noise.banding.row_correction = false;
    settings.highlight_threshold = Some(0.75);
    assert!(crate::render::controls::offers(
        family.id(),
        "/noise/chroma"
    ));
    assert!(!family.normalize(&mut settings));
    assert!(validate(family, &settings).is_ok());
}

#[test]
fn every_unsupported_classic_adjustment_is_rejected_and_normalized() {
    let family = camera("SIGMA SD14");
    let base = Recipe::new("Sunlight", "Standard");
    let mut requests = vec![base.clone(); 7];
    requests[0].noise.banding.row_correction = false;
    requests[1].highlight_threshold = Some(0.75);
    requests[2].noise.method = MerrillNoiseMethod::MultiscaleRows;
    requests[3].color_field.selectivity = 0.5;
    requests[4].highlight_mode = HighlightMode::ColorField;
    requests[5].detail.restoration.texture.fine = 1.5;
    requests[6].noise.chroma = 4;
    for mut settings in requests {
        assert!(validate(family, &settings).is_err(), "{settings:?}");
        assert!(family.normalize(&mut settings));
        assert!(validate(family, &settings).is_ok());
    }
}

#[test]
fn classic_monochrome_preserves_color_preferences_and_effect_selections() {
    let family = camera("SIGMA DP2");
    let mut settings = Recipe::new("Shade", "Vivid");
    assert!(family.white_balance_active(&settings));
    assert!(family.highlights_active(&settings));
    settings.rendering = Rendering::Monochrome;
    let before = settings.clone();
    assert!(!family.white_balance_active(&settings));
    assert!(family.color_mode_active(&settings));
    assert!(!family.highlights_active(&settings));
    assert!(!family.normalize(&mut settings));
    assert!(validate(family, &settings).is_ok());
    assert_eq!(settings, before);
}

#[test]
fn classic_normalizes_saved_merrill_monochrome_adjustments() {
    let family = camera("SIGMA DP2");
    for adjustment in 0..3 {
        let mut settings = Recipe::new("Shade", "Vivid");
        settings.rendering = Rendering::Monochrome;
        match adjustment {
            0 => settings.monochrome.mix = [0., 0., 1.],
            1 => settings.noise.monochrome_luminance = 4,
            _ => settings.noise.banding.monochrome_amount = 0,
        }
        let saved = crate::sidecar::encode(&settings).unwrap();
        let mut restored = crate::sidecar::decode(&saved).unwrap();
        assert!(validate(family, &restored).is_err());
        assert!(family.normalize(&mut restored));
        let mut expected = settings;
        expected.monochrome = Default::default();
        expected.noise = Default::default();
        assert_eq!(restored, expected);
        assert!(validate(family, &restored).is_ok());
        assert!(!family.normalize(&mut restored));
    }
}

#[test]
fn quattro_preserves_photographic_edits_and_resets_unsupported_controls() {
    let family = camera("SIGMA dp2 Quattro");
    let mut request = crate::render::RenderRequest::new("Sunlight", "Standard");
    let settings = &mut request.recipe;
    request.parameters.tiff_color_space = Some(crate::render::TiffColorSpace::ProPhotoRgb);
    request.parameters.output_size = Some([1356, 904]);
    assert!(validate(family, settings).is_ok());
    settings.white_balance = "Auto".into();
    settings.exposure = 1.;
    settings.tone.contrast = 0.5;
    settings.tone.shadows = -0.5;
    settings.tone.highlights = 0.25;
    settings.saturation = 0.7;
    settings.detail.sharpening.camera_amount = Some(1.);
    assert!(family.white_balance_active(settings));
    assert!(validate(family, settings).is_ok());
    settings.set_layer_controls(crate::noise::Controls {
        chroma: 2,
        luminance: 3,
        color_smooth_crisp: 0.5,
        ..family.default_noise_controls()
    });
    assert!(validate(family, settings).is_ok());
    let supported = settings.clone();
    settings.noise.speckles.enabled = false;
    settings.noise.banding.color_amount = 4;
    assert!(validate(family, settings).is_err());
    assert!(family.normalize(settings));
    assert_eq!(*settings, supported);
    settings.noise.speckles.enabled = false;
    assert!(validate(family, settings).is_err());
    *settings = supported;
    settings.exposure = -5.;
    assert!(validate(family, settings).is_err());
    assert!(family.normalize(settings));
    assert_eq!(settings.exposure, -4.);
    assert!(validate(family, settings).is_ok());
    request.validate_values().unwrap();
    validate_shared(&request).unwrap();
}

#[test]
fn quattro_color_modes_preserve_camera_order_and_hide_incomplete_routes() {
    use crate::source::{Metadata, PropertyList};
    let metadata = Metadata::synthetic(
        crate::source::ProcessingFamily::Quattro,
        [5888, 3672],
        [("CAMMODEL".into(), "SIGMA dp2 Quattro".into())].into(),
    )
    .calibrated(crate::source::Calibration {
        processing_version: Some([3, 1, 2, 0]),
        lists: [(
            "ColorModeCompensations".into(),
            PropertyList::new(vec![
                ("Portrait".into(), "portrait".into()),
                ("Neutral".into(), "neutral".into()),
                ("Standard".into(), "standard".into()),
                ("Vivid".into(), "vivid".into()),
            ])
            .unwrap(),
        )]
        .into(),
        ..Default::default()
    });
    let family = super::family_of(&metadata).unwrap();
    assert_eq!(
        metadata.record.offers.color_modes,
        ["Portrait", "Neutral", "Standard", "Vivid"]
    );
    let mut settings = Recipe::new("Shade", "Vivid");
    assert!(!family.normalize(&mut settings));
    assert!(validate(family, &settings).is_ok());
    // A mode the camera does not offer is the photo's catalogue's to refuse,
    // not the family's to replace.
    settings.color_mode = "Unknown".into();
    assert!(!family.normalize(&mut settings));
    assert_eq!(settings.color_mode, "Unknown");
}

/// A camera with Sunlight and Shade, and Standard and Vivid.
fn offering_camera(family: crate::source::ProcessingFamily, model: &str) -> Metadata {
    Metadata::synthetic(
        family,
        [1, 1],
        [
            ("CAMMODEL".into(), model.into()),
            ("WB_DESC".into(), "Sunlight".into()),
            ("CM_DESC".into(), "Standard".into()),
        ]
        .into(),
    )
    .calibrated(crate::source::Calibration::offering(
        &["Sunlight", "Shade"],
        &["Standard", "Vivid"],
    ))
}

/// Settings from another photo keep each of the photo's own choices its
/// camera does not offer, and say which, while the rest apply.
#[test]
fn a_choice_the_camera_does_not_offer_keeps_the_photos_own() {
    use crate::source::ProcessingFamily::{Merrill, Quattro};
    for (family, model) in [
        (Merrill, "SIGMA DP2 Merrill"),
        (Quattro, "SIGMA dp2 Quattro"),
    ] {
        let metadata = offering_camera(family, model);
        let current = Recipe::new("Shade", "Vivid");
        let mut applied = Recipe::new("AutoLSP", "Cinema");
        applied.exposure = 0.5;
        let apply = |applied: &Recipe, current: &Recipe| {
            let family = metadata.record.family;
            crate::render::controls::apply(
                &crate::render::controls::entries(applied, family),
                current,
                &metadata.record,
            )
        };
        let (applied, skipped) = apply(&applied, &current);
        let skipped: Vec<_> = skipped
            .iter()
            .map(|skip| (skip.id.as_str(), skip.value.as_str().unwrap(), &skip.why))
            .collect();
        let missing = crate::render::controls::Why::CameraDoesNotOffer;
        assert_eq!(
            skipped,
            [
                ("/color_mode", "Cinema", &missing),
                ("/white_balance", "AutoLSP", &missing),
            ],
            "{model}"
        );
        assert_eq!(
            (applied.white_balance.as_str(), applied.color_mode.as_str()),
            ("Shade", "Vivid"),
            "{model}"
        );
        assert_eq!(applied.exposure, 0.5, "{model}");

        // Offered choices and As Shot apply.
        let (applied, skipped) = apply(&Recipe::new("Sunlight", crate::render::AS_SHOT), &current);
        assert!(skipped.is_empty());
        assert_eq!(applied.white_balance, "Sunlight");
        assert_eq!(applied.color_mode, crate::render::AS_SHOT);

        // A choice the photo already had is its own, so nothing is kept.
        let own = Recipe::new("AutoLSP", "Vivid");
        let (applied, skipped) = apply(&own, &own);
        assert!(skipped.is_empty());
        assert_eq!(applied.white_balance, "AutoLSP");
    }
}

/// Rendering with a choice the camera does not offer is refused with the field and camera.
#[test]
fn a_recipe_naming_a_choice_the_camera_does_not_offer_is_refused() {
    let metadata = offering_camera(
        crate::source::ProcessingFamily::Merrill,
        "SIGMA DP2 Merrill",
    );
    let mut settings = crate::render::camera_settings(&metadata.record, None).unwrap();
    assert!(settings.validate_for_camera(&metadata).is_ok());
    settings.color_mode = "Cinema".into();
    assert_eq!(
        settings
            .validate_for_camera(&metadata)
            .unwrap_err()
            .to_string(),
        "color mode Cinema is not available on the SIGMA DP2 Merrill"
    );
    // Monochrome does not use the stored color mode, so the recipe still renders.
    settings.rendering = crate::render::Rendering::Monochrome;
    assert!(settings.validate_for_camera(&metadata).is_ok());
}

fn quattro_capture_metadata(saved: &[(&str, &str)]) -> Metadata {
    use crate::source::PropertyList;
    let mut metadata = Metadata::synthetic(
        crate::source::ProcessingFamily::Quattro,
        [5888, 3672],
        [
            ("CAMMODEL".into(), "SIGMA dp2 Quattro".into()),
            ("WB_DESC".into(), "Daylight".into()),
            ("CM_DESC".into(), "Standard".into()),
        ]
        .into(),
    )
    .calibrated(crate::source::Calibration {
        processing_version: Some([3, 1, 2, 0]),
        lists: [
            (
                "WhiteBalanceGains".into(),
                PropertyList::new(vec![
                    ("Sunlight".into(), "day".into()),
                    ("Auto".into(), "auto".into()),
                    ("Shade".into(), "shade".into()),
                ])
                .unwrap(),
            ),
            (
                "ColorModeCompensations".into(),
                PropertyList::new(vec![
                    ("Standard".into(), "standard".into()),
                    ("Vivid".into(), "vivid".into()),
                ])
                .unwrap(),
            ),
        ]
        .into(),
        ..Default::default()
    });
    for &(key, value) in saved {
        metadata
            .record
            .properties
            .insert(format!("X3F_ADJUSTMENT_{key}"), value.into());
        metadata.redescribe();
    }
    metadata
}

#[test]
fn quattro_saved_presets_override_capture_labels_with_checked_fallbacks() {
    let mut metadata = quattro_capture_metadata(&[]);
    let family = crate::render::family_of(&metadata).unwrap();
    assert_eq!(family.default_white_balance(&metadata).unwrap(), "Sunlight");
    assert_eq!(family.default_color_mode(&metadata), "Standard");
    metadata
        .record
        .properties
        .insert("X3F_ADJUSTMENT_WHITE_BALANCE".into(), "1".into());
    metadata.redescribe();
    metadata
        .record
        .properties
        .insert("X3F_ADJUSTMENT_COLOR_MODE".into(), "4".into());
    metadata.redescribe();
    assert_eq!(family.default_white_balance(&metadata).unwrap(), "Auto");
    assert_eq!(family.default_color_mode(&metadata), "Vivid");
    metadata
        .record
        .properties
        .insert("X3F_ADJUSTMENT_WHITE_BALANCE".into(), "7".into());
    metadata.redescribe();
    assert!(family.default_white_balance(&metadata).is_err());
    metadata
        .record
        .properties
        .insert("X3F_ADJUSTMENT_COLOR_MODE".into(), "13".into());
    metadata.redescribe();
    assert_eq!(family.default_color_mode(&metadata), "Standard");
}

/// A colour capture whose recorded mode the camera does not offer renders As
/// Shot with Standard, as a monochrome capture does.
#[test]
fn as_shot_names_standard_for_a_recorded_mode_the_camera_does_not_offer() {
    let mut merrill = offering_camera(
        crate::source::ProcessingFamily::Merrill,
        "SIGMA DP2 Merrill",
    );
    merrill
        .record
        .properties
        .insert("CM_DESC".into(), "Cinema".into());
    merrill.redescribe();
    let mut quattro = quattro_capture_metadata(&[]);
    quattro
        .record
        .properties
        .insert("X3F_ADJUSTMENT_COLOR_MODE".into(), "13".into());
    quattro.redescribe();
    for metadata in [merrill, quattro] {
        assert_eq!(metadata.record.choices.monochrome, Ok(false));
        let family = crate::render::family_of(&metadata).unwrap();
        assert!(super::standard_replaces_recorded_color_mode(
            &metadata.record
        ));
        assert_eq!(family.default_color_mode(&metadata), "Standard");
        let settings = crate::render::camera_settings(&metadata.record, None).unwrap();
        assert_eq!(settings.color_mode, crate::render::AS_SHOT);
        assert!(settings.validate_for_camera(&metadata).is_ok());
    }
    let offered = offering_camera(
        crate::source::ProcessingFamily::Merrill,
        "SIGMA DP2 Merrill",
    );
    assert!(!super::standard_replaces_recorded_color_mode(
        &offered.record
    ));
}

/// Issue 8: a Quattro shot in the camera's monochrome mode records no color
/// look the catalogue names, so As Shot under Color must still name one.
#[test]
fn quattro_monochrome_capture_as_shot_names_a_usable_color_mode() {
    let mut metadata = quattro_capture_metadata(&[]);
    for (key, value) in [("X3F_MARK_BITS", "2"), ("CM_DESC", "Monochrome")] {
        metadata.record.properties.insert(key.into(), value.into());
    }
    metadata.redescribe();
    let family = crate::render::family_of(&metadata).unwrap();
    assert_eq!(
        family.default_rendering(&metadata.record).unwrap(),
        Rendering::Monochrome
    );
    assert_eq!(family.default_color_mode(&metadata), "Standard");
    let mut settings = crate::render::camera_settings(&metadata.record, None).unwrap();
    assert_eq!(settings.color_mode, crate::render::AS_SHOT);
    settings.rendering = Rendering::Color;
    assert_eq!(
        settings.with_camera_choices(&metadata).color_mode,
        "Standard"
    );
    // A saved code the camera's table does not name still resolves to Standard.
    metadata
        .record
        .properties
        .insert("X3F_ADJUSTMENT_COLOR_MODE".into(), "2".into());
    metadata.redescribe();
    assert_eq!(family.default_color_mode(&metadata), "Standard");
    // A look the camera offers and the capture kept stays As Shot's choice.
    metadata
        .record
        .properties
        .insert("X3F_ADJUSTMENT_COLOR_MODE".into(), "4".into());
    metadata.redescribe();
    assert_eq!(family.default_color_mode(&metadata), "Vivid");
}

#[test]
fn quattro_saved_noise_uses_native_steps_and_preserves_explicit_edits() {
    let metadata = quattro_capture_metadata(&[
        ("CHROMA_NOISE", "0.74"),
        ("LUMINANCE_NOISE", "0.25"),
        ("SMOOTHNESS", "0.6666667"),
    ]);
    let family = crate::render::family_of(&metadata).unwrap();
    let missing = family
        .recorded_noise_controls(&quattro_capture_metadata(&[]).record)
        .unwrap();
    assert_eq!(
        (
            missing.chroma,
            missing.luminance,
            missing.banding,
            missing.color_smooth_crisp
        ),
        (2, 2, 2, 0.5)
    );
    let selected = family.recorded_noise_controls(&metadata.record).unwrap();
    // Native noise steps truncate instead of rounding to the nearest quarter.
    assert_eq!(
        (selected.chroma, selected.luminance, selected.banding),
        (2, 1, 2)
    );
    assert_eq!(selected.color_smooth_crisp, 0.6666667);
    let mut settings = Recipe::new("Shade", "Vivid");
    settings.exposure = 0.75;
    settings.detail.sharpening.camera_amount = Some(1.);
    settings.highlight_threshold = Some(0.25);
    settings.set_layer_controls(crate::noise::Controls {
        chroma: 4,
        luminance: 0,
        color_smooth_crisp: 1.,
        ..missing
    });
    let edits = settings.clone();
    let _ = family.default_white_balance(&metadata).unwrap();
    let _ = family.default_color_mode(&metadata);
    let _ = family.recorded_noise_controls(&metadata.record).unwrap();
    assert!(!family.normalize(&mut settings));
    assert_eq!(settings, edits);
    let invalid = quattro_capture_metadata(&[("CHROMA_NOISE", "1.1")]);
    assert!(family.recorded_noise_controls(&invalid.record).is_err());
}

#[test]
fn quattro_capture_initializer_maps_signed_photographic_controls() {
    let metadata = quattro_capture_metadata(&[
        ("EXPOSURE", "-0.5"),
        ("CONTRAST", "0.25"),
        ("SHADOWS", "-0.75"),
        ("HIGHLIGHTS", "0.5"),
        ("SATURATION", "-1"),
        ("SHARPNESS", "-1.5"),
        ("MONO_SHARPNESS", "0.75"),
        ("MONO_LUMINANCE_NOISE", "0.75"),
    ]);
    let family = crate::render::family_of(&metadata).unwrap();
    let mut settings = Recipe::new("Auto", "Vivid");
    family
        .apply_capture_defaults(&mut settings, &metadata.record)
        .unwrap();
    assert_eq!(settings.white_balance, "Auto");
    assert_eq!(settings.color_mode, "Vivid");
    assert_eq!(settings.exposure, -0.5);
    assert_eq!(
        (
            settings.tone.contrast,
            settings.tone.shadows,
            settings.tone.highlights
        ),
        (0.25, -0.75, 0.5)
    );
    assert_eq!(settings.saturation, 0.5);
    assert_eq!(settings.detail.sharpening.camera_amount, None);
    assert_eq!(settings.effective_sharpen_amount(&metadata).unwrap(), 0.5);
    settings.rendering = Rendering::Monochrome;
    assert_eq!(settings.effective_sharpen_amount(&metadata).unwrap(), 2.75);
    settings.rendering = Rendering::Color;
    assert_eq!(settings.noise.monochrome_luminance, 3);
    assert!(settings.validate_values().is_ok());
    assert!(validate(family, &settings).is_ok());
}

#[test]
fn quattro_sharpness_and_highlight_domains_are_checked() {
    let family = camera("SIGMA dp2 Quattro");
    for amount in [0., 1.5, 2., 4.] {
        let mut settings = Recipe::new("Sunlight", "Standard");
        settings.detail.sharpening.camera_amount = Some(amount);
        assert!(settings.validate_values().is_ok());
        assert!(validate(family, &settings).is_ok());
    }
    for amount in [-0.01, 4.01] {
        let mut settings = Recipe::new("Sunlight", "Standard");
        settings.detail.sharpening.camera_amount = Some(amount);
        assert!(validate(family, &settings).is_err());
    }
    for amount in [0., 0.5, 1.] {
        let mut settings = Recipe::new("Sunlight", "Standard");
        settings.highlight_threshold = Some(amount);
        assert!(settings.validate_values().is_ok());
        assert!(validate(family, &settings).is_ok());
    }
    for amount in [-0.01, 1.01, f32::NAN] {
        let mut settings = Recipe::new("Sunlight", "Standard");
        settings.highlight_threshold = Some(amount);
        assert!(settings.validate_values().is_err());
    }
}

#[test]
fn quattro_color_and_monochrome_smooth_crisp_remain_independent() {
    let metadata = quattro_capture_metadata(&[("SMOOTHNESS", "0.25"), ("MONO_SMOOTHNESS", "0.75")]);
    let family = crate::render::family_of(&metadata).unwrap();
    let mut settings = Recipe::new("Auto", "Standard");
    settings.set_layer_controls(crate::noise::Controls {
        chroma: 4,
        ..family.recorded_noise_controls(&metadata.record).unwrap()
    });
    assert_eq!(settings.detail.restoration.color_smooth_crisp, 0.25);
    assert_eq!(settings.detail.restoration.monochrome_smooth_crisp, None);
    settings.rendering = Rendering::Monochrome;
    settings.detail.restoration.monochrome_smooth_crisp = Some(1.);
    assert!(!family.normalize(&mut settings));
    assert!(validate(family, &settings).is_ok());
    assert_eq!(settings.detail.restoration.color_smooth_crisp, 0.25);
    assert_eq!(
        settings.detail.restoration.monochrome_smooth_crisp,
        Some(1.)
    );
    settings.rendering = Rendering::Color;
    assert!(!family.normalize(&mut settings));
    assert_eq!(settings.noise.chroma, 4);
    assert_eq!(settings.detail.restoration.color_smooth_crisp, 0.25);
    assert_eq!(
        settings.detail.restoration.monochrome_smooth_crisp,
        Some(1.)
    );
}

#[test]
fn quattro_saved_rendering_initializes_matching_tonal_values() {
    let mut metadata = quattro_capture_metadata(&[
        ("EXPOSURE", "0.5"),
        ("CONTRAST", "0.25"),
        ("MONO_EXPOSURE", "-0.5"),
        ("MONO_CONTRAST", "-0.25"),
        ("MONO_SHADOWS", "0.75"),
        ("MONO_HIGHLIGHTS", "-0.75"),
    ]);
    let family = crate::render::family_of(&metadata).unwrap();
    assert_eq!(
        family.default_rendering(&metadata.record).unwrap(),
        Rendering::Color
    );
    metadata
        .record
        .properties
        .insert("X3F_MARK_BITS".into(), "3".into());
    metadata.redescribe();
    assert_eq!(
        family.default_rendering(&metadata.record).unwrap(),
        Rendering::Monochrome
    );
    let mut settings = Recipe::new("Auto", "Standard");
    settings.rendering = family.default_rendering(&metadata.record).unwrap();
    family
        .apply_capture_defaults(&mut settings, &metadata.record)
        .unwrap();
    assert_eq!(settings.exposure, -0.5);
    assert_eq!(
        (
            settings.tone.contrast,
            settings.tone.shadows,
            settings.tone.highlights
        ),
        (-0.25, 0.75, -0.75)
    );
    settings.rendering = Rendering::Color;
    family
        .apply_capture_defaults(&mut settings, &metadata.record)
        .unwrap();
    assert_eq!(settings.rendering, Rendering::Color);
    assert_eq!(settings.exposure, 0.5);
    assert_eq!(settings.tone.contrast, 0.25);
    metadata
        .record
        .properties
        .insert("X3F_MARK_BITS".into(), "invalid".into());
    metadata.redescribe();
    assert!(family.default_rendering(&metadata.record).is_err());
}

#[test]
fn quattro_saved_monochrome_mix_initializes_before_explicit_edits() {
    let metadata = quattro_capture_metadata(&[
        ("MONO_MIX_RED", "10813"),
        ("MONO_MIX_GREEN", "10813"),
        ("MONO_MIX_BLUE", "11142"),
    ]);
    let family = crate::render::family_of(&metadata).unwrap();
    let mut settings = Recipe::default();
    family
        .apply_capture_defaults(&mut settings, &metadata.record)
        .unwrap();
    assert_eq!(
        settings.monochrome.mix,
        [10813. / 32768., 10813. / 32768., 11142. / 32768.]
    );
    settings.monochrome.mix = [0., 0., 1.];
    let edited = settings.clone();
    assert!(!family.normalize(&mut settings));
    assert_eq!(settings, edited);
}

#[test]
fn quattro_editing_defaults_resolve_saved_controls_for_each_rendering() {
    let metadata = quattro_capture_metadata(&[
        ("CHROMA_NOISE", "0.75"),
        ("LUMINANCE_NOISE", "0.25"),
        ("SMOOTHNESS", "0.6666667"),
        ("MONO_LUMINANCE_NOISE", "1"),
        ("MONO_SMOOTHNESS", "0.16666667"),
        ("SHARPNESS", "-1"),
        ("MONO_SHARPNESS", "0.8"),
        ("HIGHLIGHT_CORRECTION", "0.4"),
    ]);
    let family = crate::render::family_of(&metadata).unwrap();
    let color = family
        .editing_defaults(&metadata.record, Rendering::Color)
        .unwrap();
    let mono = family
        .editing_defaults(&metadata.record, Rendering::Monochrome)
        .unwrap();
    let noise = color.layer_controls();
    assert_eq!(
        (noise.chroma, noise.luminance, noise.color_smooth_crisp),
        (3, 1, 0.6666667)
    );
    assert_eq!(mono.noise.monochrome_luminance, 4);
    assert_eq!(
        mono.detail.restoration.monochrome_smooth_crisp,
        Some(0.16666667)
    );
    assert_eq!(color.detail.sharpening.camera_amount, Some(1.));
    assert_eq!(mono.detail.sharpening.camera_amount, Some(2.8));
    assert_eq!(color.highlight_threshold, Some(0.4));
    // The recipe owns recorded noise. Auto sharpness still follows the rendering.
    let mut fresh = Recipe::default();
    family
        .apply_capture_defaults(&mut fresh, &metadata.record)
        .unwrap();
    assert_eq!(fresh.layer_controls(), noise);
    assert_eq!(fresh.detail.sharpening.camera_amount, None);
}

#[test]
fn quattro_opening_keeps_only_supported_capture_noise_and_preserves_saved_edits() {
    use crate::render::{controls, RecipeDefaults};
    let metadata = quattro_capture_metadata(&[
        ("CHROMA_NOISE", "0.75"),
        ("LUMINANCE_NOISE", "0.25"),
        ("BANDING_NOISE", "1"),
    ]);
    let record = &metadata.record;
    let defaults = RecipeDefaults::default();
    let camera = crate::render::camera_settings(record, None).unwrap();
    let (edited, skipped) = controls::apply(
        &[("/noise/chroma".into(), serde_json::json!(4))].into(),
        &camera,
        record,
    );
    assert!(skipped.is_empty());
    crate::render::recipes::quattro::validate_photographic(&edited.clone().into_request()).unwrap();
    for (saved, chroma) in [(None, 3), (Some(&camera), 3), (Some(&edited), 4)] {
        let (opened, skipped) = defaults.open(saved, record).unwrap();
        assert!(skipped.is_empty());
        let noise = opened.layer_controls();
        assert_eq!((noise.chroma, noise.luminance), (chroma, 1));
        crate::render::recipes::quattro::validate_photographic(&opened.clone().into_request())
            .unwrap();
        assert_eq!(defaults.open(Some(&opened), record).unwrap().0, opened);
    }
}

#[test]
fn quattro_editing_waits_for_nothing_but_full_metadata_must_meet_its_geometry() {
    for model in [
        "SIGMA dp2 Quattro",
        "SD QUATTRO",
        "SIGMA sd Quattro H",
        "SD QUATTRO H",
    ] {
        let mut metadata = quattro_capture_metadata(&[]);
        metadata.record.extent.stored[0] = 0;
        metadata.record.extent.stored[1] = 0;
        metadata
            .record
            .properties
            .insert("CAMMODEL".into(), model.into());
        metadata.redescribe();
        let family = crate::render::family_of(&metadata).unwrap();
        assert!(family.editing_available(None), "{model}");
        // Full metadata must meet the recipe's geometry and processing-version
        // requirements.
        assert!(!family.editing_available(Some(&metadata)));
    }
}

#[test]
fn family_normalization_preserves_inactive_smooth_crisp_and_merrill_texture() {
    let mut settings = Recipe::new("Sunlight", "Standard");
    settings.noise.chroma = 3;
    settings.detail.restoration.color_smooth_crisp = 0.7;
    settings.detail.restoration.texture = crate::noise::TextureControls {
        fine: 0.8,
        coarse: 0.2,
        fine_size: 0.75,
        coarse_size: 1.6,
    };
    let original = settings.clone();
    let merrill = camera("SIGMA DP2 Merrill");
    // Smooth/Crisp is Quattro's: a Merrill photo never takes it, so a recipe
    // holding another value is refused rather than kept inactive.
    let error = validate(merrill, &settings).unwrap_err().to_string();
    assert!(error.contains("not available on Merrill"), "{error}");
    assert!(!merrill.normalize(&mut settings));
    assert_eq!(settings.detail.restoration.color_smooth_crisp, 0.7);
    assert_eq!(
        settings.detail.restoration.texture,
        original.detail.restoration.texture
    );
    assert_eq!(settings.noise.chroma, 3);
    assert!(!merrill.normalize(&mut settings));
    let mut quattro = original;
    let family = camera("SIGMA dp0 Quattro");
    family.normalize(&mut quattro);
    assert_eq!(quattro.detail.restoration.color_smooth_crisp, 0.7);
    assert_eq!(quattro.detail.restoration.texture, Default::default());
}

#[test]
fn quattro_accepts_shared_edits_and_transient_gui_analysis_requests() {
    let family = camera("SIGMA dp2 Quattro");
    let mut request = crate::render::RenderRequest::new("Sunlight", "Standard");
    let settings = &mut request.recipe;
    // The editor asks for the Auto swatch even when Amount is zero.
    request.parameters.dehaze_estimate = true;
    assert!(validate(family, settings).is_ok());
    assert!(!family.normalize(settings));
    settings.dehaze.amount = 35.;
    settings.dehaze.shadow = Some([0.1, 0.2, 0.3]);
    request.parameters.color_range_preview = Some(0);
    request.parameters.adaptive_tone_tuning.natural.blacks = 0.02;
    settings.exposure_auto = true;
    settings.exposure_auto_compensation = crate::render::AutoExposureCompensation::Dial;
    settings.prevent_color_clipping = false;
    let before = settings.clone();
    assert!(validate(family, settings).is_ok());
    assert!(!family.normalize(settings));
    assert_eq!(*settings, before);
    request.validate_values().unwrap();
    validate_shared(&request).unwrap();
}

#[test]
fn each_family_takes_edits_only_to_fields_it_offers() {
    use crate::source::ProcessingFamily::{Classic, Merrill, Quattro};
    for (pointer, takers) in [
        ("/exposure", &[Classic, Merrill, Quattro][..]),
        ("/noise/banding", &[Merrill]),
        ("/color_field/approach", &[Merrill]),
        ("/highlight_mode", &[Merrill]),
        ("/highlight_threshold", &[Merrill, Quattro]),
        ("/detail/restoration/monochrome_smooth_crisp", &[Quattro]),
        ("/noise/enabled", &[Classic, Merrill, Quattro]),
    ] {
        for id in crate::source::ProcessingFamily::ALL {
            assert_eq!(
                crate::render::controls::offers(id, pointer),
                takers.contains(&id),
                "{id:?} {pointer}"
            );
        }
    }
}

#[test]
fn every_family_is_listed_and_selects_its_own_implementation() {
    use crate::source::ProcessingFamily::{self, Classic, Merrill, Quattro};
    // This match stops compiling when a family is added. Raise the count
    // with it, and the assertions then require the family in `ALL`.
    let count = |id: ProcessingFamily| match id {
        Classic | Merrill | Quattro => 3,
    };
    let listed: std::collections::BTreeSet<_> = ProcessingFamily::ALL.into_iter().collect();
    assert_eq!(listed.len(), ProcessingFamily::ALL.len(), "no duplicates");
    for id in ProcessingFamily::ALL {
        assert_eq!(listed.len(), count(id));
        assert_eq!(family(id).id(), id);
    }
}

#[test]
fn a_family_rejects_what_only_quattro_offers() {
    use crate::source::ProcessingFamily::{Classic, Merrill};
    let mut quattro_only = Recipe::default();
    quattro_only.detail.restoration.monochrome_smooth_crisp = Some(0.25);
    for id in [Classic, Merrill] {
        assert!(validate(family(id), &quattro_only).is_err(), "{id:?}");
    }
}
