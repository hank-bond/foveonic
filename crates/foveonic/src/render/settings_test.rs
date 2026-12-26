//! Checks Auto sharpening coefficients, defaults, persistence, and export-only settings.

use super::*;
use crate::source::{Matrix, MatrixEncoding, Metadata, PropertyList};

#[test]
fn retained_settings_count_string_capacity_without_inline_controls() {
    let mut settings = Settings::new("Daylight", "Standard");
    settings.white_balance.reserve(71);
    settings.color_mode.reserve(109);
    let mut retained = crate::recipe::RetainedBytes::default();
    settings.account(&mut retained);
    assert_eq!(
        retained.bytes(),
        settings.white_balance.capacity() + settings.color_mode.capacity()
    );
}

#[test]
fn base_response_is_saved_and_deferred_to_dng_with_tone_bypass() {
    use crate::render::BaseResponse;
    use crate::source::ProcessingFamily;
    let mut settings: Settings = serde_json::from_str("{}").unwrap();
    assert_eq!(settings.photographic.base_response, BaseResponse::Camera);
    settings.photographic.tone_method = PhotographicMethod::Universal;
    settings.photographic.base_response = BaseResponse::Natural;
    let saved = crate::sidecar::encode(&settings).unwrap();
    let loaded = crate::sidecar::decode(&saved).unwrap();
    assert_eq!(loaded.photographic.base_response, BaseResponse::Natural);
    assert_eq!(loaded.exposure, 0.);
    assert!(loaded.tonal_ranges.is_neutral());
    let mut target = loaded.clone();
    assert_eq!(
        target.dng_settings().photographic.base_response,
        BaseResponse::Natural
    );
    target.tone_enabled = false;
    assert_eq!(
        target
            .processing_settings(ProcessingFamily::Merrill)
            .photographic
            .base_response,
        BaseResponse::Camera
    );
    target.tone_enabled = true;
    target.parameters.processing_sections.tone = false;
    assert_eq!(
        target
            .processing_settings(ProcessingFamily::Merrill)
            .photographic
            .base_response,
        BaseResponse::Camera
    );
    assert_eq!(target.photographic.base_response, BaseResponse::Natural);
    for family in [ProcessingFamily::Classic, ProcessingFamily::Quattro] {
        assert!(crate::render::controls::offers(
            family,
            "/photographic/base_response"
        ));
        let family = crate::render::family(family);
        let mut normalized = settings.clone();
        family.normalize(&mut normalized);
        assert_eq!(normalized.photographic.base_response, BaseResponse::Natural);
    }
}

#[test]
fn reference_tone_bypasses_base_response_and_preserves_the_universal_selection() {
    use crate::render::BaseResponse;
    for response in [BaseResponse::Natural, BaseResponse::Strong] {
        let mut settings = Settings::new("Sunlight", "Standard");
        settings.photographic.base_response = response;
        for method in [
            PhotographicMethod::Universal,
            PhotographicMethod::Reference,
            PhotographicMethod::Universal,
        ] {
            settings.photographic.tone_method = method;
            let universal = method == PhotographicMethod::Universal;
            assert_eq!(settings.adaptive_tone_active(), universal);
            let expected = if universal {
                response
            } else {
                BaseResponse::Camera
            };
            assert_eq!(
                settings.active_tone_settings().photographic.base_response,
                expected
            );
            assert_eq!(settings.dng_settings().photographic.base_response, expected);
            assert_eq!(settings.photographic.base_response, response);
            let loaded =
                crate::sidecar::decode(&crate::sidecar::encode(&settings).unwrap()).unwrap();
            assert_eq!(loaded.photographic.base_response, response);
            assert_eq!(loaded.adaptive_tone_active(), universal);
        }
    }
}

