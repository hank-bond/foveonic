//! Resolves saved Quattro adjustments, preset choices and supported control domains.

use super::appearance;
use crate::{
    render::{Rendering, Settings},
    source::{CaptureAdjustments, Metadata, MetadataSummary, Result},
};

/// The native Smooth/Crisp value selects seven discrete restoration levels.
pub(super) fn smooth_crisp_level(value: f32) -> Result<u8> {
    if !value.is_finite() || !(0. ..=1.).contains(&value) {
        return Err("Smooth/Crisp must be between Smooth (0) and Crisp (1)".into());
    }
    let scaled = 6. * value;
    Ok((f64::from(scaled) + 0.1) as u8)
}

const EXPOSURE_RANGE: [f32; 2] = [-2., 2.];
const SHARPENING_RANGE: [f32; 2] = [-2., 2.];

/// Validate the supported photographic and reconstruction controls.
pub(in crate::render) fn validate_photographic(settings: &Settings) -> Result<()> {
    if let Some(controls) = settings.reconstruction {
        smooth_crisp_level(controls.detail)?;
    }
    if !(EXPOSURE_RANGE[0]..=EXPOSURE_RANGE[1]).contains(&settings.exposure) {
        return Err("Quattro exposure must be in -2..2 EV".into());
    }
    if settings.color_mode != crate::render::AS_SHOT
        && !appearance::MODES.contains(&settings.color_mode.as_str())
    {
        return Err("this Quattro color mode is not implemented".into());
    }
    let mut selected = settings.clone();
    normalize_photographic(&mut selected);
    // Preset availability is resolved separately against the camera catalogue.
    selected.white_balance.clone_from(&settings.white_balance);
    selected.color_mode.clone_from(&settings.color_mode);
    if selected != *settings {
        return Err("unsupported Quattro processing controls; use supported ranges and camera correction defaults".into());
    }
    Ok(())
}

pub(in crate::render) fn normalize_photographic(settings: &mut Settings) -> bool {
    let mut supported = Settings::new(&settings.white_balance, "Standard");
    // Transient UI requests participate in validation equality too. Dropping
    // them would reject a supported photograph before it can render.
    supported.dehaze = settings.dehaze;
    supported.parameters.dehaze_estimate = settings.parameters.dehaze_estimate;
    supported.parameters.color_range_preview = settings.parameters.color_range_preview;
    supported.parameters.adaptive_tone_tuning = settings.parameters.adaptive_tone_tuning;
    supported.exposure_auto = settings.exposure_auto;
    supported.exposure_auto_compensation = settings.exposure_auto_compensation;
    supported.prevent_color_clipping = settings.prevent_color_clipping;
    if settings.color_mode == crate::render::AS_SHOT
        || appearance::MODES.contains(&settings.color_mode.as_str())
    {
        supported.color_mode.clone_from(&settings.color_mode);
    }
    supported.parameters.processing_sections = settings.parameters.processing_sections;
    supported.white_balance_bias = settings.white_balance_bias;
    if !settings.parameters.processing_sections.corrections {
        supported.repair = settings.repair;
        supported.despeckle = settings.despeckle;
        supported.highlight_restoration = settings.highlight_restoration;
    }
    supported.parameters.working_scale = settings.parameters.working_scale;
    supported.parameters.processing_quality = settings.parameters.processing_quality;
    supported.parameters.preview_region = settings.parameters.preview_region;
    supported.parameters.patch_storage = settings.parameters.patch_storage;
    supported.rendering = settings.rendering;
    supported.monochrome.noise = settings.monochrome.noise;
    supported.monochrome.detail_enabled = settings.monochrome.detail_enabled;
    supported.monochrome.mix = settings.monochrome.mix;
    supported.monochrome_smoothness = settings.monochrome_smoothness;
    supported.tone_enabled = settings.tone_enabled;
    supported.saturation_enabled = settings.saturation_enabled;
    supported.corrections_enabled = settings.corrections_enabled;
    supported.color_editor_enabled = settings.color_editor_enabled;
    supported.sharpening_enabled = settings.sharpening_enabled;
    supported.exposure = settings
        .exposure
        .clamp(EXPOSURE_RANGE[0], EXPOSURE_RANGE[1]);
    supported.tone = settings.tone;
    supported.photographic = settings.photographic;
    supported.tonal_ranges = settings.tonal_ranges;
    supported.saturation = settings.saturation;
    supported.sharpen_amount = settings
        .sharpen_amount
        .map(|v| v.clamp(SHARPENING_RANGE[0], SHARPENING_RANGE[1]));
    supported.highlight_amount = settings.highlight_amount;
    supported.reconstruction = settings
        .reconstruction
        .map(|controls| crate::noise::Controls {
            chroma: controls.chroma,
            luminance: controls.luminance,
            detail: controls.detail.clamp(0., 1.),
            noise_enabled: controls.noise_enabled,
            detail_enabled: controls.detail_enabled,
            ..default_noise_controls()
        });
    supported.parameters.tiff_color_space = settings.parameters.tiff_color_space;
    supported.parameters.output_size = settings.parameters.output_size;
    supported.crop = settings.crop;
    supported.rotation = settings.rotation;
    if supported == *settings {
        return false;
    }
    *settings = supported;
    true
}

