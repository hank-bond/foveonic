//! Composes shared photographic edits after each camera's base appearance.

use super::BuiltRecipe;
use crate::{
    graph::DataType,
    interactive::Execution,
    nodes::finish::photographic::{tone, Method},
    render::Settings,
    source::Result,
};

/// Camera adapters retain their existing RAW exposure and base appearance.
/// Universal contrast is evaluated after that boundary; saturation has its own method.
pub(super) fn camera_settings(settings: &Settings) -> Settings {
    let mut base = settings.clone();
    if base.photographic.tone_method == Method::Universal {
        base.tone.contrast = 0.;
    }
    base.saturation = settings.reference_saturation();
    base
}

pub(super) fn build(
    settings: &Settings,
    mut recipe: BuiltRecipe,
    names: &[&str],
    execution: &mut Execution<'_>,
) -> Result<BuiltRecipe> {
    if super::requested(&recipe.graph, names) {
        return Ok(recipe);
    }
    let DataType::ToneMappedRgb(space) = recipe.graph.outputs[recipe.final_id].data else {
        // Early inspection deliberately stops before the photographic boundary.
        return Ok(recipe);
    };
    if settings.photographic != Default::default()
        || !settings.tonal_ranges.is_neutral()
        || names.iter().any(|n| n.starts_with("finish."))
    {
        recipe.final_id = super::connect_view(
            &mut recipe.graph,
            recipe.final_id,
            crate::graph::boundary::ImageAlias {
                dehaze_basis: None,
                data: DataType::ToneMappedRgb(space),
                output: "finish.base",
            },
        )?;
    }
    if settings.photographic.tone_method == Method::Universal && settings.tone.contrast != 0. {
        recipe.graph.retain_for_session(recipe.final_id);
        let contrast = tone::Contrast::new(space, settings.tone.contrast);
        let node = recipe
            .graph
            .connect(contrast, "", |p| Ok([p.input.from(recipe.final_id)]))?;
        recipe.final_id = node.id(&node.ports.output)?.index();
    }
    execution.check()?;
    Ok(recipe)
}

#[cfg(test)]
#[path = "finishing_test.rs"]
mod tests;
