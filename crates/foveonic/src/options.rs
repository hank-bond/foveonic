//! Shares photographic CLI option parsing between conversion and the completed-processing profiler.

use foveonic::{
    profile::Mode,
    render::{camera_settings, controls, Settings},
    source::Result,
};
use std::{ffi::OsString, path::PathBuf};

/// Apply command-line options on top of `settings`. Each option is a control
/// from the engine's table, which checks its value. Camera choices are checked
/// against the camera in `parse_settings_for_camera`. `noise_defaults` fills
/// the noise controls a flag edits when `settings` has none.
pub(crate) fn parse_settings(
    args: &[OsString],
    mut settings: Settings,
    noise_defaults: foveonic::noise::Controls,
) -> Result<(Settings, Vec<PathBuf>, Mode)> {
    let mut paths = Vec::new();
    let mut profiling = Mode::Off;
    let mut args = args.iter().cloned();
    while let Some(arg) = args.next() {
        let Some(flag) = arg.to_str().filter(|arg| arg.starts_with("--")) else {
            paths.push(arg.into());
            continue;
        };
        let mut value = |flag: &str| -> Result<String> {
            args.next()
                .ok_or_else(|| format!("missing value for {flag}"))?
                .into_string()
                .map_err(|_| "setting must be UTF-8".into())
        };
        if flag == "--profile" {
            profiling = value(flag)?.parse()?;
            continue;
        }
        let found = controls::lookup(flag).ok_or_else(|| format!("unknown option {flag}"))?;
        let value = if found.takes_value() {
            Some(value(flag)?)
        } else {
            None
        };
        found.control.apply(
            &mut settings,
            found.negated,
            value.as_deref(),
            noise_defaults,
        )?;
    }
    settings.validate_values()?;
    Ok((settings, paths, profiling))
}

/// Start from the photograph's camera defaults, as the app does, then apply the options.
pub(crate) fn parse_settings_for_camera(
    args: &[OsString],
    metadata: &foveonic::source::Metadata,
) -> Result<(Settings, Vec<PathBuf>, Mode)> {
    let family = foveonic::render::family_of(metadata)?;
    // Only Classic, whose noise controls stay at their defaults, stores off as
    // no controls. Merrill restores missing controls to its defaults and Quattro
    // reads them from the file, so there the flag would quietly change nothing.
    if family.noise_adjustable() && args.iter().any(|arg| arg == "--no-reconstruction") {
        return Err(format!(
            "--no-reconstruction is for Classic cameras. {} uses --no-noise and --no-detail-restoration",
            family.name()
        )
        .into());
    }
    // A Quattro recipe leaves noise to the file's recorded controls, which an edit starts from.
    let noise = family.default_noise_controls_for_metadata(metadata)?;
    // Options may choose the rendering, which selects the camera's defaults.
    let (chosen, _, _) = parse_settings(args, camera_settings(&metadata.record, None)?, noise)?;
    let parsed = parse_settings(
        args,
        camera_settings(&metadata.record, Some(chosen.rendering))?,
        noise,
    )?;
    // Reject a choice this camera cannot render before any rendering starts.
    parsed.0.validate_for_camera(metadata)?;
    Ok(parsed)
}

/// Parse onto default settings, before any photograph's camera is known.
pub(crate) fn parse_args(
    args: impl IntoIterator<Item = OsString>,
) -> Result<(Settings, Vec<PathBuf>, Mode)> {
    let args: Vec<_> = args.into_iter().collect();
    parse_settings(&args, Settings::default(), Default::default())
}

#[cfg(test)]
mod tests {
    use foveonic::render::{
        ColorFieldApproach, HighlightMode, MerrillBandingMethod, MerrillNoiseMethod, Rendering,
    };

    /// Made-up metadata of a camera offering Sunlight and Shade, and Standard
    /// and Vivid, which recorded Sunlight and `mode`.
    fn camera(
        family: foveonic::source::ProcessingFamily,
        model: &str,
        mode: &str,
    ) -> foveonic::source::Metadata {
        let list = |names: [&str; 2]| {
            foveonic::source::PropertyList::new(
                names.map(|name| (name.into(), name.into())).to_vec(),
            )
            .unwrap()
        };
        foveonic::source::Metadata::synthetic(
            family,
            [1, 1],
            [
                ("CAMMODEL".into(), model.into()),
                ("WB_DESC".into(), "Sunlight".into()),
                ("CM_DESC".into(), mode.into()),
            ]
            .into(),
        )
        .calibrated(foveonic::source::Calibration {
            lists: [
                ("WhiteBalanceGains".into(), list(["Sunlight", "Shade"])),
                ("ColorModeCompensations".into(), list(["Standard", "Vivid"])),
            ]
            .into(),
            ..Default::default()
        })
    }

