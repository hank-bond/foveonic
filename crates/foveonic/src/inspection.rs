//! Describes named inspection artifacts and preserves the configuration behind each result.

use crate::{
    image::{Patch, RenderedImage, Shown},
    render::Settings,
    source::{Metadata, ProcessingFamily},
};
use std::sync::Arc;

#[derive(Clone)]
pub enum Content {
    /// A whole render.
    Image(Box<RenderedImage>),
    /// Part of a whole render, for drawing only.
    Patch(Box<Patch>),
    /// Small diagnostic tables only. Photo samples stay on the GPU.
    Table { columns: usize, values: Vec<f32> },
}

impl Content {
    /// The image to draw, measure or pick from, whole render or patch.
    pub fn shown(&self) -> Option<&dyn Shown> {
        match self {
            Self::Image(image) => Some(image.as_ref()),
            Self::Patch(patch) => Some(patch.as_ref()),
            Self::Table { .. } => None,
        }
    }
}

#[cfg(test)]
impl Content {
    /// The samples of a whole render or a patch, for tests that compare them.
    pub(crate) fn into_image(self) -> Option<RenderedImage> {
        match self {
            Self::Image(image) => Some(*image),
            Self::Patch(patch) => Some(patch.0),
            Self::Table { .. } => None,
        }
    }
    pub(crate) fn image(&self) -> Option<&RenderedImage> {
        self.shown().map(crate::image::rendered)
    }
}

/// Where one lower Merrill layer sits relative to the top layer, in native pixels.
pub struct LayerOffset {
    /// Displacement along x and y at the photograph's center.
    pub center: [f64; 2],
    /// Added outward displacement at each tenth of the distance to a corner.
    pub outward: [f64; 10],
    /// Fraction of that distance the photograph's detail covers.
    pub reach: f64,
}

/// Measures the bottom and middle layers of a Merrill original. None for a
/// layer that shares too little detail with the top one or a reduced original.
pub fn layer_offsets(
    source: &crate::source::Source,
) -> crate::source::Result<[Option<LayerOffset>; 2]> {
    use crate::nodes::sensor::layer_offsets;
    if source.metadata.record.family != ProcessingFamily::Merrill {
        return Err("layer offsets are available only for Merrill cameras".into());
    }
    if !layer_offsets::supported(&source.metadata) {
        return Ok([None, None]);
    }
    let offsets = layer_offsets::measure(source)?;
    Ok(offsets.0.map(|curve| {
        curve.is_measured().then(|| LayerOffset {
            center: curve.center,
            outward: std::array::from_fn(|tenth| {
                let radius = (tenth + 1) as f64 / 10.;
                curve.at([radius, 0.])[0] - curve.center[0]
            }),
            reach: curve.reach,
        })
    }))
}

/// Named outputs available for the selected recipe, independent of transient graph indexes.
pub fn output_names(
    settings: &Settings,
    family: ProcessingFamily,
    metadata: Option<&Metadata>,
) -> Vec<&'static str> {
    let effective = settings.processing_settings(family);
    let settings = effective.as_ref();
    let mut names = camera_output_names(settings, family, metadata);
    names.extend(
        finishing_outputs(settings, family, metadata)
            .into_iter()
            .map(|o| o.name),
    );
    names
}

fn finishing_outputs(
    settings: &Settings,
    family: ProcessingFamily,
    metadata: Option<&Metadata>,
) -> Vec<ImageOutput> {
    use crate::nodes::finish::photographic::Method;
    let Some(metadata) = metadata else {
        return Vec::new();
    };
    let active = settings.active_tone_settings();
    let settings = active.as_ref();
    if !camera_output_names(settings, family, Some(metadata)).contains(&"final") {
        return Vec::new();
    }
    let mut out = vec![ImageOutput {
        name: "finish.base",
        channels: Channels::Rgb,
    }];
    if settings.tone_enabled
        && settings.photographic.tone_method == Method::Universal
        && settings.tone.contrast != 0.
    {
        out.push(ImageOutput {
            name: "finish.tone",
            channels: Channels::Rgb,
        });
    }
    out
}