/// Camera order is retained while incomplete mode routes stay unavailable.
fn color_mode_presets(metadata: &Metadata) -> Vec<&str> {
    metadata
        .color_mode_presets()
        .into_iter()
        .filter(|mode| appearance::MODES.contains(mode))
        .collect()
}

/// Missing file adjustments use the reference file-loader defaults.
pub(in crate::render) fn default_noise_controls() -> crate::noise::Controls {
    crate::noise::Controls {
        noise_enabled: true,
        detail_enabled: true,
        chroma: 2,
        luminance: 2,
        banding: 2,
        detail: 0.5,
        texture: Default::default(),
    }
}

/// Saved normalized controls take precedence over the file-loader fallbacks.
pub(in crate::render) fn captured_noise_controls(
    record: &MetadataSummary,
) -> Result<crate::noise::Controls> {
    let captured = record.choices.adjustments()?;
    let baseline = default_noise_controls();
    let step = |value: Option<f32>, fallback: u32| -> Result<u32> {
        match value {
            Some(value) if (0. ..=1.).contains(&value) => Ok((value * 4.) as u32),
            Some(_) => Err("recorded Quattro noise must be normalized to 0..1".into()),
            None => Ok(fallback),
        }
    };
    let detail = captured.smoothness.unwrap_or(baseline.detail);
    smooth_crisp_level(detail)?;
    Ok(crate::noise::Controls {
        noise_enabled: true,
        detail_enabled: true,
        chroma: step(captured.chroma_noise, baseline.chroma)?,
        luminance: step(captured.luminance_noise, baseline.luminance)?,
        banding: step(captured.banding_noise, baseline.banding)?,
        detail,
        texture: Default::default(),
    })
}

/// Quattro's part of a record. A choice saved in the file's header as a
/// code replaces the one the camera recorded, and has no wording of its own.
pub(super) fn describe(
    properties: &std::collections::BTreeMap<String, String>,
    calibration: &crate::source::Calibration,
    window: crate::source::Recorded<[u32; 4]>,
) -> crate::source::FamilyRecord {
    use crate::source::{Choice, ProcessingFamily::Quattro};
    let recorded = |key: &str| properties.get(key).map(String::as_str);
    let adjustments =
        CaptureAdjustments::from_properties(properties).map_err(|error| error.to_string());
    let (white_balance, color_mode) = match &adjustments {
        Ok(saved) => (
            match saved.white_balance {
                Some(code) => Choice::new(None, saved_white_balance(code, calibration)),
                None => calibration.recorded_white_balance(Quattro, recorded("WB_DESC")),
            },
            match saved.color_mode {
                Some(code) => Choice::new(None, saved_color_mode(code, calibration)),
                None => calibration.recorded_color_mode(Quattro, recorded("CM_DESC")),
            },
        ),
        Err(error) => (
            Choice::new(recorded("WB_DESC"), Err(error.clone())),
            Choice::new(recorded("CM_DESC"), Err(error.clone())),
        ),
    };
    crate::source::FamilyRecord {
        window,
        white_balance,
        color_mode,
        monochrome: recorded_monochrome(properties),
        adjustments,
    }
}

/// Resolve saved presets through this camera's actual metadata catalogue.
fn saved_white_balance(
    code: u16,
    calibration: &crate::source::Calibration,
) -> crate::source::Recorded<String> {
    let aliases: &[&str] = match code {
        1 => &["Auto"],
        2 => &["Sunlight", "Daylight"],
        3 => &["Shade"],
        4 => &["Overcast"],
        5 => &["Incandescent"],
        6 => &["Fluorescent"],
        7 => &["Flash"],
        8 => &["Custom"],
        10 => &["AutoLSP"],
        11 => &["ColorTemp"],
        _ => return Err(format!("unsupported saved Quattro white balance {code}")),
    };
    calibration
        .white_balance_names(crate::source::ProcessingFamily::Quattro)
        .into_iter()
        .find(|name| aliases.iter().any(|alias| name.eq_ignore_ascii_case(alias)))
        .map(str::to_owned)
        .ok_or_else(|| "saved Quattro white balance is absent from camera calibration".into())
}

