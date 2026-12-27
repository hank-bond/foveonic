//! Shares Quattro technical reconstruction between photographic and editable DNG output.

#[cfg(test)]
use crate::graph::Operation;
mod appearance;
mod controls;
mod dng;
pub(crate) use controls::mark_monochrome_capture;
use controls::{captured_noise_controls, smooth_crisp_level};
pub(in crate::render) use controls::{validate_photographic, EXPOSURE_RANGE, SHARPENING_RANGE};
mod highlights;

mod calibration;
mod color_shading;
mod defects;
mod hlp;
mod inspection;
mod luma_repair;
mod mcc;
mod monochrome;
mod optical;
mod preview;
mod region;
mod repair;
pub(crate) mod resources;
mod sd;
mod tiger;

#[cfg(test)]
#[path = "quattro/patch_test.rs"]
mod patch_tests;
#[cfg(test)]
#[path = "quattro/preview_test.rs"]
mod preview_tests;

pub(crate) use inspection::outputs;
mod stage1;
mod stage2;
mod stage2b;
mod stage3;

use super::{requested, BuiltRecipe, FamilyRecipe};
use crate::{
    color_space::ColorSpace,
    graph::{
        contract::{CorrectedSensorBlue, Mask, Sensor},
        Graph,
    },
    interactive::Execution,
    nodes::{
        finish::{code_channel_map, code_response, mask_image},
        sensor::{calibration::EncodeParams, chroma_repair::Stage, phase_extraction},
    },
    profile::Profile,
    recipe::Key,
    render::{Engine, Keep, RenderRequest},
    source::{Metadata, Result, Source, SourceStorage},
};
use std::sync::Arc;

// The reference color route leaves optional sparse HP correction disabled.
// Photographic highlight reconstruction remains a separate operation.
const COLOR_HP_CORRECTION: bool = false;
/// Camera component grids share one numerical scale without changing metadata.
pub(super) use crate::render::Scale as WorkingGrid;

// Used when the camera records neither aperture table.
const UNRECORDED_APERTURE: f64 = 8.;

/// The capture aperture, or the camera's EffectiveAperture when the lens cannot
/// report one. For a lens without electronic contacts the camera records f/8 there.
fn recorded_aperture(metadata: &Metadata) -> Result<Option<f64>> {
    ["CaptureAperture", "EffectiveAperture"]
        .into_iter()
        .find(|name| metadata.matrix(name).is_some())
        .map(|name| metadata.scalar(name))
        .transpose()
}

/// The aperture that selects blue calibration, defaulting to f/8 like the camera.
fn calibration_aperture(metadata: &Metadata) -> Result<f64> {
    Ok(recorded_aperture(metadata)?.unwrap_or(UNRECORDED_APERTURE))
}

/// Draft and smaller previews use the existing equal-resolution numerical route.
/// Source LOW still selects its own calibration independently of this geometry.
pub(super) fn same_resolution(metadata: &crate::source::Metadata, scale: WorkingGrid) -> bool {
    metadata.is_quattro_low() || scale.divisor() >= 4
}

pub(super) fn color_scale(metadata: &crate::source::Metadata, scale: WorkingGrid) -> WorkingGrid {
    if !metadata.is_quattro_low() && same_resolution(metadata, scale) {
        WorkingGrid::new(scale.divisor() / 2).expect("power-of-two component sampling")
    } else {
        scale
    }
}

pub(super) fn color_grid(
    metadata: &crate::source::Metadata,
    scale: WorkingGrid,
) -> Result<crate::render::WorkingGrid> {
    let component_ratio = if same_resolution(metadata, scale) {
        1
    } else {
        2
    };
    let alignment = if !metadata.is_quattro_low() && component_ratio == 1 {
        8
    } else {
        4
    };
    crate::render::WorkingGrid::new(
        calibration::color_extent(metadata)?,
        color_scale(metadata, scale),
        alignment,
    )?
    .with_halo(sensor_halo(scale) / component_ratio)
}

fn sensor_halo(scale: WorkingGrid) -> u32 {
    // The finite camera support composes noise, reconstruction and finishing.
    // Sixty-four working pixels also cover stencils whose minimum stays fixed.
    region::CAMERA_SUPPORT.div_ceil(scale.divisor()).max(64)
}
pub(super) fn output_grid(
    metadata: &crate::source::Metadata,
    scale: WorkingGrid,
) -> Result<crate::render::WorkingGrid> {
    if metadata.is_quattro_low() {
        return color_grid(metadata, scale);
    }
    crate::render::WorkingGrid::new(metadata.record.extent.stored, scale, 8)?
        .with_halo(sensor_halo(scale))
}
pub(super) fn pool_noise_energy(native: [u32; 2], scale: WorkingGrid) -> f64 {
    1. / (f64::from(native[0].min(scale.divisor())) * f64::from(native[1].min(scale.divisor())))
}

/// The aligned native regional adapter requires doubled component geometry.
pub(in crate::render) fn fast_available(metadata: &crate::source::Metadata) -> bool {
    !metadata.is_quattro_low()
        && (calibration::is_ordinary_dp(metadata) || calibration::is_interchangeable(metadata))
}

pub(super) struct Quattro;

