//! Shares photographic CLI option parsing between conversion and the completed-processing profiler.

use foveonic::{
    profile::Mode,
    render::{
        camera_settings, ColorFieldApproach, HighlightMode, MerrillBandingMethod,
        MerrillNoiseMethod, MonochromeControls, Rendering, RepairThreshold, Settings,
        TiffColorSpace,
    },
    source::Result,
};
use std::{ffi::OsString, path::PathBuf};

/// Apply command-line options on top of `settings`. Values are checked here,
/// and camera choices against the camera in `parse_settings_for_camera`.
/// `noise_defaults` fills the noise controls a flag edits when `settings` has none.
pub(crate) fn parse_settings(
    args: &[OsString],
    mut settings: Settings,
    noise_defaults: foveonic::noise::Controls,
) -> Result<(Settings, Vec<PathBuf>, Mode)> {
    let mut paths = Vec::new();
    let mut profiling = Mode::Off;
    let mut args = args.iter().cloned();
    while let Some(arg) = args.next() {
        if arg == "--auto-exposure" {
            settings.exposure_auto = true;
            continue;
        }
        if arg == "--prevent-color-clipping" || arg == "--no-prevent-color-clipping" {
            settings.prevent_color_clipping = arg == "--prevent-color-clipping";
            continue;
        }
        if arg == "--reconstruction" {
            settings.reconstruction.get_or_insert(noise_defaults);
            continue;
        }
        if arg == "--repair" {
            settings.repair = Some(RepairThreshold::Camera);
            continue;
        }
        if arg == "--no-repair" {
            settings.repair = None;
            continue;
        }
        if arg == "--despeckle" || arg == "--no-despeckle" {
            settings.despeckle = arg == "--despeckle";
            continue;
        }
        if arg == "--highlight-restoration" || arg == "--no-highlight-restoration" {
            settings.highlight_restoration = arg == "--highlight-restoration";
            continue;
        }
        if arg == "--row-correction" || arg == "--no-row-correction" {
            settings.row_correction = arg == "--row-correction";
            continue;
        }
        if !arg.to_str().is_some_and(|s| s.starts_with("--")) {
            paths.push(arg.into());
            continue;
        }
        let flag = arg.to_str().ok_or("option must be UTF-8")?;
        let value = args
            .next()
            .ok_or_else(|| format!("missing value for {flag}"))?
            .into_string()
            .map_err(|_| "setting must be UTF-8")?;
        match flag {
            "--profile" => profiling = value.parse()?,
            "--wb" => settings.white_balance = value,
            "--mode" => settings.color_mode = value,
            "--rendering" => {
                settings.rendering = match value.as_str() {
                    "color" => Rendering::Color,
                    "monochrome" => Rendering::Monochrome,
                    _ => return Err("rendering must be color or monochrome".into()),
                }
            }
            "--mono-mix" => {
                let values: Vec<f32> = value
                    .split(',')
                    .map(str::parse)
                    .collect::<std::result::Result<_, _>>()?;
                settings.monochrome.mix = MonochromeControls::normalized_mix(
                    values.try_into().map_err(|_| "mono mix requires R,G,B")?,
                )?;
                settings.rendering = Rendering::Monochrome;
            }
            "--mono-noise" => {
                settings.monochrome.noise = value.parse()?;
                settings.rendering = Rendering::Monochrome;
            }
            "--mono-banding" => {
                settings.monochrome.banding = value.parse()?;
                settings.rendering = Rendering::Monochrome;
            }
            "--exposure" => {
                settings.exposure = value.parse()?;
                settings.exposure_auto = false;
            }
            "--auto-exposure-compensation" => {
                use foveonic::render::AutoExposureCompensation;
                settings.exposure_auto_compensation = match value.as_str() {
                    "bracket" => AutoExposureCompensation::Bracket,
                    "dial" => AutoExposureCompensation::Dial,
                    "both" => AutoExposureCompensation::Both,
                    _ => {
                        return Err(
                            "auto exposure compensation must be bracket, dial or both".into()
                        )
                    }
                };
            }
            "--blacks" => settings.tonal_ranges.blacks = value.parse()?,
            "--hdr-shadows" => settings.tonal_ranges.shadows = value.parse()?,
            "--hdr-highlights" => settings.tonal_ranges.highlights = value.parse()?,
            "--whites" => settings.tonal_ranges.whites = value.parse()?,
            "--tone-method" => settings.photographic.tone_method = parse_method(&value)?,
            "--base-response" => {
                settings.photographic.base_response = match value.as_str() {
                    "camera" => foveonic::render::BaseResponse::Camera,
                    "natural" => foveonic::render::BaseResponse::Natural,
                    "strong" => foveonic::render::BaseResponse::Strong,
                    _ => return Err("base response must be camera, natural or strong".into()),
                };
            }
            "--saturation-method" => {
                settings.photographic.saturation_method = parse_method(&value)?
            }
            "--universal-saturation" => {
                settings.photographic.perceptual.saturation = value.parse()?
            }
            "--saturation-contrast" => settings.photographic.perceptual.contrast = value.parse()?,
            "--saturation-shadows" => {
                settings.photographic.perceptual.bands[0].saturation = value.parse()?
            }
            "--saturation-midtones" => {
                settings.photographic.perceptual.bands[1].saturation = value.parse()?
            }
            "--adaptive-black-limit" => {
                let amount = value.parse()?;
                settings.parameters.adaptive_tone_tuning.natural.blacks = amount;
                settings.parameters.adaptive_tone_tuning.strong.blacks = amount;
            }
            "--adaptive-shadow-limit" => {
                let amount = value.parse()?;
                settings.parameters.adaptive_tone_tuning.natural.shadows = amount;
                settings.parameters.adaptive_tone_tuning.strong.shadows = amount;
            }
            "--adaptive-highlight-limit" => {
                let amount = value.parse()?;
                settings.parameters.adaptive_tone_tuning.natural.highlights = amount;
                settings.parameters.adaptive_tone_tuning.strong.highlights = amount;
            }
            "--adaptive-white-limit" => {
                let amount = value.parse()?;
                settings.parameters.adaptive_tone_tuning.natural.whites = amount;
                settings.parameters.adaptive_tone_tuning.strong.whites = amount;
            }
            "--saturation-highlights" => {
                settings.photographic.perceptual.bands[2].saturation = value.parse()?
            }
            "--sharpen-method" => settings.photographic.sharpening.method = parse_method(&value)?,
            "--universal-sharpen" => settings.photographic.sharpening.amount = value.parse()?,
            "--sharpen-radius" => settings.photographic.sharpening.radius = value.parse()?,
            "--sharpen-threshold" => settings.photographic.sharpening.threshold = value.parse()?,
            "--halo-suppression" => {
                settings.photographic.sharpening.halo_suppression = value.parse()?
            }
            "--local-contrast" => settings.photographic.local_contrast = value.parse()?,
            "--dehaze" => settings.dehaze.amount = value.parse()?,
            "--haze-color" => {
                settings.dehaze.shadow = if value == "auto" {
                    None
                } else {
                    Some(
                        value
                            .split(',')
                            .map(str::parse)
                            .collect::<std::result::Result<Vec<f32>, _>>()?
                            .try_into()
                            .map_err(|_| {
                                "haze color requires three normalized linear RGB values"
                            })?,
                    )
                }
            }
            "--color-sensitivity" => {
                let lightness = value
                    .split(',')
                    .map(str::parse)
                    .collect::<std::result::Result<Vec<f32>, _>>()?
                    .try_into()
                    .map_err(|_| "color sensitivity requires Red,Orange,Yellow,Green,Cyan,Blue,Purple,Magenta")?;
                settings.photographic.color_editor =
                    foveonic::render::ColorEditorControls::from_lightness(lightness);
            }
            "--contrast" => settings.tone.contrast = value.parse()?,
            "--shadows" => settings.tone.shadows = value.parse()?,
            "--highlights" => settings.tone.highlights = value.parse()?,
            "--highlight-amount" => settings.highlight_amount = Some(value.parse()?),
            "--highlight-threshold" => {
                settings.highlight_threshold_ev = if value == "auto" {
                    None
                } else {
                    Some(value.parse()?)
                };
            }
            "--highlight-mode" => {
                settings.highlight_mode = match value.as_str() {
                    "classic" => HighlightMode::Classic,
                    "color-field-local" | "color-field-global" => {
                        settings.color_field.approach = if value == "color-field-local" {
                            ColorFieldApproach::LocalGradient
                        } else {
                            ColorFieldApproach::Faithful
                        };
                        HighlightMode::ColorField
                    }
                    _ => return Err(
                        "highlight mode must be classic, color-field-local, or color-field-global"
                            .into(),
                    ),
                }
            }
            "--color-field-selectivity" => settings.color_field.selectivity = value.parse()?,
            "--saturation" => settings.saturation = value.parse()?,
            "--color-dq-gain" => settings.color_dq_gain = Some(value.parse()?),
            "--repair-badness" => settings.repair = Some(RepairThreshold::Manual(value.parse()?)),
            "--fine-detail" | "--coarse-detail" | "--fine-size" | "--coarse-size" => {
                let controls = settings.reconstruction.get_or_insert(noise_defaults);
                match flag {
                    "--fine-detail" => controls.texture.fine = value.parse()?,
                    "--coarse-detail" => controls.texture.coarse = value.parse()?,
                    "--fine-size" => controls.texture.fine_size = value.parse()?,
                    _ => controls.texture.coarse_size = value.parse()?,
                }
            }
            "--merrill-banding-method" => {
                settings.merrill_banding.method = match value.as_str() {
                    "reference" => MerrillBandingMethod::Reference,
                    "directional" => MerrillBandingMethod::Directional,
                    _ => {
                        return Err("Merrill banding method must be reference or directional".into())
                    }
                };
                settings.merrill_banding.enabled = true;
            }
            "--merrill-noise-method" => {
                settings.merrill_noise_method = match value.as_str() {
                    "reference" => MerrillNoiseMethod::Reference,
                    "rows" => MerrillNoiseMethod::MultiscaleRows,
                    "rows-columns" => MerrillNoiseMethod::MultiscaleRowsAndColumns,
                    _ => {
                        return Err(
                            "Merrill noise method must be reference, rows, or rows-columns".into(),
                        )
                    }
                };
                settings.reconstruction.get_or_insert(noise_defaults);
            }
            "--chroma-noise" => {
                settings.reconstruction.get_or_insert(noise_defaults).chroma = value.parse()?
            }
            "--luma-noise" => {
                settings
                    .reconstruction
                    .get_or_insert(noise_defaults)
                    .luminance = value.parse()?
            }
            "--banding-noise" => {
                settings
                    .reconstruction
                    .get_or_insert(noise_defaults)
                    .banding = value.parse()?
            }
            "--mono-smoothness" => {
                settings.monochrome_smoothness = Some(value.parse()?);
                settings.rendering = Rendering::Monochrome;
            }
            "--smooth-crisp" => {
                settings.reconstruction.get_or_insert(noise_defaults).detail = value.parse()?
            }
            "--sharpen" => {
                settings.sharpen_amount = match value.as_str() {
                    "auto" => None,
                    "off" => Some(0.),
                    _ => Some(value.parse()?),
                }
            }
            "--tiff-color-space" => {
                settings.parameters.tiff_color_space = match value.as_str() {
                    "camera" => None,
                    "srgb" => Some(TiffColorSpace::Srgb),
                    "adobe-rgb" => Some(TiffColorSpace::AdobeRgb),
                    "prophoto-rgb" => Some(TiffColorSpace::ProPhotoRgb),
                    _ => {
                        return Err(
                            "TIFF color space must be camera, srgb, adobe-rgb, or prophoto-rgb"
                                .into(),
                        )
                    }
                }
            }
            "--processing-quality" => {
                settings.parameters.processing_quality = match value.as_str() {
                    "quality" => foveonic::render::ProcessingQuality::Quality,
                    "speed" => foveonic::render::ProcessingQuality::Speed,
                    _ => return Err("processing quality must be quality or speed".into()),
                };
            }
            "--size" => {
                let (width, height) = value.split_once('x').ok_or("size requires WIDTHxHEIGHT")?;
                settings.parameters.output_size = Some([width.parse()?, height.parse()?]);
            }
            _ => return Err(format!("unknown option {flag}").into()),
        }
    }
    settings.validate_values()?;
    Ok((settings, paths, profiling))
}

/// Start from the photograph's camera defaults, as the app does, then apply the options.
pub(crate) fn parse_settings_for_camera(
    args: &[OsString],
    metadata: &foveonic::source::Metadata,
) -> Result<(Settings, Vec<PathBuf>, Mode)> {
    // A Quattro recipe leaves noise to the file's recorded controls, which an edit starts from.
    let noise =
        foveonic::render::family_of(metadata)?.default_noise_controls_for_metadata(metadata)?;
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

fn parse_method(value: &str) -> Result<foveonic::render::PhotographicMethod> {
    match value {
        "reference" => Ok(foveonic::render::PhotographicMethod::Reference),
        "universal" => Ok(foveonic::render::PhotographicMethod::Universal),
        _ => Err("method must be reference or universal".into()),
    }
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
        for (args, message) in [
            (
                ["--wb", "AutoLSP"],
                "white balance AutoLSP is not available on the SIGMA DP2 Merrill",
            ),
            (
                ["--mode", "Cinema"],
                "color mode Cinema is not available on the SIGMA DP2 Merrill",
            ),
        ] {
            assert_eq!(parse(&args).unwrap_err().to_string(), message);
        }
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
