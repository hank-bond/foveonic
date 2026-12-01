//! Runs every family's linear RGB through shared edits, a requested resize and the family's camera response.

use super::linear_edits::{self, Adaptive, Context};
use super::{requested, BuiltRecipe, RecipeInput};
use crate::{
    color_space::ColorSpace,
    graph::Operation,
    interactive::Execution,
    nodes::finish::dehaze::Basis,
    profile::Profile,
    recipe::Shared,
    render::{Engine, Scale, Settings},
    source::Result,
};

/// Dehaze separates haze along luminance with these fixed weights in every family.
const DEHAZE_LUMINANCE: [f32; 3] = [0.299, 0.587, 0.114];

/// A family's camera response: its tone and look, applied after the shared edits.
pub(super) trait Response: Sized {
    /// The camera matrix the response's color stands on, for Dehaze. Only
    /// asked when Dehaze runs in color, so a malformed matrix fails there.
    fn camera_matrix(&self) -> Result<[f64; 9]>;

    /// The response at neutral exposure and tone, which Adaptive Tone fits against.
    fn baseline_curve(&self) -> Result<Shared<f32>>;

    /// The brightness pivot of the recipe's own response, with `white` as the
    /// image's nominal white. Prepares the response once for `append`.
    fn pivot(&mut self, white: f32, profile: &mut Profile) -> Result<f32>;

    /// Adds the response node after the shared edits.
    fn append(
        self,
        recipe: &mut BuiltRecipe,
        space: ColorSpace,
        profile: &mut Profile,
    ) -> Result<()>;
}

/// A reduced grid's whole cells resized to a size the request names.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Resize {
    pub output: [u32; 2],
    /// The native samples the cells cover.
    pub window: [u32; 4],
}

/// A family's image at the shared RGB boundary and what the shared edits need from it.
pub(super) struct Handover<R> {
    /// Linear RGB holding real image only, with the photograph's window stated.
    pub recipe: BuiltRecipe,
    pub space: ColorSpace,
    /// Nominal white of the linear image.
    pub white: f32,
    /// The white shared guides classify against.
    pub guide_white: f32,
    /// Working pixels per native pixel.
    pub scale: f32,
    pub thumb_scale: Scale,
    pub response: R,
    /// Applied after the shared edits and before the pointwise response.
    pub resize: Option<Resize>,
    /// Whether Reference saturation follows the response. Classic's response contains it.
    pub reference_saturation: bool,
    /// A patch shows only its requested rectangle of the supported buffer.
    pub patch_view: bool,
}

pub(super) fn finish<R: Response>(
    engine: &Engine,
    source: RecipeInput<'_>,
    settings: &Settings,
    names: &[&str],
    handover: Handover<R>,
    profile: &mut Profile,
    execution: &mut Execution<'_>,
) -> Result<BuiltRecipe> {
    let Handover {
        mut recipe,
        space,
        white,
        guide_white,
        scale,
        thumb_scale,
        mut response,
        resize,
        reference_saturation,
        patch_view,
    } = handover;
    let show_patch = |recipe: &mut BuiltRecipe| {
        if patch_view {
            recipe
                .graph
                .set_view(recipe.final_id, super::camera_view(recipe.params));
        }
    };
    linear_edits::alias(&mut recipe, space, "linear.base")?;
    if requested(&recipe.graph, names) {
        show_patch(&mut recipe);
        return Ok(recipe);
    }
    let adaptive = if settings.adaptive_tone_active() {
        Some(Adaptive::new(
            settings,
            &recipe,
            space,
            white,
            response.baseline_curve()?,
            thumb_scale,
        )?)
    } else {
        None
    };
    let dehaze_basis = if linear_edits::needs_dehaze(settings, names) {
        Some(if settings.is_monochrome() {
            Basis::monochrome()
        } else {
            Basis::new(space, response.camera_matrix()?, DEHAZE_LUMINANCE)?
        })
    } else {
        None
    };
    let context = Context {
        dehaze_basis,
        adaptive,
        space,
        white,
        guide_white,
        scale,
    };
    linear_edits::build(
        engine,
        source,
        settings,
        &mut recipe,
        names,
        context,
        |profile| response.pivot(white, profile),
        profile,
        execution,
    )?;
    // Shared filters use all valid samples, while a patch shows only its rectangle.
    show_patch(&mut recipe);
    if requested(&recipe.graph, names) {
        return Ok(recipe);
    }
    // Internal guides keep the working grid. Resize only after the shared
    // spatial edits and before the pointwise response.
    if let Some(Resize { output, window }) = resize {
        recipe.resize(output, window, space)?;
    }
    response.append(&mut recipe, space, profile)?;
    execution.check()?;
    if requested(&recipe.graph, names) {
        return Ok(recipe);
    }
    if reference_saturation && !settings.is_monochrome() && settings.reference_saturation() != 1. {
        // Execution takes the extent from the input image.
        let dimensions = [recipe.params.source[0], recipe.params.source[1], 0, 0];
        recipe.final_id = recipe.graph.add(
            Operation::Saturation {
                params: super::saturation(
                    dimensions,
                    settings.reference_saturation(),
                    settings.prevent_color_clipping,
                ),
                space,
            },
            &[recipe.final_id],
        )?;
        execution.check()?;
    }
    Ok(recipe)
}