    #[test]
    fn noise_and_detail_turn_off_the_way_each_family_stores_off() {
        let parse = |metadata: &foveonic::source::Metadata, args: &[&str]| {
            let args: Vec<OsString> = args.iter().map(OsString::from).collect();
            parse_settings_for_camera(&args, metadata).map(|parsed| parsed.0)
        };
        let classic = camera(
            foveonic::source::ProcessingFamily::Classic,
            "SIGMA DP2",
            "Standard",
        );
        assert!(parse(&classic, &[]).unwrap().reconstruction.is_some());
        assert_eq!(
            parse(&classic, &["--no-reconstruction"])
                .unwrap()
                .reconstruction,
            None
        );
        let merrill = camera(
            foveonic::source::ProcessingFamily::Merrill,
            "SIGMA DP2 Merrill",
            "Standard",
        );
        let error = parse(&merrill, &["--no-reconstruction"])
            .unwrap_err()
            .to_string();
        assert!(error.contains("--no-noise"), "{error}");
        let off = parse(&merrill, &["--no-noise", "--no-detail-restoration"])
            .unwrap()
            .reconstruction
            .unwrap();
        assert!(!off.noise_enabled && !off.detail_enabled);
    }

    #[test]
    fn command_line_starts_from_the_camera_defaults_the_app_uses() {
        let metadata = camera(
            foveonic::source::ProcessingFamily::Merrill,
            "SIGMA DP2 Merrill",
            "Monochrome",
        );
        let parse = |args: &[&str]| {
            let args: Vec<OsString> = args.iter().map(OsString::from).collect();
            parse_settings_for_camera(&args, &metadata).unwrap().0
        };
        let camera = foveonic::render::camera_settings(&metadata.record, None).unwrap();
        let defaults = parse(&[]);
        assert_eq!(defaults, camera);
        assert_eq!(defaults.rendering, Rendering::Monochrome);
        assert!(defaults.reconstruction.is_some(), "Merrill noise reduction");
        assert_eq!(defaults.white_balance, foveonic::render::AS_SHOT);
        let color = parse(&["--rendering", "color", "--wb", "Shade"]);
        assert_eq!(
            color,
            Settings {
                white_balance: "Shade".into(),
                ..foveonic::render::camera_settings(&metadata.record, Some(Rendering::Color))
                    .unwrap()
            }
        );
    }

    /// A choice the camera does not offer would fail partway through the
    /// render, so the command line refuses it first, naming the field and camera.
    #[test]
    fn a_choice_the_camera_does_not_offer_is_refused_before_rendering() {
        let metadata = camera(
            foveonic::source::ProcessingFamily::Merrill,
            "SIGMA DP2 Merrill",
            "Standard",
        );
        let parse = |args: &[&str]| {
            let args: Vec<OsString> = args.iter().map(OsString::from).collect();
            parse_settings_for_camera(&args, &metadata).map(|parsed| parsed.0)
        };
        assert_eq!(
            parse(&["--wb", "AutoLSP"]).unwrap_err().to_string(),
            "white balance AutoLSP is not available on the SIGMA DP2 Merrill"
        );
        assert_eq!(parse(&["--wb", "Shade"]).unwrap().white_balance, "Shade");
    }

    #[test]
    fn a_quattro_noise_edit_keeps_the_files_other_noise_controls() {
        let metadata = camera(
            foveonic::source::ProcessingFamily::Quattro,
            "SIGMA dp2 Quattro",
            "Standard",
        );
        let recorded = foveonic::render::family_of(&metadata)
            .unwrap()
            .default_noise_controls_for_metadata(&metadata)
            .unwrap();
        let args: Vec<OsString> = ["--chroma-noise", "3"].map(OsString::from).to_vec();
        let edited = parse_settings_for_camera(&args, &metadata)
            .unwrap()
            .0
            .reconstruction
            .unwrap();
        assert_eq!(
            edited,
            foveonic::noise::Controls {
                chroma: 3,
                ..recorded
            }
        );
        assert_ne!(recorded.detail, foveonic::noise::Controls::default().detail);
    }

