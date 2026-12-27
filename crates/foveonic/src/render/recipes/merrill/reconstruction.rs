//! Composes Merrill tiled noise, directional conditioning and texture reconstruction.

use super::super::requested;
use super::{preview, region};
use crate::{
    graph::{
        contract::{CalibratedLayers, FilteredTiles, OutputId},
        Graph,
    },
    interactive::Execution,
    nodes::color::directional_banding::{Pass, Plane},
    noise::{Controls, Parameters},
    profile::Profile,
    render::RenderRequest,
    source::Result,
};
use std::sync::Arc;

pub(super) struct Request<'a> {
    pub source: super::super::RecipeInput<'a>,
    pub settings: &'a RenderRequest,
    pub names: &'a [&'a str],
    pub space: crate::color_space::ColorSpace,
    pub preview: Option<&'a preview::Grid>,
    pub region: Option<&'a region::Prepared>,
    /// The rectangle is a patch that may move, so whole-sensor results it
    /// reuses are kept for the session.
    pub patch: bool,
    pub directional_banding: bool,
    pub view: crate::image::View,
}

pub(super) struct Reconstructed {
    pub params: Parameters,
    pub tiles: OutputId<FilteredTiles>,
    pub color: crate::nodes::sensor::calibration::ColorParams,
    pub mode: crate::nodes::color::color_mode::Settings,
}

/// None means construction stopped at the requested inspection output.
pub(super) fn append(
    request: Request<'_>,
    graph: &mut Graph,
    calibrated: OutputId<CalibratedLayers>,
    controls: Controls,
    prepare_color: impl FnOnce(
        &mut Profile,
    ) -> Result<(
        crate::nodes::sensor::calibration::ColorParams,
        crate::nodes::color::color_mode::Settings,
    )>,
    profile: &mut Profile,
    execution: &mut Execution<'_>,
) -> Result<Option<Reconstructed>> {
    macro_rules! checkpoint {
        () => {
            execution.check()?;
            if requested(graph, request.names) {
                return Ok(None);
            }
        };
    }
    let effects = controls.merrill_effects();
    // The Reference amount stays saved while Directional owns its strengths.
    let prepared_controls = if request.directional_banding {
        crate::noise::Controls {
            banding: crate::noise::Controls::default().banding,
            ..controls
        }
    } else {
        controls
    };
    let native_params = profile.measure("prepare reference noise", || {
        crate::noise::prepare(
            request.source.metadata(),
            &request.settings.recipe.white_balance,
            prepared_controls,
        )
    })?;
    let patch = request.patch;
    let params = if let Some(grid) = request.preview {
        grid.noise(native_params)?
    } else if let Some(region) = request.region {
        native_params.for_region(region.physical)?
    } else {
        native_params
    };
    use crate::graph::contract::{ConditionedTiles, EdgeTiles};
    use crate::nodes::color::reconstruction::{Column, NoiseBase, NoiseContext, Ratio, Stitch};
    let node = NoiseBase(params);
    let noise = if params.uses_global_context() {
        let context = graph.connect(NoiseContext::new(params)?, "", |p| {
            Ok([p.input.bind(calibrated)])
        })?;
        let layers = context.id(&context.ports.layers)?;
        let edges = context.id(&context.ports.edges)?;
        if patch {
            graph.retain_for_session(layers.index());
            graph.retain_for_session(edges.index());
        }
        graph.connect(node, "", |ports| {
            let edge_input = ports
                .context_edges
                .as_ref()
                .ok_or("missing global noise input")?;
            Ok([ports.input.bind(layers), edge_input.bind(edges)])
        })?
    } else {
        graph.connect(node, "", |ports| Ok([ports.input.bind(calibrated)]))?
    };
    let tiles = noise.id(&noise.ports.tiles)?;
    let edge_tiles = noise.id(&noise.ports.edges)?;
    let seed = noise.id(&noise.ports.seed)?;
    let layers = graph.connect(
        Stitch::new(params, FilteredTiles, "noise.layers"),
        "",
        |ports| Ok([ports.input.bind(tiles)]),
    )?;
    let layers = layers.id(&layers.ports.output)?.index();
    let edges = graph.connect(Stitch::new(params, EdgeTiles, "noise.edges"), "", |ports| {
        Ok([ports.input.bind(edge_tiles)])
    })?;
    let edges = edges.id(&edges.ports.output)?.index();
    for id in [layers, edges] {
        graph.set_view(id, request.view);
    }
    checkpoint!();
    let native_columns = if effects.noise {
        profile.measure("prepare column cuts", || {
            crate::noise::column_parameters(request.source.metadata(), native_params)
        })?
    } else {
        native_params
    };
    let column_params = if let Some(grid) = request.preview {
        grid.noise(native_columns)?
    } else if let Some(region) = request.region {
        native_columns.for_region(region.physical)?
    } else {
        native_columns
    };
    let conditioned = if request.directional_banding && effects.noise {
        let (bands, _) = append_banding(
            graph,
            calibrated,
            Arc::new(crate::noise::banding_parameters(
                request.source.metadata(),
                if request.region.is_some() {
                    native_columns
                } else {
                    column_params
                },
                request.settings.recipe.merrill_banding,
                request.preview.map(|grid| grid.grid),
            )?),
        )?;
        if patch {
            graph.retain_for_session(bands.index());
        }
        // Bands cover the whole sensor's tiles. Select a rectangle's tiles
        // only when it does not keep them all.
        let id = if request.region.is_some() && column_params.window != native_columns.window {
            let pass = Pass {
                stage: crate::nodes::color::directional_banding::Stage::Window,
                prepared: Arc::new(crate::noise::banding_parameters(
                    request.source.metadata(),
                    column_params,
                    request.settings.recipe.merrill_banding,
                    None,
                )?),
            };
            let node = graph.connect(pass, "", |p| Ok([p.input.bind(bands)]))?;
            node.id(&node.ports.result)?
        } else {
            bands
        };
        graph.output_id(id.index(), ConditionedTiles)?
    } else {
        let column = graph.connect(
            Column {
                params: column_params,
                enabled: effects.noise && request.settings.reference_banding_selected(),
            },
            "",
            |ports| Ok([ports.input.bind(calibrated)]),
        )?;
        column.id(&column.ports.tiles)?
    };
    show(graph, conditioned.index(), request.view);
    checkpoint!();
    let inspected = |name| request.names.contains(&name);
    let inspect_pattern = inspected("detail.ratio") || inspected("pattern.mask");
    let ratio = if effects.strength[2] != 0. || inspect_pattern || inspected("detail.raw-ratio") {
        let node = graph.connect(Ratio(params), "", |ports| {
            Ok([ports.conditioned.bind(conditioned), ports.base.bind(tiles)])
        })?;
        let ratio = node.id(&node.ports.tiles)?;
        show(graph, ratio.index(), request.view);
        checkpoint!();
        let prepared = profile.measure("prepare pattern recipe", || {
            crate::noise::pattern_parameters(request.source.metadata(), params)
        })?;
        let blends = prepared.blends();
        // Inspection adds the node without changing which ratio the image reads.
        if blends || inspect_pattern {
            let pattern = graph.connect(prepared, "", |ports| {
                Ok([ports.original.bind(ratio), ports.seed.bind(seed)])
            })?;
            let pattern = pattern.id(&pattern.ports.tiles)?;
            show(graph, pattern.index(), request.view);
            checkpoint!();
            Some(if blends { pattern } else { ratio })
        } else {
            Some(ratio)
        }
    } else {
        None
    };
    let (color, mode) = prepare_color(profile)?;
    let mut active = request.source.metadata().record.extent.window;
    if let Some(grid) = request.preview {
        active = grid.grid.bounds(active);
    }
    let texture_color =
        crate::nodes::color::texture::Color::new(color.matrix, request.space, active)?;
    let prepared = crate::nodes::color::texture::Prepared::new(
        controls,
        request.settings.parameters.working_scale.factor(),
        texture_color,
    )?;
    let restore = crate::nodes::color::texture::Restore { params, prepared };
    let texture = match (prepared.needs_base(), prepared.needs_ratio()) {
        (_, true) => graph.connect(restore, "", |p| {
            Ok([
                p.raw.bind(conditioned),
                p.base.as_ref().unwrap().bind(tiles),
                p.ratio
                    .as_ref()
                    .unwrap()
                    .bind(ratio.ok_or("missing luminance conditioning")?),
            ])
        })?,
        (true, false) => graph.connect(restore, "", |p| {
            Ok([
                p.raw.bind(conditioned),
                p.base.as_ref().unwrap().bind(tiles),
            ])
        })?,
        (false, false) => graph.connect(restore, "", |p| Ok([p.raw.bind(conditioned)]))?,
    };
    let restored = texture.id(&texture.ports.layers)?;
    show(graph, restored.index(), request.view);
    checkpoint!();
    Ok(Some(Reconstructed {
        params,
        tiles: restored,
        color,
        mode,
    }))
}

