//! Composes equal-resolution photographic and editable DNG recipes from signed-code operations.

mod controls;
mod correction;
mod highlight;
mod inspection;
mod policy;
mod prepare;
mod preview;
mod range;
mod reference;
mod route;
mod spatial_gain;
mod white_balance;

use super::{requested, BuiltRecipe, FamilyRecipe, RecipeInput};
use crate::{
    graph::{Graph, Operation},
    interactive::Execution,
    nodes::sensor::signed_repair,
    profile::Profile,
    recipe::Key,
    render::{Engine, Keep, Settings, WhiteBalanceStats},
    source::{Result, Source},
};
use std::sync::Arc;

pub(super) struct Classic;

impl FamilyRecipe for Classic {
    fn native_extent(&self, metadata: &crate::source::Metadata) -> Result<[u32; 2]> {
        let params = prepare::geometry(metadata)?;
        Ok([params.output[0], params.output[1]])
    }

    fn build(
        &self,
        engine: &Engine,
        source: RecipeInput<'_>,
        settings: &Settings,
        names: &[&str],
        profile: &mut Profile,
        execution: &mut Execution<'_>,
    ) -> Result<BuiltRecipe> {
        compose(engine, source, settings, names, profile, execution, false)
    }

    fn build_dng(
        &self,
        engine: &Engine,
        source: &Source,
        technical: &Settings,
        profile: &mut Profile,
        execution: &mut Execution<'_>,
    ) -> Result<BuiltRecipe> {
        compose(
            engine,
            RecipeInput::Original(source),
            technical,
            &["final"],
            profile,
            execution,
            true,
        )
    }

    fn dng_appearance(
        &self,
        metadata: &crate::source::Metadata,
        settings: &Settings,
        statistics: crate::render::WhiteBalanceStats,
    ) -> Result<crate::dng::appearance::Prepared> {
        let mut prepared = crate::dng::appearance::Prepared::signed(
            prepare::prepare_dng_appearance(metadata, settings, statistics)?,
        )?;
        prepared.baked_color_mode = settings.is_monochrome();
        Ok(prepared)
    }

    fn white_balance_bias_space(
        &self,
        _metadata: &crate::source::Metadata,
    ) -> Result<crate::color_space::ColorSpace> {
        Ok(crate::color_space::ColorSpace::ProPhotoRgb)
    }

    fn default_sharpen_amount(
        &self,
        _settings: &Settings,
        _metadata: &crate::source::Metadata,
    ) -> Result<f32> {
        Ok(1.)
    }

    fn automatic_sharpening_matches(&self, _settings: &Settings, _other: &Settings) -> bool {
        true
    }

    fn estimated_white_balance(
        &self,
        engine: &Engine,
        source: &Source,
        settings: &Settings,
        profile: &mut Profile,
    ) -> Result<crate::render::WhiteBalanceStats> {
        if settings.is_monochrome() {
            return Ok(Default::default());
        }
        white_balance::estimate(
            engine,
            RecipeInput::Original(source),
            &settings.white_balance,
            profile,
        )
    }
}

/// Names every input of a calibration besides the photograph.
fn calibration_key(white_balance: &str, statistics: WhiteBalanceStats) -> Key {
    let present = |value: Option<[f64; 3]>| u32::from(value.is_some());
    Key::pod(&[present(statistics.neutral), present(statistics.mean)])
        .with(&statistics.neutral.unwrap_or_default())
        .with(&statistics.mean.unwrap_or_default())
        .slice(white_balance.as_bytes())
}