fn saved_color_mode(
    code: u16,
    calibration: &crate::source::Calibration,
) -> crate::source::Recorded<String> {
    let aliases: &[&str] = match code {
        3 => &["Standard"],
        4 => &["Vivid"],
        5 => &["Neutral"],
        6 => &["Portrait"],
        7 => &["Landscape"],
        8 => &["FCBlue", "FOVClassicBlue"],
        9 => &["SunsetRed"],
        10 => &["ForestGreen", "FOVClassicGreen"],
        11 => &["FCYellow", "FOVClassicYellow"],
        12 => &["Cinema"],
        13 => &["TealOrange"],
        _ => return Err(format!("unsupported saved Quattro color mode {code}")),
    };
    calibration
        .color_mode_names(crate::source::ProcessingFamily::Quattro)
        .into_iter()
        .find(|name| aliases.iter().any(|alias| name.eq_ignore_ascii_case(alias)))
        .map(str::to_owned)
        .ok_or_else(|| "saved Quattro color mode is absent from camera calibration".into())
}

/// Header mark interpretation belongs beside the family's saved adjustments.
fn recorded_monochrome(
    properties: &std::collections::BTreeMap<String, String>,
) -> crate::source::Recorded<bool> {
    let marks = properties
        .get("X3F_MARK_BITS")
        .map(|value| value.parse::<u32>())
        .transpose()
        .map_err(|error| error.to_string())?
        .unwrap_or(0);
    Ok(marks & 2 != 0)
}

/// Initialize a new photo before explicit edits are applied.
fn apply_capture_defaults(settings: &mut Settings, record: &MetadataSummary) -> Result<()> {
    let captured = record.choices.adjustments()?;
    let (exposure, contrast, shadows, highlights) = if settings.is_monochrome() {
        (
            captured.mono_exposure,
            captured.mono_contrast,
            captured.mono_shadows,
            captured.mono_highlights,
        )
    } else {
        (
            captured.exposure,
            captured.contrast,
            captured.shadows,
            captured.highlights,
        )
    };
    settings.exposure = exposure.unwrap_or(0.);
    settings.tone.contrast = f64::from(contrast.unwrap_or(0.));
    settings.tone.shadows = f64::from(shadows.unwrap_or(0.));
    settings.tone.highlights = f64::from(highlights.unwrap_or(0.));
    settings.saturation = 1. + captured.saturation.unwrap_or(0.) * 0.5;
    // Leave source-derived sharpening unresolved so a rendering-mode switch
    // selects the matching color or monochrome header value.
    settings.sharpen_amount = None;
    settings.monochrome.mix = captured
        .mono_mix
        .unwrap_or(crate::render::MonochromeControls::default().mix);
    settings.monochrome.noise =
        (captured.mono_luminance_noise.unwrap_or(0.5).clamp(0., 1.) * 4.) as u32;
    settings.validate_values()
}

fn default_rendering(record: &MetadataSummary) -> Result<Rendering> {
    Ok(if record.choices.monochrome.clone()? {
        Rendering::Monochrome
    } else {
        Rendering::Color
    })
}

/// Resolve the values displayed and restored by the family's editing controls.
fn editing_defaults(record: &MetadataSummary, rendering: Rendering) -> Result<Settings> {
    let mut defaults = Settings {
        rendering,
        ..Settings::default()
    };
    apply_capture_defaults(&mut defaults, record)?;
    let captured = record.choices.adjustments()?;
    defaults.reconstruction = Some(captured_noise_controls(record)?);
    defaults.monochrome_smoothness = Some(captured.mono_smoothness.unwrap_or(0.5));
    // Fresh defaults leave the amount to the capture, so this is what they resolve to.
    defaults.sharpen_amount = Some(default_sharpen_amount(&defaults, record)?);
    defaults.highlight_amount = Some(captured.highlight_correction.unwrap_or(1.));
    Ok(defaults)
}

/// Optional channel sharpening follows the saved color or monochrome adjustment.
pub(in crate::render) fn default_sharpen_amount(
    settings: &Settings,
    record: &MetadataSummary,
) -> Result<f32> {
    let captured = record.choices.adjustments()?;
    Ok(if settings.is_monochrome() {
        captured.mono_sharpness
    } else {
        captured.sharpness
    }
    .unwrap_or(0.))
}

