//! Answers what Merrill offers the editor and fits recipes to it.

use super::Merrill;
use crate::{
    render::{Family, MerrillNoiseMethod, Rendering, Scale, Settings},
    source::{Metadata, MetadataSummary, ProcessingFamily, Result},
};

/// Merrill's part of a record. Monochrome is one of the camera's color modes
/// and has no entry among the color calibrations.
pub(super) fn describe(
    properties: &std::collections::BTreeMap<String, String>,
    calibration: &crate::source::Calibration,
    window: crate::source::Recorded<[u32; 4]>,
) -> crate::source::FamilyRecord {
    let recorded = |key: &str| properties.get(key).map(String::as_str);
    let mode = recorded("CM_DESC");
    crate::source::FamilyRecord {
        window,
        white_balance: calibration
            .recorded_white_balance(ProcessingFamily::Merrill, recorded("WB_DESC")),
        color_mode: calibration.recorded_color_mode(ProcessingFamily::Merrill, mode),
        monochrome: Ok(mode.is_some_and(|mode| mode.trim().eq_ignore_ascii_case("Monochrome"))),
        adjustments: Ok(Default::default()),
    }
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

    fn editing_available(&self, _metadata: Option<&Metadata>) -> bool {
        true
    }

    fn default_rendering(&self, record: &MetadataSummary) -> Result<Rendering> {
        Ok(if record.choices.monochrome.clone()? {
            Rendering::Monochrome
        } else {
            Rendering::Color
        })
    }

    fn default_color_mode(&self, metadata: &Metadata) -> Result<String> {
        let choices = &metadata.record.choices;
        if choices.monochrome.clone()? {
            Ok("Standard".into())
        } else {
            Ok(choices.color_mode.value()?.clone())
        }
    }

    fn apply_capture_defaults(
        &self,
        settings: &mut Settings,
        _record: &MetadataSummary,
    ) -> Result<()> {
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

    fn noise_holds_speckles(&self) -> bool {
        true
    }

    fn owns_field(&self, pointer: &str) -> bool {
        pointer.starts_with("/merrill_")
            || pointer.starts_with("/color_field")
            || matches!(pointer, "/highlight_mode" | "/highlight_threshold_ev")
    }

    fn clear_own_controls(&self, settings: &mut Settings) -> bool {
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

    fn reject_own_controls(&self, settings: &Settings) -> Result<()> {
        if settings.neutralize_shadows != Default::default() {
            return Err("Neutralize shadows is available only for Merrill cameras".into());
        }
        if settings.merrill_speckles != Default::default() {
            return Err(
                "speckle threshold and size controls are available only for Merrill cameras".into(),
            );
        }
        if settings.merrill_banding != Default::default() {
            return Err(
                "directional banding controls are available only for Merrill cameras".into(),
            );
        }
        if settings.merrill_noise_method != MerrillNoiseMethod::Reference {
            return Err("multiscale noise methods are available only for Merrill cameras".into());
        }
        Ok(())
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
        let others_changed = crate::render::family::clear_other_families(self.id(), settings);
        // Off is stored as controls with noise disabled. Missing controls,
        // as 0.3.0 to 0.4.0 saved an off checkbox, mean the camera default.
        let missing = settings.reconstruction.is_none();
        settings
            .reconstruction
            .get_or_insert(self.default_noise_controls());
        others_changed || missing
    }

    fn validate(&self, settings: &Settings) -> Result<()> {
        crate::render::family::validate_shared(settings)?;
        crate::render::family::reject_other_families(self.id(), settings)
    }
}
