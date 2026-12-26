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
    nodes::sensor::{
        banding, calibrated_defects, calibration, defringe, despeckle, highlight, layer_alignment,
        layer_differences, layer_offsets,
    },
    profile::Profile,
    recipe::Key,
    render::{
        source_preparation::StatisticKind, HighlightMode, Keep, MerrillNoiseMethod,
        ProcessingQuality, Settings,
    },
    source::{Metadata, Result},
};
use std::sync::Arc;

/// Selected native corrections are independent of the working grid.
pub(super) struct Policy {
    pub multiscale: bool,
    pub directional_banding: bool,
    pub reference_rows: bool,
    pub retain_calibrated: bool,
}
impl Policy {
    pub fn new(settings: &Settings, retain_calibrated: bool) -> Self {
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
    settings: &Settings,
    native_params: calibration::EncodeParams,
    policy: &Policy,
    preview: Option<&preview::Grid>,
    working_params: calibration::EncodeParams,
    names: &[&str],
    profile: &mut Profile,
    execution: &mut Execution<'_>,
) -> Result<Output> {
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
    if settings.highlight_restoration && names.contains(&"highlight.density") {
        let prepared = profile.measure("prepare original saturation", || {
            highlight::deferred(metadata, settings.highlight_threshold_ev)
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
    let defects = match engine
        .noise_calibration
        .as_ref()
        .filter(|_| settings.parameters.processing_sections.noise && settings.despeckle)
    {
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
    let calibration_gains = layer_color::gains(metadata, &settings.white_balance)?;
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
                &settings.white_balance,
                calibration_gains,
                settings.merrill_noise_method == MerrillNoiseMethod::MultiscaleRowsAndColumns,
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
        calibration::key(&settings.white_balance),
        Keep::Recent,
        || {
            profile.measure("prepare calibration", || {
                calibration::prepare(metadata, &settings.white_balance, calibration_gains)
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
    let repair_records = if let Some(threshold) = settings.repair {
        execution.check()?;
        let key = repair::key(threshold);
        let prepared = engine.prepared(metadata, key, Keep::Recent, || {
            profile.measure("prepare repair records", || {
                repair::prepare(metadata, threshold)
            })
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
    let color_field =
        settings.highlight_restoration && settings.highlight_mode == HighlightMode::ColorField;
    if color_field {
        graph.retain_as_sensor_data(black.index());
    }
    if preview.is_some() && working_multiscale.is_none() {
        finish!(calibrated, working_params);
    }
    if settings.highlight_restoration {
        calibrated = if color_field {
            let prepared = profile.measure("prepare color-field highlights", || {
                layer_color::prepare_color_field(
                    metadata,
                    &settings.white_balance,
                    calibration_gains,
                    grid,
                    repair_records
                        .as_ref()
                        .map(|repair| repair.recorded_pixels()),
                    settings.color_field,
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
                    highlight::deferred(metadata, settings.highlight_threshold_ev)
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
    settings: &Settings,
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
    let speckles = if settings.despeckle {
        let recipe = profile.measure("prepare noise couplings", || {
            crate::noise::couplings(
                metadata,
                &settings.white_balance,
                settings.sensor_noise_controls(),
            )
        })?;
        couplings = Some(recipe);
        let prepared = profile.measure("prepare despeckle", || {
            despeckle::prepare(metadata, calibration_gains, recipe.despeckle_scale)?
                .with_controls(settings.merrill_speckles)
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

/// Alignment and the correction of what it leaves.
pub(super) struct Alignment {
    layers: layer_alignment::Prepared,
    defringe: Option<defringe::Prepared>,
}
impl Alignment {
    pub fn append(
        self,
        graph: &mut Graph,
        input: OutputId<CalibratedLayers>,
    ) -> Result<OutputId<CalibratedLayers>> {
        let aligned = graph.connect(self.layers, "", |p| Ok([p.layers.input().bind(input)]))?;
        let output = aligned.id(aligned.ports.layers.output())?;
        let Some(defringe) = self.defringe else {
            return Ok(output);
        };
        let defringed = graph.connect(defringe, "", |p| Ok([p.layers.input().bind(output)]))?;
        defringed.id(defringed.ports.layers.output())
    }
}

/// Prepares layer alignment while it is selected. The photograph's offsets and
/// remaining differences are measured once and kept with its other statistics.
/// Reduced originals and photographs without enough shared detail get zeros,
/// which both nodes declare as returning their input.
pub(super) fn prepare_alignment(
    engine: &crate::render::Engine,
    source: super::super::RecipeInput<'_>,
    settings: &Settings,
    image_frame: [u32; 4],
    grid: Option<crate::render::WorkingGrid>,
    profile: &mut Profile,
) -> Result<Option<Alignment>> {
    if !settings.layer_alignment_selected() {
        return Ok(None);
    }
    let metadata = source.metadata();
    let offsets = if layer_offsets::supported(metadata) {
        let values: layer_offsets::Values = profile.measure("measure layer offsets", || {
            engine.source_statistic(
                source,
                StatisticKind::LayerOffsets,
                layer_offsets::key(metadata),
                |original| Ok(bytemuck::cast(layer_offsets::measure(original)?)),
            )
        })?;
        bytemuck::cast(values)
    } else {
        layer_offsets::Offsets::default()
    };
    let extent = metadata.record.extent;
    let layers =
        layer_alignment::Prepared::new(extent.stored, image_frame, extent.window, offsets)?;
    let defringe = if settings.defringe_selected() {
        let map = if offsets.is_unmeasured() {
            layer_differences::UNMEASURED
        } else {
            profile.measure("measure layer differences", || {
                engine.source_statistic(
                    source,
                    StatisticKind::LayerDifferences,
                    layer_differences::key(metadata),
                    |original| layer_differences::measure(original, &offsets),
                )
            })?
        };
        let prepared = defringe::Prepared::new(extent.stored, image_frame, &map)?;
        Some(prepared.on_grid(grid))
    } else {
        None
    };
    Ok(Some(Alignment {
        layers: layers.on_grid(grid),
        defringe,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        render::{
            recipes::{merrill::technical, Recipe, RecipeInput},
            Engine, MerrillBandingMethod, Scale,
        },
        source::Source,
    };

    fn inspection_fixture() -> (Engine, Source, Settings) {
        let source = Source::open(crate::test_originals().join("sunlit-red-flower.x3f")).unwrap();
        let mut settings = Settings::new("Sunlight", "Standard");
        settings.reconstruction = Some(Default::default());
        settings.merrill_banding.enabled = true;
        settings.merrill_banding.method = MerrillBandingMethod::Directional;
        settings.merrill_noise_method = MerrillNoiseMethod::MultiscaleRowsAndColumns;
        settings.highlight_mode = HighlightMode::ColorField;
        (Engine::test_executor(), source, settings)
    }

    fn assert_rejected(result: Result<Graph>, message: &str) {
        let Err(error) = result else {
            panic!("expected inspection to fail with {message}");
        };
        assert!(error.to_string().contains(message), "{error}");
    }

    /// Interpolation needs repaired samples, and color and the monochrome mix
    /// need aligned ones.
    #[test]
    #[ignore = "gpu originals"]
    fn layers_are_aligned_between_row_correction_and_mixing_only_while_selected() {
        const STAGES: [&str; 5] = [
            "banding.layers",
            "aligned.layers",
            "defringe.layers",
            "color.rgb",
            "mono.mix",
        ];
        let engine = Engine::test_executor();
        let stages = |photo: &str, rendering, align, defringe| {
            let source = Source::open(crate::test_originals().join(photo)).unwrap();
            let mut settings = Settings::new("Sunlight", "Standard");
            settings.rendering = rendering;
            settings.reconstruction = Some(Default::default());
            settings.merrill_banding.enabled = true;
            settings.merrill_align_layers = align;
            settings.merrill_defringe = defringe;
            let (prepared, _) = engine
                .prepare_recipe(
                    RecipeInput::Original(&source),
                    &settings,
                    Recipe::Photographic(&["final"]),
                    &mut Profile::default(),
                    &mut Execution::default(),
                )
                .unwrap();
            let graph = prepared.built.graph;
            let names = graph
                .nodes
                .iter()
                .filter(|node| !node.operation.passes_through())
                .flat_map(|node| node.outputs.iter().map(|&id| graph.outputs[id].name));
            names
                .filter(|name| STAGES.contains(name))
                .collect::<Vec<_>>()
        };
        use crate::render::Rendering;
        for (rendering, mixed) in [
            (Rendering::Color, "color.rgb"),
            (Rendering::Monochrome, "mono.mix"),
        ] {
            let full =
                |align, defringe| stages("blue-parking-sign.x3f", rendering, align, defringe);
            assert_eq!(full(false, true), ["banding.layers", mixed]);
            assert_eq!(
                full(true, false),
                ["banding.layers", "aligned.layers", mixed]
            );
            assert_eq!(
                full(true, true),
                ["banding.layers", "aligned.layers", "defringe.layers", mixed]
            );
            // Reduced originals are not measured, so both steps return their input.
            assert_eq!(
                stages("dp3-merrill-medium.x3f", rendering, true, true),
                ["banding.layers", mixed]
            );
        }
    }

    // Invalid controls expose eager preparation inside the builder. The public
    // renderer validates all settings before it gets here.
    fn build_layers(
        engine: &Engine,
        source: &Source,
        settings: &Settings,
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
                settings.highlight_mode = mode;
                settings.color_field.selectivity = selectivity;
                settings.highlight_threshold_ev = threshold;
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
        settings: &Settings,
        names: &[&str],
    ) -> Result<Graph> {
        let (recipe, _) = engine.prepare_recipe(
            RecipeInput::Original(source),
            settings,
            Recipe::Photographic(names),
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
        settings.despeckle = true;
        prepare_inspection(&engine, &source, &settings, &["sensor.calibrated-defects"]).unwrap();
        assert_rejected(
            prepare_inspection(&engine, &source, &settings, &["shield-noise.layers"]),
            "unavailable white balance",
        );
    }

    #[test]
    #[ignore = "gpu originals"]
    fn color_field_distinguishes_empty_repair_from_disabled_repair() {
        let (engine, mut source, mut settings) = inspection_fixture();
        let matrices = &mut Arc::make_mut(&mut source.metadata).calibration.matrices;
        matrices.remove("Jpeg_BadClusters");
        let main = matrices.get_mut("BadPixelsF20").unwrap();
        main.dimensions[1] = 0;
        main.values.clear();
        for repair in [Some(crate::render::RepairThreshold::Camera), None] {
            settings.repair = repair;
            let graph =
                prepare_inspection(&engine, &source, &settings, &["highlight.layers"]).unwrap();
            let field = graph
                .nodes
                .iter()
                .find_map(|node| match &node.operation {
                    Operation::ColorField(field) => Some(field),
                    _ => None,
                })
                .unwrap();
            assert_eq!(field.params.options[2], u32::from(repair.is_some()));
            assert!(field.repairs.is_empty());
        }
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
        settings.repair = None;
        settings.merrill_banding.enabled = false;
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
            settings.merrill_banding.enabled = rows;
            settings.merrill_noise_method = method;
            settings.highlight_restoration = recovery;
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
        let mut settings = Settings::new("Sunlight", "Standard");
        settings.row_correction = true;
        settings.merrill_banding.enabled = true;
        settings.merrill_banding.method = MerrillBandingMethod::Reference;
        settings.reconstruction = Some(Default::default());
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
