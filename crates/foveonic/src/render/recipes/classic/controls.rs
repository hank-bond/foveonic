//! Answers what Classic offers the editor and fits recipes to it.

use super::Classic;
use crate::{
    render::{
        ColorFieldControls, Family, HighlightMode, Rendering, RepairThreshold, Scale, Settings,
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
        offers: calibration.offers(ProcessingFamily::Classic),
    }
}

impl Family for Classic {
    fn id(&self) -> ProcessingFamily {
        ProcessingFamily::Classic
    }

    fn name(&self) -> &'static str {
        "Classic"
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

    /// Classic monochrome skips chromatic highlight reconstruction.
    fn highlights_active(&self, settings: &Settings) -> bool {
        !settings.is_monochrome()
    }

    fn noise_holds_speckles(&self) -> bool {
        false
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
        before != fitted(settings)
    }
}
