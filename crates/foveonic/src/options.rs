//! Parses a command line's editing flags once into control entries, for conversion and the profiling examples.

use foveonic::{render::controls, source::Result};
use std::{ffi::OsString, path::PathBuf};

/// What a command line's editing options say. Every photo of a batch takes
/// the same entries, each as far as its camera offers them.
pub(crate) struct Options {
    pub entries: controls::Entries,
    pub paths: Vec<PathBuf>,
}

/// Parse flags from the engine's control table into entries, and collect
/// the other arguments as paths. A value no camera takes is refused here.
pub(crate) fn parse(args: &[OsString]) -> Result<Options> {
    let mut options = Options {
        entries: Default::default(),
        paths: Vec::new(),
    };
    let mut args = args.iter().cloned();
    while let Some(arg) = args.next() {
        let Some(flag) = arg.to_str().filter(|arg| arg.starts_with("--")) else {
            options.paths.push(arg.into());
            continue;
        };
        let found = controls::lookup(flag).ok_or_else(|| format!("unknown option {flag}"))?;
        let value = if found.takes_value() {
            let value = args
                .next()
                .ok_or_else(|| format!("missing value for {flag}"))?;
            Some(value.into_string().map_err(|_| "setting must be UTF-8")?)
        } else {
            None
        };
        for (id, value) in found.entries(value.as_deref())? {
            options.entries.insert(id.into(), value);
        }
    }
    Ok(options)
}

#[cfg(test)]
mod tests {
    use super::*;
    use foveonic::render::{
        camera_settings, camera_settings_with, controls::Why, ColorFieldApproach, HighlightMode,
        MerrillBandingMethod, Recipe, Rendering,
    };
    use foveonic::source::ProcessingFamily::{self, Classic, Merrill, Quattro};

    /// Made-up metadata of a camera of `family` that recorded Sunlight and `mode`.
    fn camera(family: ProcessingFamily, mode: &str) -> foveonic::source::Metadata {
        let model = match family {
            Classic => "SIGMA DP2",
            Merrill => "SIGMA DP2 Merrill",
            Quattro => "SIGMA dp2 Quattro",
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
    }

    fn args(args: &[&str]) -> Vec<OsString> {
        args.iter().map(OsString::from).collect()
    }

    /// The settings a photo of `family` exports with under these flags.
    fn settings(family: ProcessingFamily, flags: &[&str]) -> Recipe {
        let options = parse(&args(flags)).unwrap();
        camera_settings_with(&options.entries, &camera(family, "Standard").record)
            .unwrap()
            .0
    }

    #[test]
    fn one_highlight_threshold_accepts_both_cameras_and_keeps_auto_symbolic() {
        for family in [Merrill, Quattro] {
            for (value, expected) in [
                ("0", Some(0.)),
                ("0.75", Some(0.75)),
                ("1", Some(1.)),
                ("auto", None),
            ] {
                let options = parse(&args(&["--highlight-threshold", value])).unwrap();
                let (recipe, skipped) =
                    camera_settings_with(&options.entries, &camera(family, "Standard").record)
                        .unwrap();
                assert!(skipped.is_empty());
                assert_eq!(recipe.highlight_threshold, expected);
            }
        }
    }

    #[test]
    fn command_line_starts_from_the_camera_defaults_the_app_uses() {
        let metadata = camera(Merrill, "Monochrome");
        let parse = |flags: &[&str]| {
            let options = parse(&args(flags)).unwrap();
            camera_settings_with(&options.entries, &metadata.record)
                .unwrap()
                .0
        };
        let camera = camera_settings(&metadata.record, None).unwrap();
        let defaults = parse(&[]);
        assert_eq!(defaults, camera);
        assert_eq!(defaults.rendering, Rendering::Monochrome);
        assert!(defaults.noise.enabled, "Merrill noise reduction");
        assert_eq!(defaults.white_balance, foveonic::render::AS_SHOT);
        assert_eq!(
            parse(&["--rendering", "color"]),
            camera_settings(&metadata.record, Some(Rendering::Color)).unwrap(),
            "the rendering chooses the camera's defaults"
        );
    }

    #[test]
    fn the_noise_flag_reaches_every_family() {
        for family in [Classic, Merrill, Quattro] {
            assert!(settings(family, &[]).noise.enabled);
            assert!(!settings(family, &["--no-noise"]).noise.enabled);
        }
        let off = settings(Merrill, &["--no-noise", "--no-detail-restoration"]);
        assert!(!off.noise.enabled && !off.detail.restoration.enabled);
    }

    #[test]
    fn a_quattro_noise_edit_keeps_the_files_other_noise_controls() {
        let metadata = camera(Quattro, "Standard");
        let recorded = foveonic::render::family_of(&metadata)
            .unwrap()
            .recorded_noise_controls(&metadata.record)
            .unwrap();
        let options = parse(&args(&["--chroma-noise", "3"])).unwrap();
        let edited = camera_settings_with(&options.entries, &metadata.record)
            .unwrap()
            .0;
        assert_eq!(edited.noise.chroma, 3);
        assert_eq!(edited.noise.color_luminance, recorded.luminance);
        assert_eq!(
            edited.detail.restoration.color_smooth_crisp,
            recorded.color_smooth_crisp
        );
    }

    #[test]
    fn flags_that_also_set_fields_and_later_flags_win() {
        let mono = settings(Merrill, &["--mono-mix", "2,1,1", "--mono-noise", "0"]);
        assert!(mono.is_monochrome());
        assert_eq!(mono.monochrome.mix, [0.5, 0.25, 0.25]);
        assert!(
            !settings(Merrill, &["--mono-mix", "2,1,1", "--rendering", "color"]).is_monochrome()
        );
        let exposure = settings(Merrill, &["--auto-exposure", "--exposure", "0.4"]);
        assert!(!exposure.exposure_auto);
        assert_eq!(exposure.exposure, 0.4);
        let auto = settings(Merrill, &["--exposure", "0.4", "--auto-exposure"]);
        assert!(auto.exposure_auto);
        assert_eq!(auto.exposure, 0.4);
        let off = parse(&args(&["--no-auto-exposure"])).unwrap();
        assert_eq!(
            off.entries,
            [("/exposure_auto".into(), false.into())].into()
        );
        let banding = settings(Merrill, &["--merrill-banding-method", "directional"]);
        assert!(banding.noise.banding.enabled);
        assert_eq!(
            banding.noise.banding.method,
            MerrillBandingMethod::Directional
        );
        let haze = |flags: &[&str]| settings(Merrill, flags).dehaze.shadow;
        assert_eq!(
            haze(&["--haze-color", "0.08,0.1,0.12"]),
            Some([0.08, 0.1, 0.12])
        );
        assert_eq!(
            haze(&["--haze-color", "0.08,0.1,0.12", "--haze-color", "auto"]),
            None
        );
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
            let settings = settings(Merrill, &["--highlight-mode", name]);
            assert_eq!(settings.highlight_mode, mode);
            assert_eq!(settings.color_field.approach, approach);
        }
    }

