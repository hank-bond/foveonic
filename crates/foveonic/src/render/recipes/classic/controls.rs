//! Answers what Classic offers the editor and fits recipes to it.

use super::Classic;
use crate::{
    render::{
        ColorFieldControls, Family, HighlightMode, MonochromeControls, Rendering, RepairThreshold,
        Scale, Settings,
    },
    source::{Metadata, MetadataSummary, ProcessingFamily, Result},
};

/// Classic's part of a record.
pub(super) fn describe(
    properties: &std::collections::BTreeMap<String, String>,
    calibration: &crate::source::Calibration,
    window: crate::source::Recorded<[u32; 4]>,
) -> crate::source::FamilyRecord {
    let recorded = |key: &str| properties.get(key).map(String::as_str);
    crate::source::FamilyRecord {
        window,
        white_balance: calibration
            .recorded_white_balance(ProcessingFamily::Classic, recorded("WB_DESC")),
        color_mode: calibration.recorded_color_mode(ProcessingFamily::Classic, recorded("CM_DESC")),
        monochrome: Ok(false),
        adjustments: Ok(Default::default()),
    }
}

impl Family for Classic {
    fn id(&self) -> ProcessingFamily {
        ProcessingFamily::Classic
    }

    fn name(&self) -> &'static str {
        "Classic"
    }

    fn decoded_cache_default(&self) -> bool {
        false
    }

    fn uses_cap_calibration(&self) -> bool {
        false
    }

    /// Thumb keeps the smaller Classic captures at the same grid as Draft.
    fn thumb_scale(&self) -> Scale {
        Scale::new(4).expect("preview scales are powers of two")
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

    fn default_rendering(&self, _record: &MetadataSummary) -> Result<Rendering> {
        Ok(Rendering::Color)
    }

    fn apply_capture_defaults(
        &self,
        settings: &mut Settings,
        _record: &MetadataSummary,
    ) -> Result<()> {
        settings.reconstruction = Some(self.default_noise_controls());
        Ok(())
    }

    fn white_balance_active(&self, settings: &Settings) -> bool {
        !settings.is_monochrome()
    }

    /// Classic color modes also select the monochrome sensor mixture and appearance.
    fn color_mode_active(&self, _settings: &Settings) -> bool {
        true
    }

    fn color_mode_presets<'a>(&self, metadata: &'a Metadata) -> Vec<&'a str> {
        metadata.color_mode_presets()
    }

    /// Classic monochrome skips chromatic highlight reconstruction.
    fn highlights_active(&self, settings: &Settings) -> bool {
        !settings.is_monochrome()
    }

    fn color_dq_adjustable(&self) -> bool {
        false
    }

    fn noise_adjustable(&self) -> bool {
        false
    }

    fn noise_holds_speckles(&self) -> bool {
        false
    }

    fn owns_field(&self, _pointer: &str) -> bool {
        false
    }

    fn clear_own_controls(&self, _settings: &mut Settings) -> bool {
        false
    }

    fn reject_own_controls(&self, _settings: &Settings) -> Result<()> {
        Ok(())
    }

    fn inspection_outputs(
        &self,
        settings: &Settings,
        metadata: Option<&Metadata>,
    ) -> Vec<&'static str> {
        super::inspection::outputs(metadata, settings)
    }

    fn inspection_comparison(
        &self,
        settings: &Settings,
        output: &str,
        metadata: Option<&Metadata>,
    ) -> Option<&'static str> {
        super::inspection::comparison(metadata?, settings, output)
    }

    fn normalize(&self, settings: &mut Settings) -> bool {
        let others_changed = crate::render::family::clear_other_families(self.id(), settings);
        let fitted = |settings: &Settings| {
            (
                settings.monochrome,
                settings.reconstruction,
                settings.highlight_mode,
                settings.highlight_threshold_ev,
                settings.color_field,
                settings.row_correction,
                settings.repair,
                settings.color_dq_gain,
            )
        };
        let before = fitted(settings);
        settings.monochrome = Default::default();
        settings.reconstruction = settings.reconstruction.map(|_| Default::default());
        settings.highlight_mode = HighlightMode::Classic;
        settings.highlight_threshold_ev = None;
        settings.color_field = ColorFieldControls::default();
        settings.row_correction = true;
        settings.repair = settings.repair.map(|_| RepairThreshold::Camera);
        settings.color_dq_gain = None;
        others_changed || before != fitted(settings)
    }

    fn validate(&self, settings: &Settings) -> Result<()> {
        crate::render::family::validate_shared(settings)?;
        crate::render::family::reject_other_families(self.id(), settings)?;
        if settings.is_monochrome()
            && settings.monochrome != Default::default()
            && settings.monochrome
                != (MonochromeControls {
                    detail_enabled: settings.parameters.processing_sections.detail,
                    ..Default::default()
                })
        {
            return Err("Classic monochrome uses its camera mixture and reconstruction. Merrill monochrome mix, noise and banding overrides are unsupported".into());
        }
        if settings
            .repair
            .is_some_and(|value| value != RepairThreshold::Camera)
        {
            return Err("Classic repair uses its exposure-derived cutoff, manual Merrill badness is unsupported".into());
        }
        if settings.highlight_restoration
            && (settings.highlight_mode != HighlightMode::Classic
                || settings.highlight_threshold_ev.is_some())
        {
            return Err("Classic rendering currently supports its camera highlight threshold and streaming neutralization".into());
        }
        if !settings.row_correction {
            return Err(
                "Classic calibration currently requires its camera row-correction contract".into(),
            );
        }
        if settings.color_field != ColorFieldControls::default() {
            return Err("Classic rendering does not support color-field controls".into());
        }
        if settings.color_dq_gain.is_some() {
            return Err(
                "Classic nonlinear camera color does not yet support a ColorDQ gain override"
                    .into(),
            );
        }
        if settings.reconstruction.is_some_and(|controls| {
            controls != crate::noise::Controls::default()
                && controls
                    != crate::noise::Controls {
                        noise_enabled: settings.parameters.processing_sections.noise,
                        detail_enabled: settings.parameters.processing_sections.detail,
                        ..Default::default()
                    }
        }) {
            return Err(
                "Classic reconstruction currently supports the reference control defaults".into(),
            );
        }
        Ok(())
    }
}
