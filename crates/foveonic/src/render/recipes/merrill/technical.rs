//! Coordinates Merrill native layers, tiled reconstruction and technical RGB finishing.

use super::super::{requested, BuiltRecipe};
use super::{dng_base, native_layers, preview, reconstruction, region};
use crate::color_space::ColorSpace;
use crate::nodes::{
    color::{color_dq, color_mode, matrix},
    finish::sharpen,
    sensor::calibration,
};
use crate::{
    graph::{
        contract::{Linear, OutputId},
        Graph,
    },
    interactive::Execution,
    profile::Profile,
    render::{Engine, Settings},
    source::Result,
};

pub(super) enum Prepared {
    Requested(BuiltRecipe),
    Linear(BuiltRecipe, color_mode::Settings),
}

pub(super) fn build(
    engine: &Engine,
    source: super::super::RecipeInput<'_>,
    settings: &Settings,
    names: &[&str],
    mode: Option<&str>,
    profile: &mut Profile,
    execution: &mut Execution<'_>,
) -> Result<Prepared> {
    let space = ColorSpace::from_metadata(source.metadata())?;
    let mut params = super::encode(source.metadata(), space)?;
    let native_params = params;
    // Working scale sets sensor sampling. Native DNG requests select identity sampling.
    let image_frame = crate::nodes::sensor::merrill_areas::frame(source.metadata())?;
    let preview = (settings.parameters.working_scale.is_reduced()
        && mode.is_some()
        && settings.parameters.preview_region.is_none())
    .then(|| {
        preview::Grid::new(params, settings.parameters.working_scale)
            .map(|grid| grid.with_image_frame(image_frame))
    })
    .transpose()?;
    if let Some(grid) = &preview {
        params = grid.encode;
    }
    let region = settings
        .parameters
        .preview_region
        .filter(|_| mode.is_some() && (names == ["final"] || names == ["linear.base"]))
        .map(|rect| {
            region::Prepared::new(params, image_frame, rect, settings.parameters.patch_storage)
        })
        .transpose()?;
    // A moved patch reuses whole-sensor results that a whole render does not keep.
    let patch = region.is_some();
    // A whole native render hands RGB its image frame, as a patch hands its
    // rectangle of it, through the same cut. A reduced grid hands over the
    // frame's whole cells. Until the cut, outputs lie on the stored sensor.
    let region = match region {
        None if preview.is_none() => Some(region::Prepared::whole(params, image_frame)?),
        region => region,
    };
    let mut rgb_to_native = [[1., 0., 0.], [0., 1., 0.]];
    let output = region.as_ref().map_or(params.output, |r| r.encode.output);
    engine.check_extent([output[0], output[1]])?;
    let policy = native_layers::Policy::new(
        settings,
        mode.is_some()
            && (names == ["final"] || names == ["linear.base"])
            && settings.parameters.working_scale.is_native(),
    );
    let (mut graph, mut calibrated, calibration_gains, sensor_codes) = match native_layers::build(
        engine,
        source.metadata(),
        settings,
        native_params,
        &policy,
        preview.as_ref(),
        params,
        names,
        profile,
        execution,
    )? {
        native_layers::Output::Requested(recipe) => return Ok(Prepared::Requested(recipe)),
        native_layers::Output::Ready {
            graph,
            calibrated,
            calibration_gains,
            sensor_codes,
        } => (graph, calibrated, calibration_gains, sensor_codes),
    };
    macro_rules! finish {
        () => {
            execution.check()?;
            if requested(&graph, names) {
                return Ok(Prepared::Requested(BuiltRecipe {
                    sampling: None,
                    graph,
                    final_id: calibrated.index(),
                    params,
                    rgb_to_native,
                    rgb_extent: [params.source[0], params.source[1]],
                    rgb_bounds: params.crop,
                }));
            }
        };
    }
    let (couplings, rows, speckles) = native_layers::prepare_working(
        source.metadata(),
        settings,
        calibration_gains,
        sensor_codes,
        policy.reference_rows,
        profile,
    )?;
    if preview.is_none() {
        graph.retain_as_sensor_data(calibrated.index());
    }
    if policy.retain_calibrated {
        graph.retain_for_session(calibrated.index());
    }
    if let Some(speckles) = speckles {
        calibrated = speckles.append(&mut graph, calibrated, preview.as_ref())?;
        finish!();
    }
    if settings.is_monochrome() && policy.directional_banding {
        let metadata = source.metadata();
        let grid = preview.as_ref();
        let bands = profile.measure("prepare monochrome bands", || {
            let params = crate::noise::prepare(
                metadata,
                &settings.white_balance,
                settings.sensor_noise_controls(),
            )?;
            let params = match grid {
                Some(grid) => grid.noise(params)?,
                None => params,
            };
            crate::noise::banding_parameters(
                metadata,
                params,
                settings.merrill_banding,
                grid.map(|grid| grid.grid),
            )
        })?;
        // Monochrome uses the projection onto working layers instead of tiles.
        (_, calibrated) =
            reconstruction::append_banding(&mut graph, calibrated, std::sync::Arc::new(bands))?;
        finish!();
    }
    if let Some(rows) = rows {
        let band = graph.connect(
            rows.on_grid(preview.as_ref().map(|grid| grid.grid)),
            "",
            |ports| Ok([ports.input.bind(calibrated)]),
        )?;
        calibrated = band.id(&band.ports.image)?;
        finish!();
    }
    // Repairs come first. Interpolation would spread a defect to its neighbors.
    if let Some(alignment) = native_layers::prepare_alignment(
        engine,
        source,
        settings,
        image_frame,
        preview.as_ref().map(|grid| grid.grid),
        profile,
    )? {
        let aligned = graph.connect(alignment, "", |p| Ok([p.input.bind(calibrated)]))?;
        calibrated = aligned.id(&aligned.ports.output)?;
        finish!();
    }
    if settings.is_monochrome() {
        return match super::monochrome::build(
            source.metadata(),
            settings,
            BuiltRecipe {
                sampling: None,
                graph,
                final_id: calibrated.index(),
                params,
                rgb_to_native,
                rgb_extent: [params.source[0], params.source[1]],
                rgb_bounds: params.crop,
            },
            names,
            profile,
            execution,
            preview.as_ref(),
            space,
            region.as_ref(),
        )? {
            Prepared::Linear(mut recipe, mode) => {
                if let Some(cells) = preview.as_ref().and_then(|grid| grid.frame_cells) {
                    recipe.cut(cells)?;
                }
                Ok(Prepared::Linear(recipe, mode))
            }
            requested => Ok(requested),
        };
    }
    let noise_controls = settings.merrill_reconstruction();
    if let Some(region) = &region {
        if patch {
            graph.retain_for_session(calibrated.index());
        }
        params = region.encode;
        rgb_to_native = region.to_native();
    }
    let prepare_color =
        |profile: &mut Profile| -> Result<(calibration::ColorParams, color_mode::Settings)> {
            let mode = match mode {
                Some(name) => profile.measure("prepare color mode", || {
                    color_mode::prepare(source.metadata(), name)
                })?,
                None => dng_base::unselected_mode(),
            };
            let mut color = profile.measure("prepare color matrix", || {
                calibration::color(source.metadata(), &settings.white_balance, &mode)
            })?;
            color.source[..2].copy_from_slice(&params.source[..2]);
            Ok((color, mode))
        };
    let (reconstruction, color, mode) = if let Some(controls) = noise_controls {
        let result = reconstruction::append(
            reconstruction::Request {
                source,
                settings,
                names,
                space,
                preview: preview.as_ref(),
                region: region.as_ref(),
                patch,
                directional_banding: policy.directional_banding,
                view: super::super::camera_view(params),
            },
            &mut graph,
            calibrated,
            controls,
            prepare_color,
            profile,
            execution,
        )?;
        match result {
            None => {
                return Ok(Prepared::Requested(BuiltRecipe {
                    sampling: None,
                    graph,
                    final_id: calibrated.index(),
                    params,
                    rgb_to_native,
                    rgb_extent: [params.source[0], params.source[1]],
                    rgb_bounds: params.crop,
                }));
            }
            Some(reconstruction::Reconstructed {
                params,
                tiles,
                color,
                mode,
            }) => (Some((params, tiles)), color, mode),
        }
    } else {
        let (color, mode) = prepare_color(profile)?;
        (None, color, mode)
    };
    // A whole or patch render shows the photograph from its rectangle at every
    // output from here on. Nothing later frames a DNG base.
    let framed = region.as_ref().map(region::Prepared::view);
    // Restored tiles become one layer image first, so color conversion and
    // ColorDQ run once on whole images whether or not reconstruction ran.
    let layers = if let Some((params, restored)) = reconstruction {
        let stitch = crate::nodes::color::reconstruction::Stitch::new(
            params,
            crate::graph::contract::FilteredTiles,
            "reconstruction.layers",
        );
        let node = graph.connect(stitch, "", |ports| Ok([ports.input.bind(restored)]))?;
        let layers = node.id(&node.ports.output)?;
        if let Some(view) = framed {
            reconstruction::show(&mut graph, layers.index(), view);
        }
        if patch {
            graph.mark_patch_input(layers.index());
        }
        finish!();
        layers
    } else {
        calibrated
    };
    // Without reconstruction the layers still cover the stored sensor, and
    // color conversion reads the rectangle from them.
    let rectangle = match (&region, reconstruction) {
        (Some(region), None) => Some(region.physical),
        _ => None,
    };
    let conversion = graph.connect(
        matrix::Prepared {
            params: color,
            rectangle,
            space,
        },
        "",
        |p| Ok([p.input.bind(layers)]),
    )?;
    let mut linear = conversion.id(&conversion.ports.output)?;
    let rgb = linear.index();
    if let Some(view) = framed {
        reconstruction::show(&mut graph, rgb, view);
    }
    if patch && rectangle.is_some() {
        graph.mark_patch_input(rgb);
    }
    finish!();
    if settings.color_dq_selected() {
        let gain = if let Some(gain) = settings.color_dq_gain {
            gain
        } else {
            let recipe = match couplings {
                Some(recipe) => recipe,
                None => profile.measure("prepare noise couplings", || {
                    crate::noise::couplings(
                        source.metadata(),
                        &settings.white_balance,
                        settings.sensor_noise_controls(),
                    )
                })?,
            };
            crate::noise::processing_gain(source.metadata())?
                .1
                .min(recipe.color_dq_limit)
        };
        let prepared = profile.measure("prepare ColorDQ", || {
            color_dq::prepare(space, source.metadata().fixed("ColorDQCamRGB")?, gain)
        })?;
        let node = graph.connect(prepared, "", |ports| Ok([ports.input.bind(linear)]))?;
        linear = node.id(&node.ports.output)?;
        if let Some(view) = framed {
            reconstruction::show(&mut graph, linear.index(), view);
        }
        finish!();
    }
    let alias = |graph: &mut Graph, input: OutputId<Linear>, output| {
        let id = super::super::connect_view(
            graph,
            input.index(),
            crate::graph::boundary::ImageAlias {
                dehaze_basis: None,
                data: crate::graph::DataType::LinearRgb(space),
                output,
            },
        )?;
        graph.output_id(id, Linear(space))
    };
    if reconstruction.is_some() {
        linear = alias(&mut graph, linear, "reconstruction.rgb")?;
        finish!();
    }
    // A reduced grid still pads the stored sensor; keep its image frame.
    if let Some(grid) = &preview {
        if let Some(cells) = grid.frame_cells {
            // Outputs before the cut keep the identity mapping; the cut starts
            // from the grid's mapping.
            let mut framed = BuiltRecipe {
                sampling: None,
                graph,
                final_id: linear.index(),
                params,
                rgb_to_native: grid.grid.native_mapping(),
                rgb_extent: [params.source[0], params.source[1]],
                rgb_bounds: params.crop,
            };
            framed.cut(cells)?;
            graph = framed.graph;
            linear = graph.output_id(framed.final_id, Linear(space))?;
            params = framed.params;
            rgb_to_native = framed.rgb_to_native;
        }
    }
    let scale = if region.is_some() {
        1.
    } else {
        settings.parameters.working_scale.factor()
    };
    if let Some(prepared) = settings.neutralize_shadows.prepare(space, scale) {
        linear = alias(&mut graph, linear, "shadow-neutralize.input")?;
        finish!();
        let guide = graph.connect(prepared.guide(), "", |p| Ok([p.input.bind(linear)]))?;
        let guide = guide.id(&guide.ports.output)?;
        let node = graph.connect(prepared, "", |p| {
            Ok([p.rgb.bind(linear), p.guide.bind(guide)])
        })?;
        linear = node.id(&node.ports.output)?;
        finish!();
    }
    // Final sharpening uses the actual reconstructed RGB, independently of
    // denoising and texture restoration. Inspection can request it without sharpening.
    let sharpen = settings.native_sharpening_enabled();
    if sharpen || names.contains(&"detail.signal") {
        let scale = settings.parameters.working_scale.factor();
        let sharp = sharpen::SharpSignal { space, scale };
        let node = graph.connect(sharp, "", |p| Ok([p.input.bind(linear)]))?;
        let signal = node.id(&node.ports.output)?;
        finish!();
        if sharpen {
            let amount = profile.measure("prepare sharpening amount", || {
                super::applied_sharpen_amount(settings, source.metadata())
            })?;
            let node = graph.connect(sharpen::Color { space, amount }, "", |p| {
                Ok([p.rgb.input().bind(linear), p.detail.bind(signal)])
            })?;
            linear = node.id(node.ports.rgb.output())?;
            finish!();
        }
    }
    let recipe = BuiltRecipe {
        graph,
        final_id: linear.index(),
        params,
        rgb_to_native,
        rgb_extent: [params.source[0], params.source[1]],
        rgb_bounds: region
            .as_ref()
            .map_or(params.crop, |region| region.rgb_bounds),
        sampling: region.as_ref().and_then(|region| region.sampling),
    };
    Ok(Prepared::Linear(recipe, mode))
}