impl FamilyRecipe for Quattro {
    fn describe(
        &self,
        properties: &std::collections::BTreeMap<String, String>,
        calibration: &crate::source::Calibration,
        stored: [u32; 2],
    ) -> crate::source::FamilyRecord {
        controls::describe(
            properties,
            calibration,
            calibration::window(calibration, stored).map_err(|error| error.to_string()),
        )
    }

    fn build(
        &self,
        engine: &Engine,
        source: super::RecipeInput<'_>,
        settings: &RenderRequest,
        names: &[&str],
        profile: &mut crate::profile::Profile,
        execution: &mut Execution<'_>,
    ) -> Result<BuiltRecipe> {
        let names = super::camera_targets(names);
        // A patch is built on the rectangle of the photograph its support rules
        // plan, and shows the requested one from it. Without a plan it covers
        // the whole photograph, which is how the plan is made.
        let patch = match settings.parameters.preview_region {
            Some(rect) if names == ["final"] || names == ["linear.base"] => {
                let whole =
                    calibration::encode(source.metadata(), crate::color_space::ColorSpace::Srgb)?
                        .output;
                let whole = [whole[0], whole[1]];
                let storage = settings
                    .parameters
                    .patch_storage
                    .unwrap_or([0, 0, whole[0], whole[1]]);
                Some((rect, storage, whole))
            }
            _ => None,
        };
        // The rest of the recipe sees a patch as the rectangle it stores, and
        // any other request as the whole photograph.
        let mut regional = settings.clone();
        regional.parameters.preview_region = patch.map(|(_, storage, _)| storage);
        let mut recipe = compose(engine, source, &regional, names, profile, execution, false)?;
        if let Some((rect, storage, whole)) = patch {
            region::show(&mut recipe, rect, storage, whole);
        }
        Ok(recipe)
    }