fn camera_output_names(
    settings: &Settings,
    family: ProcessingFamily,
    metadata: Option<&Metadata>,
) -> Vec<&'static str> {
    let mut names = crate::render::family(family).inspection_outputs(settings, metadata);
    if !names.contains(&"final") {
        return names;
    }
    let mut linear = Vec::new();
    if settings.dehaze_active() {
        linear.extend(["dehaze.input", "dehaze.rgb"]);
    }
    if settings.adaptive_tone_active() {
        linear.extend(["base-response.mask", "base-response.rgb"]);
    }
    let active = settings.active_tone_settings();
    if active.color_editor_active() {
        linear.extend(["color-editor.guide", "color-editor.rgb"]);
    }
    if active.advanced_color_active() {
        if !linear.contains(&"color-editor.guide") {
            linear.push("color-editor.guide");
        }
        linear.push("advanced-color.rgb");
    }
    if active.universal_saturation() {
        linear.extend([
            "perceptual.input",
            "perceptual.rgb",
            "perceptual.shadows",
            "perceptual.midtones",
            "perceptual.highlights",
        ]);
    }
    linear.extend(["tonal-ranges.mask", "tonal-ranges.rgb"]);
    if active.tone_enabled && active.photographic.brightness != 0. {
        linear.push("linear.brightness");
    }
    if active.tone_enabled && active.photographic.local_contrast != 0. {
        linear.push("linear.local-contrast");
    }
    if active.sharpening_enabled && active.photographic.sharpening.is_active() {
        linear.push("linear.sharpen");
    }
    let index = names
        .iter()
        .position(|n| *n == "tone.rgb")
        .unwrap_or(names.len());
    names.splice(index..index, linear);
    names
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Channels {
    Layers,
    Rgb,
    Scalar,
}

#[derive(Clone, Copy, Debug)]
pub struct ImageOutput {
    pub name: &'static str,
    pub channels: Channels,
}

/// Visual buffers and their component meanings, for a photo's camera family.
/// Components remain views of one retained image. Without full `metadata`, as
/// before a render has read it, only planes established by decoding are
/// offered, without guessing calibration.
pub fn image_outputs(
    settings: &Settings,
    family: ProcessingFamily,
    metadata: Option<&Metadata>,
) -> Vec<ImageOutput> {
    // Quattro assembles its own camera stages. Listing every family makes a
    // new one choose.
    let own_stages = match family {
        ProcessingFamily::Quattro => true,
        ProcessingFamily::Classic | ProcessingFamily::Merrill => false,
    };
    if own_stages {
        let mut outputs = crate::render::quattro_inspection_outputs(metadata);
        outputs.extend(finishing_outputs(settings, family, metadata));
        if settings.dehaze_active() && outputs.iter().any(|o| o.name == "final") {
            for name in ["dehaze.input", "dehaze.rgb"] {
                outputs.push(ImageOutput {
                    name,
                    channels: Channels::Rgb,
                });
            }
        }
        if settings.active_tone_settings().photographic.brightness != 0.
            && outputs.iter().any(|o| o.name == "final")
        {
            outputs.push(ImageOutput {
                name: "linear.brightness",
                channels: Channels::Rgb,
            });
        }
        if settings.universal_saturation() && outputs.iter().any(|o| o.name == "final") {
            for name in [
                "perceptual.input",
                "perceptual.rgb",
                "perceptual.shadows",
                "perceptual.midtones",
                "perceptual.highlights",
            ] {
                outputs.push(ImageOutput {
                    name,
                    channels: if matches!(name, "perceptual.input" | "perceptual.rgb") {
                        Channels::Rgb
                    } else {
                        Channels::Scalar
                    },
                });
            }
        }
        if settings.advanced_color_active() && outputs.iter().any(|o| o.name == "final") {
            outputs.push(ImageOutput {
                name: "advanced-color.rgb",
                channels: Channels::Rgb,
            });
        }
        return outputs;
    }
    let names = output_names(settings, family, metadata);
    names
        .into_iter()
        .filter_map(|name| {
            let channels = match name {
                "black.levels" | "black.histogram" | "banding.rows" => return None,
                "sensor.layers"
                | "shield-noise.layers"
                | "row-guard.layers"
                | "multiscale.layers"
                | "calibration.layers"
                | "repair.layers"
                | "despeckle.layers"
                | "highlight.layers"
                | "banding.layers"
                | "aligned.layers"
                | "defringe.layers"
                | "noise.layers"
                | "column.layers"
                | "red-detail.layers"
                | "chroma.small-layers"
                | "chroma.layers"
                | "color.corrected-layers" => Channels::Layers,
                "tonal-ranges.mask"
                | "perceptual.shadows"
                | "perceptual.midtones"
                | "perceptual.highlights"
                | "noise.edges"
                | "detail.ratio"
                | "detail.raw-ratio"
                | "pattern.mask"
                | "detail.signal"
                | "texture.change"
                | "highlight.density"
                | "mono.mix"
                | "mono.directional"
                | "mono.column"
                | "mono.filtered"
                | "mono.despeckle"
                | "mono.texture" => Channels::Scalar,
                _ => Channels::Rgb,
            };
            Some(ImageOutput { name, channels })
        })
        .collect()
}

