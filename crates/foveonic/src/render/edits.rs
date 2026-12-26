//! Builds a photo's settings from its camera's defaults, family defaults and camera-derived numeric editing values.

use super::controls::{Entries, Skipped};
use super::Settings;
use crate::source::{Metadata, MetadataSummary, ProcessingFamily};
use serde::{Deserialize, Serialize};
use std::{borrow::Cow, collections::BTreeMap};

/// Camera-relative photographic defaults. Optional source choices remain authored as As Shot.
pub fn camera_settings(
    record: &MetadataSummary,
    rendering: Option<super::Rendering>,
) -> crate::source::Result<Settings> {
    let family = super::family(record.family);
    let mut settings = Settings {
        rendering: match rendering {
            Some(rendering) => rendering,
            None => family.default_rendering(record)?,
        },
        ..Settings::default()
    };
    family.apply_capture_defaults(&mut settings, record)?;
    Ok(settings)
}

/// The camera's settings for a photograph with `entries` applied over them,
/// and the entries it did not take. The camera's defaults are those of the
/// rendering the entries choose.
pub fn camera_settings_with(
    entries: &Entries,
    record: &MetadataSummary,
) -> crate::source::Result<(Settings, Vec<Skipped>)> {
    let rendering = entries
        .get("/rendering")
        .and_then(|rendering| serde_json::from_value(rendering.clone()).ok());
    let camera = camera_settings(record, rendering)?;
    Ok(super::controls::apply(entries, &camera, record))
}

/// Compute the recommendations and reset values for the current recipe.
/// Missing optional calibration leaves just that recommendation unavailable.
pub fn editing_defaults(
    settings: &Settings,
    metadata: &Metadata,
) -> crate::source::Result<Settings> {
    let family = super::family_of(metadata)?;
    let mut reset = family.editing_defaults(&metadata.record, settings.rendering)?;
    reset.reconstruction = Some(family.recorded_noise_controls(&metadata.record)?);
    let mut automatic = settings.clone();
    automatic.sharpening_enabled = true;
    automatic.sharpen_amount = None;
    reset.sharpen_amount = automatic.effective_sharpen_amount(metadata).ok();
    if super::controls::offers_control(family.id(), "/color_dq_gain") {
        automatic.color_dq_gain = None;
        reset.color_dq_gain = automatic.effective_color_dq_gain(metadata).ok();
    }
    reset.highlight_threshold_ev = Some(0.);
    reset.highlight_amount.get_or_insert(1.);
    reset.monochrome_smoothness.get_or_insert(0.5);
    reset.dehaze.shadow = None;
    Ok(reset)
}

/// Fill only the implicit fields in a working copy. The authored recipe
/// stays symbolic even if its effective amount equals a manual setting.
pub fn numeric_settings(
    settings: &Settings,
    record: Option<&MetadataSummary>,
    defaults: Option<&Settings>,
) -> Settings {
    let mut numeric = settings.clone();
    if let Some(d) = defaults {
        numeric.reconstruction = numeric.reconstruction.or(d.reconstruction);
        numeric.sharpen_amount = numeric.sharpen_amount.or(d.sharpen_amount);
        numeric.color_dq_gain = numeric.color_dq_gain.or(d.color_dq_gain);
        numeric.highlight_threshold_ev =
            numeric.highlight_threshold_ev.or(d.highlight_threshold_ev);
        numeric.highlight_amount = numeric.highlight_amount.or(d.highlight_amount);
        numeric.monochrome_smoothness = numeric.monochrome_smoothness.or(d.monochrome_smoothness);
    }
    if let Some(record) = record {
        numeric.exposure = settings.effective_exposure(record);
    }
    numeric
}

/// Each camera family's default entries, which a photo without saved edits
/// starts from over its camera's defaults.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct RecipeDefaults(pub BTreeMap<ProcessingFamily, Entries>);
impl RecipeDefaults {
    pub fn configured(&self, family: ProcessingFamily) -> bool {
        self.0
            .get(&family)
            .is_some_and(|entries| !entries.is_empty())
    }
    pub fn is_empty(&self) -> bool {
        self.0.values().all(Entries::is_empty)
    }
    /// A family's entries, empty when it has none.
    pub fn entries(&self, family: ProcessingFamily) -> &Entries {
        static NONE: Entries = Entries::new();
        self.0.get(&family).unwrap_or(&NONE)
    }
    /// A photo's settings as it opens, for editing and export alike, with
    /// the entries it did not take: what its family takes of its saved
    /// recipe, or of these defaults without one, over its camera's
    /// defaults. How the render is done stays the saved recipe's, since it
    /// is no control. A recipe the photo's own editing built opens unchanged.
    pub fn open(
        &self,
        saved: Option<&Settings>,
        record: &MetadataSummary,
    ) -> crate::source::Result<(Settings, Vec<Skipped>)> {
        let (mut settings, skipped) =
            camera_settings_with(&self.opening(saved, record.family), record)?;
        if let Some(saved) = saved {
            settings.parameters = saved.parameters.clone();
        }
        Ok((settings, skipped))
    }
    /// The entries a photo of `family` opens with over its camera's
    /// defaults, for editing, export and conversion alike: its saved
    /// recipe's for its family, or these defaults without one.
    pub fn opening(&self, saved: Option<&Settings>, family: ProcessingFamily) -> Cow<'_, Entries> {
        match saved {
            Some(saved) => Cow::Owned(super::controls::entries(saved, family)),
            None => Cow::Borrowed(self.entries(family)),
        }
    }
}

#[cfg(test)]
#[path = "edits_test.rs"]
mod tests;
