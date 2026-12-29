//! Answers what Merrill offers the editor and fits recipes to it.

use super::Merrill;
use crate::{
    render::{Family, Recipe, Rendering, Scale},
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
        offers: calibration.offers(ProcessingFamily::Merrill),
    }
}

impl Family for Merrill {
    fn id(&self) -> ProcessingFamily {
        ProcessingFamily::Merrill
    }

    fn name(&self) -> &'static str {
        "Merrill"
    }

    fn uses_cap_calibration(&self) -> bool {
        true
    }

    fn thumb_scale(&self) -> Scale {
        Scale::new(8).expect("preview scales are powers of two")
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

    fn apply_capture_defaults(
        &self,
        settings: &mut Recipe,
        _record: &MetadataSummary,
    ) -> Result<()> {
        settings.set_layer_controls(self.default_noise_controls());
        Ok(())
    }

    fn editing_defaults(&self, record: &MetadataSummary, rendering: Rendering) -> Result<Recipe> {
        let mut defaults = Recipe {
            rendering,
            ..Recipe::default()
        };
        self.apply_capture_defaults(&mut defaults, record)?;
        defaults.highlight_threshold = Some(super::native_layers::CAMERA_THRESHOLD);
        Ok(defaults)
    }

    fn white_balance_active(&self, _settings: &Recipe) -> bool {
        true
    }

    fn color_mode_active(&self, settings: &Recipe) -> bool {
        !settings.is_monochrome()
    }

    fn highlights_active(&self, _settings: &Recipe) -> bool {
        true
    }

    fn inspection_outputs(
        &self,
        settings: &crate::render::RenderRequest,
        _metadata: Option<&Metadata>,
    ) -> Vec<&'static str> {
        super::inspection::outputs(settings)
    }

    fn inspection_comparison(
        &self,
        settings: &crate::render::RenderRequest,
        output: &str,
        _metadata: Option<&Metadata>,
    ) -> Option<&'static str> {
        super::inspection::comparison(settings, output)
    }

    fn normalize(&self, _settings: &mut Recipe) -> bool {
        false
    }
}