    #[test]
    fn explicit_noop_preserves_seeded_settings() {
        let mut initial = foveonic::render::Settings::new("Sunlight", "Standard");
        initial.reconstruction = Some(Default::default());
        let (actual, _, _) = parse_settings(
            &["--exposure", "0"].map(std::ffi::OsString::from),
            initial.clone(),
            Default::default(),
        )
        .unwrap();
        assert_eq!(actual, initial);
    }
    #[test]
    fn dehaze_cli_preserves_auto_and_manual_shadow_tones() {
        let parse = |args: &[&str]| {
            parse_args(
                ["--wb", "Sunlight", "--mode", "Standard"]
                    .into_iter()
                    .chain(args.iter().copied())
                    .map(std::ffi::OsString::from),
            )
        };
        let (manual, _, _) = parse(&["--dehaze", "35"]).unwrap();
        assert_eq!(manual.dehaze.amount, 35.);
        assert_eq!(
            manual.dehaze.shadow,
            foveonic::render::DehazeControls::default().shadow
        );
        let (auto, _, _) = parse(&["--dehaze", "35", "--haze-color", "auto"]).unwrap();
        assert!(auto.dehaze.shadow.is_none());
        let (manual, _, _) = parse(&["--dehaze", "-50", "--haze-color", "0.08,0.1,0.12"]).unwrap();
        assert_eq!(manual.dehaze.shadow, Some([0.08, 0.1, 0.12]));
        let (auto, _, _) =
            parse(&["--haze-color", "0.08,0.1,0.12", "--haze-color", "auto"]).unwrap();
        assert_eq!(auto.dehaze.shadow, None);
        assert!(parse(&["--dehaze", "101"]).is_err());
        assert!(parse(&["--haze-color", "0,0,0"]).is_err());
        assert!(parse(&["--haze-color", "0.1,0.2"]).is_err());
    }
    #[test]
    fn base_response_is_an_independent_saved_choice() {
        let (settings, _, _) = parse_args(
            [
                "--base-response",
                "natural",
                "--wb",
                "Sunlight",
                "--mode",
                "Standard",
            ]
            .into_iter()
            .map(std::ffi::OsString::from),
        )
        .unwrap();
        assert_eq!(
            settings.photographic.base_response,
            foveonic::render::BaseResponse::Natural
        );
        assert_eq!(settings.exposure, 0.);
        assert!(settings.tonal_ranges.is_neutral());
        assert!(parse_args(
            ["--base-response", "unknown"]
                .into_iter()
                .map(std::ffi::OsString::from),
        )
        .is_err());
    }

    use super::*;

    #[test]
    fn saturation_method_and_tonal_amounts_are_independent_of_tone() {
        let args = [
            "--wb",
            "Sunlight",
            "--mode",
            "Standard",
            "--saturation-method",
            "universal",
            "--universal-saturation",
            "0.4",
            "--saturation-contrast",
            "-0.2",
            "--saturation-shadows",
            "-0.3",
            "--saturation-midtones",
            "0.1",
            "--saturation-highlights",
            "-0.5",
        ];
        let (s, _, _) = parse_args(args.into_iter().map(OsString::from)).unwrap();
        assert_eq!(
            s.photographic.tone_method,
            foveonic::render::PhotographicMethod::Reference
        );
        assert!(s.universal_saturation());
        assert_eq!(s.photographic.perceptual.saturation, 0.4);
        assert_eq!(s.photographic.perceptual.contrast, -0.2);
        assert_eq!(
            s.photographic.perceptual.bands.map(|b| b.saturation),
            [-0.3, 0.1, -0.5]
        );
        for flag in [
            "--universal-saturation",
            "--saturation-contrast",
            "--saturation-shadows",
            "--saturation-midtones",
            "--saturation-highlights",
        ] {
            let upper = if flag == "--saturation-contrast" {
                "1.01"
            } else {
                "2.01"
            };
            for invalid in [upper, "-1.01", "NaN"] {
                assert!(parse_args(
                    ["--wb", "Sunlight", "--mode", "Standard", flag, invalid]
                        .into_iter()
                        .map(OsString::from)
                )
                .is_err());
            }
        }
    }