/// Compare against the operation's actual input, not the previous item in the UI.
/// The graph branches, so neighboring list entries may not be related. Keep both
/// sides in the same units. A tone or color-space change would otherwise look
/// like correction detail rather than a change in how values are represented.
pub fn comparison_input(
    settings: &Settings,
    family: ProcessingFamily,
    output: &str,
    metadata: Option<&Metadata>,
) -> Option<&'static str> {
    if output == "dehaze.rgb" {
        return Some("dehaze.input");
    }
    if output.starts_with("finish.") {
        if output == "finish.base" {
            return None;
        }
        let mut input = "finish.base";
        for candidate in finishing_outputs(settings, family, metadata) {
            if candidate.name == output {
                return Some(input);
            }
            input = candidate.name;
        }
        return None;
    }
    if output == "linear.brightness" {
        return Some("brightness.input");
    }
    if output == "advanced-color.rgb" {
        return Some("advanced-color.input");
    }
    if output == "linear.local-contrast" {
        return Some("local-contrast.input");
    }
    if output == "color-editor.rgb" {
        return Some("color-editor.input");
    }
    if output == "perceptual.rgb" {
        return Some("perceptual.input");
    }
    if output == "linear.sharpen" {
        return Some("linear.sharpen-input");
    }
    if output == "tonal-ranges.rgb" {
        return Some(if settings.color_editor_active() {
            "color-editor.rgb"
        } else if settings.universal_saturation_active() {
            "perceptual.rgb"
        } else if settings.adaptive_tone_active() {
            "base-response.rgb"
        } else if settings.dehaze_active() {
            "dehaze.rgb"
        } else {
            "linear.edits-input"
        });
    }
    crate::render::family(family).inspection_comparison(settings, output, metadata)
}

pub struct Artifact {
    pub name: &'static str,
    /// Automatic haze color in normalized linear sRGB, when requested and available.
    pub dehaze_estimate: Option<[f32; 3]>,
    pub metadata: Arc<Metadata>,
    pub settings: Settings,
    pub content: Content,
}

