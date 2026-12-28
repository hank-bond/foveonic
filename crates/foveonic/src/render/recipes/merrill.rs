//! Selects Merrill photographic and editable DNG recipes over their shared technical stages.

mod appearance;
mod controls;
mod dng_base;
mod inspection;
pub(in crate::render) mod layer_color;
mod layer_noise;
mod monochrome;
mod native_layers;
mod photographic;
mod preview;
mod reconstruction;
mod region;
pub(in crate::render) mod repair;
mod technical;

#[cfg(test)]
mod tonal_ranges_test;

#[cfg(test)]
mod noise_test;

#[cfg(test)]
mod sharpening_test;

#[cfg(test)]
mod patch_test;

use super::{BuiltRecipe, FamilyRecipe, RecipeInput};
use crate::{
    interactive::Execution,
    profile::Profile,
    render::{Engine, RenderRequest},
    source::{Metadata, Result, Source},
};

/// The original's fixed black-and-white sharpening base.
const MONOCHROME_SHARPEN_BASE: f32 = 1.25;

/// Encoding parameters that show `merrill_areas::window` as the photograph.
fn encode(
    metadata: &Metadata,
    space: crate::color_space::ColorSpace,
) -> Result<crate::nodes::sensor::calibration::EncodeParams> {
    Ok(crate::nodes::sensor::calibration::encode(
        &metadata.record.extent,
        space,
    ))
}

pub(super) struct Merrill;

impl FamilyRecipe for Merrill {
    fn describe(
        &self,
        properties: &std::collections::BTreeMap<String, String>,
        calibration: &crate::source::Calibration,
        stored: [u32; 2],
    ) -> crate::source::FamilyRecord {
        controls::describe(
            properties,
            calibration,
            crate::nodes::sensor::merrill_areas::window(calibration, stored)
                .map_err(|error| error.to_string()),
        )
    }

    fn build(
        &self,
        engine: &Engine,
        source: RecipeInput<'_>,
        settings: &RenderRequest,
        names: &[&str],
        profile: &mut Profile,
        execution: &mut Execution<'_>,
    ) -> Result<BuiltRecipe> {
        let targets = super::camera_targets(names);
        if names.contains(&"mono.texture")
            && !settings.recipe.monochrome_controls().has_texture_output()
        {
            return Err("unavailable output mono.texture".into());
        }
        if !settings.recipe.sharpen_selected() {
            if names.contains(&"sharpen.rgb") {
                return Err("unavailable output sharpen.rgb".into());
            }
            // Color high-pass was available on its own only when requested
            // directly from the camera. Monochrome always produces it.
            if !settings.recipe.is_monochrome()
                && names.contains(&"detail.signal")
                && !targets.contains(&"detail.signal")
            {
                return Err("unavailable output detail.signal".into());
            }
        }
        photographic::build(engine, source, settings, targets, profile, execution)
    }

    fn build_dng(
        &self,
        engine: &Engine,
        source: &Source,
        technical: &RenderRequest,
        profile: &mut Profile,
        execution: &mut Execution<'_>,
    ) -> Result<BuiltRecipe> {
        dng_base::build(engine, source, technical, profile, execution)
    }

    fn dng_appearance(
        &self,
        metadata: &Metadata,
        settings: &RenderRequest,
        _statistics: crate::render::WhiteBalanceStats,
    ) -> Result<crate::dng::appearance::Prepared> {
        appearance::prepare(metadata, settings)
    }

    fn white_balance_bias_space(
        &self,
        metadata: &Metadata,
    ) -> Result<crate::color_space::ColorSpace> {
        crate::color_space::ColorSpace::from_metadata(metadata)
    }

    fn default_sharpen_amount(
        &self,
        settings: &crate::render::Recipe,
        metadata: &Metadata,
    ) -> Result<f32> {
        if settings.is_monochrome() {
            Ok(MONOCHROME_SHARPEN_BASE)
        } else {
            Ok(settings.noise_couplings(metadata)?.sharpen_base)
        }
    }

    fn regional_available(&self, _: &Metadata) -> bool {
        true
    }
}

/// The original applies less final sharpening to reduced RAW resolutions.
const MEDIUM_RESOLUTION_SHARPENING: f32 = 0.840_896_4; // 2^(-1/4)
const LOW_RESOLUTION_SHARPENING: f32 = 0.707_106_77; // 2^(-1/2)

/// The amount final sharpening applies. Like the original, reduced RAW
/// resolutions and reduced working sizes sharpen less, by the square root of
/// the size ratio, so a reduced preview resembles its full-size result.
/// Export output size is not a working size and does not change it.
fn applied_sharpen_amount(settings: &RenderRequest, metadata: &Metadata) -> Result<f32> {
    let resolution = match metadata
        .record
        .properties
        .get("RESOLUTION")
        .map(String::as_str)
    {
        Some("MED") => MEDIUM_RESOLUTION_SHARPENING,
        Some("LOW") => LOW_RESOLUTION_SHARPENING,
        _ => 1.,
    };
    Ok(settings.recipe.effective_sharpen_amount(metadata)?
        * resolution
        * settings.parameters.working_scale.factor().sqrt())
}