    #[test]
    fn merrill_banding_method_selects_and_enables_method() {
        for (value, method) in [
            ("reference", MerrillBandingMethod::Reference),
            ("directional", MerrillBandingMethod::Directional),
        ] {
            let (settings, _, _) = parse_args(
                [
                    "--wb",
                    "Sunlight",
                    "--mode",
                    "Standard",
                    "--merrill-banding-method",
                    value,
                ]
                .into_iter()
                .map(OsString::from),
            )
            .unwrap();
            assert!(settings.merrill_banding.enabled);
            assert_eq!(settings.merrill_banding.method, method);
        }
        let mut initial = Settings::new("Sunlight", "Standard");
        initial.merrill_banding.enabled = false;
        initial.merrill_banding.rows.bands[0].strength = 0.5;
        let (selected, _, _) = parse_settings(
            &["--merrill-banding-method", "directional"].map(OsString::from),
            initial,
            Default::default(),
        )
        .unwrap();
        assert!(selected.merrill_banding.enabled);
        assert_eq!(selected.merrill_banding.rows.bands[0].strength, 0.5);
        for args in [
            vec!["--merrill-banding-method"],
            vec!["--merrill-banding-method", "invalid"],
        ] {
            assert!(parse_args(
                ["--wb", "Sunlight", "--mode", "Standard"]
                    .into_iter()
                    .chain(args)
                    .map(OsString::from)
            )
            .is_err());
        }
    }

    #[test]
    fn merrill_noise_method_selects_both_shield_choices_and_preserves_noise_strength() {
        for (value, method) in [
            ("reference", MerrillNoiseMethod::Reference),
            ("rows", MerrillNoiseMethod::MultiscaleRows),
            ("rows-columns", MerrillNoiseMethod::MultiscaleRowsAndColumns),
        ] {
            let (settings, _, _) = parse_args(
                [
                    "--wb",
                    "Sunlight",
                    "--mode",
                    "Standard",
                    "--chroma-noise",
                    "3",
                    "--merrill-noise-method",
                    value,
                ]
                .into_iter()
                .map(OsString::from),
            )
            .unwrap();
            assert_eq!(settings.merrill_noise_method, method);
            assert_eq!(settings.reconstruction.unwrap().chroma, 3);
            assert!(settings.reconstruction.unwrap().noise_enabled);
            let (method_only, _, _) = parse_args(
                [
                    "--wb",
                    "Sunlight",
                    "--mode",
                    "Standard",
                    "--merrill-noise-method",
                    value,
                ]
                .into_iter()
                .map(OsString::from),
            )
            .unwrap();
            assert!(method_only.reconstruction.unwrap().noise_enabled);
        }
        for args in [
            vec!["--merrill-noise-method"],
            vec!["--merrill-noise-method", "invalid"],
        ] {
            assert!(parse_args(
                ["--wb", "Sunlight", "--mode", "Standard"]
                    .into_iter()
                    .chain(args)
                    .map(OsString::from)
            )
            .is_err());
        }
    }

    #[test]
    fn three_highlight_presets_select_shared_color_field_configurations() {
        for (name, mode, approach) in [
            (
                "classic",
                HighlightMode::Classic,
                ColorFieldApproach::Faithful,
            ),
            (
                "color-field-local",
                HighlightMode::ColorField,
                ColorFieldApproach::LocalGradient,
            ),
            (
                "color-field-global",
                HighlightMode::ColorField,
                ColorFieldApproach::Faithful,
            ),
        ] {
            let (settings, _, _) = parse_args(
                [
                    "--wb",
                    "Sunlight",
                    "--mode",
                    "Standard",
                    "--highlight-mode",
                    name,
                ]
                .into_iter()
                .map(OsString::from),
            )
            .unwrap();
            assert_eq!(settings.highlight_mode, mode);
            assert_eq!(settings.color_field.approach, approach);
            assert!(settings.highlight_restoration);
            assert_eq!(settings.highlight_threshold_ev, None);
        }
    }