#[cfg(test)]
mod tests {
    use crate::source::ProcessingFamily;
    #[test]
    fn dehaze_inspection_is_independent_of_tone_and_exposes_the_actual_input() {
        use crate::{render::Settings, source::ProcessingFamily};
        let mut s = Settings::new("Sunlight", "Standard");
        s.dehaze.amount = 35.;
        s.tone_enabled = false;
        let images = super::image_outputs(&s, ProcessingFamily::Merrill, None);
        assert!(images.iter().any(|o| o.name == "dehaze.rgb"));
        assert!(images.iter().any(|o| o.name == "dehaze.input"));
        // A family hint alone cannot establish a calibrated photographic output.
        let early = super::image_outputs(&s, ProcessingFamily::Quattro, None);
        assert!(!early.iter().any(|o| o.name.starts_with("dehaze.")));
        assert_eq!(
            super::comparison_input(&s, ProcessingFamily::Merrill, "dehaze.rgb", None),
            Some("dehaze.input")
        );
        assert_eq!(
            super::comparison_input(&s, ProcessingFamily::Merrill, "tonal-ranges.rgb", None),
            Some("dehaze.rgb")
        );
        s.parameters.processing_sections.corrections = false;
        assert!(!super::output_names(&s, ProcessingFamily::Merrill, None).contains(&"dehaze.rgb"));
    }
    #[test]
    fn color_sensitivity_and_texture_publish_their_actual_inputs() {
        use crate::render::{Rendering, Settings};
        let mut s = Settings::new("Sunlight", "Standard");
        s.rendering = Rendering::Monochrome;
        s.monochrome.texture.fine = 1.3;
        s.photographic.color_editor.bands[0].lightness = 0.3;
        let outputs = super::image_outputs(&s, ProcessingFamily::Merrill, None);
        assert!(outputs
            .iter()
            .any(|o| o.name == "mono.texture" && o.channels == super::Channels::Scalar));
        assert!(outputs
            .iter()
            .any(|o| o.name == "color-editor.rgb" && o.channels == super::Channels::Rgb));
        assert_eq!(
            super::comparison_input(&s, ProcessingFamily::Merrill, "mono.texture", None),
            Some("mono.despeckle")
        );
        assert_eq!(
            super::comparison_input(&s, ProcessingFamily::Merrill, "color-editor.rgb", None),
            Some("color-editor.input")
        );
        assert_eq!(
            super::comparison_input(&s, ProcessingFamily::Merrill, "tonal-ranges.rgb", None),
            Some("color-editor.rgb")
        );
        s.rendering = Rendering::Color;
        assert!(
            super::output_names(&s, ProcessingFamily::Merrill, None).contains(&"color-editor.rgb")
        );
        assert_eq!(
            super::comparison_input(&s, ProcessingFamily::Merrill, "color-editor.rgb", None),
            Some("color-editor.input")
        );
        s.tone_enabled = false;
        assert!(
            super::output_names(&s, ProcessingFamily::Merrill, None).contains(&"color-editor.rgb")
        );
        s.color_editor_enabled = false;
        assert!(
            !super::output_names(&s, ProcessingFamily::Merrill, None).contains(&"color-editor.rgb")
        );
        s.rendering = Rendering::Color;
        assert!(!super::output_names(&s, ProcessingFamily::Merrill, None)
            .iter()
            .any(|name| name.starts_with("mono.")));
    }

    #[test]
    fn merrill_catalogue_omits_bypassed_local_contrast() {
        let metadata = crate::source::Metadata::synthetic(
            crate::source::ProcessingFamily::Merrill,
            [4928, 3264],
            [("CAMMODEL".into(), "SIGMA DP2 Merrill".into())].into(),
        );
        let mut settings = crate::render::Settings::new("Sunlight", "Standard");
        settings.photographic.local_contrast = 0.4;
        assert!(
            !super::output_names(&settings, metadata.record.family, Some(&metadata))
                .contains(&"linear.local-contrast")
        );
        settings.photographic.tone_method = crate::render::PhotographicMethod::Universal;
        assert!(
            super::output_names(&settings, metadata.record.family, Some(&metadata))
                .contains(&"linear.local-contrast")
        );
    }
    #[test]
    fn monochrome_outputs_ignore_retained_color_controls() {
        let mut s = crate::render::Settings::new("Sunlight", "Vivid");
        s.rendering = crate::render::Rendering::Monochrome;
        s.reconstruction = Some(Default::default());
        s.sharpen_amount = Some(0.5);
        s.saturation = 0.;
        let names = super::output_names(&s, ProcessingFamily::Merrill, None);
        for name in [
            "mono.mix",
            "mono.directional",
            "mono.column",
            "mono.filtered",
            "mono.despeckle",
            "detail.signal",
            "monochrome.rgb",
            "sharpen.rgb",
            "tone.rgb",
            "final",
        ] {
            assert!(names.contains(&name));
        }
        for name in [
            "color.rgb",
            "color-dq.rgb",
            "reconstruction.rgb",
            "noise.layers",
            "detail.ratio",
            "saturation.rgb",
        ] {
            assert!(!names.contains(&name));
        }
        assert_eq!(
            super::comparison_input(&s, ProcessingFamily::Merrill, "sharpen.rgb", None),
            Some("monochrome.rgb")
        );
        assert_eq!(
            super::comparison_input(&s, ProcessingFamily::Merrill, "mono.despeckle", None),
            Some("mono.filtered")
        );
        s.monochrome.noise = 0;
        assert!(
            !super::output_names(&s, ProcessingFamily::Merrill, None).contains(&"mono.filtered")
        );
        assert_eq!(
            super::comparison_input(&s, ProcessingFamily::Merrill, "mono.despeckle", None),
            Some("mono.column")
        );
        assert!(super::image_outputs(&s, ProcessingFamily::Merrill, None)
            .iter()
            .filter(|o| o.name.starts_with("mono."))
            .all(|o| o.channels == super::Channels::Scalar));
    }

