//! Builds a photo's settings from its camera's defaults, family defaults and camera-derived numeric editing values.

use super::controls::{Entries, Skipped};
use super::Recipe;
use crate::source::{Metadata, MetadataSummary, ProcessingFamily};
use serde::{Deserialize, Serialize};
use std::{borrow::Cow, collections::BTreeMap};

/// Camera-relative photographic defaults. Optional source choices remain authored as As Shot.
pub fn camera_settings(
    record: &MetadataSummary,
    rendering: Option<super::Rendering>,
) -> crate::source::Result<Recipe> {
    let family = super::family(record.family);
    let mut settings = Recipe {
        rendering: match rendering {
            Some(rendering) => rendering,
            None => family.default_rendering(record)?,
        },
        ..Recipe::default()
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
) -> crate::source::Result<(Recipe, Vec<Skipped>)> {
    let rendering = entries
        .get("/rendering")
        .and_then(|rendering| serde_json::from_value(rendering.clone()).ok());
    let camera = camera_settings(record, rendering)?;
    Ok(super::controls::apply(entries, &camera, record))
}

/// Compute the recommendations and reset values for the current recipe.
/// Missing optional calibration leaves just that recommendation unavailable.
pub fn editing_defaults(settings: &Recipe, metadata: &Metadata) -> crate::source::Result<Recipe> {
    let family = super::family_of(metadata)?;
    let mut reset = family.editing_defaults(&metadata.record, settings.rendering)?;
    let mut automatic = settings.clone();
    automatic.detail.sharpening.enabled = true;
    automatic.detail.sharpening.method = super::PhotographicMethod::Reference;
    automatic.detail.sharpening.camera_amount = None;
    reset.detail.sharpening.camera_amount = automatic.effective_sharpen_amount(metadata).ok();
    reset.highlight_threshold_ev = Some(0.);
    reset.highlight_amount.get_or_insert(1.);
    reset
        .detail
        .restoration
        .monochrome_smooth_crisp
        .get_or_insert(0.5);
    reset.dehaze.shadow = None;
    Ok(reset)
}

/// Fill only the implicit fields in a working copy. The authored recipe
/// stays symbolic even if its effective amount equals a manual setting.
pub fn numeric_settings(
    settings: &Recipe,
    record: Option<&MetadataSummary>,
    defaults: Option<&Recipe>,
) -> Recipe {
    let mut numeric = settings.clone();
    if let Some(d) = defaults {
        numeric.detail.sharpening.camera_amount = numeric
            .detail
            .sharpening
            .camera_amount
            .or(d.detail.sharpening.camera_amount);
        numeric.highlight_threshold_ev =
            numeric.highlight_threshold_ev.or(d.highlight_threshold_ev);
        numeric.highlight_amount = numeric.highlight_amount.or(d.highlight_amount);
        numeric.detail.restoration.monochrome_smooth_crisp = numeric
            .detail
            .restoration
            .monochrome_smooth_crisp
            .or(d.detail.restoration.monochrome_smooth_crisp);
    }
    if let Some(record) = record {
        numeric.exposure = settings.effective_exposure(record);
        // These two amounts only need the capture summary, before calibration arrives.
        let offered = |id| super::controls::offers(record.family, id);
        let mono = &mut numeric.detail.restoration.monochrome_smooth_crisp;
        if (settings.is_monochrome()
            && mono.is_none()
            && offered(super::Restoration::MONOCHROME_SMOOTH_CRISP.id))
            || (numeric.highlight_amount.is_none() && offered("/highlight_amount"))
        {
            if let Ok(capture) =
                super::family(record.family).editing_defaults(record, settings.rendering)
            {
                if settings.is_monochrome() {
                    *mono = mono.or(capture.detail.restoration.monochrome_smooth_crisp);
                }
                numeric.highlight_amount = numeric.highlight_amount.or(capture.highlight_amount);
            }
        }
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
    /// defaults.
    pub fn open(
        &self,
        saved: Option<&Recipe>,
        record: &MetadataSummary,
    ) -> crate::source::Result<(Recipe, Vec<Skipped>)> {
        camera_settings_with(&self.opening(saved, record.family), record)
    }
    /// The entries a photo of `family` opens with over its camera's
    /// defaults, for editing, export and conversion alike: its saved
    /// recipe's for its family, or these defaults without one.
    pub fn opening(&self, saved: Option<&Recipe>, family: ProcessingFamily) -> Cow<'_, Entries> {
        match saved {
            Some(saved) => Cow::Owned(super::controls::entries(saved, family)),
            None => Cow::Borrowed(self.entries(family)),
        }
    }
}

#[cfg(test)]
#[path = "edits_test.rs"]
mod tests;
