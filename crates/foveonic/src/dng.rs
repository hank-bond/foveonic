//! Exports original-derived linear DNG samples with explicit baked edits and separate camera appearance.

pub(crate) mod appearance;
mod writer;

use crate::{
    image::RenderedImage,
    profile::Profile,
    render::Engine,
    render::Settings,
    source::{Result, Source},
};

/// Keep technical corrections in the samples and the selected look in metadata.
///
/// Rebuild from the original source and frozen output settings. WB-dependent
/// calibration, repair, highlight recovery, noise, detail, ColorDQ and selected
/// sharpening stay baked, along with active Color Editor, HDR and Local Contrast.
/// Camera response, exposure, global tone and saturation remain presentation metadata.
/// Active chromatic Color Editor edits also bake selected pre-tone color reconstruction,
/// mapping it back through the profile's inverse linear basis.
/// Classic monochrome
/// also bakes the selected color-mode mixture because it collapses the sensor
/// channels before reconstruction. Its tone and exposure remain editable.
/// With scalar-only edits, Quattro uses a canonical Standard technical color recipe. Its adaptive color
/// and spatial corrections stay baked, while the embedded selected mode is an
/// approximation. Existing reconstruction clamps cannot be undone by export.
///
/// The result is still linear working RGB, not stored DNG camera samples. Its
/// settings retain the whole requested recipe, including the later appearance.
/// Exports render it on the scheduler. Tests render it directly.
#[cfg(test)]
pub(crate) fn prepare_base(
    engine: &Engine,
    source: &Source,
    settings: &Settings,
    profile: &mut Profile,
) -> Result<RenderedImage> {
    let quality_settings = settings.for_export();
    let settings = &quality_settings;
    settings.validate_for_camera(&source.metadata)?;
    engine.render_dng_base(source, settings, profile)
}

/// Write a DNG of `source` without the scheduler, for tests of its contents.
#[cfg(test)]
pub(crate) fn write_source(
    engine: &Engine,
    source: &Source,
    settings: &Settings,
    destination: &std::path::Path,
    profile: &mut Profile,
) -> Result<()> {
    settings.validate_for_camera(&source.metadata)?;
    // The order `export::Export::plan` resolves a DNG recipe in.
    let resolved = settings
        .for_export()
        .with_camera_choices(&source.metadata)
        .into_owned();
    let base = prepare_base(engine, source, &resolved, profile)?;
    encode(engine, source, &resolved, &base, profile)?.write(destination, profile)
}

/// A DNG's samples and appearance, ready to package into a file.
pub(crate) struct Encoded {
    packed: Vec<u8>,
    size: [u32; 2],
    prepared: appearance::Prepared,
    presentation: appearance::ProfileData,
    metadata: std::sync::Arc<crate::source::Metadata>,
    settings: Settings,
    scale: f32,
}

/// Fit the appearance and pack the samples of `base`, a DNG base rendered
/// from `source` with `settings` by `engine`, which owns it.
pub(crate) fn encode(
    engine: &Engine,
    source: &Source,
    settings: &Settings,
    base: &RenderedImage,
    profile: &mut Profile,
) -> Result<Encoded> {
    let white_balance = crate::render::estimated_white_balance(engine, source, settings, profile)?;
    let prepared = profile.measure("DNG presentation preparation", || {
        crate::render::dng_appearance(&source.metadata, settings, white_balance)
    })?;
    let mut samples_profile = Profile::new(profile.mode);
    let (packed, scale) = profile.measure("DNG samples", || {
        engine.encode_dng_base(base, &prepared, &mut samples_profile)
    })?;
    profile.gpu.extend(samples_profile.gpu);
    let presentation = profile.measure("DNG appearance composition", || prepared.finish(scale))?;
    Ok(Encoded {
        packed,
        size: base.view().extent,
        prepared,
        presentation,
        metadata: base.metadata.clone(),
        settings: settings.clone(),
        scale,
    })
}

impl Encoded {
    /// Writes a new file at `destination`. `export` stages it and publishes
    /// only a complete file.
    pub(crate) fn write(&self, destination: &std::path::Path, profile: &mut Profile) -> Result<()> {
        let mut file = crate::platform::files::create_new(destination)?;
        profile.measure("DNG uncompressed packaging", || {
            writer::write(
                &mut file,
                &self.packed,
                self.size,
                &self.prepared,
                &self.presentation,
                &self.metadata,
                (&self.settings, self.scale),
            )
        })?;
        Ok(crate::platform::files::finish(file)?)
    }
}

#[cfg(test)]
#[path = "dng_test.rs"]
mod tests;
