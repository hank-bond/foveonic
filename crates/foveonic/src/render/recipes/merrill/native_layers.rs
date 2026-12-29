//! Composes Merrill native layer corrections before Color and Monochrome diverge.

use super::super::{requested, BuiltRecipe};
use super::{layer_color, layer_noise, preview, repair};
#[cfg(test)]
use crate::graph::Operation;
use crate::{
    graph::{
        contract::{CalibratedLayers, OutputId, SensorLayers},
        Graph,
    },
    interactive::Execution,
    nodes::sensor::{banding, calibrated_defects, calibration, despeckle, highlight},
    profile::Profile,
    recipe::Key,
    render::{HighlightMode, Keep, MerrillNoiseMethod, ProcessingQuality, RenderRequest},
    source::{Metadata, Result},
};
use std::sync::Arc;

pub(super) const CAMERA_THRESHOLD: f32 = 0.5;
const THRESHOLD_SPAN_EV: f32 = 4.;

fn threshold_ev(value: f32) -> f32 {
    (value - CAMERA_THRESHOLD) * THRESHOLD_SPAN_EV
}

/// Selected native corrections are independent of the working grid.
pub(super) struct Policy {
    pub multiscale: bool,
    pub directional_banding: bool,
    pub reference_rows: bool,
    pub retain_calibrated: bool,
}

impl Policy {
    pub fn new(settings: &RenderRequest, retain_calibrated: bool) -> Self {
        Self {
            multiscale: settings.multiscale_noise_selected(),
            directional_banding: settings.directional_banding_selected(),
            reference_rows: settings.reference_rows_selected(),
            retain_calibrated,
        }
    }
}

pub(super) enum Output {
    Requested(BuiltRecipe),
    Ready {
        graph: Graph,
        calibrated: OutputId<CalibratedLayers>,
        calibration_gains: [f32; 3],
        sensor_codes: OutputId<SensorLayers>,
    },
}

/// Speed samples highlight donors on a grid of at most this many sites.
const SPEED_HIGHLIGHT_DONORS: u32 = 1 << 20;