    #[test]
    fn aligned_layers_are_offered_and_compared_only_while_alignment_is_selected() {
        use crate::render::{MerrillBandingMethod, Rendering};
        let family = ProcessingFamily::Merrill;
        let mut settings = crate::render::Settings::new("Sunlight", "Standard");
        settings.reconstruction = Some(Default::default());
        for (rendering, banding, input) in [
            (
                Rendering::Color,
                MerrillBandingMethod::Reference,
                "banding.layers",
            ),
            (
                Rendering::Monochrome,
                MerrillBandingMethod::Reference,
                "banding.layers",
            ),
            (
                Rendering::Monochrome,
                MerrillBandingMethod::Directional,
                "column.layers",
            ),
        ] {
            settings.rendering = rendering;
            settings.merrill_banding.method = banding;
            settings.merrill_align_layers = false;
            let compared = |settings: &crate::render::Settings, name| {
                super::comparison_input(settings, family, name, None)
            };
            let before = compared(&settings, "noise.layers");
            assert!(!super::output_names(&settings, family, None).contains(&"aligned.layers"));
            settings.merrill_align_layers = true;
            let names = super::output_names(&settings, family, None);
            let position = |name| names.iter().position(|n| *n == name).unwrap();
            assert!(position(input) < position("aligned.layers"));
            assert_eq!(compared(&settings, "aligned.layers"), Some(input));
            if rendering == Rendering::Color {
                assert_eq!(before, Some(input));
                assert_eq!(compared(&settings, "noise.layers"), Some("aligned.layers"));
            }
            settings.merrill_defringe = true;
            let names = super::output_names(&settings, family, None);
            assert!(names.contains(&"defringe.layers"));
            assert!(super::image_outputs(&settings, family, None)
                .iter()
                .filter(|output| output.name == "defringe.layers")
                .all(|output| output.channels == super::Channels::Layers));
            assert_eq!(
                compared(&settings, "defringe.layers"),
                Some("aligned.layers")
            );
            if rendering == Rendering::Color {
                assert_eq!(compared(&settings, "noise.layers"), Some("defringe.layers"));
            }
            settings.merrill_align_layers = false;
            let names = super::output_names(&settings, family, None);
            assert!(!names.contains(&"defringe.layers"));
            settings.merrill_defringe = false;
        }
    }

    #[test]
    fn monochrome_native_band_outputs_follow_the_selected_recipe() {
        let mut settings = crate::render::Settings::new("Sunlight", "Standard");
        settings.rendering = crate::render::Rendering::Monochrome;
        settings.merrill_noise_method = crate::render::MerrillNoiseMethod::MultiscaleRows;
        settings.merrill_banding.method = crate::render::MerrillBandingMethod::Directional;
        let names = super::output_names(&settings, ProcessingFamily::Merrill, None);
        for name in [
            "shield-noise.layers",
            "row-guard.layers",
            "multiscale.layers",
            "column.layers",
            "mono.mix",
            "mono.filtered",
        ] {
            assert!(names.contains(&name), "missing {name}");
        }
        for name in [
            "banding.layers",
            "mono.column",
            "noise.layers",
            "reconstruction.rgb",
        ] {
            assert!(!names.contains(&name), "unavailable {name}");
        }
        assert_eq!(
            super::comparison_input(&settings, ProcessingFamily::Merrill, "mono.filtered", None),
            Some("mono.mix")
        );
        settings.monochrome.noise = 0;
        assert_eq!(
            super::comparison_input(&settings, ProcessingFamily::Merrill, "mono.despeckle", None),
            Some("mono.mix")
        );
        settings.merrill_banding.enabled = false;
        assert!(
            !super::output_names(&settings, ProcessingFamily::Merrill, None)
                .contains(&"column.layers")
        );
        assert!(
            !super::output_names(&settings, ProcessingFamily::Merrill, None)
                .contains(&"mono.column")
        );
        settings.parameters.processing_sections.noise = false;
        for name in [
            "row-guard.layers",
            "multiscale.layers",
            "column.layers",
            "mono.column",
            "mono.filtered",
        ] {
            assert!(
                !super::output_names(&settings, ProcessingFamily::Merrill, None).contains(&name)
            );
        }
    }