impl crate::render::Family for super::Quattro {
    fn id(&self) -> crate::source::ProcessingFamily {
        crate::source::ProcessingFamily::Quattro
    }

    fn name(&self) -> &'static str {
        "Quattro"
    }

    fn decoded_cache_default(&self) -> bool {
        true
    }

    fn uses_cap_calibration(&self) -> bool {
        false
    }

    fn thumb_scale(&self) -> crate::render::Scale {
        crate::render::Scale::new(8).expect("preview scales are powers of two")
    }

    fn exposure_range(&self) -> [f32; 2] {
        EXPOSURE_RANGE
    }

    fn reference_sharpening_range(&self) -> [f32; 2] {
        SHARPENING_RANGE
    }

    fn default_noise_controls(&self) -> crate::noise::Controls {
        default_noise_controls()
    }

    fn default_noise_controls_for_metadata(
        &self,
        metadata: &Metadata,
    ) -> Result<crate::noise::Controls> {
        captured_noise_controls(&metadata.record)
    }

    fn default_rendering(&self, record: &MetadataSummary) -> Result<Rendering> {
        default_rendering(record)
    }

    fn apply_capture_defaults(
        &self,
        settings: &mut Settings,
        record: &MetadataSummary,
    ) -> Result<()> {
        apply_capture_defaults(settings, record)
    }

    fn editing_defaults(&self, record: &MetadataSummary, rendering: Rendering) -> Result<Settings> {
        editing_defaults(record, rendering)
    }

    /// Full metadata checks the variant's geometry and processing version.
    fn editing_available(&self, metadata: Option<&Metadata>) -> bool {
        metadata.is_none_or(|metadata| {
            super::inspection::outputs(Some(metadata))
                .iter()
                .any(|output| output.name == "final")
        })
    }

    fn white_balance_active(&self, settings: &Settings) -> bool {
        !settings.is_monochrome()
    }

    fn color_mode_active(&self, settings: &Settings) -> bool {
        !settings.is_monochrome()
    }

    fn color_mode_presets<'a>(&self, metadata: &'a Metadata) -> Vec<&'a str> {
        color_mode_presets(metadata)
    }

    fn highlights_active(&self, _settings: &Settings) -> bool {
        false
    }

    fn color_dq_adjustable(&self) -> bool {
        false
    }

    fn noise_adjustable(&self) -> bool {
        true
    }

    fn noise_holds_speckles(&self) -> bool {
        false
    }

    fn owns_field(&self, pointer: &str) -> bool {
        pointer == "/monochrome_smoothness"
    }

    fn clear_own_controls(&self, settings: &mut Settings) -> bool {
        let changed =
            settings.highlight_amount.is_some() || settings.monochrome_smoothness.is_some();
        settings.highlight_amount = None;
        settings.monochrome_smoothness = None;
        changed
    }

    /// Other families also keep sharpening unsigned, which only Quattro's control lets go negative.
    fn reject_own_controls(&self, settings: &Settings) -> Result<()> {
        if settings.monochrome_smoothness.is_some() {
            return Err("monochrome Smooth/Crisp is unavailable for this camera family".into());
        }
        if settings.highlight_amount.is_some() {
            return Err("this recipe uses its existing highlight threshold controls".into());
        }
        if settings.sharpen_amount.is_some_and(|value| value < 0.) {
            return Err("sharpening amount must be nonnegative for this camera".into());
        }
        Ok(())
    }

    fn inspection_outputs(
        &self,
        _settings: &Settings,
        metadata: Option<&Metadata>,
    ) -> Vec<&'static str> {
        super::inspection::outputs(metadata)
            .into_iter()
            .map(|output| output.name)
            .collect()
    }

    fn inspection_comparison(
        &self,
        _settings: &Settings,
        output: &str,
        metadata: Option<&Metadata>,
    ) -> Option<&'static str> {
        super::inspection::comparison_input(metadata?, output)
    }

    fn normalize(&self, settings: &mut Settings) -> bool {
        let others_changed = crate::render::family::clear_other_families(self.id(), settings);
        normalize_photographic(settings) || others_changed
    }

    fn validate(&self, settings: &Settings) -> Result<()> {
        crate::render::family::validate_shared(settings)?;
        crate::render::family::reject_other_families(self.id(), settings)?;
        validate_photographic(settings)
    }
}