/// Each speckle input follows the same sampling grid. Only Compact needs codes.
pub(super) struct Speckles {
    prepared: despeckle::Thresholds,
    sensor_codes: OutputId<SensorLayers>,
}
impl Speckles {
    pub fn append(
        self,
        graph: &mut Graph,
        input: OutputId<CalibratedLayers>,
        grid: Option<&preview::Grid>,
    ) -> Result<OutputId<CalibratedLayers>> {
        let prepared = self.prepared.on_grid(grid.map(|grid| grid.grid));
        let node = if prepared.needs_sensor_codes() {
            let codes = match grid {
                Some(grid) => grid.append(graph, self.sensor_codes, SensorLayers)?,
                None => self.sensor_codes,
            };
            graph.connect(prepared, "", |p| {
                Ok([p.layers.bind(input), p.original().unwrap().bind(codes)])
            })?
        } else {
            graph.connect(prepared, "", |p| Ok([p.layers.bind(input)]))?
        };
        node.id(&node.ports.output)
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn build(
    engine: &crate::render::Engine,
    metadata: &Arc<Metadata>,
    settings: &RenderRequest,
    native_params: calibration::EncodeParams,
    policy: &Policy,
    preview: Option<&preview::Grid>,
    working_params: calibration::EncodeParams,
    names: &[&str],
    profile: &mut Profile,
    execution: &mut Execution<'_>,
) -> Result<Output> {
    let threshold_ev = settings.recipe.highlight_threshold.map(threshold_ev);
    let grid = preview.map(|g| g.grid);
    let mut graph = Graph::default();
    let source = graph.connect(crate::graph::boundary::Source, "", |_| Ok([]))?;
    let input = source.id(&source.ports.image)?;
    let input = graph.output_id(input.index(), SensorLayers)?;
    graph.set_view(input.index(), super::super::camera_view(native_params));
    macro_rules! finish {
        () => {
            finish!(input, native_params)
        };
        ($id:expr, $encode:expr) => {
            let params = $encode;
            execution.check()?;
            if requested(&graph, names) {
                return Ok(Output::Requested(BuiltRecipe {
                    sampling: None,
                    graph,
                    final_id: $id.index(),
                    params,
                    rgb_to_native: [[1., 0., 0.], [0., 1., 0.]],
                    rgb_extent: [params.source[0], params.source[1]],
                    rgb_bounds: params.crop,
                }));
            }
        };
    }
    finish!();
    let mut highlight_params = None;
    if settings.recipe.highlight_restoration && names.contains(&"highlight.density") {
        let prepared = profile.measure("prepare original saturation", || {
            highlight::deferred(metadata, threshold_ev)
        })?;
        let node = graph.connect(highlight::Density(Arc::new(prepared.clone())), "", |_| {
            Ok([])
        })?;
        let density = node.id(&node.ports.output)?;
        graph.set_view(density.index(), super::super::camera_view(native_params));
        highlight_params = Some(prepared);
        finish!();
    }
    let black_params = profile.measure("prepare black", || calibration::black(metadata))?;
    let levels = graph.connect(black_params, "", |p| Ok([p.input.bind(input)]))?;
    let black = levels.id(&levels.ports.levels)?;
    finish!();
    let defects = match engine.noise_calibration.as_ref().filter(|_| {
        settings.parameters.processing_sections.noise && settings.recipe.noise.speckles.enabled
    }) {
        Some(profile) => (*engine.prepared(
            metadata,
            Key::default().slice(profile.signature().as_bytes()),
            Keep::Recent,
            || {
                profile
                    .matching_defects(metadata)
                    .filter(|map| !map.points.is_empty())
                    .map(calibrated_defects::defects)
                    .transpose()
            },
        )?)
        .clone(),
        None => None,
    };
    let mut corrected = if let Some(defects) = &defects {
        let node = graph.connect(
            calibrated_defects::Prepared::new(defects.clone(), false),
            "",
            |p| Ok([p.layers.input().bind(input)]),
        )?;
        let repaired = node.id(node.ports.layers.output())?;
        finish!();
        repaired
    } else {
        input
    };
    let calibration_gains = layer_color::gains(metadata, &settings.recipe.white_balance)?;
    let prepare_rows = |profile: &mut Profile, model, working| {
        profile.measure("prepare guarded native rows", || {
            layer_noise::prepare_row_guard(metadata, model, working)
        })
    };
    let prepare_filter = |profile: &mut Profile, neutral| {
        profile.measure("prepare multiscale noise", || {
            layer_noise::prepare_multiscale(metadata, neutral)
        })
    };
    let mut working_rows = None;
    let mut working_multiscale = None;
    if policy.multiscale || policy.directional_banding {
        let model = engine.noise_model(metadata)?;
        let (shields, neutral) = profile.measure("prepare shield noise", || {
            layer_noise::prepare_shield(
                metadata,
                &settings.recipe.white_balance,
                calibration_gains,
                settings.recipe.noise.method == MerrillNoiseMethod::MultiscaleRowsAndColumns,
                model,
            )
        })?;
        let shield = graph.connect(Arc::new(shields), "", |p| {
            Ok([
                p.layers.bind(corrected),
                p.original.bind(input),
                p.black.bind(black),
            ])
        })?;
        corrected = shield.id(&shield.ports.output)?;
        finish!();

        // Native filtering precedes calibration. Reduced filtering follows pooling.
        if preview.is_some() {
            working_rows = policy.directional_banding.then_some(model);
            working_multiscale = policy.multiscale.then_some(neutral);
        } else {
            if policy.directional_banding {
                let guard = prepare_rows(profile, model, None)?;
                let rows = graph.connect(Arc::new(guard), "", |p| {
                    Ok([
                        p.original.bind(input),
                        p.shield_corrected.bind(corrected),
                        p.black.bind(black),
                    ])
                })?;
                let output = rows.id(&rows.ports.output)?.index();
                corrected = graph.output_id(output, SensorLayers)?;
                finish!();
            }
            if policy.multiscale {
                let filter = prepare_filter(profile, neutral)?;
                let filtered = graph.connect(Arc::new(filter), "", |p| {
                    let native = p.native.as_ref().unwrap();
                    Ok([
                        p.input.from(corrected.index()),
                        native.original.bind(input),
                        native.black.bind(black),
                    ])
                })?;
                let output = filtered.id(&filtered.ports.output)?.index();
                corrected = graph.output_id(output, SensorLayers)?;
                finish!();
            }
        }
    }
    // The filter preserves original clipped triplets. Check mapped outliers in
    // those triplets again without weakening the immutable clipping evidence.
    if let Some(defects) = defects.filter(|_| policy.multiscale && grid.is_none()) {
        let node = graph.connect(calibrated_defects::Prepared::new(defects, true), "", |p| {
            Ok([p.layers.input().bind(corrected)])
        })?;
        corrected = node.id(node.ports.layers.output())?;
        finish!();
    }
    let calibration = engine.prepared(
        metadata,
        calibration::key(&settings.recipe.white_balance),
        Keep::Recent,
        || {
            profile.measure("prepare calibration", || {
                calibration::prepare(metadata, &settings.recipe.white_balance, calibration_gains)
            })
        },
    )?;
    // The grid is shared, so this copy is small.
    let correction = graph.connect((*calibration).clone(), "", |p| {
        Ok([p.layers.bind(corrected), p.black.bind(black)])
    })?;
    let mut calibrated = correction.id(&correction.ports.output)?;
    finish!();
    let unrepaired = calibrated;
    let repair_records = if settings.parameters.processing_sections.corrections {
        execution.check()?;
        let prepared = engine.prepared(metadata, Key::default(), Keep::ForPhoto, || {
            profile.measure("prepare repair records", || repair::prepare(metadata))
        })?;
        let repair = graph.connect(prepared.clone(), "", |p| {
            Ok([p.layers.input().bind(calibrated), p.original.bind(input)])
        })?;
        calibrated = repair.id(repair.ports.layers.output())?;
        finish!();
        Some(prepared)
    } else {
        None
    };
    let repaired = calibrated;
    // A preview can be the last requested output. Register Black for reuse
    // before stopping at the input of Row Guard or Color Field.
    if let Some(preview) = preview {
        calibrated = preview.append(&mut graph, calibrated, CalibratedLayers)?;
        if let Some(model) = working_rows {
            let original = preview.append(&mut graph, input, SensorLayers)?;
            let shield = preview.append(&mut graph, corrected, SensorLayers)?;
            graph.retain_as_sensor_data(black.index());
            finish!(calibrated, working_params);
            let guard = prepare_rows(profile, model, Some((preview.grid, calibration.clone())))?;
            let rows = graph.connect(Arc::new(guard), "", |p| {
                Ok([
                    p.calibrated.as_ref().unwrap().bind(calibrated),
                    p.original.bind(original),
                    p.shield_corrected.bind(shield),
                    p.black.bind(black),
                ])
            })?;
            let output = rows.id(&rows.ports.output)?.index();
            calibrated = graph.output_id(output, CalibratedLayers)?;
        }
        if let Some(neutral) = working_multiscale {
            finish!(calibrated, working_params);
            let filter = Arc::new(
                prepare_filter(profile, neutral)?.on_grid(preview.grid, calibration.clone()),
            );
            let filtered = graph.connect(filter, "", |p| Ok([p.input.from(calibrated.index())]))?;
            let output = filtered.id(&filtered.ports.output)?.index();
            calibrated = graph.output_id(output, CalibratedLayers)?;
            finish!(calibrated, working_params);
        }
    }
    let color_field = settings.recipe.highlight_restoration
        && settings.recipe.highlight_mode == HighlightMode::ColorField;
    if color_field {
        graph.retain_as_sensor_data(black.index());
    }
    if preview.is_some() && working_multiscale.is_none() {
        finish!(calibrated, working_params);
    }
    if settings.recipe.highlight_restoration {
        calibrated = if color_field {
            let prepared = profile.measure("prepare color-field highlights", || {
                layer_color::prepare_color_field(
                    metadata,
                    &settings.recipe.white_balance,
                    calibration_gains,
                    grid,
                    repair_records
                        .as_ref()
                        .map(|repair| repair.recorded_pixels()),
                    settings.recipe.color_field,
                )
            })?;
            let (original, unrepaired, repaired) = if let Some(preview) = preview {
                (
                    preview.append(&mut graph, input, SensorLayers)?,
                    preview.append(&mut graph, unrepaired, CalibratedLayers)?,
                    preview.append(&mut graph, repaired, CalibratedLayers)?,
                )
            } else {
                (input, unrepaired, repaired)
            };
            let node = graph.connect(prepared, "", |p| {
                Ok([
                    p.layers.bind(calibrated),
                    p.original.bind(original),
                    p.black.bind(black),
                    p.unrepaired.bind(unrepaired),
                    p.repaired.bind(repaired),
                ])
            })?;
            node.id(&node.ports.output)?
        } else {
            let prepared = match highlight_params {
                Some(prepared) => prepared,
                None => profile.measure("prepare highlight restoration", || {
                    highlight::deferred(metadata, threshold_ev)
                })?,
            };
            let donor_limit = (settings.parameters.processing_quality == ProcessingQuality::Speed)
                .then_some(SPEED_HIGHLIGHT_DONORS);
            let prepared = prepared.on_grid(grid).with_donor_limit(donor_limit);
            let node = graph.connect(Arc::new(prepared), "", |p| Ok([p.input.bind(calibrated)]))?;
            node.id(&node.ports.output)?
        };
        finish!(calibrated, working_params);
    }
    Ok(Output::Ready {
        graph,
        calibrated,
        calibration_gains,
        sensor_codes: input,
    })
}

/// Prepare later spatial corrections only after earlier requested outputs exist.
pub(super) fn prepare_working(
    metadata: &Metadata,
    settings: &RenderRequest,
    calibration_gains: [f32; 3],
    sensor_codes: OutputId<SensorLayers>,
    reference_rows: bool,
    profile: &mut Profile,
) -> Result<(
    Option<crate::noise::Couplings>,
    Option<banding::Description>,
    Option<Speckles>,
)> {
    let mut couplings = None;
    let speckles = if settings.recipe.noise.speckles.enabled {
        let recipe = profile.measure("prepare noise couplings", || {
            crate::noise::couplings(
                metadata,
                &settings.recipe.white_balance,
                settings.recipe.sensor_noise_controls(),
            )
        })?;
        couplings = Some(recipe);
        let prepared = profile.measure("prepare despeckle", || {
            despeckle::prepare(metadata, calibration_gains, recipe.despeckle_scale)?
                .with_controls(settings.recipe.noise.speckles)
        })?;
        Some(Speckles {
            prepared,
            sensor_codes,
        })
    } else {
        None
    };
    let rows = if reference_rows {
        Some(profile.measure("prepare row correction", || {
            banding::describe(metadata, calibration_gains)
        })?)
    } else {
        None
    };
    Ok((couplings, rows, speckles))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        render::{
            recipes::{merrill::technical, RecipeInput, RequestedOutputs},
            Engine, MerrillBandingMethod, Scale,
        },
        source::Source,
    };

    #[test]
    fn highlight_threshold_spans_the_original_four_stops() {
        assert_eq!(
            [0., 0.25, 0.5, 0.75, 1.].map(threshold_ev),
            [-2., -1., 0., 1., 2.]
        );
    }

    fn inspection_fixture() -> (Engine, Source, RenderRequest) {
        let source = Source::open(crate::test_originals().join("sunlit-red-flower.x3f")).unwrap();
        let mut settings = RenderRequest::new("Sunlight", "Standard");
        settings.recipe.set_layer_controls(Default::default());
        settings.recipe.noise.banding.enabled = true;
        settings.recipe.noise.banding.method = MerrillBandingMethod::Directional;
        settings.recipe.noise.method = MerrillNoiseMethod::MultiscaleRowsAndColumns;
        settings.recipe.highlight_mode = HighlightMode::ColorField;
        (Engine::test_executor(), source, settings)
    }

    fn assert_rejected(result: Result<Graph>, message: &str) {
        let Err(error) = result else {
            panic!("expected inspection to fail with {message}");
        };
        assert!(error.to_string().contains(message), "{error}");
    }

    // Invalid controls expose eager preparation inside the builder. The public
    // renderer validates all settings before it gets here.
    fn build_layers(
        engine: &Engine,
        source: &Source,
        settings: &RenderRequest,
        names: &[&str],
    ) -> Result<Graph> {
        let technical::Prepared::Requested(recipe) = technical::build(
            engine,
            RecipeInput::Original(source),
            settings,
            names,
            Some("Standard"),
            &mut Profile::default(),
            &mut Execution::default(),
        )?
        else {
            panic!("expected inspection of {names:?}");
        };
        assert!(requested(&recipe.graph, names), "{names:?}");
        Ok(recipe.graph)
    }

    #[test]
    #[ignore = "gpu originals"]
    fn layer_builder_skips_unrequested_highlight_controls() {
        let (engine, source, mut settings) = inspection_fixture();
        let density = ["highlight.density", "multiscale.layers"];
        for scale in [Scale::NATIVE, Scale::new(4).unwrap()] {
            settings.parameters.working_scale = scale;
            for (mode, selectivity, threshold, message) in [
                (
                    HighlightMode::ColorField,
                    2.,
                    None,
                    "color-field selectivity",
                ),
                (HighlightMode::Classic, 0., Some(3.), "highlight threshold"),
            ] {
                settings.recipe.highlight_mode = mode;
                settings.recipe.color_field.selectivity = selectivity;
                settings.recipe.highlight_threshold = threshold;
                let build = |names: &[&str]| build_layers(&engine, &source, &settings, names);
                for name in ["row-guard.layers", "multiscale.layers", "repair.layers"] {
                    build(&[name]).unwrap_or_else(|e| panic!("{scale:?} {mode:?} {name}: {e}"));
                }
                if scale.is_reduced() {
                    build(&["preview.layers"]).unwrap();
                    assert_rejected(build(&["preview.layers", "highlight.layers"]), message);
                }
                assert_rejected(build(&["row-guard.layers", "highlight.layers"]), message);
                // Density needs the threshold even when recovery isn't requested.
                if threshold.is_some() {
                    assert_rejected(build(&density), message);
                } else {
                    build(&density).unwrap();
                }
            }
        }
    }

    fn prepare_inspection(
        engine: &Engine,
        source: &Source,
        settings: &RenderRequest,
        names: &[&str],
    ) -> Result<Graph> {
        let (recipe, _) = engine.prepare_recipe(
            RecipeInput::Original(source),
            settings,
            RequestedOutputs::Photographic(names),
            &mut Profile::default(),
            &mut Execution::default(),
        )?;
        Ok(recipe.built.graph)
    }

    #[test]
    #[ignore = "gpu originals"]
    fn only_calibrated_samples_need_aperture() {
        let (engine, mut source, mut settings) = inspection_fixture();
        Arc::make_mut(&mut source.metadata)
            .record
            .properties
            .remove("APERTURE")
            .unwrap();
        for scale in [Scale::NATIVE, Scale::new(4).unwrap()] {
            settings.parameters.working_scale = scale;
            let build = |names: &[&str]| prepare_inspection(&engine, &source, &settings, names);
            build(&["shield-noise.layers"]).unwrap();
            for name in ["row-guard.layers", "multiscale.layers"] {
                if scale.is_reduced() {
                    assert_rejected(build(&[name]), "missing aperture");
                } else {
                    build(&[name]).unwrap();
                }
            }
            assert_rejected(build(&["calibration.layers"]), "missing aperture");
            assert_rejected(
                build(&["shield-noise.layers", "calibration.layers"]),
                "missing aperture",
            );
        }
    }

    #[test]
    #[ignore = "gpu originals"]
    fn learned_defects_precede_white_balance() {
        let (mut engine, mut source, mut settings) = inspection_fixture();
        let mut calibration = crate::noise_calibration::test_profile();
        let map = &mut calibration.defects[0];
        let metadata = Arc::make_mut(&mut source.metadata);
        map.extent = metadata.record.extent.stored;
        metadata
            .record
            .properties
            .insert("CAMMODEL".into(), map.camera_model.clone());
        metadata
            .record
            .properties
            .insert("CAMSERIAL".into(), map.serial.clone());
        metadata
            .calibration
            .lists
            .remove("WhiteBalanceGains")
            .unwrap();
        engine.set_noise_calibration(Some(Arc::new(calibration)));
        settings.recipe.noise.speckles.enabled = true;
        prepare_inspection(&engine, &source, &settings, &["sensor.calibrated-defects"]).unwrap();
        assert_rejected(
            prepare_inspection(&engine, &source, &settings, &["shield-noise.layers"]),
            "unavailable white balance",
        );
    }

    #[test]
    #[ignore = "gpu originals"]
    fn color_field_records_an_empty_camera_repair() {
        let (engine, mut source, settings) = inspection_fixture();
        let matrices = &mut Arc::make_mut(&mut source.metadata).calibration.matrices;
        matrices.remove("Jpeg_BadClusters");
        let main = matrices.get_mut("BadPixelsF20").unwrap();
        main.dimensions[1] = 0;
        main.values.clear();
        let graph = prepare_inspection(&engine, &source, &settings, &["highlight.layers"]).unwrap();
        let field = graph
            .nodes
            .iter()
            .find_map(|node| match &node.operation {
                Operation::ColorField(field) => Some(field),
                _ => None,
            })
            .unwrap();
        assert_eq!(field.params.options[2], 1);
        assert!(field.repairs.is_empty());
    }

    #[test]
    #[ignore = "gpu originals"]
    fn calibration_and_repair_need_row_guard_iso_only_on_the_native_path() {
        let (engine, mut source, mut settings) = inspection_fixture();
        Arc::make_mut(&mut source.metadata)
            .record
            .properties
            .remove("ISO")
            .unwrap();
        for scale in [Scale::NATIVE, Scale::new(4).unwrap()] {
            settings.parameters.working_scale = scale;
            for name in [
                "calibration.layers",
                "repair.layers",
                "row-guard.layers",
                "multiscale.layers",
            ] {
                let result = prepare_inspection(&engine, &source, &settings, &[name]);
                if scale.is_reduced() && matches!(name, "calibration.layers" | "repair.layers") {
                    result.unwrap();
                } else {
                    assert_rejected(result, "missing camera ISO");
                }
            }
        }
    }

    #[test]
    #[ignore = "gpu originals"]
    fn shield_noise_does_not_require_the_multiscale_matrix() {
        let (engine, mut source, mut settings) = inspection_fixture();
        Arc::make_mut(&mut source.metadata)
            .calibration
            .matrices
            .remove("ColorNoiseModel")
            .unwrap();
        settings.parameters.processing_sections.corrections = false;
        settings.recipe.noise.banding.enabled = false;
        for scale in [Scale::NATIVE, Scale::new(4).unwrap()] {
            settings.parameters.working_scale = scale;
            let build = |name| prepare_inspection(&engine, &source, &settings, &[name]);
            build("shield-noise.layers").unwrap();
            if scale.is_reduced() {
                build("calibration.layers").unwrap();
                build("preview.layers").unwrap();
            }
            assert_rejected(build("multiscale.layers"), "ColorNoiseModel");
        }
    }

    #[test]
    #[ignore = "gpu originals"]
    fn preview_stops_before_later_corrections_and_preserves_black_retention() {
        let (engine, source, mut settings) = inspection_fixture();
        settings.parameters.working_scale = Scale::new(4).unwrap();
        use MerrillNoiseMethod::{MultiscaleRowsAndColumns, Reference};
        for (rows, method, recovery, keep_black) in [
            (true, MultiscaleRowsAndColumns, true, true),
            (true, Reference, false, true),
            (false, MultiscaleRowsAndColumns, true, false),
            (false, Reference, true, true),
            (false, Reference, false, false),
        ] {
            settings.recipe.noise.banding.enabled = rows;
            settings.recipe.noise.method = method;
            settings.recipe.highlight_restoration = recovery;
            let graph =
                prepare_inspection(&engine, &source, &settings, &["preview.layers"]).unwrap();
            assert!(!graph.nodes.iter().any(|n| matches!(
                n.operation,
                Operation::RowGuard(_) | Operation::Multiscale(_) | Operation::ColorField(_)
            )));
            let black = graph
                .sensor_data_outputs
                .iter()
                .any(|&id| matches!(graph.outputs[id].data, crate::graph::DataType::BlackLevels));
            assert_eq!(black, keep_black, "{rows} {method:?} {recovery}");
        }
    }

    #[test]
    fn row_correction_stays_selected_at_every_working_scale() {
        let mut settings = RenderRequest::new("Sunlight", "Standard");
        settings.recipe.noise.banding.row_correction = true;
        settings.recipe.noise.banding.enabled = true;
        settings.recipe.noise.banding.method = MerrillBandingMethod::Reference;
        settings.recipe.set_layer_controls(Default::default());
        for quality in [
            Scale::NATIVE,
            Scale::new(2).unwrap(),
            Scale::new(4).unwrap(),
            Scale::new(8).unwrap(),
        ] {
            settings.parameters.working_scale = quality;
            let policy = Policy::new(&settings, false);
            assert!(policy.reference_rows);
        }
        settings.parameters.processing_sections.noise = false;
        assert!(!Policy::new(&settings, false).reference_rows);
    }
}