    #[test]
    fn comparison_inputs_follow_enabled_stages_and_branches() {
        let mut s = crate::render::Settings::new("Sunlight", "Standard");
        assert_eq!(
            super::comparison_input(&s, ProcessingFamily::Merrill, "banding.layers", None),
            None
        );
        s.reconstruction = Some(Default::default());
        assert_eq!(
            super::comparison_input(&s, ProcessingFamily::Merrill, "repair.layers", None),
            Some("calibration.layers")
        );
        assert_eq!(
            super::comparison_input(&s, ProcessingFamily::Merrill, "banding.layers", None),
            Some("despeckle.layers")
        );
        s.repair = None;
        s.highlight_restoration = false;
        s.despeckle = false;
        s.row_correction = false;
        s.reconstruction = Some(Default::default());
        for output in ["noise.layers", "column.layers"] {
            assert_eq!(
                super::comparison_input(&s, ProcessingFamily::Merrill, output, None),
                Some("calibration.layers")
            );
        }
        assert_eq!(
            super::comparison_input(&s, ProcessingFamily::Merrill, "reconstruction.rgb", None),
            None
        );
        s.color_dq_gain = Some(0.);
        assert_eq!(
            super::comparison_input(&s, ProcessingFamily::Merrill, "reconstruction.rgb", None),
            None
        );
        s.sharpen_amount = Some(0.75);
        assert_eq!(
            super::comparison_input(&s, ProcessingFamily::Merrill, "sharpen.rgb", None),
            Some("reconstruction.rgb")
        );
        s.reconstruction = None;
        assert_eq!(
            super::comparison_input(&s, ProcessingFamily::Merrill, "sharpen.rgb", None),
            Some("color.rgb")
        );
        for output in [
            "sensor.layers",
            "final",
            "color.rgb",
            "tone.rgb",
            "noise.edges",
            "detail.ratio",
            "repair.layers",
        ] {
            assert_eq!(
                super::comparison_input(&s, ProcessingFamily::Merrill, output, None),
                None,
                "{output}"
            );
        }
        s.saturation = 1.2;
        assert_eq!(
            super::comparison_input(&s, ProcessingFamily::Merrill, "saturation.rgb", None),
            Some("tone.rgb")
        );
        let images = super::image_outputs(&s, ProcessingFamily::Merrill, None);
        for output in &images {
            if let Some(input) =
                super::comparison_input(&s, ProcessingFamily::Merrill, output.name, None)
            {
                // Shared edits compare against private graph aliases, not extra menu entries.
                assert!(
                    images.iter().any(|i| i.name == input) || input == "linear.edits-input",
                    "{input}"
                );
            }
        }
    }

    #[test]
    fn texture_catalog_exposes_one_scalar_change_view_only_with_reconstruction() {
        let mut s = crate::render::Settings::new("Sunlight", "Standard");
        assert!(
            !super::output_names(&s, ProcessingFamily::Merrill, None).contains(&"texture.change")
        );
        s.reconstruction = Some(Default::default());
        let images = super::image_outputs(&s, ProcessingFamily::Merrill, None);
        assert_eq!(
            images
                .iter()
                .find(|o| o.name == "texture.change")
                .unwrap()
                .channels,
            super::Channels::Scalar
        );
        assert!(!images
            .iter()
            .any(|o| matches!(o.name, "texture.fine" | "texture.coarse")));
        assert_eq!(
            super::comparison_input(&s, ProcessingFamily::Merrill, "texture.change", None),
            None
        );
        s.reconstruction.as_mut().unwrap().detail_enabled = false;
        assert!(
            super::output_names(&s, ProcessingFamily::Merrill, None).contains(&"texture.change")
        );
        s.reconstruction.as_mut().unwrap().noise_enabled = false;
        let outputs = super::output_names(&s, ProcessingFamily::Merrill, None);
        assert!(!outputs.contains(&"texture.change"));
        assert!(!outputs.contains(&"reconstruction.rgb"));
        assert!(!outputs.contains(&"color-dq.rgb"));
        s.reconstruction.as_mut().unwrap().detail_enabled = true;
        assert!(
            !super::output_names(&s, ProcessingFamily::Merrill, None).contains(&"texture.change")
        );
        s.reconstruction.as_mut().unwrap().texture.fine = 0.8;
        assert!(
            super::output_names(&s, ProcessingFamily::Merrill, None).contains(&"texture.change")
        );
        s.rendering = crate::render::Rendering::Monochrome;
        assert!(
            !super::output_names(&s, ProcessingFamily::Merrill, None).contains(&"texture.change")
        );
    }

