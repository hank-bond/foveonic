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
    graph::{
        contract::{CalibratedLayers, LinearCodeRgb, NormalizedCodeRgb},
        Graph,
    },
    interactive::Execution,
    nodes::finish::signed_response,
    profile::Profile,
    recipe::Key,
    render::{Engine, Keep, Settings, WhiteBalanceStats},
    source::{Metadata, Result, Source},
};
use std::sync::Arc;

pub(super) struct Classic;

impl FamilyRecipe for Classic {
    fn describe(
        &self,
        properties: &std::collections::BTreeMap<String, String>,
        calibration: &crate::source::Calibration,
        stored: [u32; 2],
    ) -> crate::source::FamilyRecord {
        controls::describe(
            properties,
            calibration,
            prepare::window(calibration, stored).map_err(|error| error.to_string()),
        )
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
        compose(
            engine,
            source,
            settings,
            super::camera_targets(names),
            profile,
            execution,
            false,
        )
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

    engine.check_extent([params.output[0], params.output[1]])?;
    let mut graph = Graph::default();
    let source_node = graph.connect(crate::graph::boundary::Source, "", |_| Ok([]))?;
    let mut final_id = source_node.id(&source_node.ports.image)?.index();
    graph.set_view(final_id, native_view);
    macro_rules! finish {
        () => {
            finish!(final_id)
        };
        ($output:expr) => {
            execution.check()?;
            if requested(&graph, names) {
                return Ok(BuiltRecipe {
                    sampling: None,
                    graph,
                    final_id: $output,
                    params,
                    rgb_to_native: [[1., 0., 0.], [0., 1., 0.]],
                    rgb_extent: [params.source[0], params.source[1]],
                    rgb_bounds: params.crop,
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
    let calibration = graph.connect(Arc::new(prepared.correction), "", |p| {
        Ok([p.input.from(final_id)])
    })?;
    let mut layers = calibration.id(&calibration.ports.output)?;
    finish!(layers.index());
    if route.repair {
        let repair = prepare::prepare_signed_repair(metadata)?;
        let node = graph.connect(repair, "", |p| Ok([p.image.input().bind(layers)]))?;
        layers = node.id(node.ports.image.output())?;
        finish!(layers.index());
    }
    if let Some(strength) = route.red_detail_strength()? {
        let red = prepare::prepare_red_detail(metadata, strength)?;
        let node = graph.connect(red, "", |p| Ok([p.image.input().bind(layers)]))?;
        layers = node.id(node.ports.image.output())?;
        finish!(layers.index());
    }
    if route.highlights()? {
        let highlight = prepare::prepare_highlight(metadata, gains)?;
        let node = graph.connect(highlight, "", |p| Ok([p.input.bind(layers)]))?;
        layers = node.id(&node.ports.output)?;
        finish!(layers.index());
    }
    if route.despeckle {
        let despeckle = prepare::prepare_despeckle(metadata)?;
        let node = graph.connect(despeckle, "", |p| Ok([p.image.input().bind(layers)]))?;
        layers = node.id(node.ports.image.output())?;
        finish!(layers.index());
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
        .then(|| preview::Grid::new(params, settings.parameters.working_scale, halo))
        .transpose()?;
    if let Some(grid) = &preview {
        let pooled = grid.append(&mut graph, layers.index())?;
        layers = graph.output_id(pooled, CalibratedLayers)?;
        params = grid.encode;
        prepared.color.extent = grid.extent().map(|v| v as usize);
    } else {
        graph.retain_as_sensor_data(layers.index());
    }
    let color_extent = prepared.color.extent.map(|v| v as u32);
    let mut dehaze_matrix = None;
    let codes = if let Some(controls) = range_controls {
        if super::linear_edits::needs_dehaze(settings, names) && !settings.is_monochrome() {
            dehaze_matrix = Some(range::color_matrix(
                metadata,
                &prepared.color,
                Some(&settings.color_mode),
            )?);
        }
        let reconstruction =
            crate::nodes::color::range_reconstruction::Prepared::new(color_extent, controls)?;
        let node = graph.connect(Arc::new(reconstruction), "", |p| Ok([p.input.bind(layers)]))?;
        let codes = node.id(&node.ports.output)?;
        finish!(codes.index());
        codes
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
                let node = graph.connect(p, "", |p| Ok([p.input.bind(layers)]))?;
                layers = node.id(&node.ports.output)?;
                finish!(layers.index());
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
        let transform = graph.connect(Arc::new(color.transform), "", |p| {
            Ok([p.input.bind(layers)])
        })?;
        let codes = transform.id(&transform.ports.codes)?;
        let corrected = transform.id(&transform.ports.corrected)?;
        finish!(codes.index());
        let mut codes = if route.logarithmic()? {
            let key = Key::pod(&[color.matrix_green_sum, color.digital_gain]);
            let fir = engine.prepared(metadata, key, Keep::Recent, || {
                prepare::prepare_reconstruction(
                    metadata,
                    color.matrix_green_sum,
                    color.digital_gain,
                )
            })?;
            let mut fir = (*fir).clone();
            if let Some(grid) = &preview {
                fir = fir.on_grid(grid.grid)?;
            }
            let normalized = graph.output_id(codes.index(), NormalizedCodeRgb)?;
            let node = graph.connect(fir, "", |p| {
                Ok([p.original.bind(normalized), p.filtered.bind(corrected)])
            })?;
            let codes = node.id(&node.ports.output)?;
            finish!(codes.index());
            codes
        } else if route.restore_gain()? {
            // When spatial filtering is off, restore the gain normally fused into reconstruction.
            let gain = prepare::prepare_reconstruction_gain(
                color_extent,
                color.matrix_green_sum,
                color.digital_gain,
            )?;
            let normalized = graph.output_id(codes.index(), NormalizedCodeRgb)?;
            let node = graph.connect(gain, "", |p| Ok([p.input.bind(normalized)]))?;
            let codes = node.id(&node.ports.output)?;
            finish!(codes.index());
            codes
        } else {
            graph.output_id(codes.index(), LinearCodeRgb)?
        };
        if route.recursive_chroma()? {
            let mut chroma = prepare::prepare_recursive_chroma(
                metadata,
                gains,
                settings.parameters.working_scale,
            )?;
            if let Some(grid) = &preview {
                chroma = chroma.on_grid(grid.extent(), grid.divisor)?;
            }
            let node = graph.connect(chroma, "", |p| Ok([p.input.bind(codes)]))?;
            codes = node.id(&node.ports.output)?;
            finish!(codes.index());
        }
        codes
    };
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
    let connected = graph.connect(root, "", |p| Ok([p.input.bind(codes)]))?;
    let rgb = connected.id(&connected.ports.rgb)?;
    let detail = connected.id(&connected.ports.detail)?;
    final_id = rgb.index();
    finish!();
    let detail_amount = f64::from(settings.effective_sharpen_amount(metadata)?) - 1.;
    let connect_detail = |graph: &mut Graph| -> Result<usize> {
        let linear = signed_response::prepare_linear_detail(detail_amount)?;
        let connected =
            graph.connect(linear, "", |p| Ok([p.rgb.bind(rgb), p.detail.bind(detail)]))?;
        Ok(connected.id(&connected.ports.output)?.index())
    };
    if dng {
        final_id = connect_detail(&mut graph)?;
        let mut recipe = BuiltRecipe {
            sampling: None,
            graph,
            final_id,
            params,
            rgb_to_native: [[1., 0., 0.], [0., 1., 0.]],
            rgb_extent: [params.source[0], params.source[1]],
            rgb_bounds: params.crop,
        };
        recipe.cut(params.crop)?;
        return Ok(recipe);
    }
    // Shared edits and the DNG base receive the photograph alone. Classic
    // records no exposed margin around it: stored samples are masked within a
    // few pixels of it. A reduced grid pools only the photograph, in whole cells.
    if preview.is_some()
        || super::linear_edits::active(settings)
        || names
            .iter()
            .any(|n| super::linear_edits::requested_output(n))
    {
        final_id = connect_detail(&mut graph)?;
        let space = crate::color_space::ColorSpace::ProPhotoRgb;
        let white = signed_response::SIGNAL_CODE_UNIT;
        final_id = super::connect_view(
            &mut graph,
            final_id,
            crate::graph::boundary::LinearCodeRgb {
                space,
                white: white as u32,
            },
        )?;
        let mut recipe = BuiltRecipe {
            sampling: None,
            graph,
            final_id,
            params,
            rgb_to_native: preview
                .as_ref()
                .map_or([[1., 0., 0.], [0., 1., 0.]], preview::Grid::to_native),
            rgb_extent: [params.source[0], params.source[1]],
            rgb_bounds: params.crop,
        };
        recipe.cut(params.crop)?;
        let white = white as f32;
        let handover = super::handover::Handover {
            recipe,
            space,
            white,
            guide_white: white,
            scale: settings.parameters.working_scale.factor(),
            thumb_scale: crate::render::Family::thumb_scale(&Classic),
            response: SignedResponse {
                engine,
                metadata,
                settings,
                matrix: dehaze_matrix,
            },
            reference_saturation: false,
            patch_view: false,
        };
        return super::handover::finish(
            engine, source, settings, names, handover, profile, execution,
        );
    }
    let finish = prepare::cached_photographic(engine, metadata, settings)?;
    let connected = graph.connect(
        signed_response::Photographic::new(finish, detail_amount)?,
        "",
        |p| Ok([p.rgb.bind(rgb), p.detail.bind(detail)]),
    )?;
    final_id = connected.id(&connected.ports.output)?.index();
    Ok(BuiltRecipe {
        sampling: None,
        graph,
        final_id,
        params,
        rgb_to_native: [[1., 0., 0.], [0., 1., 0.]],
        rgb_extent: [params.source[0], params.source[1]],
        rgb_bounds: params.crop,
    })
}

/// Classic's camera response on signed codes, which also holds its saturation.
struct SignedResponse<'a> {
    engine: &'a Engine,
    metadata: &'a Arc<Metadata>,
    settings: &'a Settings,
    /// Prepared with the camera's color stage when Dehaze needs it.
    matrix: Option<[f64; 9]>,
}

impl super::handover::Response for SignedResponse<'_> {
    fn camera_matrix(&self) -> Result<[f64; 9]> {
        self.matrix
            .ok_or_else(|| "missing Classic Dehaze matrix".into())
    }

    fn baseline_curve(&self) -> Result<crate::recipe::Shared<f32>> {
        prepare::cached_adaptive_basis(self.engine, self.metadata, self.settings)
    }

    fn pivot(&mut self, white: f32, _: &mut Profile) -> Result<f32> {
        let prepared = prepare::cached_photographic(self.engine, self.metadata, self.settings)?;
        super::linear_edits::pivot_from_response(white, |code| {
            prepared.evaluate_linear([code / f64::from(white); 3])[1]
        })
    }

    fn append(
        self,
        recipe: &mut BuiltRecipe,
        _: crate::color_space::ColorSpace,
        _: &mut Profile,
    ) -> Result<()> {
        // The store returns the response `pivot` prepared.
        let prepared = prepare::cached_photographic(self.engine, self.metadata, self.settings)?;
        let connected = recipe
            .graph
            .connect(prepared, "", |p| Ok([p.input.from(recipe.final_id)]))?;
        recipe.final_id = connected.id(&connected.ports.output)?.index();
        Ok(())
    }
}