    #[test]
    fn color_field_cli_bounds_selectivity_and_preserves_strength_across_methods() {
        for value in ["auto", "-0.001", "1.001", "NaN", "inf"] {
            assert!(
                parse_args(
                    [
                        "--wb",
                        "Sunlight",
                        "--mode",
                        "Standard",
                        "--color-field-selectivity",
                        value
                    ]
                    .into_iter()
                    .map(OsString::from)
                )
                .is_err(),
                "{value}"
            );
        }
        for method in ["classic", "color-field-local", "color-field-global"] {
            for (value, expected) in [("0", 0.), ("0.5", 0.5), ("1", 1.)] {
                let (s, _, _) = parse_args(
                    [
                        "--wb",
                        "Sunlight",
                        "--mode",
                        "Standard",
                        "--color-field-selectivity",
                        value,
                        "--highlight-mode",
                        method,
                    ]
                    .into_iter()
                    .map(OsString::from),
                )
                .unwrap();
                assert_eq!(s.color_field.selectivity, expected);
            }
        }
        for flag in [
            "--color-field-restraint",
            "--color-field-cutoff",
            "--color-field-donation",
            "--color-field-agreement",
            "--color-field-boundary",
            "--color-field-area",
            "--color-field-approach",
        ] {
            assert!(parse_args(
                ["--wb", "Sunlight", "--mode", "Standard", flag, "1"]
                    .into_iter()
                    .map(OsString::from)
            )
            .is_err());
        }
    }

    #[test]
    fn color_field_cli_selects_shared_controls_without_changing_classic_threshold() {
        let args = [
            "--wb",
            "Sunlight",
            "--mode",
            "Standard",
            "--highlight-mode",
            "color-field-global",
            "--highlight-threshold",
            "1.25",
            "--color-field-selectivity",
            "0.5",
        ];
        let (s, paths, _) = parse_args(args.into_iter().map(OsString::from)).unwrap();
        assert!(paths.is_empty());
        assert_eq!(s.highlight_mode, HighlightMode::ColorField);
        assert_eq!(s.highlight_threshold_ev, Some(1.25));
        assert_eq!(s.color_field.selectivity, 0.5);
        assert_eq!(s.color_field.approach, ColorFieldApproach::Faithful);
        assert!(parse_args(
            [
                "--wb",
                "Sunlight",
                "--mode",
                "Standard",
                "--color-field-donation",
                "2"
            ]
            .into_iter()
            .map(OsString::from)
        )
        .is_err());
    }
    #[test]
    fn texture_cli_preserves_amounts_sizes_and_validates_ranges() {
        let parse = |args: &[&str]| {
            parse_args(
                ["--wb", "Sunlight", "--mode", "Standard"]
                    .into_iter()
                    .map(OsString::from)
                    .chain(args.iter().map(OsString::from)),
            )
        };
        let (s, _, _) = parse(&[
            "--fine-detail",
            "0.8",
            "--coarse-detail",
            "0.2",
            "--fine-size",
            "0.75",
            "--coarse-size",
            "1.8",
        ])
        .unwrap();
        let c = s.reconstruction.unwrap();
        assert_eq!(c.texture.fine, 0.8);
        assert_eq!(c.texture.coarse, 0.2);
        assert_eq!(c.texture.fine_size, 0.75);
        assert_eq!(c.texture.coarse_size, 1.8);
        assert_eq!(c.detail, foveonic::noise::Controls::default().detail);
        let (maximum, _, _) = parse(&["--fine-detail", "3", "--coarse-detail", "3"]).unwrap();
        let maximum = maximum.reconstruction.unwrap().texture;
        assert_eq!((maximum.fine, maximum.coarse), (3., 3.));
        assert!(parse(&["--fine-detail", "3.01"]).is_err());
        assert!(parse(&["--coarse-detail", "3.01"]).is_err());
        assert!(parse(&["--fine-detail", "NaN"]).is_err());
        assert!(parse(&["--coarse-detail", "-0.1"]).is_err());
        assert!(parse(&["--fine-size", "0.49"]).is_err());
        assert!(parse(&["--coarse-size", "2.01"]).is_err());
        assert!(parse(&["--reconstruction-method", "other"]).is_err());
    }
}

