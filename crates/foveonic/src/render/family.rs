//! Declares what the editor, shared rendering and the disk cache ask of a camera family.

use super::{Rendering, Settings, AS_SHOT};
use crate::source::{Metadata, MetadataSummary, ProcessingFamily, Result};

/// The camera's normal color look.
pub(crate) const STANDARD_COLOR_MODE: &str = "Standard";

/// What a camera family offers the editor, how it fits a recipe and how its
/// files are cached. Each family answers beside its own recipe, so shared code
/// and the editor ask here and do not branch on the family.
pub trait Family {
    /// The saved identity of this family.
    fn id(&self) -> ProcessingFamily;

    /// The name shown in the interface.
    fn name(&self) -> &'static str;

    /// Whether a lens-cap noise calibration applies to this family's photos.
    fn uses_cap_calibration(&self) -> bool;

    /// The working scale of the Thumb preview.
    fn thumb_scale(&self) -> super::Scale;

    /// Authored exposure limits before extending the row to a captured automatic value.
    fn exposure_range(&self) -> [f32; 2];

    /// The signed range of the original sharpening control.
    fn reference_sharpening_range(&self) -> [f32; 2];

    /// The recipe's noise and detail baseline when the file records none.
    fn default_noise_controls(&self) -> crate::noise::Controls;

    /// The noise and detail choices the file records, over that baseline.
    fn recorded_noise_controls(&self, _record: &MetadataSummary) -> Result<crate::noise::Controls> {
        Ok(self.default_noise_controls())
    }

    /// The rendering the capture selects, independently of color looks.
    fn default_rendering(&self, record: &MetadataSummary) -> Result<Rendering>;

    /// The white balance As Shot resolves to.
    fn default_white_balance(&self, metadata: &Metadata) -> Result<String> {
        Ok(metadata.record.choices.white_balance.value()?.clone())
    }

    /// The color mode As Shot resolves to: the recorded mode where the
    /// camera offers it, otherwise Standard, the camera's normal look. A
    /// capture shot in monochrome, for one, may record no look it offers.
    fn default_color_mode(&self, metadata: &Metadata) -> String {
        let record = &metadata.record;
        match record.choices.color_mode.value() {
            Ok(mode) if offers_color_mode(record, mode) => mode.clone(),
            _ => STANDARD_COLOR_MODE.into(),
        }
    }

    /// Initialize a new photo before applying saved edits or explicit overrides.
    /// Existing editing settings must not be passed to this initializer.
    fn apply_capture_defaults(
        &self,
        settings: &mut Settings,
        record: &MetadataSummary,
    ) -> Result<()>;

    /// Resolve display and reset values without changing an existing editing recipe.
    /// Source-following options become concrete values in this snapshot only.
    fn editing_defaults(&self, record: &MetadataSummary, rendering: Rendering) -> Result<Settings> {
        let mut defaults = Settings {
            rendering,
            ..Settings::default()
        };
        self.apply_capture_defaults(&mut defaults, record)?;
        Ok(defaults)
    }

    /// Whether this camera variant can be edited. Before full rendering
    /// metadata arrives, every camera of the family is taken to be.
    fn editing_available(&self, metadata: Option<&Metadata>) -> bool;

    /// Inactive white balance remains stored while the recipe selects its own calibration.
    fn white_balance_active(&self, settings: &Settings) -> bool;

    /// An inactive color mode remains stored while the recipe selects its own appearance.
    fn color_mode_active(&self, settings: &Settings) -> bool;

    /// Whether highlight reconstruction applies to these settings.
    fn highlights_active(&self, settings: &Settings) -> bool;

    /// Whether the Noise section holds the speckle, row and shadow-neutralizing
    /// controls, which otherwise sit under Corrections.
    fn noise_holds_speckles(&self) -> bool;

    /// The camera stages that can be inspected, in pipeline order. Without
    /// full metadata, only what decoding establishes.
    fn inspection_outputs(
        &self,
        settings: &Settings,
        metadata: Option<&Metadata>,
    ) -> Vec<&'static str>;

    /// The stage a camera output is compared against: the operation's actual
    /// input. A family whose stages depend on full metadata answers `None`
    /// without it.
    fn inspection_comparison(
        &self,
        settings: &Settings,
        output: &str,
        metadata: Option<&Metadata>,
    ) -> Option<&'static str>;

    /// Restore unsupported saved adjustments to their supported defaults, and
    /// report whether anything changed. Preserve effect on/off selections and
    /// photographic edits.
    fn normalize(&self, settings: &mut Settings) -> bool;
}

/// The family with this saved identity.
pub fn family(id: ProcessingFamily) -> &'static dyn Family {
    super::recipes::family_recipe(id)
}

/// The family of the camera that recorded this metadata.
pub fn family_of(metadata: &Metadata) -> Result<&'static dyn Family> {
    Ok(family(metadata.record.family))
}

/// Whether As Shot's color mode is Standard in place of the mode the file
/// recorded, because the camera does not offer it or the file names none.
pub fn standard_replaces_recorded_color_mode(record: &MetadataSummary) -> bool {
    !record
        .choices
        .color_mode
        .value()
        .is_ok_and(|mode| offers_color_mode(record, mode))
}

/// Whether the photo's camera offers this color mode.
pub(crate) fn offers_color_mode(record: &MetadataSummary, mode: &str) -> bool {
    record
        .offers
        .color_modes
        .iter()
        .any(|offered| offered == mode)
}

/// The first camera option `settings` render with that the photo's camera
/// does not offer, with its control's label. A stored option the rendering
/// does not use stays as it is.
pub(super) fn unoffered_choice(
    record: &MetadataSummary,
    settings: &Settings,
) -> Option<(&'static str, String)> {
    let family = family(record.family);
    [
        (
            "/white_balance",
            &settings.white_balance,
            family.white_balance_active(settings),
        ),
        (
            "/color_mode",
            &settings.color_mode,
            family.color_mode_active(settings),
        ),
    ]
    .into_iter()
    .find_map(|(id, option, active)| {
        (active && !super::controls::camera_options(id, record).contains(&option.as_str())).then(
            || {
                (
                    super::controls::find(id).expect("a control").label,
                    option.clone(),
                )
            },
        )
    })
}

/// Display name of a white-balance or color-mode option.
pub fn option_label(option: &str) -> &str {
    if option == AS_SHOT {
        "As Shot"
    } else {
        option
    }
}

/// The requests every family rejects.
pub(super) fn validate_shared(settings: &Settings) -> Result<()> {
    if settings.adaptive_tone_active() && settings.parameters.preview_region.is_some() {
        return Err("adaptive base responses require whole-photo processing".into());
    }
    Ok(())
}

#[cfg(test)]
#[path = "family_test.rs"]
mod tests;