    fn build_dng(
        &self,
        engine: &Engine,
        source: &Source,
        technical: &RenderRequest,
        profile: &mut crate::profile::Profile,
        execution: &mut Execution<'_>,
    ) -> Result<BuiltRecipe> {
        compose(
            engine,
            super::RecipeInput::Original(source),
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
        settings: &RenderRequest,
        _statistics: crate::render::WhiteBalanceStats,
    ) -> Result<crate::dng::appearance::Prepared> {
        let mut prepared = crate::dng::appearance::Prepared::sampled(dng::prepare_appearance(
            metadata, settings,
        )?)?;
        prepared.baked_color_mode = settings.recipe.is_monochrome();
        Ok(prepared)
    }

    fn white_balance_bias_space(
        &self,
        _metadata: &crate::source::Metadata,
    ) -> Result<crate::color_space::ColorSpace> {
        Ok(crate::color_space::ColorSpace::Srgb)
    }

    fn default_sharpen_amount(
        &self,
        settings: &crate::render::Recipe,
        metadata: &crate::source::Metadata,
    ) -> Result<f32> {
        controls::default_sharpen_amount(settings, &metadata.record)
    }

    fn regional_available(&self, metadata: &crate::source::Metadata) -> bool {
        fast_available(metadata)
    }
}

fn compose(
    engine: &Engine,
    source: super::RecipeInput<'_>,
    settings: &RenderRequest,
    names: &[&str],
    profile: &mut crate::profile::Profile,
    execution: &mut Execution<'_>,
    dng: bool,
) -> Result<BuiltRecipe> {
    let metadata = source.metadata();
    let mut selected = settings.clone();
    if !settings.parameters.processing_sections.corrections {
        selected.recipe.highlight_amount = Some(0.);
    }
    let noise_enabled = settings.parameters.processing_sections.noise
        && crate::render::controls::noise_amounts_enabled(
            &settings.recipe,
            crate::source::ProcessingFamily::Quattro,
        );
    let detail_enabled = settings.parameters.processing_sections.detail
        && settings
            .recipe
            .reconstruction
            .is_none_or(|c| c.detail_enabled);
    if !noise_enabled || !detail_enabled {
        let mut controls = selected
            .recipe
            .reconstruction
            .unwrap_or_else(controls::default_noise_controls);
        if !noise_enabled {
            controls.chroma = 0;
            controls.luminance = 0;
            selected.recipe.monochrome.noise = 0;
        }
        if !detail_enabled {
            controls.color_smooth_crisp = 0.5;
            selected.recipe.monochrome_smooth_crisp = Some(0.5);
        }
        selected.recipe.reconstruction = Some(controls);
    }
    let settings = &selected;
    let low = metadata.is_quattro_low();
    let storage = if low {
        SourceStorage::InterleavedRgb
    } else {
        SourceStorage::PackedRgbBluePhases
    };
    if source
        .original()
        .is_ok_and(|source| source.storage() != storage)
    {
        return Err("Quattro sensor storage does not match its resolution".into());
    }
    let grid = if dng {
        WorkingGrid::NATIVE
    } else {
        settings.parameters.working_scale
    };
    let reduced = grid.is_reduced();
    let early_reduction = grid.divisor() >= 4;
    let color_geometry = color_grid(metadata, grid)?;
    let output_geometry = output_grid(metadata, grid)?;
    let available = outputs(Some(metadata));
    if names.iter().any(|name| {
        !super::linear_edits::requested_output(name)
            && !available.iter().any(|output| output.name == *name)
    }) {
        return Err("requested output is unavailable for this Quattro input".into());
    }
    let [width, height] = calibration::color_extent(metadata)?;
    let mut graph = Graph::default();
    let raw_params = phase_extraction::Params::new(width, height)?;
    let (source_op, raw_params) = if low {
        (
            graph.connect(crate::graph::boundary::Source, "", |_| Ok([]))?,
            raw_params.with_triplets(),
        )
    } else {
        (
            graph.connect(
                crate::graph::boundary::SourcePhaseCells {
                    extent: [width, height],
                },
                "",
                |_| Ok([]),
            )?,
            raw_params,
        )
    };
    let input = source_op.id(&source_op.ports.image)?.index();
    let cells = graph.output_id(input, raw_params.input_kind())?;
    // Native regional requests can reuse the original sensor cells.
    if names == ["final"] && fast_available(metadata) && !reduced {
        graph.retain_for_session(input);
    }
    let pair = graph.connect(raw_params, "", |p| Ok([p.input.bind(cells)]))?;
    let raw = pair.id(&pair.ports.rgb)?.index();
    let raw_blue = pair.id(&pair.ports.blue)?.index();
    let sensor_view = |extent: [u32; 2]| crate::image::View {
        sampling: None,
        crop: [0, 0, extent[0], extent[1]],
        rotation: metadata.record.extent.orientation,
        extent: if matches!(metadata.record.extent.orientation, 90 | 270) {
            [extent[1], extent[0]]
        } else {
            extent
        },
    };
    let color_view = sensor_view([width, height]);
    let blue_view = sensor_view(metadata.record.extent.stored);
    graph.set_view(raw, color_view);
    graph.set_view(raw_blue, blue_view);
    let factor = if low { 1 } else { 2 };
    let mut params = EncodeParams {
        mapping: [[0.; 4]; 2],
        source: [
            width * factor,
            height * factor,
            metadata.record.extent.orientation,
            0,
        ],
        crop: [0, 0, width * factor, height * factor],
        output: [width * factor, height * factor, 0, 0],
    };
    graph.set_view(input, super::camera_view(params));
    macro_rules! finish {
        ($output:expr) => {
            execution.check()?;
            if requested(&graph, names) {
                return Ok(BuiltRecipe {
                    sampling: None,
                    graph,
                    final_id: $output,
                    params,
                    rgb_to_native: [[1., 0., 0.], [0., 1., 0.]],
                    rgb_extent: [params.output[0], params.output[1]],
                    rgb_bounds: [0, 0, params.output[0], params.output[1]],
                });
            }
        };
    }
    finish!(raw);

    let column_gain = engine.prepared(metadata, Key::default(), Keep::ForPhoto, || {
        calibration::column_gain(metadata)
    })?;
    let calibrated_input = if let Some(prepared) = column_gain.as_ref() {
        let gain = graph.connect(prepared.clone(), "", |p| Ok([p.input.bind(cells)]))?;
        gain.id(&gain.ports.output)?
    } else {
        cells
    };
    let pair = graph.connect(calibration::extraction(metadata)?, "", |p| {
        Ok([p.input.bind(calibrated_input)])
    })?;
    let extracted = pair.id(&pair.ports.rgb)?.index();
    let extracted_blue = pair.id(&pair.ports.blue)?.index();
    graph.set_view(extracted, color_view);
    graph.set_view(extracted_blue, blue_view);
    finish!(extracted);

    let extracted = graph.output_id(extracted, Sensor)?;
    let extracted_blue = graph.output_id(extracted_blue, CorrectedSensorBlue)?;

    let is_tiger = tiger::supported(metadata);
    let is_interchangeable = calibration::is_interchangeable(metadata);
    let (sparse, sparse_blue) = if is_interchangeable {
        let prepared = engine.prepared(metadata, Key::default(), Keep::ForPhoto, || {
            if is_tiger {
                tiger::chroma(metadata)
            } else {
                sd::chroma(metadata)
            }
        })?;
        let node = graph.connect(prepared, "", |p| Ok([p.rgb.input().bind(extracted)]))?;
        let rgb = node.id(node.ports.rgb.output())?;
        finish!(rgb.index());
        (rgb, extracted_blue)
    } else {
        let (refreshed, corrected_blue) = if low {
            (extracted, extracted_blue)
        } else {
            // Changing the engine's calibration resources clears the store.
            let gain = engine.prepared(metadata, Key::default(), Keep::ForPhoto, || {
                calibration::phase_gain(metadata, engine.calibration_resources.as_deref())
            })?;
            let node = graph.connect(gain, "", |p| Ok([p.input.bind(extracted_blue)]))?;
            let corrected_blue = node.id(&node.ports.output)?;
            finish!(corrected_blue.index());

            let refresh = crate::nodes::sensor::blue_refresh::Params::new([width, height])?;
            let node = graph.connect(refresh, "", |p| {
                Ok([p.rgb.bind(extracted), p.blue.bind(corrected_blue)])
            })?;
            let refreshed = node.id(&node.ports.output)?;
            finish!(refreshed.index());
            (refreshed, corrected_blue)
        };

        let prepared = engine.prepared(metadata, Key::default(), Keep::ForPhoto, || {
            hlp::prepare(metadata)
        })?;
        let node = graph.connect(prepared, "", |p| {
            Ok([
                p.source_rgb.bind(refreshed),
                p.source_blue.bind(corrected_blue),
            ])
        })?;
        let calibrated = node.id(&node.ports.rgb)?;
        let blue = node.id(&node.ports.blue)?;
        graph.set_view(blue.index(), blue_view);
        finish!(calibrated.index());
        let prepared = repair::prepare(metadata, COLOR_HP_CORRECTION)?;
        let node = graph.connect(Arc::new(prepared), "", |p| {
            Ok([p.source.bind(calibrated), p.blue.input().bind(blue)])
        })?;
        let sparse = node.id(&node.ports.rgb)?;
        let blue = node.id(node.ports.blue.output())?;
        graph.set_view(blue.index(), blue_view);
        finish!(sparse.index());
        (sparse, blue)
    };
    let prepared = defects::prepare(engine, metadata, profile)?;
    let node = graph.connect(prepared.stage(Stage::Single), "", |p| {
        Ok([p.rgb.input().bind(sparse)])
    })?;
    let single = node.id(node.ports.rgb.output())?;
    finish!(single.index());
    let node = graph.connect(prepared.stage(Stage::General), "", |p| {
        Ok([p.rgb.input().bind(single)])
    })?;
    let general = node.id(node.ports.rgb.output())?;
    finish!(general.index());
    let node = graph.connect(Arc::new(defects::prepare_despeckle(metadata)?), "", |p| {
        Ok([p.input.bind(general)])
    })?;
    let despeckled = node.id(&node.ports.output)?;
    finish!(despeckled.index());
    let cluster_controls = engine.prepared(metadata, Key::default(), Keep::ForPhoto, || {
        defects::prepare_clusters(metadata)
    })?;
    let node = graph.connect(cluster_controls.clone(), "", |p| {
        Ok([p.rgb.input().bind(despeckled)])
    })?;
    let chroma = node.id(node.ports.rgb.output())?;
    finish!(chroma.index());
    use crate::nodes::sensor::ordered_blue_repair::{DARK_OFFSETS, DIRECTIONAL, GENERAL};
    // Sparse phase-detection sites survive a 2x2 mean on both sd models.
    // Apply their own native-grid correction before any preview reduction.
    let phase_corrected_blue = if is_interchangeable && !low {
        let prepared = engine.prepared(metadata, Key::default(), Keep::ForPhoto, || {
            if is_tiger {
                tiger::luma(metadata)
            } else {
                sd::luma(metadata)
            }
        })?;
        let node = graph.connect(prepared, "", |p| Ok([p.blue.input().bind(sparse_blue)]))?;
        let corrected = node.id(node.ports.blue.output())?;
        finish!(corrected.index());
        corrected
    } else {
        sparse_blue
    };
    let mismatch = if low {
        phase_corrected_blue
    } else {
        let blue = if is_interchangeable {
            if let Some(prepared) = sd::pattern(metadata)? {
                let node =
                    graph.connect(prepared, "", |p| Ok([p.input.bind(phase_corrected_blue)]))?;
                let corrected = node.id(&node.ports.output)?;
                finish!(corrected.index());
                corrected
            } else {
                phase_corrected_blue
            }
        } else {
            phase_corrected_blue
        };
        let node = graph.connect(
            luma_repair::prepare_records::<DIRECTIONAL>(engine, metadata, profile)?,
            "",
            |p| Ok([p.blue.input().bind(blue)]),
        )?;
        let directional = node.id(node.ports.blue.output())?;
        let directional_map = node.id(&node.ports.map)?;
        finish!(directional.index());
        // The selected reference SuperBlue worker has no reachable pixel writes.
        let node = graph.connect(
            luma_repair::prepare_records::<DARK_OFFSETS>(engine, metadata, profile)?,
            "",
            |p| Ok([p.blue.input().bind(directional)]),
        )?;
        let offsets = node.id(node.ports.blue.output())?;
        finish!(offsets.index());
        let node = graph.connect(luma_repair::dark_pairs(metadata)?, "", |p| {
            Ok([p.input.bind(offsets)])
        })?;
        let dark_filtered = node.id(&node.ports.output)?;
        finish!(dark_filtered.index());
        let node = graph.connect(
            luma_repair::prepare_records::<GENERAL>(engine, metadata, profile)?,
            "",
            |p| {
                Ok([
                    p.blue.input().bind(dark_filtered),
                    p.map.bind(directional_map),
                ])
            },
        )?;
        let repaired = node.id(node.ports.blue.output())?;
        finish!(repaired.index());
        let node = graph.connect(luma_repair::general_despeckle(metadata)?, "", |p| {
            Ok([p.input.bind(repaired)])
        })?;
        let filtered = node.id(&node.ports.output)?;
        finish!(filtered.index());
        let prepared = engine.prepared(metadata, Key::default(), Keep::ForPhoto, || {
            luma_repair::prepare_clusters(metadata)
        })?;
        let repair = graph.connect(prepared, "", |p| Ok([p.blue.input().bind(filtered)]))?;
        let clusters = repair.id(repair.ports.blue.output())?;
        finish!(clusters.index());
        if !is_tiger && (calibration::normalization(metadata)? - 1.).abs() < f32::EPSILON {
            let node = graph.connect(highlights::prepare_blue(metadata)?, "", |p| {
                Ok([p.input.bind(clusters)])
            })?;
            node.id(&node.ports.output)?
        } else {
            clusters
        }
    };
    finish!(mismatch.index());
    // The DP1 optical correction belongs after factory repairs and before
    // highlight restoration. Other DP recipes keep the same RGB history.
    let optical_controls = optical::prepare(metadata)?.map(std::sync::Arc::new);
    let chroma = if let Some(prepared) = &optical_controls {
        let node = graph.connect(prepared.clone(), "", |p| Ok([p.input.bind(chroma)]))?;
        node.id(&node.ports.output)?
    } else {
        chroma
    };
    finish!(chroma.index());
    let restoration = highlights::prepare_restoration(metadata)?;
    let preview_restoration = early_reduction.then(|| restoration.clone());
    let node = graph.connect(restoration, "", |p| Ok([p.input.bind(chroma)]))?;
    let restored = node.id(&node.ports.rgb)?;
    let native_highlight_mask = node.id(&node.ports.mask)?;
    let native_recovery_mask = node.ports.flags().map(|h| node.id(h)).transpose()?;
    if is_tiger && names.contains(&inspection::RECOVERY_MASK) {
        let flags = native_recovery_mask.ok_or("missing recovery flags")?;
        let mask = graph.connect(
            mask_image::Prepared::new([width, height], inspection::RECOVERY_MASK)?,
            "",
            |p| Ok([p.input.bind(flags)]),
        )?;
        let mask = mask.id(&mask.ports.output)?;
        finish!(mask.index());
    }
    finish!(restored.index());
    let mismatch = if low {
        let node = graph.connect(
            crate::nodes::color::extract_blue::Prepared([width, height]),
            "",
            |p| Ok([p.input.bind(restored)]),
        )?;
        let blue = node.id(&node.ports.output)?;
        finish!(blue.index());
        blue
    } else {
        mismatch
    };
    let color_mode = if settings.recipe.is_monochrome() || dng {
        "Standard"
    } else {
        &settings.recipe.color_mode
    };
    let mut controls = match settings.recipe.reconstruction {
        Some(controls) => controls,
        None => captured_noise_controls(&metadata.record)?,
    };
    let smooth_crisp = if settings.recipe.is_monochrome() {
        controls.luminance = settings.recipe.monochrome.noise;
        settings.recipe.monochrome_smooth_crisp.unwrap_or(
            metadata
                .record
                .choices
                .adjustments()?
                .mono_smoothness
                .unwrap_or(0.5),
        )
    } else {
        controls.color_smooth_crisp
    };
    let small_white_balance = if reduced {
        Some(if settings.recipe.is_monochrome() {
            "Auto".into()
        } else {
            settings.recipe.white_balance.clone()
        })
    } else {
        None
    };
    let (noise_input, mismatch, highlight_mask, recovery_mask) = if let Some(restoration) =
        preview_restoration
    {
        let inputs = preview::build(
            &mut graph,
            metadata,
            grid,
            preview::NativeRepairs {
                restoration,
                rgb: general,
                clusters: cluster_controls,
                optical: optical_controls,
            },
            small_white_balance.as_deref().expect("reduced balance"),
        )?;
        (
            inputs.rgb,
            inputs.blue,
            inputs.highlight_mask,
            inputs.recovery_mask,
        )
    } else if reduced {
        use crate::nodes::sensor::pool::{Prepared, Signal};
        let (shaded, blue) = stage2::shade_preprocessing(
            &mut graph,
            metadata,
            restored,
            mismatch,
            small_white_balance.as_deref().expect("reduced balance"),
        )?;
        let mut pool =
            |input, native, geometry: crate::render::WorkingGrid, signal, scope| -> Result<usize> {
                let prepared = Prepared::new(native, geometry.scale.divisor(), grid, signal)?
                    .with_extent(geometry.extent)?
                    .with_origin(geometry.origin);
                let pooled = graph.connect(prepared.corrected(), scope, |p| {
                    Ok([p.image.input().from(input)])
                })?;
                let output = pooled.id(pooled.ports.image.output())?.index();
                graph.retain_for_session(output);
                graph.retain_as_sensor_data(output);
                Ok(output)
            };
        let rgb = pool(
            shaded.index(),
            [width, height],
            color_geometry,
            Signal::Rgb,
            "sensor-rgb-grid",
        )?;
        let blue_geometry = if low { color_geometry } else { output_geometry };
        let blue = pool(
            blue.index(),
            metadata.record.extent.stored,
            blue_geometry,
            Signal::Blue,
            "sensor-blue-grid",
        )?;
        let mask = pool(
            native_highlight_mask.index(),
            [width, height],
            color_geometry,
            Signal::Mask,
            "sensor-highlight-grid",
        )?;
        let flags = native_recovery_mask
            .map(|flags| {
                pool(
                    flags.index(),
                    [width, height],
                    color_geometry,
                    Signal::Flags,
                    "sensor-recovery-grid",
                )
            })
            .transpose()?;
        (
            graph.output_id(rgb, Sensor)?,
            graph.output_id(blue, CorrectedSensorBlue)?,
            graph.output_id(mask, Mask)?,
            flags.map(|id| graph.output_id(id, Mask)).transpose()?,
        )
    } else {
        for input in [
            restored.index(),
            mismatch.index(),
            native_highlight_mask.index(),
        ]
        .into_iter()
        .chain(native_recovery_mask.map(|id| id.index()))
        {
            graph.retain_as_sensor_data(input);
        }
        (
            restored,
            mismatch,
            native_highlight_mask,
            native_recovery_mask,
        )
    };
    let (noise, calibrated) = if settings.recipe.is_monochrome() {
        let node = graph.connect(
            std::sync::Arc::new(monochrome::prepare_stage1_on_grid(metadata, grid)?),
            "",
            |p| Ok([p.source.input().bind(noise_input)]),
        )?;
        (
            node.id(&node.ports.rgb)?,
            node.id(node.ports.source.output())?,
        )
    } else {
        let node = graph.connect(
            std::sync::Arc::new(stage1::prepare_filter_on_grid(
                metadata,
                controls.chroma as u8,
                grid,
                settings.parameters.processing_quality,
            )?),
            "",
            |p| Ok([p.input.bind(noise_input)]),
        )?;
        (
            node.id(&node.ports.rgb)?,
            node.id(&node.ports.source_after)?,
        )
    };
    finish!(noise.index());
    let white_balance = if settings.recipe.is_monochrome() {
        "Auto"
    } else {
        &settings.recipe.white_balance
    };

    let highlight_amount = settings.recipe.highlight_amount.unwrap_or(
        metadata
            .record
            .choices
            .adjustments()?
            .highlight_correction
            .unwrap_or(1.),
    );
    let response = if settings.recipe.is_monochrome() {
        monochrome::prepare_stage2(
            metadata,
            color_geometry.extent,
            highlight_amount,
            color_mode,
        )?
    } else {
        stage2::prepare(
            metadata,
            color_geometry.extent,
            highlight_amount,
            white_balance,
            color_mode,
        )?
    };
    let signals = (if reduced {
        stage2::build_shaded_signals
    } else {
        stage2::build_signals
    })(
        &mut graph,
        metadata,
        noise,
        calibrated,
        mismatch,
        stage2::Rendering {
            white_balance,
            color_mode,
            response,
            recovery_mask,
        },
    )?;
    finish!(signals.processed.index());
    params = calibration::encode(metadata, crate::color_space::ColorSpace::Srgb)?;
    let physical_extent = [params.source[0], params.source[1]];
    let window = params.crop;
    params.source[..2].copy_from_slice(&output_geometry.extent);
    // A reduced image is the photograph's whole cells: samples that do not
    // fill a cell are left out and nothing is interpolated.
    let whole_cells = if reduced {
        let window = output_geometry.scale.snap(window);
        if window[0] >= window[2] || window[1] >= window[3] {
            return Err("working scale leaves no whole cell of the photograph".into());
        }
        Some(output_geometry.bounds(window))
    } else {
        None
    };
    if let Some([left, top, right, bottom]) = whole_cells {
        let cells = [right - left, bottom - top];
        params.output[..2].copy_from_slice(&if matches!(
            metadata.record.extent.orientation % 360,
            90 | 270
        ) {
            [cells[1], cells[0]]
        } else {
            cells
        });
    } else {
        let output_extent = grid.extent([params.output[0], params.output[1]]);
        params.output[..2].copy_from_slice(&output_extent);
    }
    let reference_sharpening = settings.recipe.sharpening_enabled
        && settings.recipe.photographic.sharpening.method
            == crate::render::PhotographicMethod::Reference;
    let region = settings
        .parameters
        .preview_region
        .map(|rect| {
            // Box contrast without Reference sharpening is the only native color
            // finish whose support fits the smaller patch margin.
            let camera_support = if grid.is_native()
                && !settings.recipe.is_monochrome()
                && !reference_sharpening
                && stage3::uses_box_contrast(metadata)?
            {
                region::BOX_CAMERA_SUPPORT
            } else {
                region::CAMERA_SUPPORT
            };
            region::Prepared::new(
                metadata,
                [params.output[0], params.output[1]],
                rect,
                camera_support,
            )
        })
        .transpose()?;
    let (signals, highlight_mask) = if let Some(region) = &region {
        params.source[..2].copy_from_slice(&region.extent());
        params.output[..2].copy_from_slice(&region.crop.extent());
        region.build(&mut graph, metadata, &signals, highlight_mask)?
    } else {
        (signals, highlight_mask)
    };
    engine.check_extent([params.output[0], params.output[1]])?;
    let residual_level = smooth_crisp_level(smooth_crisp)?;
    let reconstruction_controls = stage2b::Controls {
        luma: controls.luminance as u8,
        detail: 1.,
        residual_level,
        grid,
        quality: settings.parameters.processing_quality,
    };
    let reconstruction = if settings.recipe.is_monochrome() {
        monochrome::prepare_stage2b(metadata, reconstruction_controls, color_mode)?
    } else {
        stage2b::prepare(metadata, reconstruction_controls, color_mode)?
    };
    let reconstruction = if let Some(region) = &region {
        reconstruction.with_extent(region.extent())?
    } else {
        reconstruction
    };
    let mut reconstruction_view = super::camera_view(params);
    if reduced {
        reconstruction_view.crop = output_geometry.bounds(reconstruction_view.crop);
    }
    // A full native render lets doubled reconstruction retire before residual RGB
    // allocates. Reference sharpening already runs mask and detail work in between.
    let wait_for_reconstruction = grid.is_native()
        && settings.parameters.preview_region.is_none()
        && !reference_sharpening
        && reconstruction.reconstruct.doubles_output();
    let (reconstructed, detail) = stage2b::build(
        &mut graph,
        &signals,
        highlight_mask,
        reconstruction,
        reconstruction_view,
        wait_for_reconstruction,
    )?;
    finish!(reconstructed.index());
    let extent = [params.source[0], params.source[1]];
    let spatial_input = if settings.recipe.is_monochrome() {
        let weights =
            if settings.recipe.monochrome.mix == crate::render::MonochromeControls::default().mix {
                [1.; 3]
            } else {
                settings.recipe.monochrome.mix.map(f64::from)
            };
        let node = graph.connect(
            code_channel_map::Prepared::mix(extent, weights)?,
            "mono-mix",
            |p| Ok([p.input.bind(reconstructed)]),
        )?;
        node.id(&node.ports.output)?
    } else {
        reconstructed
    };
    let spatial_controls = if settings.recipe.is_monochrome() {
        let mut controls = monochrome::stage3_controls(
            usize::from(residual_level),
            usize::from(residual_level),
            settings.recipe.effective_sharpen_amount(metadata)?,
        )?;
        controls.grid = grid;
        controls.region = region.as_ref().map(|r| r.physical);
        controls
    } else {
        stage3::Controls {
            contrast_level: usize::from(residual_level),
            sharpen_level: usize::from(residual_level),
            sharpen_base: settings.recipe.effective_sharpen_amount(metadata)?,
            lowest_band_factor: None,
            preserve_dark_detail: true,
            grid,
            region: region.as_ref().map(|r| r.physical),
        }
    };
    let contrast = stage3::build_contrast(
        &mut graph,
        metadata,
        spatial_input,
        color_mode,
        spatial_controls,
    )?;
    let sharpened = if reference_sharpening {
        let prepared = if settings.recipe.is_monochrome() {
            monochrome::prepare_sharpen(metadata, extent, spatial_controls)?
        } else {
            stage3::prepare_sharpen(metadata, extent, spatial_controls)?
        };
        let node = graph.connect(prepared, "", |p| {
            Ok([p.rgb.bind(contrast), p.detail.bind(detail)])
        })?;
        node.id(&node.ports.output)?
    } else {
        contrast
    };
    finish!(sharpened.index());
    // The same sharpening base selects the proportional table and the optional
    // per-channel amount. Residual restoration remains a separate control.
    let amount = stage3::color_sharpen_amount(metadata, color_mode, spatial_controls.sharpen_base)?;
    let amount = amount * grid.factor().sqrt();
    let sharpened = if amount > 0. && !settings.recipe.is_monochrome() && reference_sharpening {
        let params = crate::nodes::finish::color_sharpen::Params::new(
            extent,
            stage3::capture_iso_gain(metadata)?,
            amount,
        )?;
        let node = graph.connect(params, "", |p| Ok([p.input.bind(sharpened)]))?;
        node.id(&node.ports.output)?
    } else {
        sharpened
    };
    finish!(sharpened.index());
    let sharpened = if settings.recipe.is_monochrome() {
        let node = graph.connect(
            code_channel_map::Prepared::copy_red_to_blue(extent)?,
            "mono-detail-channel",
            |p| Ok([p.input.bind(sharpened)]),
        )?;
        node.id(&node.ports.output)?
    } else {
        sharpened
    };
    let regional_origin = region.as_ref().map(|r| [r.physical[0], r.physical[1]]);
    let crop = if let Some(region) = region {
        std::sync::Arc::new(region.crop)
    } else {
        let output = [params.output[0], params.output[1]];
        // Everything else the crop reads follows from the metadata and the grid.
        let key = Key::pod(&[output[0], output[1], grid.divisor()]);
        engine.prepared(metadata, key, Keep::Recent, || {
            if let Some(cells) = whole_cells {
                crate::nodes::finish::code_crop::Prepared::new(
                    output_geometry.extent,
                    cells,
                    output,
                    metadata.record.extent.orientation,
                    true,
                )
            } else {
                // The recorded right and bottom are exclusive in the reference
                // operation. Nominal output dimensions still include that final pixel.
                crate::nodes::finish::code_crop::Prepared::new(
                    physical_extent,
                    calibration::recorded_window(metadata)?,
                    output,
                    metadata.record.extent.orientation,
                    true,
                )
            }
        })?
    };
    let mut rgb_to_native = crop.input_mapping();
    for axis in 0..2 {
        if let Some(origin) = regional_origin {
            rgb_to_native[axis][2] += f64::from(origin[axis]);
        } else if reduced {
            let d = f64::from(grid.divisor());
            rgb_to_native[axis][2] += 0.5 - f64::from(output_geometry.origin[axis]);
            for value in &mut rgb_to_native[axis] {
                *value *= d;
            }
            rgb_to_native[axis][2] -= 0.5;
        }
    }
    let node = graph.connect(crop, "", |p| Ok([p.input.bind(sharpened)]))?;
    let cropped = node.id(&node.ports.output)?;
    // The shared edits after the crop plan how much of the photograph a
    // patch needs around its rectangle.
    if regional_origin.is_some() {
        graph.mark_patch_input(cropped.index());
    }
    finish!(cropped.index());
    validate_photographic(settings)?;
    let response_input = if settings.recipe.is_monochrome() {
        let node = graph.connect(
            code_channel_map::Prepared::mix([params.output[0], params.output[1]], [1., 0., 0.])?,
            "mono-response-channel",
            |p| Ok([p.input.bind(cropped)]),
        )?;
        node.id(&node.ports.output)?
    } else {
        cropped
    };
    // CodeCrop has already applied the camera crop and orientation for both outputs.
    let [width, height] = [params.output[0], params.output[1]];
    params.source[..3].copy_from_slice(&[width, height, 0]);
    params.crop = [0, 0, width, height];
    if dng {
        // The reconstruction and Lab conversion operate on linear-light codes.
        // Keep their 16384-code nominal white for the export basis to interpret.
        // The unsigned precision does not imply a photographic transfer curve.
        let final_id = super::connect_view(
            &mut graph,
            response_input.index(),
            crate::graph::boundary::LinearCodeBase,
        )?;
        return Ok(BuiltRecipe {
            sampling: None,
            graph,
            final_id,
            params,
            rgb_to_native,
            rgb_extent: [params.output[0], params.output[1]],
            rgb_bounds: [0, 0, params.output[0], params.output[1]],
        });
    }
    let space = ColorSpace::Srgb;
    let response = CodeResponse {
        engine,
        metadata,
        settings,
        color_mode,
        white_balance,
    };
    if super::linear_edits::active(settings)
        || names
            .iter()
            .any(|n| super::linear_edits::requested_output(n))
    {
        let codes = super::connect_view(
            &mut graph,
            response_input.index(),
            crate::graph::boundary::LinearCodeBase,
        )?;
        let id = super::connect_view(
            &mut graph,
            codes,
            crate::graph::boundary::LinearCodeRgb {
                space,
                white: appearance::LINEAR_CODE_WHITE,
            },
        )?;
        let recipe = BuiltRecipe {
            sampling: None,
            graph,
            final_id: id,
            params,
            rgb_to_native,
            rgb_extent: [params.output[0], params.output[1]],
            rgb_bounds: [0, 0, params.output[0], params.output[1]],
        };
        let handover = super::handover::Handover {
            recipe,
            space,
            white: appearance::LINEAR_CODE_WHITE as f32,
            guide_white: appearance::LINEAR_CODE_WHITE as f32,
            scale: if settings.parameters.preview_region.is_some() {
                1.
            } else {
                let native = calibration::encode(metadata, space)?;
                (params.output[0] as f32 / native.output[0] as f32)
                    .min(params.output[1] as f32 / native.output[1] as f32)
            },
            thumb_scale: crate::render::Family::thumb_scale(&Quattro),
            response,
            reference_saturation: true,
            patch_view: false,
        };
        return super::handover::finish(
            engine, source, settings, names, handover, profile, execution,
        );
    }
    let node = graph.connect(
        code_response::UnsignedResponse::new(response.authored()?, space),
        "",
        |p| Ok([p.input.bind(response_input)]),
    )?;
    let final_id = node.id(&node.ports.output)?.index();
    let final_id = super::saturation(&mut graph, final_id, space, settings)?;
    Ok(BuiltRecipe {
        sampling: None,
        graph,
        final_id,
        params,
        rgb_to_native,
        rgb_extent: [params.output[0], params.output[1]],
        rgb_bounds: [0, 0, params.output[0], params.output[1]],
    })
}

/// Quattro's camera response on linear codes, from its color mode's tone and look.
struct CodeResponse<'a> {
    engine: &'a Engine,
    metadata: &'a Arc<Metadata>,
    settings: &'a RenderRequest,
    color_mode: &'a str,
    white_balance: &'a str,
}