#[cfg(test)]
mod saturation_policy_tests {
    #[test]
    fn cli_accepts_extended_amounts_and_one_shared_policy_without_selecting_reference_or_tone() {
        let parse = |flags: &[&str]| {
            super::parse_args(
                ["--wb", "Sunlight", "--mode", "Standard"]
                    .iter()
                    .chain(flags.iter())
                    .map(std::ffi::OsString::from),
            )
        };
        let (s, _, _) = parse(&[
            "--universal-saturation",
            "2",
            "--saturation-highlights",
            "2",
            "--no-prevent-color-clipping",
        ])
        .unwrap();
        assert!(!s.prevent_color_clipping);
        assert_eq!(s.photographic.perceptual.saturation, 2.);
        assert_eq!(s.photographic.perceptual.bands[2].saturation, 2.);
        assert_eq!(
            s.photographic.saturation_method,
            foveonic::render::PhotographicMethod::Reference
        );
        let (s, _, _) =
            parse(&["--no-prevent-color-clipping", "--prevent-color-clipping"]).unwrap();
        assert!(s.prevent_color_clipping);
        assert!(parse(&["--universal-saturation", "2.01"]).is_err());
        assert!(parse(&["--saturation-contrast", "1.01"]).is_err());
    }
}

#[cfg(test)]
mod exposure_auto_tests {
    #[test]
    fn cli_keeps_auto_compensation_dynamic_and_manual_ev_turns_it_off() {
        let parse = |flags: &[&str]| {
            super::parse_args(
                ["--wb", "Sunlight", "--mode", "Standard"]
                    .iter()
                    .chain(flags.iter())
                    .map(std::ffi::OsString::from),
            )
        };
        let (s, _, _) =
            parse(&["--auto-exposure", "--auto-exposure-compensation", "bracket"]).unwrap();
        assert!(s.exposure_auto);
        assert_eq!(
            s.exposure_auto_compensation,
            foveonic::render::AutoExposureCompensation::Bracket
        );
        assert_eq!(s.exposure, 0.);
        let (s, _, _) = parse(&["--auto-exposure", "--exposure", "0.4"]).unwrap();
        assert!(!s.exposure_auto);
        assert_eq!(s.exposure, 0.4);
        assert!(parse(&["--auto-exposure-compensation", "none"]).is_err());
    }
}

#[cfg(test)]
mod script_command_lines {
    //! The command lines the profiling cases and help examples pass. They are
    //! this parser's acceptance tests: a build comparison runs main's cases
    //! against both builds, so a flag they use must keep its name and meaning.

    /// Every case and example file that holds command-line options.
    const SOURCES: [(&str, &str); 8] = [
        (
            "test_inputs.json",
            include_str!("../../../scripts/profiling/test_inputs.json"),
        ),
        (
            "dehaze.json",
            include_str!("../../../scripts/help-examples/dehaze.json"),
        ),
        (
            "saturation-clipping.json",
            include_str!("../../../scripts/help-examples/saturation-clipping.json"),
        ),
        (
            "adaptive-exposure.json",
            include_str!("../../../scripts/help-examples/adaptive-exposure.json"),
        ),
        (
            "bad-pixels",
            include_str!("../../foveonic-gui/assets/help/bad-pixels/comparison.json"),
        ),
        (
            "row-banding",
            include_str!("../../foveonic-gui/assets/help/row-banding/comparison.json"),
        ),
        (
            "speckles",
            include_str!("../../foveonic-gui/assets/help/speckles/comparison.json"),
        ),
        (
            "highlight-correction",
            include_str!("../../foveonic-gui/assets/help/highlight-correction/comparison.json"),
        ),
    ];

