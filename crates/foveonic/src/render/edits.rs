//! Builds a photo's settings from its camera's defaults, family defaults and camera-derived numeric editing values.

use super::controls::{Entries, Skipped};
use super::Settings;
use crate::source::{Metadata, MetadataSummary, ProcessingFamily};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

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

/// What a photo takes of `recipe`: its family's entries over its camera's
/// defaults, with the entries it did not take. How the render is done
/// stays the recipe's, since it is no control. A recipe the photo's own
/// editing built comes back unchanged.
pub fn taken_recipe(
    recipe: &Settings,
    record: &MetadataSummary,
) -> crate::source::Result<(Settings, Vec<Skipped>)> {
    let (taken, skipped) =
        camera_settings_with(&super::controls::entries(recipe, record.family), record)?;
    let parameters = recipe.parameters.clone();
    Ok((
        Settings {
            parameters,
            ..taken
        },
        skipped,
    ))
}

/// Derive numeric control values and context-dependent reset values from camera metadata.
/// The returned pair is `(numeric_values, reset_values)`. Both are editing
/// snapshots, not authored or executable recipes. Automatic choices remain in
/// the caller's settings. Render-produced estimates are supplied separately.
pub fn numeric_settings(
    settings: &Settings,
    metadata: &Metadata,
) -> crate::source::Result<(Settings, Settings)> {
    let family = super::family_of(metadata)?;
    let defaults = family.editing_defaults(&metadata.record, settings.rendering)?;
    let mut reset = defaults.clone();
    let noise = family.recorded_noise_controls(&metadata.record)?;
    reset.reconstruction = Some(noise);
    let mut automatic = settings.clone();
    automatic.sharpening_enabled = true;
    automatic.sharpen_amount = None;
    reset.sharpen_amount = Some(automatic.effective_sharpen_amount(metadata)?);
    automatic.color_dq_gain = None;
    if super::controls::offers(family.id(), "/color_dq_gain") {
        reset.color_dq_gain = Some(automatic.effective_color_dq_gain(metadata)?);
    }
    reset.highlight_threshold_ev = Some(0.);
    reset.highlight_amount = Some(defaults.highlight_amount.unwrap_or(1.));
    reset.monochrome_smoothness = Some(defaults.monochrome_smoothness.unwrap_or(0.5));
    reset.dehaze.shadow = None;
    let mut numeric = settings.clone();
    numeric.reconstruction.get_or_insert(noise);
    if numeric.sharpen_amount.is_none() {
        numeric.sharpen_amount = reset.sharpen_amount;
    }
    if numeric.color_dq_gain.is_none() && super::controls::offers(family.id(), "/color_dq_gain") {
        numeric.color_dq_gain = reset.color_dq_gain;
    }
    if numeric.highlight_threshold_ev.is_none() {
        numeric.highlight_threshold_ev = Some(0.);
    }
    if numeric.highlight_amount.is_none() {
        numeric.highlight_amount = Some(defaults.highlight_amount.unwrap_or(1.));
    }
    if numeric.monochrome_smoothness.is_none() {
        numeric.monochrome_smoothness = Some(defaults.monochrome_smoothness.unwrap_or(0.5));
    }
    if settings.exposure_auto {
        let capture = metadata.record.choices.exposure_compensation;
        numeric.exposure = settings
            .exposure_auto_compensation
            .inverse(capture)
            .unwrap_or(0.);
    }
    Ok((numeric, reset))
}

/// Each camera family's default entries, which a photo without saved edits
/// starts from over its camera's defaults.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Defaults(pub BTreeMap<ProcessingFamily, Entries>);
impl Defaults {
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
    /// A photo's settings before any edit: its camera's defaults, then
    /// these defaults.
    pub fn for_record(&self, record: &MetadataSummary) -> crate::source::Result<Settings> {
        self.opening(None, record).map(|(settings, _)| settings)
    }
    /// A photo's settings as it opens, for editing or export alike: the
    /// entries of its saved recipe for its family, or these defaults
    /// without one, over its camera's defaults. Also returns the entries
    /// the photo did not take.
    pub fn opening(
        &self,
        saved: Option<&Settings>,
        record: &MetadataSummary,
    ) -> crate::source::Result<(Settings, Vec<Skipped>)> {
        match saved {
            Some(saved) => taken_recipe(saved, record),
            None => camera_settings_with(self.entries(record.family), record),
        }
    }
}

#[cfg(test)]
#[path = "edits_test.rs"]
mod tests;
