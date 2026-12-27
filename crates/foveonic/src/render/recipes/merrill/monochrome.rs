//! Authors sensor-layer monochrome filtering and finishing without the color reconstruction path.

use super::super::{requested, BuiltRecipe};
use super::technical::Prepared;
use crate::{
    image::ColorSpace,
    interactive::Execution,
    nodes::{
        finish::sharpen,
        monochrome::{texture, Prepared as MonoPrepared, Stage},
    },
    profile::Profile,
    render::RenderRequest,
    source::{Metadata, Result},
};
use std::sync::Arc;

fn guide_controls(settings: &RenderRequest) -> crate::render::MonochromeControls {
    let mut controls = settings.recipe.monochrome;
    // The reference amount controls its selected banding method only. The
    // scalar denoiser still needs a stable guide when that method is inactive.
    if !settings.reference_banding_selected() {
        controls.banding = crate::render::MonochromeControls::default().banding;
    }
    controls
}

#[allow(clippy::too_many_arguments)]
pub(super) fn build(
    metadata: &Arc<Metadata>,
    settings: &RenderRequest,
    mut recipe: BuiltRecipe,
    names: &[&str],
    profile: &mut Profile,
    execution: &mut Execution<'_>,
    grid: Option<&super::preview::Grid>,
    space: ColorSpace,
    region: Option<&super::region::Prepared>,
) -> Result<Prepared> {
    let mut prepared = Arc::new(profile.measure("prepare monochrome", || {
        MonoPrepared::new(
            metadata,
            &settings.recipe.white_balance,
            guide_controls(settings),
        )?
        .on_grid(grid.map(|g| g.grid))
    })?);
    macro_rules! node {
        ($stage:expr, &[$input:expr $(, $neighbors:expr)?]) => {{
            let pass = crate::nodes::monochrome::Pass {
                stage: $stage,
                prepared: prepared.clone(),
                space,
            };
            let node = recipe.graph.connect(pass, "", |p| {
                Ok([
                    p.input.from($input),
                    $(p.neighbors.as_ref().ok_or("missing monochrome neighbor port")?.from($neighbors),)?
                ])
            })?;
            let id = node.id(&node.ports.output)?.index();
            execution.check()?;
            if requested(&recipe.graph, names) {
                return Ok(Prepared::Requested(recipe));
            }
            id
        }};
    }
    let mix = node!(Stage::Mix, &[recipe.final_id]);
    let directional = node!(Stage::Directional, &[mix]);
    let column = if settings.reference_banding_selected() {
        node!(Stage::Column, &[mix, directional])
    } else {
        mix
    };
    let (mono, neighbors) =
        if settings.parameters.processing_sections.noise && prepared.params.filter_values[1] > 0. {
            let filtered = node!(Stage::Histogram(None), &[column, directional]);
            (filtered, filtered)
        } else {
            (column, directional)
        };
    let (mono, neighbors) = if let Some(region) = region {
        let source = metadata.record.extent.stored;
        let patch = region.sampling.is_some();
        let mut extract = |input, output| {
            // A moved patch cuts the same results again. The planner keeps a
            // histogram's inputs instead when it stores only the patch.
            if patch {
                recipe.graph.retain_for_session(input);
            }
            super::super::extract_region(&mut recipe.graph, input, source, region.physical, output)
        };
        let local_mono = extract(mono, "region.mono")?;
        let local_neighbors = if mono == neighbors {
            local_mono
        } else {
            extract(neighbors, "region.mono-neighbors")?
        };
        if patch {
            recipe.graph.mark_patch_input(local_mono);
            recipe.graph.mark_patch_input(local_neighbors);
        }
        let mut local = MonoPrepared {
            params: prepared.params,
        };
        local.params.source[..2].copy_from_slice(&region.encode.source[..2]);
        prepared = Arc::new(local);
        // Later outputs lie on the rectangle, not the stored sensor.
        recipe.params = region.encode;
        recipe.rgb_extent = [region.encode.source[0], region.encode.source[1]];
        recipe.rgb_bounds = region.rgb_bounds;
        recipe.rgb_to_native = region.to_native();
        recipe.sampling = region.sampling;
        let view = region.view();
        recipe.graph.set_view(local_mono, view);
        recipe.graph.set_view(local_neighbors, view);
        (local_mono, local_neighbors)
    } else {
        (mono, neighbors)
    };
    let mut corrected = if settings.recipe.despeckle {
        node!(Stage::Despeckle, &[mono, neighbors])
    } else {
        mono
    };
    if settings.recipe.monochrome.detail_enabled {
        let node = recipe.graph.connect(
            texture::Prepared {
                controls: settings.recipe.monochrome.texture,
                scale: settings.parameters.working_scale.factor(),
            },
            "",
            |p| Ok([p.image.input().from(corrected)]),
        )?;
        corrected = node.id(node.ports.image.output())?.index();
        execution.check()?;
        if requested(&recipe.graph, names) {
            return Ok(Prepared::Requested(recipe));
        }
    }
    let signal = node!(Stage::Signal, &[corrected]);
    let mut linear = node!(Stage::Expand, &[corrected]);
    if settings.recipe.native_sharpening_enabled() {
        let amount = profile.measure("prepare sharpening amount", || {
            super::applied_sharpen_amount(settings, metadata)
        })?;
        let node = recipe
            .graph
            .connect(sharpen::Monochrome { space, amount }, "", |p| {
                Ok([p.rgb.input().from(linear), p.detail.from(signal)])
            })?;
        linear = node.id(node.ports.rgb.output())?.index();
        execution.check()?;
    }
    recipe.final_id = linear;
    if let Some(grid) = grid {
        recipe.rgb_to_native = grid.grid.native_mapping();
    }
    if requested(&recipe.graph, names) {
        return Ok(Prepared::Requested(recipe));
    }
    Ok(Prepared::Linear(recipe, super::dng_base::unselected_mode()))
}