    fn strings(value: &serde_json::Value) -> Vec<String> {
        value
            .as_array()
            .map(|items| {
                items
                    .iter()
                    .filter_map(|item| item.as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Each case's `options`, and each example's `base_args` followed by each
    /// variant's `args`, labelled by where they came from.
    fn all() -> Vec<(String, Vec<String>)> {
        fn walk(label: &str, value: &serde_json::Value, found: &mut Vec<(String, Vec<String>)>) {
            match value {
                serde_json::Value::Object(object) => {
                    if let Some(options) = object.get("options") {
                        found.push((label.into(), strings(options)));
                    }
                    if let Some(base) = object.get("base_args") {
                        let base = strings(base);
                        found.push((label.into(), base.clone()));
                        for variant in object
                            .get("variants")
                            .and_then(|variants| variants.as_array())
                            .into_iter()
                            .flatten()
                        {
                            let mut args = base.clone();
                            args.extend(strings(&variant["args"]));
                            found.push((label.into(), args));
                        }
                    }
                    for child in object.values() {
                        walk(label, child, found);
                    }
                }
                serde_json::Value::Array(items) => {
                    for item in items {
                        walk(label, item, found);
                    }
                }
                _ => (),
            }
        }
        let mut found = Vec::new();
        for (label, text) in SOURCES {
            walk(label, &serde_json::from_str(text).unwrap(), &mut found);
        }
        found
    }

    /// One use of every flag the command line had before it was generated
    /// from the control table, each with an ordinary value.
    const EVERY_FLAG: &[&[&str]] = &[
        &["--auto-exposure"],
        &["--prevent-color-clipping"],
        &["--no-prevent-color-clipping"],
        &["--reconstruction"],
        &["--repair"],
        &["--no-repair"],
        &["--despeckle"],
        &["--no-despeckle"],
        &["--highlight-restoration"],
        &["--no-highlight-restoration"],
        &["--row-correction"],
        &["--no-row-correction"],
        &["--wb", "Shade"],
        &["--mode", "Vivid"],
        &["--rendering", "monochrome"],
        &["--mono-mix", "1,1,2"],
        &["--mono-noise", "3"],
        &["--mono-banding", "1"],
        &["--exposure", "0.5"],
        &["--auto-exposure-compensation", "dial"],
        &["--blacks", "0.2"],
        &["--hdr-shadows", "0.3"],
        &["--hdr-highlights", "-0.3"],
        &["--whites", "-0.2"],
        &["--tone-method", "universal"],
        &["--base-response", "natural"],
        &["--saturation-method", "universal"],
        &["--universal-saturation", "1.5"],
        &["--saturation-contrast", "0.5"],
        &["--saturation-shadows", "0.5"],
        &["--saturation-midtones", "-0.5"],
        &["--saturation-highlights", "1"],
        &["--adaptive-black-limit", "0.4"],
        &["--adaptive-shadow-limit", "0.4"],
        &["--adaptive-highlight-limit", "0.4"],
        &["--adaptive-white-limit", "0.4"],
        &["--sharpen-method", "universal"],
        &["--universal-sharpen", "2"],
        &["--sharpen-radius", "1.5"],
        &["--sharpen-threshold", "0.05"],
        &["--halo-suppression", "0.7"],
        &["--local-contrast", "0.4"],
        &["--dehaze", "40"],
        &["--haze-color", "auto"],
        &["--haze-color", "0.1,0.2,0.3"],
        &["--color-sensitivity", "0.2,0.1,0,-0.3,0,0,0.05,0.1"],
        &["--contrast", "0.5"],
        &["--shadows", "-1"],
        &["--highlights", "1"],
        &["--highlight-amount", "0.5"],
        &["--highlight-threshold", "1"],
        &["--highlight-threshold", "auto"],
        &["--highlight-mode", "classic"],
        &["--highlight-mode", "color-field-local"],
        &["--highlight-mode", "color-field-global"],
        &["--color-field-selectivity", "0.5"],
        &["--saturation", "1.2"],
        &["--color-dq-gain", "1.5"],
        &["--repair-badness", "8"],
        &["--fine-detail", "3"],
        &["--coarse-detail", "0.5"],
        &["--fine-size", "1.5"],
        &["--coarse-size", "0.5"],
        &["--merrill-banding-method", "directional"],
        &["--merrill-noise-method", "rows-columns"],
        &["--chroma-noise", "1"],
        &["--luma-noise", "4"],
        &["--banding-noise", "3"],
        &["--mono-smoothness", "0.25"],
        &["--smooth-crisp", "0.75"],
        &["--sharpen", "auto"],
        &["--sharpen", "off"],
        &["--sharpen", "0.75"],
        &["--tiff-color-space", "adobe-rgb"],
        &["--size", "600x400"],
    ];

    fn merrill() -> foveonic::source::Metadata {
        foveonic::source::Metadata::synthetic(
            foveonic::source::ProcessingFamily::Merrill,
            [1, 1],
            [("CAMMODEL".into(), "SIGMA DP2 Merrill".into())].into(),
        )
    }

    #[test]
    fn every_script_command_line_parses() {
        let lines = all();
        assert!(lines.len() > 40, "found {} command lines", lines.len());
        let flags = EVERY_FLAG.iter().map(|flag| {
            (
                "flag".to_string(),
                flag.iter().map(|s| s.to_string()).collect(),
            )
        });
        for (label, args) in lines.into_iter().chain(flags) {
            let args: Vec<std::ffi::OsString> = args.iter().map(Into::into).collect();
            super::parse_settings_for_camera(&args, &merrill())
                .unwrap_or_else(|error| panic!("{label} {args:?}: {error}"));
        }
    }
}