    #[test]
    fn visual_catalog_excludes_tables_and_keeps_enabled_image_stages() {
        let mut settings = crate::render::Settings::new("Sunlight", "Standard");
        settings.sharpen_amount = Some(0.);
        assert_eq!(
            super::image_outputs(&settings, ProcessingFamily::Merrill, None)
                .iter()
                .map(|o| o.name)
                .collect::<Vec<_>>(),
            [
                "final",
                "sensor.layers",
                "calibration.layers",
                "repair.layers",
                "highlight.layers",
                "highlight.density",
                "despeckle.layers",
                "color.rgb",
                "tonal-ranges.mask",
                "tonal-ranges.rgb",
                "tone.rgb"
            ]
        );
        settings.repair = Some(crate::render::RepairThreshold::Camera);
        settings.color_dq_gain = Some(1.);
        settings.saturation = 1.1;
        settings.sharpen_amount = Some(0.5);
        let images: Vec<_> = super::image_outputs(&settings, ProcessingFamily::Merrill, None)
            .iter()
            .map(|o| o.name)
            .collect();
        for name in [
            "repair.layers",
            "color-dq.rgb",
            "saturation.rgb",
            "detail.signal",
            "sharpen.rgb",
        ] {
            assert!(images.contains(&name));
        }
        assert!(!images.contains(&"black.levels") && !images.contains(&"black.histogram"));
        assert!(
            super::output_names(&settings, ProcessingFamily::Merrill, None)
                .contains(&"black.histogram")
        ); // still available to engine consumers
        settings.reconstruction = Some(Default::default());
        let images = super::image_outputs(&settings, ProcessingFamily::Merrill, None);
        assert!(images.iter().any(|image| image.name == "banding.layers"));
        for (name, kind) in [
            ("noise.layers", super::Channels::Layers),
            ("column.layers", super::Channels::Layers),
            ("noise.edges", super::Channels::Scalar),
            ("detail.ratio", super::Channels::Scalar),
            ("detail.raw-ratio", super::Channels::Scalar),
            ("pattern.mask", super::Channels::Scalar),
            ("detail.signal", super::Channels::Scalar),
            ("reconstruction.rgb", super::Channels::Rgb),
        ] {
            assert_eq!(
                images.iter().find(|o| o.name == name).unwrap().channels,
                kind
            );
        }
    }
}

#[cfg(test)]
mod quattro_tests {
    use super::*;

    #[test]
    fn a_family_whose_stages_need_metadata_offers_only_decoded_planes_before_it_arrives() {
        let mut settings = Settings::new("Sunlight", "Standard");
        settings.dehaze.amount = 20.;
        assert_eq!(
            image_outputs(&settings, ProcessingFamily::Classic, None)
                .iter()
                .map(|output| output.name)
                .collect::<Vec<_>>(),
            ["sensor.layers"]
        );
        for family in [ProcessingFamily::Classic, ProcessingFamily::Quattro] {
            // Camera stages wait for metadata. Shared stages answer for every family.
            assert_eq!(
                comparison_input(&settings, family, "repair.layers", None),
                None,
                "{family:?}"
            );
            assert_eq!(
                comparison_input(&settings, family, "dehaze.rgb", None),
                Some("dehaze.input"),
                "{family:?}"
            );
        }
        assert_eq!(
            comparison_input(&settings, ProcessingFamily::Merrill, "repair.layers", None),
            Some("calibration.layers")
        );
    }