    #[test]
    fn sharpening_off_only_changes_the_section_switch() {
        let off = parse(&args(&["--sharpen", "off"])).unwrap();
        let section = parse(&args(&["--no-sharpening-section"])).unwrap();
        assert_eq!(off.entries, section.entries);
        let saved = settings(Merrill, &["--sharpen", "0.75", "--sharpen", "off"]);
        assert_eq!(saved.detail.sharpening.camera_amount, Some(0.75));
        assert!(!saved.detail.sharpening.enabled);
    }

    #[test]
    fn sharpening_and_color_sensitivity_write_their_fields() {
        for (option, amount) in [("auto", None), ("0", Some(0.)), ("0.75", Some(0.75))] {
            assert_eq!(
                settings(Merrill, &["--sharpen", option])
                    .detail
                    .sharpening
                    .camera_amount,
                amount
            );
        }
        for retired in [
            "--no-repair",
            "--repair",
            "--repair-badness",
            "--no-reconstruction",
            "--color-dq-gain",
            "--corrections-section",
        ] {
            assert!(parse(&args(&[retired])).is_err());
        }
        let lightness = [0.2, 0.1, 0., -0.3, 0., 0., 0.05, 0.1];
        let colors = settings(
            Merrill,
            &["--color-sensitivity", "0.2,0.1,0,-0.3,0,0,0.05,0.1"],
        );
        assert_eq!(
            colors.photographic.color_editor,
            foveonic::render::ColorEditorControls::from_lightness(lightness)
        );
        assert_eq!(colors.rendering, Rendering::Color);
    }

    /// A value no camera takes fails before any photo opens. One only some
    /// cameras take is skipped on the others.
    #[test]
    fn values_no_camera_takes_are_refused_and_others_skip_per_family() {
        for invalid in [
            "--sharpen invalid",
            "--highlight-threshold NaN",
            "--highlight-threshold 1.01",
            "--highlight-threshold -0.01",
            "--highlight-amount 0.5",
            "--contrast NaN",
            "--shadows 3",
            "--channel-gains 1,1,1",
            "--processing-quality speed",
            "--saturation -1",
            "--color-dq-gain -1",
            "--repair-badness 16",
            "--banding-noise 5",
            "--banding-noise 1.5",
            "--chroma-noise 5",
            "--smooth-crisp -1",
            "--mono-mix 0,0,0",
            "--mono-mix 1,1",
            "--rendering invalid",
            "--haze-color 0,0,0",
            "--dehaze 101",
            "--fine-detail 3.01",
            "--base-response unknown",
            "--merrill-noise-method invalid",
            "--auto-exposure-compensation none",
            "--color-field-selectivity auto",
            "--highlight-threshold",
        ] {
            let flags: Vec<_> = invalid.split_whitespace().collect();
            assert!(parse(&args(&flags)).is_err(), "{invalid}");
        }
        let record = camera(Quattro, "Standard").record;
        for (value, expected) in [("-4", -4.), ("4", 4.)] {
            let options = parse(&args(&["--exposure", value])).unwrap();
            let (settings, skipped) = camera_settings_with(&options.entries, &record).unwrap();
            assert!(skipped.is_empty());
            assert_eq!(settings.exposure, expected);
        }
        let options = parse(&args(&["--exposure", "5", "--contrast", "0.5"])).unwrap();
        let (quattro, skipped) = camera_settings_with(&options.entries, &record).unwrap();
        assert_eq!(quattro.tone.contrast, 0.5);
        assert_eq!(skipped.len(), 1);
        assert_eq!(skipped[0].id, "/exposure");
        assert!(matches!(skipped[0].why, Why::Invalid(_)));
    }

    #[test]
    fn paths_are_kept_apart_from_entries() {
        let options = parse(&args(&["a.x3f", "--contrast", "0.5", "b.x3f"])).unwrap();
        assert_eq!(
            options.paths,
            [PathBuf::from("a.x3f"), PathBuf::from("b.x3f")]
        );
        assert_eq!(options.entries.len(), 1);
    }
}