/// Show the photograph from every output of the node that produced `id`.
/// Outputs stitched from tiles, or converted from a rectangle of the stored
/// layers, cover the requested rectangle and not the stored sensor whose view
/// they would otherwise inherit.
pub(super) fn show(graph: &mut Graph, id: usize, view: crate::image::View) {
    for output in graph.nodes[graph.outputs[id].producer].outputs.clone() {
        graph.set_view(output, view);
    }
}

/// Freeze both Fine axes before fitting residual Coarse, with independent measurement keys.
pub(super) fn append_banding(
    graph: &mut Graph,
    calibrated: OutputId<CalibratedLayers>,
    prepared: Arc<crate::nodes::color::directional_banding::Prepared>,
) -> Result<(OutputId<Plane>, OutputId<CalibratedLayers>)> {
    use crate::nodes::color::directional_banding::{Axis, Band, Stage};
    let pass = |stage| Pass {
        stage,
        prepared: prepared.clone(),
    };
    let first = graph.connect(pass(Stage::Tiles), "", |p| {
        Ok([p.input.from(calibrated.index())])
    })?;
    let mut tiles = first.id(&first.ports.result)?;
    let mut projection = None;
    for band in [Band::Fine, Band::Coarse] {
        for axis in [Axis::Columns, Axis::Rows] {
            let node = graph.connect(pass(Stage::Measure(band, axis)), "", |p| {
                Ok([p.input.bind(tiles)])
            })?;
            let estimates = node.id(&node.ports.result)?;
            // Compact offset tables let a strength adjustment skip measurement.
            graph.retain_for_session(estimates.index());
            let node = graph.connect(pass(Stage::Correct(band, axis)), "", |p| {
                Ok([
                    p.input.bind(tiles),
                    p.estimates
                        .as_ref()
                        .ok_or("missing band measurement port")?
                        .bind(estimates),
                ])
            })?;
            tiles = node.id(&node.ports.result)?;
            if let Some(port) = &node.ports.projection {
                projection = Some(node.id(port)?);
            }
        }
    }
    Ok((tiles, projection.ok_or("missing band projection")?))
}