impl CodeResponse<'_> {
    /// No color mode selects the monochrome response.
    fn mode(&self) -> Option<&str> {
        (!self.settings.recipe.is_monochrome()).then_some(self.color_mode)
    }

    /// The response for the authored exposure and tone, from the engine's store.
    fn authored(&self) -> Result<Arc<code_response::Prepared>> {
        appearance::response(
            self.engine,
            self.metadata,
            self.mode(),
            f64::from(self.settings.recipe.exposure),
            self.settings.recipe.tone,
        )
    }
}

impl super::handover::Response for CodeResponse<'_> {
    fn camera_matrix(&self) -> Result<[f64; 9]> {
        calibration::color_matrix(self.metadata, self.white_balance, self.color_mode)
    }

    fn baseline_curve(&self) -> Result<crate::recipe::Shared<f32>> {
        appearance::adaptive_basis(self.engine, self.metadata, self.mode())
    }

    fn pivot(&mut self, white: f32, _: &mut Profile) -> Result<f32> {
        let prepared = self.authored()?;
        super::linear_edits::pivot_from_response(white, |code| {
            prepared.evaluate_codes([code; 3])[1]
        })
    }

    fn append(self, recipe: &mut BuiltRecipe, space: ColorSpace, _: &mut Profile) -> Result<()> {
        // The store returns the response `pivot` prepared.
        let node = recipe.graph.connect(
            code_response::LinearResponse::new(self.authored()?, space),
            "",
            |p| Ok([p.input.from(recipe.final_id)]),
        )?;
        recipe.final_id = node.id(&node.ports.output)?.index();
        Ok(())
    }
}
