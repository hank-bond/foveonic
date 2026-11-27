//! Answers what Merrill offers the editor and fits recipes to it.

use super::Merrill;
use crate::{
    render::{Family, MerrillNoiseMethod, Rendering, Scale, Settings},
    source::{Metadata, ProcessingFamily, Result},
};

fn recorded_monochrome(metadata: &Metadata) -> bool {
    metadata
        .properties
        .get("CM_DESC")
        .is_some_and(|mode| mode.trim().eq_ignore_ascii_case("Monochrome"))
}

impl Family for Merrill {
    fn id(&self) -> ProcessingFamily {
        ProcessingFamily::Merrill
    }

    fn name(&self) -> &'static str {
        "Merrill"
    }

    fn decoded_cache_default(&self) -> bool {
        true
    }

    fn uses_cap_calibration(&self) -> bool {
        true
    }

    fn thumb_scale(&self) -> Scale {
        Scale::new(8).expect("preview scales are powers of two")
    }

    fn exposure_range(&self) -> [f32; 2] {
        [-4., 4.]
    }

    fn reference_sharpening_range(&self) -> [f32; 2] {
        [0., 2.]
    }

    fn default_noise_controls(&self) -> crate::noise::Controls {
        Default::default()
    }

    fn editing_available(&self, _metadata: Option<&Metadata>, _camera_model: Option<&str>) -> bool {
        true
    }

    fn default_rendering(&self, metadata: &Metadata) -> Result<Rendering> {
        Ok(if recorded_monochrome(metadata) {
            Rendering::Monochrome
        } else {
            Rendering::Color
        })
    }

    fn default_white_balance(&self, metadata: &Metadata) -> Result<String> {
        metadata.recorded_white_balance()
    }

    fn default_color_mode(&self, metadata: &Metadata) -> Result<String> {
        if recorded_monochrome(metadata) {
            Ok("Standard".into())
        } else {
            metadata.recorded_color_mode()
        }
    }

    fn apply_capture_defaults(&self, settings: &mut Settings, _metadata: &Metadata) -> Result<()> {
        settings.reconstruction = Some(self.default_noise_controls());
        Ok(())
    }

    fn white_balance_active(&self, _settings: &Settings) -> bool {
        true
    }

    fn color_mode_active(&self, settings: &Settings) -> bool {
        !settings.is_monochrome()
    }

    fn color_mode_presets<'a>(&self, metadata: &'a Metadata) -> Vec<&'a str> {
        metadata.color_mode_presets()
    }

    fn highlights_active(&self, _settings: &Settings) -> bool {
        true
    }

    fn color_dq_adjustable(&self) -> bool {
        true
    }

    fn noise_adjustable(&self) -> bool {
        true
    }

    fn adjusts_field(&self, pointer: &str) -> bool {
        !super::super::quattro::owns_field(pointer)
            && crate::render::family::adjusts_shared_field(self, pointer)
    }

    fn inspection_outputs(
        &self,
        settings: &Settings,
        _metadata: Option<&Metadata>,
    ) -> Vec<&'static str> {
        super::inspection::outputs(settings)
    }

    fn inspection_comparison(
        &self,
        settings: &Settings,
        output: &str,
        _metadata: Option<&Metadata>,
    ) -> Option<&'static str> {
        super::inspection::comparison(settings, output)
    }

    fn normalize(&self, settings: &mut Settings) -> bool {
        let quattro_changed = super::super::quattro::clear_controls(settings);
        // Off is stored as controls with noise disabled. Missing controls,
        // as 0.3.0 to 0.4.0 saved an off checkbox, mean the camera default.
        let missing = settings.reconstruction.is_none();
        settings
            .reconstruction
            .get_or_insert(self.default_noise_controls());
        quattro_changed || missing
    }

    fn validate(&self, settings: &Settings) -> Result<()> {
        crate::render::family::validate_shared(settings)?;
        super::super::quattro::reject_controls(settings)
    }
}

/// Restore the adjustments only Merrill offers to their defaults, and report
/// whether anything changed.
pub(in crate::render) fn clear_controls(settings: &mut Settings) -> bool {
    let changed = settings.neutralize_shadows != Default::default()
        || settings.merrill_speckles != Default::default()
        || settings.merrill_banding != Default::default()
        || settings.merrill_noise_method != MerrillNoiseMethod::Reference;
    settings.neutralize_shadows = Default::default();
    settings.merrill_speckles = Default::default();
    settings.merrill_banding = Default::default();
    settings.merrill_noise_method = MerrillNoiseMethod::Reference;
    changed
}

/// Whether the recipe field at this JSON pointer is one only Merrill offers.
pub(in crate::render) fn owns_field(pointer: &str) -> bool {
    pointer.starts_with("/merrill_")
        || pointer.starts_with("/color_field")
        || matches!(pointer, "/highlight_mode" | "/highlight_threshold_ev")
}

/// Reject the adjustments only Merrill offers.
pub(in crate::render) fn reject_controls(settings: &Settings) -> Result<()> {
    if settings.neutralize_shadows != Default::default() {
        return Err("Neutralize shadows is available only for Merrill cameras".into());
    }
    if settings.merrill_speckles != Default::default() {
        return Err(
            "speckle threshold and size controls are available only for Merrill cameras".into(),
        );
    }
    if settings.merrill_banding != Default::default() {
        return Err("directional banding controls are available only for Merrill cameras".into());
    }
    if settings.merrill_noise_method != MerrillNoiseMethod::Reference {
        return Err("multiscale noise methods are available only for Merrill cameras".into());
    }
    Ok(())
}
