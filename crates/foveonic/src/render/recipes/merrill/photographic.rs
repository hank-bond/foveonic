//! Hands Merrill's linear RGB to the shared edits with its camera tone table as the response.

use super::super::handover::{self, Handover, Response};
use super::super::BuiltRecipe;
use super::technical;
use crate::{
    color_space::ColorSpace,
    interactive::Execution,
    nodes::color::color_mode,
    profile::Profile,
    recipe::Shared,
    render::{Engine, Keep, RenderRequest},
    source::{Metadata, Result},
};
use std::sync::Arc;

// Camera tone tables use 4095 as nominal white. The sensitivity model uses
// the reconstruction's Q12 signal unit, preserving its established response.
const LINEAR_CODE_WHITE: f32 = 4095.;
const CLASSIFIER_CODE_UNIT: f32 = 4096.;

pub(super) fn build(
    engine: &Engine,
    source: super::super::RecipeInput<'_>,
    settings: &RenderRequest,
    names: &[&str],
    profile: &mut Profile,
    execution: &mut Execution<'_>,
) -> Result<BuiltRecipe> {
    let (recipe, mode) = match technical::build(
        engine,
        source,
        settings,
        names,
        Some(&settings.recipe.color_mode),
        profile,
        execution,
    )? {
        technical::Prepared::Requested(recipe) => return Ok(recipe),
        technical::Prepared::Linear(recipe, mode) => (recipe, mode),
    };
    let patch = recipe.sampling.is_some();
    let handover = Handover {
        recipe,
        space: ColorSpace::from_metadata(source.metadata())?,
        white: LINEAR_CODE_WHITE,
        guide_white: CLASSIFIER_CODE_UNIT,
        scale: if patch {
            1.
        } else {
            settings.parameters.working_scale.factor()
        },
        thumb_scale: crate::render::Family::thumb_scale(&super::Merrill),
        response: ToneResponse {
            engine,
            metadata: source.metadata(),
            settings,
            mode,
            curve: None,
        },
        reference_saturation: true,
        patch_view: patch,
    };
    handover::finish(
        engine, source, settings, names, handover, profile, execution,
    )
}

/// Merrill's camera tone table, applied with exposure as a linear gain.
struct ToneResponse<'a> {
    engine: &'a Engine,
    metadata: &'a Arc<Metadata>,
    settings: &'a RenderRequest,
    mode: color_mode::Settings,
    curve: Option<Shared<f32>>,
}

impl ToneResponse<'_> {
    fn curve(&self, profile: &mut Profile) -> Result<Shared<f32>> {
        profile.measure("prepare tone curve", || {
            super::appearance::cached_curve(
                self.engine,
                self.metadata,
                &self.mode,
                self.settings.recipe.tone,
                self.settings.recipe.is_monochrome(),
                Keep::Recent,
            )
        })
    }
}

impl Response for ToneResponse<'_> {
    fn camera_matrix(&self) -> Result<[f64; 9]> {
        let rows = crate::nodes::sensor::calibration::color(
            self.metadata,
            &self.settings.recipe.white_balance,
            &self.mode,
        )?
        .matrix;
        Ok(std::array::from_fn(|i| f64::from(rows[i / 3][i % 3])))
    }

    fn baseline_curve(&self) -> Result<Shared<f32>> {
        super::appearance::cached_curve(
            self.engine,
            self.metadata,
            &self.mode,
            Default::default(),
            self.settings.recipe.is_monochrome(),
            Keep::ForPhoto,
        )
    }

    fn pivot(&mut self, _white: f32, profile: &mut Profile) -> Result<f32> {
        // The tone table's own domain sets the pivot, not the image's white.
        let curve = self.curve(profile)?;
        let pivot =
            crate::nodes::finish::tone_equalizer::pivot(&curve, self.settings.recipe.exposure)?;
        self.curve = Some(curve);
        Ok(pivot)
    }

    fn append(
        self,
        recipe: &mut BuiltRecipe,
        space: ColorSpace,
        profile: &mut Profile,
    ) -> Result<()> {
        let curve = match &self.curve {
            Some(curve) => curve.clone(),
            None => self.curve(profile)?,
        };
        let tone = crate::nodes::finish::tone::Tone {
            curve,
            exposure: self.settings.recipe.exposure.exp2(),
            space,
        };
        let node = recipe
            .graph
            .connect(tone, "", |p| Ok([p.input.from(recipe.final_id)]))?;
        recipe.final_id = node.id(&node.ports.output)?.index();
        Ok(())
    }
}