fn compose(
    engine: &Engine,
    source: RecipeInput<'_>,
    settings: &Settings,
    names: &[&str],
    profile: &mut Profile,
    execution: &mut Execution<'_>,
    dng: bool,
) -> Result<BuiltRecipe> {
    let metadata = source.metadata();
    let mut params = prepare::geometry(metadata)?;
    let native_view = super::camera_view(params);

    if let Some(size) = settings.processing_output_size() {
        params.output[..2].copy_from_slice(&size);
    }
    engine.check_extent([params.output[0], params.output[1]])?;
    let mut graph = Graph::default();
    let mut final_id = graph.add(Operation::Source, &[])?;
    graph.set_view(final_id, native_view);
    macro_rules! finish {
        () => {
            execution.check()?;
            if requested(&graph, names) {
                return Ok(BuiltRecipe {
                    graph,
                    final_id,
                    params,
                    rgb_to_native: [[1., 0., 0.], [0., 1., 0.]],
                    rgb_extent: [params.source[0], params.source[1]],
                    rgb_bounds: params.crop,
                    sensor_cells: None,
                });
            }
        };
    }
    finish!();
    prepare::validate_request(metadata, settings)?;
    if dng {
        prepare::validate_color_mode(metadata, &settings.color_mode)?;
    }
    let route = route::Route::new(metadata, settings);
    let white_balance = route.white_balance(settings);
    let neutral = white_balance::estimate(engine, source, white_balance, profile)?;
    let key = calibration_key(white_balance, neutral);
    let prepared = engine.prepared(metadata, key, Keep::Recent, || {
        profile.measure("prepare fixed-point camera recipe", || {
            prepare::prepare_with_white_balance(metadata, white_balance, neutral)
        })
    })?;
    // A reduced preview resizes the colour extent, so take a copy. The knots
    // are shared, so it is small.
    let mut prepared = (*prepared).clone();
    let gains = prepared.final_gain;
    final_id = graph.add(
        Operation::FixedPointCalibration(Arc::new(prepared.correction)),
        &[final_id],
    )?;
    finish!();
    if route.repair {
        let repair = signed_repair::Defects::prepare(metadata)?;
        final_id = graph.add(Operation::SignedRepair(Arc::new(repair)), &[final_id])?;
        finish!();
    }
    if route.red_detail()? {
        if let Some(red) = prepare::prepare_red_detail(metadata)? {
            final_id = graph.add(Operation::RedDetail(red), &[final_id])?;
            finish!();
        }
    }
    if route.highlights()? {
        if let Some(p) = prepare::prepare_highlight(metadata, gains)? {
            final_id = graph.add(Operation::HighlightStream(p), &[final_id])?;
            finish!();
        }
    }
    if route.despeckle {
        final_id = graph.add(
            Operation::SignedDespeckle(prepare::prepare_despeckle(metadata)?),
            &[final_id],
        )?;
        finish!();
    }
    let range_controls = route
        .high_iso()?
        .then(|| {
            range::controls(
                metadata,
                &prepared.color,
                settings,
                route.defer_color_mode(dng),
            )
            .map(|controls| controls.on_grid(settings.parameters.working_scale))
        })
        .transpose()?;
    let halo = range_controls
        .as_ref()
        .map_or(8, |controls| controls.required_halo());
    let preview = settings
        .parameters
        .working_scale
        .is_reduced()
        .then(|| {
            preview::Grid::new(
                params,
                settings.parameters.working_scale,
                settings.processing_output_size(),
                halo,
            )
        })
        .transpose()?;
    if let Some(grid) = &preview {
        final_id = grid.append(&mut graph, final_id)?;
        params = grid.encode;
        prepared.color.extent = grid.extent().map(|v| v as usize);
    } else {
        graph.retain_as_sensor_data(final_id);
    }
    let mut dehaze_matrix = None;
    if route.high_iso()? {
        if super::linear_edits::needs_dehaze(settings, names) && !settings.is_monochrome() {
            dehaze_matrix = Some(range::color_matrix(
                metadata,
                &prepared.color,
                Some(&settings.color_mode),
            )?);
        }
        let reconstruction = crate::nodes::color::range_reconstruction::Prepared::new(
            prepared.color.extent.map(|value| value as u32),
            range_controls.unwrap(),
        )?;
        final_id = graph.add(
            Operation::RangeReconstruct(Arc::new(reconstruction)),
            &[final_id],
        )?;
        finish!();
    } else {
        if route.small_chroma()? {
            for p in prepare::prepare_chroma(
                metadata,
                gains,
                route.monochrome,
                settings.parameters.working_scale,
            )? {
                let p = if let Some(grid) = &preview {
                    p.on_grid(grid.extent(), grid.divisor)?
                } else {
                    p
                };
                final_id = graph.add(Operation::ChromaSmooth(p), &[final_id])?;
                finish!();
            }
        }
        let color = profile.measure("prepare signed camera color", || {
            if route.defer_color_mode(dng) {
                prepare::prepare_unselected_color(metadata, &prepared.color)
            } else {
                prepare::prepare_color(metadata, &prepared.color, &settings.color_mode)
            }
        })?;
        if super::linear_edits::needs_dehaze(settings, names) && !settings.is_monochrome() {
            let p = &color.transform.params;
            dehaze_matrix = Some(std::array::from_fn(|i| {
                f64::from(p.matrix[i / 3][i % 3]) / f64::from(1u32 << p.source[3])
            }));
        }
        final_id = graph.add(
            Operation::FixedPointColor(Arc::new(color.transform)),
            &[final_id],
        )?;
        finish!();
        if route.logarithmic()? {
            let key = Key::pod(&[color.matrix_green_sum, color.digital_gain]);
            let fir = engine.prepared(metadata, key, Keep::Recent, || {
                prepare::prepare_reconstruction(
                    metadata,
                    color.matrix_green_sum,
                    color.digital_gain,
                )
            })?;
            if let Some(fir) = (*fir).clone() {
                let fir = if let Some(grid) = &preview {
                    fir.on_grid(grid.grid)?
                } else {
                    fir
                };
                let corrected = graph.named_output(final_id, "color.corrected-layers")?;
                final_id = graph.add(Operation::LogReconstruct(fir), &[final_id, corrected])?;
                finish!();
            }
        } else if route.restore_gain()? {
            if let Some(gain) = prepare::prepare_reconstruction_gain(
                metadata,
                color.matrix_green_sum,
                color.digital_gain,
            )? {
                // The filtered reference path fuses this required color gain into
                // its final integer reconstruction. Bypassing spatial filtering
                // must retain that gain without changing enabled-path rounding.
                let gain = if let Some(grid) = &preview {
                    gain.with_extent(grid.extent())?
                } else {
                    gain
                };
                final_id = graph.add(Operation::CodeGain(gain), &[final_id])?;
                finish!();
            }
        }
        if route.recursive_chroma()? {
            if let Some(chroma) = prepare::prepare_recursive_chroma(
                metadata,
                gains,
                settings.parameters.working_scale,
            )? {
                let chroma = if let Some(grid) = &preview {
                    chroma.on_grid(grid.extent(), grid.divisor)?
                } else {
                    chroma
                };
                final_id = graph.add(Operation::CodeChromaSmooth(chroma), &[final_id])?;
                finish!();
            }
        }
    }
    let root = if let Some(grid) = &preview {
        prepare::prepare_root_on_grid(
            metadata,
            params.crop,
            params.source[2],
            grid.extent(),
            f64::from(grid.grid.scale.factor()).powi(2),
        )?
    } else {
        prepare::prepare_root(metadata, params.crop, params.source[2])?
    };
    final_id = graph.add(Operation::RootDetail(root), &[final_id])?;
    let detail = graph.named_output(final_id, "detail.signal")?;
    finish!();
    if dng {
        let detail_amount = f64::from(settings.effective_sharpen_amount(metadata)?) - 1.;
        let linear = crate::nodes::finish::signed_response::prepare_linear_detail(detail_amount)?;
        final_id = graph.add(
            Operation::SignedLinearDetail(Arc::new(linear)),
            &[final_id, detail],
        )?;
        return Ok(BuiltRecipe {
            graph,
            final_id,
            params,
            rgb_to_native: [[1., 0., 0.], [0., 1., 0.]],
            rgb_extent: [params.source[0], params.source[1]],
            rgb_bounds: params.crop,
            sensor_cells: None,
        });
    }
    if preview.is_some()
        || super::linear_edits::active(settings)
        || names
            .iter()
            .any(|n| super::linear_edits::requested_output(n))
    {
        let detail_amount = f64::from(settings.effective_sharpen_amount(metadata)?) - 1.;
        let linear = crate::nodes::finish::signed_response::prepare_linear_detail(detail_amount)?;
        final_id = graph.add(
            Operation::SignedLinearDetail(Arc::new(linear)),
            &[final_id, detail],
        )?;
        let space = crate::color_space::ColorSpace::ProPhotoRgb;
        final_id = graph.add(
            Operation::LinearCodeRgb {
                space,
                white: crate::nodes::finish::signed_response::SIGNAL_CODE_UNIT as u32,
            },
            &[final_id],
        )?;
        let mut recipe = BuiltRecipe {
            graph,
            final_id,
            params,
            rgb_to_native: preview
                .as_ref()
                .map_or([[1., 0., 0.], [0., 1., 0.]], |grid| {
                    grid.grid.native_mapping()
                }),
            rgb_extent: [params.source[0], params.source[1]],
            rgb_bounds: params.crop,
            sensor_cells: preview.as_ref().map(|grid| grid.grid.sensor_cells()),
        };
        super::linear_edits::alias(&mut recipe, space, "linear.base")?;
        if requested(&recipe.graph, names) {
            return Ok(recipe);
        }
        let dehaze_basis = if super::linear_edits::needs_dehaze(settings, names) {
            use crate::nodes::finish::dehaze::Basis;
            Some(if settings.is_monochrome() {
                Basis::monochrome()
            } else {
                Basis::new(
                    space,
                    dehaze_matrix.ok_or("missing Classic Dehaze matrix")?,
                    [0.299, 0.587, 0.114],
                )?
            })
        } else {
            None
        };
        let adaptive = if settings.adaptive_tone_active() {
            let curve = prepare::cached_adaptive_basis(engine, metadata, settings)?;
            Some(super::linear_edits::Adaptive::new(
                settings,
                &recipe,
                space,
                crate::nodes::finish::signed_response::SIGNAL_CODE_UNIT as f32,
                curve,
                crate::render::Family::thumb_scale(&Classic),
            )?)
        } else {
            None
        };
        let context = super::linear_edits::Context {
            dehaze_basis,
            adaptive,
            space,
            white: crate::nodes::finish::signed_response::SIGNAL_CODE_UNIT as f32,
            guide_white: crate::nodes::finish::signed_response::SIGNAL_CODE_UNIT as f32,
            scale: settings.parameters.working_scale.factor(),
        };
        let context_white = context.white;
        super::linear_edits::build(
            engine,
            source,
            settings,
            &mut recipe,
            names,
            context,
            |_| {
                let prepared = prepare::cached_photographic(engine, metadata, settings)?;
                super::linear_edits::pivot_from_response(context_white, |code| {
                    prepared.evaluate_linear([code / f64::from(context_white); 3])[1]
                })
            },
            profile,
            execution,
        )?;
        if requested(&recipe.graph, names) {
            return Ok(recipe);
        }
        if let Some(grid) = &preview {
            grid.frame(&mut recipe)?;
        }
        let finish = prepare::cached_photographic(engine, metadata, settings)?;
        recipe.final_id = recipe
            .graph
            .add(Operation::LinearSignedResponse(finish), &[recipe.final_id])?;
        return Ok(recipe);
    }
    let finish = prepare::cached_photographic(engine, metadata, settings)?;
    final_id = graph.add(Operation::SignedPhotographic(finish), &[final_id, detail])?;
    Ok(BuiltRecipe {
        graph,
        final_id,
        params,
        rgb_to_native: [[1., 0., 0.], [0., 1., 0.]],
        rgb_extent: [params.source[0], params.source[1]],
        rgb_bounds: params.crop,
        sensor_cells: None,
    })
}