    #[test]
    fn early_family_catalogue_is_decoded_only_and_the_decided_family_selects_the_catalogue() {
        let settings = Settings::new("Sunlight", "Standard");
        let early = image_outputs(&settings, ProcessingFamily::Quattro, None);
        assert_eq!(
            early.iter().map(|o| o.name).collect::<Vec<_>>(),
            ["sensor.rgb", "sensor.blue"]
        );
        let mut metadata = Metadata::synthetic(
            crate::source::ProcessingFamily::Quattro,
            [5888, 3672],
            [("CAMMODEL".into(), "SIGMA dp2 Quattro".into())].into(),
        )
        .calibrated(crate::source::Calibration {
            processing_version: Some([3, 1, 2, 0]),
            matrices: [(
                "CAMERAID".into(),
                crate::source::Matrix {
                    encoding: crate::source::MatrixEncoding::Float32,
                    representation: "f64",
                    dimensions: vec![1],
                    values: vec![81.],
                },
            )]
            .into(),
            ..Default::default()
        });
        let full = image_outputs(&settings, ProcessingFamily::Quattro, Some(&metadata));
        for image in full {
            let expected = if image.name.ends_with(".blue") {
                Channels::Scalar
            } else {
                Channels::Layers
            };
            assert_eq!(image.channels, expected, "{}", image.name);
        }
        metadata.record.family = ProcessingFamily::Merrill;
        metadata
            .record
            .properties
            .insert("CAMMODEL".into(), "SIGMA DP2 Merrill".into());
        let full = image_outputs(&settings, ProcessingFamily::Merrill, Some(&metadata));
        assert!(full.iter().any(|o| o.name == "final"));
        assert!(!full.iter().any(|o| o.name == "sensor.blue"));
    }
}

#[cfg(test)]
mod multiscale_inspection_test {
    use super::*;

    #[test]
    fn native_noise_planes_follow_bypasses_and_report_their_actual_inputs() {
        let mut settings = Settings {
            reconstruction: Some(Default::default()),
            merrill_noise_method: crate::render::MerrillNoiseMethod::MultiscaleRows,
            ..Default::default()
        };
        let outputs = image_outputs(&settings, ProcessingFamily::Merrill, None);
        for name in ["shield-noise.layers", "multiscale.layers"] {
            assert_eq!(
                outputs.iter().find(|o| o.name == name).unwrap().channels,
                Channels::Layers
            );
        }
        assert_eq!(
            comparison_input(
                &settings,
                ProcessingFamily::Merrill,
                "shield-noise.layers",
                None
            ),
            Some("sensor.layers")
        );
        assert_eq!(
            comparison_input(
                &settings,
                ProcessingFamily::Merrill,
                "multiscale.layers",
                None
            ),
            Some("shield-noise.layers")
        );
        assert_eq!(
            comparison_input(
                &settings,
                ProcessingFamily::Merrill,
                "calibration.layers",
                None
            ),
            Some("multiscale.layers")
        );
        settings.merrill_banding.enabled = true;
        settings.merrill_banding.method = crate::render::MerrillBandingMethod::Directional;
        assert!(
            output_names(&settings, ProcessingFamily::Merrill, None).contains(&"row-guard.layers")
        );
        assert_eq!(
            comparison_input(
                &settings,
                ProcessingFamily::Merrill,
                "row-guard.layers",
                None
            ),
            Some("shield-noise.layers")
        );
        assert_eq!(
            comparison_input(
                &settings,
                ProcessingFamily::Merrill,
                "multiscale.layers",
                None
            ),
            Some("row-guard.layers")
        );
        settings.parameters.processing_sections.noise = false;
        assert!(!output_names(&settings, ProcessingFamily::Merrill, None)
            .contains(&"multiscale.layers"));
        assert_eq!(
            comparison_input(
                &settings,
                ProcessingFamily::Merrill,
                "calibration.layers",
                None
            ),
            Some("sensor.layers")
        );
    }
    #[test]
    fn noise_bypass_hides_inactive_speckle_and_shadow_planes() {
        let mut settings = crate::render::Settings::default();
        settings.neutralize_shadows.strength = 0.8;
        assert!(
            super::output_names(&settings, ProcessingFamily::Merrill, None)
                .contains(&"shadow-neutralize.rgb")
        );
        settings.parameters.processing_sections.noise = false;
        let names = super::output_names(&settings, ProcessingFamily::Merrill, None);
        assert!(!names.contains(&"shadow-neutralize.rgb"));
        assert!(!names.contains(&"despeckle.layers"));
        assert!(settings.despeckle);
    }
}