#[test]
fn directional_banding_defaults_round_trip_and_retain_inactive_values() {
    let old: Settings = serde_json::from_str("{}").unwrap();
    assert_eq!(old.merrill_banding, MerrillBandingControls::default());
    assert!(old.merrill_banding.enabled);
    assert_eq!(
        old.merrill_banding.method,
        crate::render::MerrillBandingMethod::Reference
    );
    assert_eq!(
        old.merrill_banding.rows.bands.map(|b| (b.size, b.strength)),
        [(27, 1.), (119, 0.)]
    );
    assert_eq!(old.merrill_banding.rows, old.merrill_banding.columns);
    let mut settings = Settings::new("Sunlight", "Standard");
    settings.merrill_banding.enabled = false;
    settings.merrill_banding.method = crate::render::MerrillBandingMethod::Directional;
    settings.merrill_banding.columns.bands[1].size = 65;
    settings.merrill_banding.columns.bands[1].strength = 0.7;
    let restored = crate::sidecar::decode(&crate::sidecar::encode(&settings).unwrap()).unwrap();
    assert_eq!(settings, restored);
    assert_eq!(
        old.changed_parameters(&Settings {
            merrill_banding: settings.merrill_banding,
            ..old.clone()
        }),
        ["merrill-banding"]
    );
    assert_eq!(
        serde_json::to_value(settings.merrill_banding).unwrap()["method"],
        "directional"
    );
    assert!(
        serde_json::from_str::<Settings>(r#"{"merrill_banding":{"method":"unknown"}}"#).is_err()
    );
    assert_eq!(
        serde_json::from_str::<Settings>(r#"{"merrill_banding":{"unknown":1}}"#).unwrap(),
        Settings::default()
    );
}

#[test]
fn directional_banding_rejects_bad_sizes_order_and_strength_even_when_disabled() {
    let mut settings = Settings::new("Sunlight", "Standard");
    for size in [0, 1, 2, 4, 120, 121] {
        settings.merrill_banding = Default::default();
        settings.merrill_banding.enabled = false;
        settings.merrill_banding.rows.bands[0].size = size;
        assert!(settings.validate_values().is_err(), "size {size}");
    }
    for strength in [-0.01, 3.01, f32::NAN, f32::INFINITY] {
        settings.merrill_banding = Default::default();
        settings.merrill_banding.enabled = false;
        settings.merrill_banding.columns.bands[1].strength = strength;
        assert!(settings.validate_values().is_err(), "strength {strength}");
    }
    settings.merrill_banding = Default::default();
    settings.merrill_banding.rows.bands[0].size = 119;
    assert!(settings.validate_values().is_err());
    settings.merrill_banding.rows.bands[0].size = 3;
    settings.merrill_banding.rows.bands[1].size = 5;
    assert!(settings.validate_values().is_ok());
    assert_eq!(settings.merrill_banding.rows.size_range(0), 3..=3);
    assert_eq!(settings.merrill_banding.rows.size_range(1), 5..=119);
    settings.merrill_banding.columns.bands[0].strength = 3.;
    assert!(settings.validate_values().is_ok());
}

#[test]
fn merrill_noise_method_defaults_and_round_trips_without_changing_inactive_controls() {
    assert_eq!(
        serde_json::from_str::<Settings>("{}")
            .unwrap()
            .merrill_noise_method,
        MerrillNoiseMethod::Reference
    );
    for (method, stored) in [
        (MerrillNoiseMethod::Reference, "reference"),
        (MerrillNoiseMethod::MultiscaleRows, "multiscale_rows"),
        (
            MerrillNoiseMethod::MultiscaleRowsAndColumns,
            "multiscale_rows_and_columns",
        ),
    ] {
        let settings = Settings {
            merrill_noise_method: method,
            ..Default::default()
        };
        let encoded = serde_json::to_value(&settings).unwrap();
        assert_eq!(encoded["merrill_noise_method"], stored);
        let restored: Settings = serde_json::from_value(encoded).unwrap();
        assert_eq!(restored, settings);
        assert!(restored.reconstruction.is_none());
    }
    assert!(
        serde_json::from_str::<Settings>(r#"{"merrill_noise_method":"unrecognized"}"#).is_err()
    );
}

#[test]
fn merrill_noise_method_changes_have_a_distinct_interactive_identity() {
    let settings = Settings::default();
    let mut edited = settings.clone();
    edited.merrill_noise_method = MerrillNoiseMethod::MultiscaleRows;
    assert_eq!(
        settings.changed_parameters(&edited),
        ["merrill-noise-method"]
    );
    edited.merrill_noise_method = MerrillNoiseMethod::MultiscaleRowsAndColumns;
    assert_eq!(
        settings.changed_parameters(&edited),
        ["merrill-noise-method"]
    );
}

#[test]
fn layer_alignment_defaults_off_round_trips_and_follows_the_detail_switches() {
    let mut settings: Settings = serde_json::from_str("{}").unwrap();
    assert!(!settings.merrill_align_layers);
    assert!(!settings.layer_alignment_selected());
    settings.merrill_align_layers = true;
    assert!(settings.layer_alignment_selected());
    assert_eq!(
        Settings::default().changed_parameters(&settings),
        ["merrill-align-layers"]
    );
    let encoded = serde_json::to_value(&settings).unwrap();
    assert_eq!(encoded["merrill_align_layers"], true);
    assert_eq!(
        serde_json::from_value::<Settings>(encoded).unwrap(),
        settings
    );
    for rendering in [Rendering::Color, Rendering::Monochrome] {
        let mut color_off = settings.clone();
        color_off.rendering = rendering;
        color_off
            .reconstruction
            .get_or_insert_default()
            .detail_enabled = false;
        assert_eq!(
            color_off.layer_alignment_selected(),
            rendering == Rendering::Monochrome
        );
        let mut mono_off = settings.clone();
        mono_off.rendering = rendering;
        mono_off.monochrome.detail_enabled = false;
        assert_eq!(
            mono_off.layer_alignment_selected(),
            rendering == Rendering::Color
        );
        let mut section_off = settings.clone();
        section_off.rendering = rendering;
        section_off.parameters.processing_sections.detail = false;
        assert!(!section_off.layer_alignment_selected());
    }
}

#[test]
fn defringe_defaults_off_round_trips_and_runs_only_with_layer_alignment() {
    let mut settings: Settings = serde_json::from_str("{}").unwrap();
    assert!(!settings.merrill_defringe);
    settings.merrill_defringe = true;
    assert!(!settings.defringe_selected());
    assert_eq!(
        Settings::default().changed_parameters(&settings),
        ["merrill-defringe"]
    );
    settings.merrill_align_layers = true;
    assert!(settings.defringe_selected());
    let encoded = serde_json::to_value(&settings).unwrap();
    assert_eq!(encoded["merrill_defringe"], true);
    assert_eq!(
        serde_json::from_value::<Settings>(encoded).unwrap(),
        settings
    );
    settings.parameters.processing_sections.detail = false;
    assert!(!settings.defringe_selected());
}

#[test]
fn monochrome_native_methods_follow_mono_noise_and_independent_banding_policy() {
    let mut settings = Settings {
        rendering: Rendering::Monochrome,
        merrill_noise_method: MerrillNoiseMethod::MultiscaleRows,
        ..Settings::default()
    };
    assert!(settings.reconstruction.is_none());
    assert!(settings.multiscale_noise_selected());
    assert!(settings.reference_banding_selected());
    assert_eq!(settings.reference_rows_selected(), settings.row_correction);
    settings.monochrome.noise = 0;
    assert!(
        settings.multiscale_noise_selected(),
        "the reference amount must not disable the native method"
    );
    settings.merrill_banding.method = crate::render::MerrillBandingMethod::Directional;
    settings.monochrome.banding = 4;
    assert!(settings.directional_banding_selected());
    assert!(!settings.reference_banding_selected());
    assert!(!settings.reference_rows_selected());
    assert_eq!(
        settings.sensor_noise_controls().banding,
        crate::noise::Controls::default().banding
    );
    settings.merrill_noise_method = MerrillNoiseMethod::Reference;
    assert!(settings.directional_banding_selected());
    assert!(!settings.multiscale_noise_selected());
    settings.merrill_banding.enabled = false;
    assert!(!settings.directional_banding_selected());
    settings.merrill_banding.enabled = true;
    settings.merrill_noise_method = MerrillNoiseMethod::MultiscaleRows;
    settings.parameters.processing_sections.noise = false;
    assert!(!settings.multiscale_noise_selected());
    assert!(!settings.directional_banding_selected());
    assert!(!settings.reference_rows_selected());
    settings.parameters.processing_sections.noise = true;
    settings.merrill_banding.method = crate::render::MerrillBandingMethod::Reference;
    assert_eq!(settings.sensor_noise_controls().banding, 4);
}

#[test]
fn saturation_is_independent_of_tone_method_and_section_bypass() {
    let mut settings = Settings::default();
    settings.photographic.saturation_method = PhotographicMethod::Universal;
    settings.photographic.perceptual.saturation = 0.3;
    settings.saturation = 1.8;
    settings.tone.shadows = 0.4;
    let authored = settings.clone();
    assert!(settings.universal_saturation_active());
    assert_eq!(settings.reference_saturation(), 1.);
    assert_eq!(settings.active_tone_settings().tone.shadows, 0.4);
    settings.parameters.processing_sections.tone = false;
    let active = settings.processing_settings(crate::source::ProcessingFamily::Classic);
    assert!(active.universal_saturation_active());
    assert_eq!(active.tone, Default::default());
    drop(active);
    settings.parameters.processing_sections.tone = true;
    settings.parameters.processing_sections.saturation = false;
    let active = settings.processing_settings(crate::source::ProcessingFamily::Classic);
    assert!(!active.universal_saturation_active());
    assert_eq!(active.tone.shadows, 0.4);
    drop(active);
    settings.parameters.processing_sections.saturation = true;
    settings.photographic.saturation_method = PhotographicMethod::Reference;
    assert_eq!(settings.reference_saturation(), 1.8);
    assert_eq!(
        settings.photographic.perceptual,
        authored.photographic.perceptual
    );
    let decoded: Settings =
        serde_json::from_slice(&serde_json::to_vec(&settings).unwrap()).unwrap();
    assert_eq!(decoded, settings);
    let old: Settings = serde_json::from_str(
        r#"{"photographic":{"perceptual":{"enabled":true,"saturation":0.4}}}"#,
    )
    .unwrap();
    assert_eq!(
        old.photographic.saturation_method,
        PhotographicMethod::default()
    );
}

fn metadata() -> Metadata {
    let matrix = |dimensions, values| Matrix {
        encoding: MatrixEncoding::Float32,
        representation: "f64",
        dimensions,
        values,
    };
    let mut rows = [[1_f64; 13]; 2];
    rows[0][0] = 100.;
    rows[0][12] = 1.25;
    rows[1][0] = 400.;
    rows[1][12] = 2.75;
    let sliders: [[f64; 13]; 5] = std::array::from_fn(|r| {
        let mut row = [1.; 13];
        row[12] = [0.5, 0.75, 1., 1.25, 1.5][r];
        row
    });
    Metadata::synthetic(
        crate::source::ProcessingFamily::Merrill,
        [1, 1],
        [("ISO", "200"), ("APERTURE", "8"), ("SHUTTER", "0.01")]
            .map(|(k, v)| (k.into(), v.into()))
            .into(),
    )
    .calibrated(crate::source::Calibration {
        matrices: [
            ("WB", matrix(vec![3], vec![1.; 3])),
            ("ISONoiseSettings", matrix(vec![2, 13], rows.concat())),
            (
                "DenoisingSlidersStep",
                matrix(vec![5, 13], sliders.concat()),
            ),
            ("HistPercent", matrix(vec![1], vec![0.])),
            ("HistBitDepth", matrix(vec![1], vec![8.])),
            (
                "EstimatedISOreference",
                matrix(vec![1, 3], vec![0., 0., 1.]),
            ),
            (
                "Histogram",
                Matrix {
                    encoding: MatrixEncoding::Uint8,
                    representation: "u32",
                    dimensions: vec![3, 1],
                    values: vec![0.; 3],
                },
            ),
        ]
        .map(|(k, v)| (k.into(), v))
        .into(),
        lists: [(
            "WhiteBalanceGains".into(),
            PropertyList::new(vec![("Sunlight".into(), "WB".into())]).unwrap(),
        )]
        .into(),
        ..Default::default()
    })
}

#[test]
fn classic_auto_sharpening_matches_recipe_default_without_merrill_descriptors() {
    let mut metadata = metadata();
    metadata.record.family = crate::source::ProcessingFamily::Classic;
    metadata
        .record
        .properties
        .insert("CAMMODEL".into(), "SIGMA SD14".into());
    metadata.redescribe();
    metadata.calibration.matrices.clear();
    let mut settings = Settings::new("Sunlight", "Standard");
    settings.sharpen_amount = None;
    assert_eq!(settings.effective_sharpen_amount(&metadata).unwrap(), 1.);
    settings.reconstruction = None;
    assert_eq!(settings.effective_sharpen_amount(&metadata).unwrap(), 1.);
    for amount in [0., 0.75, 2.] {
        settings.sharpen_amount = Some(amount);
        assert_eq!(
            settings.effective_sharpen_amount(&metadata).unwrap(),
            amount
        );
    }
}

#[test]
fn merrill_color_auto_sharpening_uses_the_camera_base_and_monochrome_a_fixed_one() {
    let mut metadata = metadata();
    metadata
        .record
        .properties
        .insert("CAMMODEL".into(), "SIGMA DP2 Merrill".into());
    metadata.redescribe();
    let mut settings = Settings::new("Sunlight", "Standard");
    assert_eq!(settings.sharpen_amount, None);
    let camera_base = |settings: &Settings, metadata: &Metadata| {
        crate::noise::couplings(
            metadata,
            &settings.white_balance,
            settings.sensor_noise_controls(),
        )
        .unwrap()
        .sharpen_base
    };
    for choice in 0..=4 {
        settings.reconstruction = Some(crate::noise::Controls {
            chroma: choice,
            luminance: 4 - choice,
            texture: crate::noise::TextureControls {
                fine: choice as f32 / 2.,
                coarse_size: 2.,
                ..Default::default()
            },
            ..Default::default()
        });
        let base = camera_base(&settings, &metadata);
        assert_eq!(settings.effective_sharpen_amount(&metadata).unwrap(), base);
        settings.parameters.output_size = Some([9, 17]);
        settings.parameters.tiff_color_space = Some(TiffColorSpace::ProPhotoRgb);
        assert_eq!(
            settings.effective_sharpen_amount(&metadata).unwrap(),
            base,
            "export size does not change Auto"
        );
    }
    settings.reconstruction = None;
    // ISO 200 lies one third between the source knots, giving the base 1.75.
    assert_eq!(settings.effective_sharpen_amount(&metadata).unwrap(), 1.75);
    settings.sharpen_amount = Some(0.75);
    assert_eq!(settings.effective_sharpen_amount(&metadata).unwrap(), 0.75);
    settings.sharpen_amount = None;
    let mut zero = metadata.clone();
    let table = zero
        .calibration
        .matrices
        .get_mut("ISONoiseSettings")
        .unwrap();
    table.values[12] = -1.;
    table.values[25] = -2.;
    assert_eq!(settings.effective_sharpen_amount(&zero).unwrap(), 0.);
    settings.rendering = Rendering::Monochrome;
    assert_eq!(settings.effective_sharpen_amount(&metadata).unwrap(), 1.25);
    assert_eq!(
        crate::inspection::comparison_input(
            &settings,
            crate::source::ProcessingFamily::Merrill,
            "sharpen.rgb",
            None
        ),
        Some("monochrome.rgb")
    );
    settings.rendering = Rendering::Color;
    metadata.calibration.matrices.remove("Histogram");
    assert!(settings.effective_sharpen_amount(&metadata).is_err());
}

#[test]
fn automatic_manual_and_export_choices_round_trip_without_changing_numeric_recipes() {
    for amount in [None, Some(-1.), Some(0.), Some(0.75)] {
        for destination in [
            None,
            Some(TiffColorSpace::Srgb),
            Some(TiffColorSpace::AdobeRgb),
            Some(TiffColorSpace::ProPhotoRgb),
        ] {
            let mut settings = Settings::new("Sunlight", "Standard");
            settings.sharpen_amount = amount;
            let mut exported = settings.clone();
            exported.parameters.tiff_color_space = destination;
            let bytes = crate::sidecar::encode(&exported).unwrap();
            assert_eq!(
                crate::sidecar::decode(&bytes).unwrap(),
                settings,
                "an export's destination is not saved with the recipe"
            );
        }
    }
    let numeric =
        br#"{"format":"foveonic-editing","version":1,"settings":{"sharpen_amount":0.75}}"#;
    assert_eq!(
        crate::sidecar::decode(numeric).unwrap().sharpen_amount,
        Some(0.75)
    );
    let explicit_auto =
        br#"{"format":"foveonic-editing","version":1,"settings":{"sharpen_amount":null}}"#;
    assert_eq!(
        crate::sidecar::decode(explicit_auto)
            .unwrap()
            .sharpen_amount,
        None
    );
    for invalid in ["\"auto\"", "[]"] {
        let json = format!(
            r#"{{"format":"foveonic-editing","version":1,"settings":{{"sharpen_amount":{invalid}}}}}"#
        );
        assert!(crate::sidecar::decode(json.as_bytes()).is_err());
    }
    let unspecified = br#"{"format":"foveonic-editing","version":1,"settings":{}}"#;
    assert_eq!(
        crate::sidecar::decode(unspecified).unwrap().sharpen_amount,
        None
    );
    let manual_off =
        br#"{"format":"foveonic-editing","version":1,"settings":{"sharpen_amount":0}}"#;
    assert_eq!(
        crate::sidecar::decode(manual_off).unwrap().sharpen_amount,
        Some(0.)
    );
    let bypass =
        br#"{"format":"foveonic-editing","version":1,"settings":{"sharpening_enabled":false}}"#;
    let bypass = crate::sidecar::decode(bypass).unwrap();
    assert!(!bypass.sharpening_enabled);
    let saved: serde_json::Value =
        serde_json::from_slice(&crate::sidecar::encode(&bypass).unwrap()).unwrap();
    assert_eq!(saved["settings"]["sharpening_enabled"], false);
    assert!(saved["settings"].get("refinement_enabled").is_none());
    let settings = Settings::default();
    let mut edited = settings.clone();
    edited.sharpen_amount = Some(0.);
    assert_eq!(settings.changed_parameters(&edited), ["sharpen"]);
    edited = settings.clone();
    edited.parameters.tiff_color_space = Some(TiffColorSpace::ProPhotoRgb);
    assert_eq!(settings.changed_parameters(&edited), ["tiff-color-space"]);
}

#[test]
fn camera_validation_accepts_recorded_as_shot_and_ignores_inactive_choices() {
    let mut metadata = crate::source::Metadata::synthetic(
        crate::source::ProcessingFamily::Classic,
        [1, 1],
        [("CAMMODEL".into(), "SIGMA DP2".into())].into(),
    );
    let mut settings = Settings::new("", "Standard");
    settings.rendering = Rendering::Monochrome;
    assert!(
        settings.validate_for_camera(&metadata).is_ok(),
        "Classic mono WB is inactive"
    );
    settings.color_mode.clear();
    assert!(
        settings.validate_for_camera(&metadata).is_ok(),
        "Classic As Shot falls back to the camera's Standard mode"
    );
    metadata.record.family = crate::source::ProcessingFamily::Merrill;
    metadata
        .record
        .properties
        .insert("CAMMODEL".into(), "SIGMA DP2 Merrill".into());
    metadata.calibration.lists.insert(
        "WhiteBalanceGains".into(),
        crate::source::PropertyList::new(vec![("Sunlight".into(), "sun".into())]).unwrap(),
    );
    metadata.redescribe();
    assert!(
        settings.validate_for_camera(&metadata).is_err(),
        "Merrill mono uses WB, and this file recorded none"
    );
    settings.white_balance = "Sunlight".into();
    assert!(
        settings.validate_for_camera(&metadata).is_ok(),
        "Merrill mono color mode is inactive"
    );
}

#[test]
fn working_scale_is_transient_and_invalidates_active_rendering() {
    let full = Settings::new("Sunlight", "Standard");
    let mut fast = full.clone();
    fast.parameters.working_scale = Scale::new(2).unwrap();
    assert_eq!(full.changed_parameters(&fast), ["working-scale"]);
    assert_eq!(
        crate::sidecar::encode(&full).unwrap(),
        crate::sidecar::encode(&fast).unwrap()
    );
    assert_eq!(
        crate::sidecar::decode(&crate::sidecar::encode(&fast).unwrap())
            .unwrap()
            .parameters
            .working_scale,
        Scale::NATIVE
    );
}

#[test]
fn preview_region_is_transient_and_invalidates_only_regional_work() {
    let full = Settings::new("Sunlight", "Standard");
    let mut region = full.clone();
    region.parameters.preview_region = Some([100, 200, 500, 600]);
    assert_eq!(full.changed_parameters(&region), ["preview-region"]);
    assert_eq!(
        crate::sidecar::encode(&full).unwrap(),
        crate::sidecar::encode(&region).unwrap()
    );
}
#[test]
fn merrill_group_switches_keep_colordq_independent_of_detail() {
    let mut settings = super::Settings::new("Sunlight", "Standard");
    settings.reconstruction = Some(Default::default());
    assert!(settings.color_dq_selected());
    settings.reconstruction.as_mut().unwrap().detail_enabled = false;
    assert!(settings.color_dq_selected());
    assert!(settings.merrill_reconstruction().is_some());
    settings.reconstruction.as_mut().unwrap().noise_enabled = false;
    assert!(!settings.color_dq_selected());
    assert!(settings.merrill_reconstruction().is_none());
    settings.reconstruction.as_mut().unwrap().detail_enabled = true;
    assert!(!settings.color_dq_selected());
    assert!(settings.merrill_reconstruction().is_none());
    settings.reconstruction.as_mut().unwrap().texture.fine = 0.8;
    assert!(settings.merrill_reconstruction().is_some());
    settings.color_dq_gain = Some(0.7);
    assert!(settings.color_dq_selected());
}

#[test]
fn section_bypasses_resolve_to_neutral_and_preserve_stored_edits() {
    let mut settings = Settings::new("Shade", "Vivid");
    settings.exposure = 0.7;
    settings.saturation = 1.3;
    settings.tone.contrast = 0.4;
    settings.tonal_ranges.shadows = 0.5;
    settings.sharpen_amount = None;
    settings.tone_enabled = false;
    settings.sharpening_enabled = false;
    let saved = settings.clone();
    let effective = settings.processing_settings(crate::source::ProcessingFamily::Classic);
    assert_eq!(effective.exposure, 0.);
    assert_eq!(effective.saturation, 1.3);
    assert_eq!(effective.tone, ToneControls::default());
    assert!(effective.tonal_ranges.is_neutral());
    assert_eq!(effective.sharpen_amount, Some(0.));
    assert_eq!(effective.color_mode, "Vivid");
    assert_eq!(settings, saved);
    assert!(!settings.sharpen_selected());
    assert_eq!(
        crate::sidecar::decode(&crate::sidecar::encode(&settings).unwrap()).unwrap(),
        saved
    );
    settings.tone_enabled = true;
    settings.sharpening_enabled = true;
    assert!(matches!(
        settings.processing_settings(crate::source::ProcessingFamily::Classic),
        std::borrow::Cow::Borrowed(_)
    ));
    assert_eq!(settings.exposure, saved.exposure);
    assert_eq!(settings.sharpen_amount, None);
}

#[test]
fn color_editor_roundtrips_and_stays_separate_from_technical_dng_settings() {
    let mut settings = Settings::new("Sunlight", "Standard");
    settings.photographic.color_editor = crate::render::ColorEditorControls::from_lightness([
        0.2,
        (0.2 + 0.) * 0.5,
        0.,
        -0.3,
        0.,
        0.,
        (0. + 0.1) * 0.5,
        0.1,
    ]);
    settings.photographic.local_contrast = 0.4;
    settings.photographic.tone_method = super::PhotographicMethod::Universal;
    settings.tone.shadows = 0.3;
    settings.tone.highlights = -0.2;
    settings.parameters.working_scale = super::Scale::new(2).unwrap();
    settings.parameters.preview_region = Some([10, 10, 200, 200]);
    let stored = serde_json::to_value(&settings).unwrap();
    assert!(stored["photographic"]
        .get("monochrome_sensitivity")
        .is_none());
    assert_eq!(
        serde_json::from_value::<Settings>(stored)
            .unwrap()
            .photographic,
        settings.photographic
    );
    let dng = settings.dng_settings();
    assert_eq!(dng.photographic.color_editor, Default::default());
    assert_eq!(dng.photographic.local_contrast, 0.);
    assert_eq!(dng.tone.shadows, 0.);
    assert_eq!(dng.tone.highlights, 0.);
    assert_eq!(settings.tone.shadows, 0.3);
    assert_eq!(settings.tone.highlights, -0.2);
    assert_eq!(dng.parameters.working_scale, super::Scale::NATIVE);
    assert!(dng.parameters.preview_region.is_none());
}

#[test]
fn batch_section_exclusions_leave_authored_sidecars_and_values_unchanged() {
    let mut settings = Settings::new("Sunlight", "Vivid");
    settings.exposure = 0.5;
    settings.tonal_ranges.shadows = 0.4;
    settings.photographic.local_contrast = 0.6;
    settings.photographic.color_editor.bands[3].lightness = 0.8;
    settings.photographic.sharpening.method = PhotographicMethod::Universal;
    settings.photographic.sharpening.amount = 1.2;
    settings.reconstruction = Some(Default::default());
    let authored = serde_json::to_vec(&settings).unwrap();
    settings.parameters.processing_sections = ProcessingSections {
        tone: false,
        saturation: false,
        color_editor: false,
        noise: false,
        detail: false,
        sharpening: false,
        corrections: false,
    };
    let effective = settings.processing_settings(crate::source::ProcessingFamily::Classic);
    assert!(!effective.tone_enabled && !effective.sharpening_enabled);
    assert_eq!(effective.exposure, 0.);
    assert!(effective.tonal_ranges.is_neutral());
    assert_eq!(effective.photographic.local_contrast, 0.);
    assert_eq!(effective.photographic.sharpening.amount, 0.);
    assert!(!effective.reconstruction.unwrap().noise_enabled);
    assert!(!effective.reconstruction.unwrap().detail_enabled);
    assert!(!effective.monochrome.detail_enabled);
    assert!(effective.repair.is_none());
    assert!(!effective.despeckle && !effective.highlight_restoration);
    assert_eq!(serde_json::to_vec(&settings).unwrap(), authored);
    assert_eq!(settings.exposure, 0.5);
    assert_eq!(settings.photographic.sharpening.amount, 1.2);
}

#[test]
fn color_editor_bypass_is_independent_and_retains_authored_values() {
    let mut settings = Settings::new("Sunlight", "Standard");
    settings.photographic.color_editor.bands[0].hue = 0.5;
    settings.tone_enabled = false;
    let effective = settings.processing_settings(crate::source::ProcessingFamily::Classic);
    assert!(effective.color_editor_enabled);
    assert_eq!(
        effective.photographic.color_editor,
        settings.photographic.color_editor
    );
    settings.parameters.processing_sections.color_editor = false;
    let effective = settings.processing_settings(crate::source::ProcessingFamily::Classic);
    assert!(!effective.color_editor_enabled);
    assert_eq!(
        effective.photographic.color_editor,
        settings.photographic.color_editor
    );
    settings.parameters.processing_sections = Default::default();
    settings.tone_enabled = true;
    settings.color_editor_enabled = false;
    let stored = serde_json::to_value(&settings).unwrap();
    let restored: Settings = serde_json::from_value(stored).unwrap();
    assert!(!restored.color_editor_enabled && restored.tone_enabled);
    assert_eq!(
        restored.photographic.color_editor,
        settings.photographic.color_editor
    );
    assert!(
        serde_json::from_str::<Settings>("{}")
            .unwrap()
            .color_editor_enabled
    );
}

#[test]
fn merrill_speckles_follow_noise_scope_and_validate_controls() {
    use crate::source::ProcessingFamily;
    let mut s = Settings::default();
    let original = s.clone();
    s.parameters.processing_sections.corrections = false;
    assert!(s.processing_settings(ProcessingFamily::Merrill).despeckle);
    assert!(!s.processing_settings(ProcessingFamily::Classic).despeckle);
    s.parameters.processing_sections.noise = false;
    assert!(!s.processing_settings(ProcessingFamily::Merrill).despeckle);
    assert!(s.despeckle);
    for threshold in [0., f32::NAN, 5.] {
        s.merrill_speckles.threshold = threshold;
        assert!(s.validate_values().is_err());
    }
    s = original;
    for size in [0, 2, 4, 9] {
        s.merrill_speckles.size = size;
        assert!(s.validate_values().is_err());
    }
}

#[test]
fn saturation_protection_round_trips_and_survives_global_bypass_for_color_range() {
    assert!(
        serde_json::from_str::<Settings>("{}")
            .unwrap()
            .prevent_color_clipping
    );
    let mut settings = Settings::new("Sunlight", "Standard");
    settings.prevent_color_clipping = false;
    settings.photographic.perceptual.saturation = 2.;
    settings.photographic.perceptual.bands[2].saturation = 2.;
    settings.photographic.color_editor.master.saturation = 2.;
    settings
        .photographic
        .color_editor
        .advanced
        .push(crate::render::AdvancedColorRange::default());
    settings.validate_values().unwrap();
    let loaded = crate::sidecar::decode(&crate::sidecar::encode(&settings).unwrap()).unwrap();
    assert!(!loaded.prevent_color_clipping);
    settings.saturation_enabled = false;
    let effective = settings.processing_settings(crate::source::ProcessingFamily::Merrill);
    assert!(!effective.prevent_color_clipping);
    assert!(effective.color_editor_active());
    assert!(!settings.dng_settings().prevent_color_clipping);
}

#[test]
fn auto_exposure_defaults_resolve_each_photos_compensation_without_saving_the_result() {
    use crate::source::ProcessingFamily;
    let mut authored = Settings::new("Sunlight", "Standard");
    authored.exposure = 1.75;
    authored.exposure_auto = true;
    let saved = crate::sidecar::encode(&authored).unwrap();
    let loaded = crate::sidecar::decode(&saved).unwrap();
    assert!(loaded.exposure_auto);
    assert_eq!(loaded.exposure, 1.75);
    for family in [
        ProcessingFamily::Merrill,
        ProcessingFamily::Classic,
        ProcessingFamily::Quattro,
    ] {
        let recipe = Settings {
            exposure: loaded.exposure,
            exposure_auto: loaded.exposure_auto,
            ..Settings::new("Sunlight", "Standard")
        };
        for (compensation, expected) in [("1.3", -1.3), ("-0.7", 0.7), ("0", 0.)] {
            let mut metadata = metadata();
            metadata
                .record
                .properties
                .insert("EXPCOMP".into(), compensation.into());
            metadata.redescribe();
            let effective = recipe.resolved_exposure(&metadata);
            assert_eq!(effective.exposure, expected);
            assert!(!effective.exposure_auto);
            assert_eq!(effective.resolved_exposure(&metadata).exposure, expected);
            let mut bypass = recipe.clone();
            bypass.parameters.processing_sections.tone = false;
            let resolved = bypass.resolved_exposure(&metadata);
            assert_eq!(resolved.processing_settings(family).exposure, 0.);
        }
        assert_eq!(recipe.exposure, 1.75);
        assert!(recipe.exposure_auto);
    }
    assert!(
        !serde_json::from_str::<Settings>("{}")
            .unwrap()
            .exposure_auto
    );
}

#[test]
fn auto_exposure_uses_finite_capture_compensation_and_neutral_missing_metadata() {
    let mut m = metadata();
    let mut settings = Settings::new("Sunlight", "Standard");
    settings.exposure_auto = true;
    settings.exposure = 2.;
    for value in ["", "bad", "NaN", "inf", "1000", "-1000"] {
        m.record.properties.insert("EXPCOMP".into(), value.into());
        m.redescribe();
        assert_eq!(
            crate::source::AutoExposureCompensation::Both.inverse(
                crate::source::CaptureExposureCompensation::from_properties(&m.record.properties)
            ),
            None
        );
        assert_eq!(settings.resolved_exposure(&m).exposure, 0.);
    }
    m.record
        .properties
        .insert("EXIF_EXPOSURE_BIAS".into(), " 0.5 ".into());
    m.redescribe();
    assert_eq!(settings.resolved_exposure(&m).exposure, -0.5);
    m.record.properties.insert("EXPCOMP".into(), "0".into());
    m.redescribe();
    m.record.properties.insert("EXPNET".into(), "+1.00".into());
    m.redescribe();
    assert_eq!(
        settings.resolved_exposure(&m).exposure,
        -1.,
        "net bracketing must take precedence over the exposure dial"
    );
    settings.exposure_auto = false;
    assert_eq!(settings.resolved_exposure(&m).exposure, 2.);
}

#[test]
fn auto_exposure_component_selection_is_exclusive_saved_and_used_by_defaults() {
    use crate::render::{
        AutoExposureCompensation::{Both, Bracket, Dial},
        RecipeDefaults,
    };
    use crate::source::{CaptureExposureCompensation, ProcessingFamily};
    let mut metadata = metadata();
    metadata.record.properties.extend([
        ("EXPCOMP".into(), "+0.50".into()),
        ("EXPNET".into(), "+1.50".into()),
        ("BRACKET".into(), "3 of 3".into()),
    ]);
    metadata.redescribe();
    let values = metadata.record.choices.exposure_compensation;
    assert_eq!(
        values,
        CaptureExposureCompensation {
            dial: Some(0.5),
            bracket: Some(1.),
            net: Some(1.5)
        }
    );
    for (choice, expected) in [(Bracket, -1.), (Dial, -0.5), (Both, -1.5)] {
        let mut settings = Settings::new("Sunlight", "Standard");
        settings.exposure_auto = true;
        settings.exposure_auto_compensation = choice;
        settings.exposure = 1.75;
        let restored = crate::sidecar::decode(&crate::sidecar::encode(&settings).unwrap()).unwrap();
        assert_eq!(restored.exposure_auto_compensation, choice);
        let mut defaults = RecipeDefaults::default();
        let tone = crate::render::controls::entries(&restored, ProcessingFamily::Merrill)
            .into_iter()
            .filter(|(id, _)| id.starts_with("/exposure"))
            .collect();
        defaults.0.insert(ProcessingFamily::Merrill, tone);
        let applied = defaults.open(None, &metadata.record).unwrap().0;
        assert_eq!(applied.resolved_exposure(&metadata).exposure, expected);
        assert!(applied.exposure_auto);
        assert_eq!(applied.exposure, 1.75);
    }
    metadata.record.properties.remove("EXPNET");
    metadata.redescribe();
    let unknown = CaptureExposureCompensation::from_properties(&metadata.record.properties);
    assert_eq!(Dial.inverse(unknown), Some(-0.5));
    assert_eq!(Bracket.inverse(unknown), None);
    assert_eq!(Both.inverse(unknown), None);
    metadata.record.properties.remove("BRACKET");
    metadata.redescribe();
    let unbracketed = CaptureExposureCompensation::from_properties(&metadata.record.properties);
    assert_eq!(Bracket.inverse(unbracketed), Some(0.));
    assert_eq!(Both.inverse(unbracketed), Some(-0.5));
    assert_eq!(Settings::default().exposure_auto_compensation, Both);
}

#[test]
fn corrections_bypass_is_saved_and_preserves_noise_and_authored_values() {
    use crate::source::ProcessingFamily;
    let mut settings = Settings {
        corrections_enabled: false,
        ..Default::default()
    };
    settings.dehaze.amount = 25.;
    settings.dehaze.shadow = None;
    let original = settings.clone();
    assert!(!settings.dehaze_active() && !settings.dehaze_auto());
    for family in [
        ProcessingFamily::Classic,
        ProcessingFamily::Merrill,
        ProcessingFamily::Quattro,
    ] {
        let effective = settings.processing_settings(family);
        assert!(!effective.parameters.processing_sections.corrections);
        assert_eq!(effective.dehaze.amount, 0.);
        assert!(!effective.highlight_restoration);
        assert!(effective.repair.is_none());
        assert_eq!(effective.despeckle, family == ProcessingFamily::Merrill);
        assert_eq!(settings, original);
    }
    let restored = crate::sidecar::decode(&crate::sidecar::encode(&settings).unwrap()).unwrap();
    assert_eq!(restored, settings);
    assert!(
        serde_json::from_str::<Settings>("{}")
            .unwrap()
            .corrections_enabled
    );
    settings.corrections_enabled = true;
    assert_eq!(
        settings
            .processing_settings(ProcessingFamily::Merrill)
            .dehaze
            .amount,
        25.
    );
}

#[test]
fn quattro_as_shot_waits_for_recorded_white_balance_and_keeps_explicit_choices() {
    use crate::source::PropertyList;
    let mut metadata = Metadata::synthetic(
        crate::source::ProcessingFamily::Quattro,
        [5888, 3672],
        [
            ("CAMMODEL".into(), "SIGMA dp2 Quattro".into()),
            ("WB_DESC".into(), "Auto".into()),
            ("CM_DESC".into(), "Standard".into()),
        ]
        .into(),
    )
    .calibrated(crate::source::Calibration {
        processing_version: Some([3, 1, 2, 0]),
        lists: [(
            "ColorModeCompensations".into(),
            PropertyList::new(vec![("Standard".into(), "standard".into())]).unwrap(),
        )]
        .into(),
        ..Default::default()
    });
    let family = crate::render::family_of(&metadata).unwrap();
    let mut settings = Settings::new(crate::render::AS_SHOT, crate::render::AS_SHOT);
    family.normalize(&mut settings);
    assert!(settings.white_balance.is_empty());
    // No recorded white-balance preset: As Shot cannot render, and the request is unchanged.
    assert_eq!(
        settings.with_camera_choices(&metadata).white_balance,
        crate::render::AS_SHOT
    );
    assert!(settings.validate_for_camera(&metadata).is_err());
    metadata.calibration.lists.insert(
        "WhiteBalanceGains".into(),
        PropertyList::new(vec![("Auto".into(), "auto_gain".into())]).unwrap(),
    );
    metadata.redescribe();
    let resolved = settings.with_camera_choices(&metadata);
    assert_eq!(resolved.white_balance, "Auto");
    assert_eq!(resolved.color_mode, "Standard");
    assert!(settings.white_balance.is_empty() && settings.color_mode.is_empty());
    settings.white_balance = "Shade".into();
    settings.color_mode = "Vivid".into();
    family.normalize(&mut settings);
    let resolved = settings.with_camera_choices(&metadata);
    assert_eq!(resolved.white_balance, "Shade");
    assert_eq!(resolved.color_mode, "Vivid");
}

#[test]
fn a_dng_under_universal_saturation_keeps_no_saved_reference_amount() {
    let mut settings = Settings::new("Daylight", "Standard");
    settings.saturation = 0.5;
    assert_eq!(settings.dng_settings().reference_saturation(), 0.5);
    settings.photographic.saturation_method = PhotographicMethod::Universal;
    assert_eq!(settings.reference_saturation(), 1.);
    assert_eq!(settings.dng_settings().reference_saturation(), 1.);
}
