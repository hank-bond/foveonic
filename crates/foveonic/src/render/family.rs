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
    fn default_noise_controls_for_metadata(
        &self,
        _metadata: &Metadata,
    ) -> Result<crate::noise::Controls> {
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
            Ok(mode) if !standard_replaces_recorded_color_mode(record) => mode.clone(),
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

    /// Whether the ColorDQ gain can be overridden.
    fn color_dq_adjustable(&self) -> bool;

    /// Whether the noise and detail controls can leave their defaults.
    fn noise_adjustable(&self) -> bool;

    /// Whether the Noise section holds the speckle, row and shadow-neutralizing
    /// controls, which otherwise sit under Corrections.
    fn noise_holds_speckles(&self) -> bool;

    /// Whether the recipe field at this JSON pointer is one only this family offers.
    fn owns_field(&self, pointer: &str) -> bool;

    /// Restore the adjustments only this family offers to their defaults, and
    /// report whether anything changed.
    fn clear_own_controls(&self, settings: &mut Settings) -> bool;

    /// Reject the adjustments only this family offers.
    fn reject_own_controls(&self, settings: &Settings) -> Result<()>;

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

    /// Reject unsupported requests without silently changing processing choices.
    /// Numeric validity and camera metadata requirements are checked separately.
    fn validate(&self, settings: &Settings) -> Result<()>;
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
        .is_ok_and(|mode| CameraChoice::ColorMode.offered(record, mode))
}

/// A recipe field that names one of the camera's own choices.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum CameraChoice {
    WhiteBalance,
    ColorMode,
}

impl CameraChoice {
    const ALL: [Self; 2] = [Self::WhiteBalance, Self::ColorMode];

    /// The field's name in messages.
    pub fn label(self) -> &'static str {
        match self {
            Self::WhiteBalance => "white balance",
            Self::ColorMode => "color mode",
        }
    }

    /// The options a photo's camera offers for this field, in camera order,
    /// with As Shot first.
    pub fn options(self, record: &MetadataSummary) -> Vec<&str> {
        std::iter::once(AS_SHOT)
            .chain(self.offered_names(record).iter().map(String::as_str))
            .collect()
    }

    pub(crate) fn offered(self, record: &MetadataSummary, option: &str) -> bool {
        option == AS_SHOT || self.offered_names(record).iter().any(|name| name == option)
    }

    fn offered_names(self, record: &MetadataSummary) -> &[String] {
        match self {
            Self::WhiteBalance => &record.offers.white_balances,
            Self::ColorMode => &record.offers.color_modes,
        }
    }

    fn active(self, settings: &Settings, family: &dyn Family) -> bool {
        match self {
            Self::WhiteBalance => family.white_balance_active(settings),
            Self::ColorMode => family.color_mode_active(settings),
        }
    }

    fn value(self, settings: &Settings) -> &str {
        match self {
            Self::WhiteBalance => &settings.white_balance,
            Self::ColorMode => &settings.color_mode,
        }
    }

    pub(crate) fn value_mut(self, settings: &mut Settings) -> &mut String {
        match self {
            Self::WhiteBalance => &mut settings.white_balance,
            Self::ColorMode => &mut settings.color_mode,
        }
    }
}

/// A choice a photo kept because its camera does not offer the one applied.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeptChoice {
    pub choice: CameraChoice,
    /// The option the photo's camera does not offer.
    pub unavailable: String,
}

/// Fit `settings`, which another photo or a saved source gave a photo whose
/// settings were `current`, to that photo: each camera choice its camera does
/// not offer keeps `current`'s, and its family fits the rest. Returns the
/// choices kept.
pub fn fit_to_photo(
    record: &MetadataSummary,
    settings: &mut Settings,
    current: &Settings,
) -> Vec<KeptChoice> {
    let mut kept = Vec::new();
    for choice in CameraChoice::ALL {
        let own = choice.value(current);
        let applied = choice.value_mut(settings);
        if applied.as_str() != own && !choice.offered(record, applied) {
            kept.push(KeptChoice {
                choice,
                unavailable: std::mem::replace(applied, own.to_owned()),
            });
        }
    }
    family(record.family).normalize(settings);
    kept
}

/// The first camera choice `settings` render with that the photo's camera
/// does not offer. A stored choice the rendering does not use stays as it is.
pub(super) fn unoffered_choice(
    record: &MetadataSummary,
    settings: &Settings,
) -> Option<(CameraChoice, String)> {
    let family = family(record.family);
    CameraChoice::ALL.into_iter().find_map(|choice| {
        let option = choice.value(settings);
        (choice.active(settings, family) && !choice.offered(record, option))
            .then(|| (choice, option.to_owned()))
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

/// Whether `family`'s photos take an edit to the recipe field at this JSON
/// pointer. Several photos edited together share only such fields.
pub fn adjusts_field(family: &dyn Family, pointer: &str) -> bool {
    let shared = if pointer == "/color_dq_gain" {
        family.color_dq_adjustable()
    } else if pointer.starts_with("/reconstruction/") {
        family.noise_adjustable()
    } else {
        true
    };
    shared && other_families(family.id()).all(|other| !other.owns_field(pointer))
}

fn other_families(own: ProcessingFamily) -> impl Iterator<Item = &'static dyn Family> {
    ProcessingFamily::ALL
        .into_iter()
        .filter(move |&id| id != own)
        .map(family)
}

/// Restore what only the other families offer to its defaults, and report
/// whether anything changed.
pub(super) fn clear_other_families(own: ProcessingFamily, settings: &mut Settings) -> bool {
    let mut changed = false;
    for other in other_families(own) {
        changed |= other.clear_own_controls(settings);
    }
    changed
}

/// Reject what only the other families offer.
pub(super) fn reject_other_families(own: ProcessingFamily, settings: &Settings) -> Result<()> {
    other_families(own).try_for_each(|other| other.reject_own_controls(settings))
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
