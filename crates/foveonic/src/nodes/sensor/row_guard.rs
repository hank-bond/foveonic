//! Bounds row offsets with scale-aware image evidence, Gaussian supports and layer covariance.

use super::calibration::{Calibration, Layers, WorkingCalibration, BLACK_GRID};
use super::noise_model;
use crate::graph::{
    contract::{
        BlackLevels, Builder, CalibratedLayers, Image, In, InitialContents::Zeroed, NodeIdentity,
        Out, PreparedNode, Run, SensorLayers, Slot, TableSlot, UniformSlot,
    },
    SupportRule::{Global, Pointwise},
    Window::Whole,
};
use crate::{
    recipe::{Key, NodeParameters, Shared},
    render::WorkingGrid,
    source::Result,
};
use foveonic_engine::Geometry::Fixed;
use std::sync::Arc;

mod shader {
    use super::Params;
    use crate::nodes::sensor::calibration::CalibrationParams;
    crate::gpu::bindings!(sensor::row_guard);
}

const LAYERS: u32 = 3;
const SPANS: u32 = 12;
const SPAN_COMPONENTS: u32 = 9;
const ROW_COMPONENTS: u32 = 9;
const MINIMUM_SIDE: u32 = 65;

const GAUSSIANS: [(f64, usize); 4] = [
    (noise_model::ROW_PRIOR_SIGMA, 5),
    (3., 12),
    (8., 32),
    (4., 16),
];

#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    source: [u32; 4],
    area: [u32; 4],
    noise: [[f32; 4]; 3],
    inverse_covariance: [[f32; 4]; 3],
    mean_pass: u32,
    reserved0: u32,
    reserved1: u32,
    reserved2: u32,
    radii: [u32; 4],
    offsets: [u32; 4],
    sampling: [u32; 4],
    limits: [f32; 4],
}

#[derive(Clone, Debug)]
pub struct Prepared {
    params: Params,
    weights: Shared<f32>,
    working: Option<(WorkingGrid, Arc<Calibration>)>,
}

fn gaussian(sigma: f64, radius: usize) -> Vec<f32> {
    let kernel: Vec<f64> = (-(radius as isize)..=radius as isize)
        .map(|x| (-0.5 * (x as f64 / sigma).powi(2)).exp())
        .collect();
    let sum: f64 = kernel.iter().sum();
    kernel.into_iter().map(|v| (v / sum) as f32).collect()
}

fn highpass_energy(weights: &[f32]) -> f64 {
    weights
        .iter()
        .enumerate()
        .map(|(i, &w)| {
            let h = f64::from(w) - if i == weights.len() / 2 { 1. } else { 0. };
            h * h
        })
        .sum()
}

impl Prepared {
    /// Uses uncalibrated sensor codes and a half-open active rectangle.
    /// Noise terms are constant, linear and quadratic, each in layer order.
    pub(crate) fn new(
        extent: [u32; 2],
        area: [u32; 4],
        noise: [f32; 9],
        iso: u32,
        model: &noise_model::Model,
        working: Option<(WorkingGrid, Arc<Calibration>)>,
    ) -> Result<Self> {
        if area[0] >= area[2]
            || area[1] >= area[3]
            || area[2] > extent[0]
            || area[3] > extent[1]
            || area[2] - area[0] < MINIMUM_SIDE
            || area[3] - area[1] < MINIMUM_SIDE
            || noise.iter().any(|v| !v.is_finite())
            || iso == 0
            || u64::from(extent[0]) * u64::from(extent[1]) > u64::from(u32::MAX) / u64::from(LAYERS)
        {
            return Err("invalid native row guard parameters".into());
        }
        let (extent, area, d, origin) = match &working {
            Some((grid, _)) => (
                grid.extent,
                grid.bounds(area),
                grid.scale.divisor(),
                grid.origin,
            ),
            None => (extent, area, 1, [0; 2]),
        };
        let radii = GAUSSIANS.map(|(_, radius)| (radius as u32).div_ceil(d));
        let mut weights = Vec::new();
        let mut offsets = [0; 4];
        for (i, (sigma, _)) in GAUSSIANS.into_iter().enumerate() {
            offsets[i] = weights.len() as u32;
            weights.extend(gaussian((sigma / f64::from(d)).max(0.5), radii[i] as usize));
        }

        let pixels = (u64::from(d) * u64::from(d)) as f32;
        let noise = noise.map(|value| value / pixels);
        let mut covariance = model.row_inverse_covariance(iso);
        if d > 1 {
            // Only vertical averaging reduces coherent row variance. Convert
            // the high-pass response used in training to the sampled grid.
            let (sigma, radius) = GAUSSIANS[0];
            let native_energy = highpass_energy(&gaussian(sigma, radius));
            let energy = highpass_energy(&weights[..offsets[1] as usize]);
            let inverse_factor = f64::from(d) * native_energy / energy;
            covariance = covariance.map(|value| (f64::from(value) * inverse_factor) as f32);
        }
        let width = area[2] - area[0];
        Ok(Self {
            params: Params {
                source: [extent[0], extent[1], width, area[3] - area[1]],
                area,
                noise: std::array::from_fn(|i| {
                    [noise[i * 3], noise[i * 3 + 1], noise[i * 3 + 2], 0.]
                }),
                inverse_covariance: std::array::from_fn(|i| {
                    [
                        covariance[i * 3],
                        covariance[i * 3 + 1],
                        covariance[i * 3 + 2],
                        0.,
                    ]
                }),
                mean_pass: 0,
                reserved0: 0,
                reserved1: 0,
                reserved2: 0,
                radii,
                offsets,
                sampling: [d, SPANS.min(width), origin[0], origin[1]],
                limits: [1e-5 / pixels, 1e-6 / pixels, 0.05 / d as f32, pixels],
            },
            weights: weights.into(),
            working,
        })
    }

    pub(crate) fn grid(&self) -> Option<WorkingGrid> {
        self.working.as_ref().map(|(grid, _)| *grid)
    }

    pub(crate) fn extent(&self) -> [u32; 2] {
        [self.params.source[0], self.params.source[1]]
    }

    pub(crate) fn key(&self) -> Key {
        let mut key = Key::pod(&self.params).with_shared(&self.weights);
        if let Some((_, calibration)) = &self.working {
            calibration.visit(&mut key);
        }
        key
    }
}

impl NodeIdentity for Arc<Prepared> {
    fn node_key(&self, _: &str) -> Key {
        self.key()
    }

    fn account_node(&self, bytes: &mut crate::recipe::RetainedBytes) -> Option<()> {
        bytes.account_owner(self, |prepared, bytes| {
            prepared.weights.account(bytes);
            if let Some((_, calibration)) = &prepared.working {
                bytes.account_owner(calibration, NodeParameters::visit);
            }
        });
        Some(())
    }
}

pub(crate) struct Ports {
    pub calibrated: Option<In<Self, CalibratedLayers>>,
    pub original: In<Self, SensorLayers>,
    pub shield_corrected: In<Self, SensorLayers>,
    pub black: In<Self, BlackLevels>,
    pub output: Out<Self, Layers>,
    working: Option<WorkingCalibration<Self>>,
    params: UniformSlot<Self, Params>,
    final_mean: UniformSlot<Self, Params>,
    weights: TableSlot<Self, f32>,
    spans: Slot<Self, f32>,
    stats: Slot<Self, f32>,
    field: Slot<Self, f32>,
    highpass: Slot<Self, f32>,
    guarded: Slot<Self, f32>,
    means: Slot<Self, f32>,
    residual: Slot<Self, [f32; LAYERS as usize]>,
    variance: Slot<Self, [f32; LAYERS as usize]>,
}

impl PreparedNode for Arc<Prepared> {
    const DECLARES_SCRATCH: bool = true;
    type Ports = Ports;
    type Output = Image<Layers>;
    fn node_label(&self) -> &'static str {
        "estimate guarded fine native row errors"
    }

    fn describe_ports(&self, b: &mut Builder<Ports>) -> Ports {
        b.require_extent(self.extent());
        let calibrated = self
            .grid()
            .map(|_| b.input(CalibratedLayers, Pointwise, Whole));
        let layers = if calibrated.is_some() {
            Layers::Calibrated
        } else {
            Layers::Native
        };
        let [_, _, columns, rows] = self.params.source;
        let span_count = self.params.sampling[1];
        let row_field = Fixed([rows, LAYERS]);
        let evidence = Fixed([columns, rows]);
        Ports {
            calibrated,
            working: self
                .working
                .as_ref()
                .map(|(grid, c)| WorkingCalibration::declare(b, *grid, c)),
            params: b.uniform(),
            final_mean: b.uniform(),
            weights: b.table_slot("Row Gaussian weights", self.weights.len()),
            spans: b.plane(
                "Independent row spans",
                Zeroed,
                Fixed([rows, span_count * SPAN_COMPONENTS]),
            ),
            stats: b.plane(
                "Robust row statistics",
                Zeroed,
                Fixed([rows, ROW_COMPONENTS]),
            ),
            field: b.plane("Row reliability field", Zeroed, row_field),
            highpass: b.plane("Row high-pass field", Zeroed, row_field),
            guarded: b.plane("Guarded row field", Zeroed, row_field),
            means: b.plane("Row field means", Zeroed, Fixed([2, LAYERS])),
            residual: b.plane("Row evidence and signal workspace", Zeroed, evidence),
            variance: b.plane("Row pixel variances", Zeroed, evidence),
            original: b.input(SensorLayers, Global, Whole),
            shield_corrected: b.input(SensorLayers, Global, Whole),
            black: b.input_grid(BlackLevels, BLACK_GRID, Global, Whole),
            output: b.output("row-guard.layers", layers, Fixed(self.extent())),
        }
    }

    /// Measurement always uses paired original/post-shield codes. Later calibrated
    /// repairs remain on the numerical input and cannot become row evidence.
    fn execute(&self, ctx: &mut Run<Ports>, ports: Ports) -> Result<Self::Output> {
        let original = ctx.read(ports.original).binding();
        let shield_corrected = ctx.read(ports.shield_corrected).binding();
        let black = ctx.read(ports.black).binding();
        let reduced = if let Some(input) = ports.calibrated {
            let (grid, c) = self.working.as_ref().unwrap();
            let tables = ports.working.unwrap().upload(ctx, *grid, c)?;
            Some((ctx.read(input).binding(), tables))
        } else {
            None
        };
        let [_, _, columns, rows] = self.params.source;
        let span_count = self.params.sampling[1];
        let mut spans = ctx.acquire(ports.spans)?;
        let mut stats = ctx.acquire(ports.stats)?;
        let mut field = ctx.acquire(ports.field)?;
        let mut highpass = ctx.acquire(ports.highpass)?;
        let mut guarded = ctx.acquire(ports.guarded)?;
        let mut means = ctx.acquire(ports.means)?;
        let weights = ctx.upload_declared(ports.weights, &self.weights)?;
        let weights = weights.binding();
        let p = &ctx.upload_uniform(ports.params, &self.params)?;
        let mut residual = ctx.acquire(ports.residual)?.flatten();
        let mut variance = ctx.acquire(ports.variance)?.flatten();
        let evidence_residual = residual.write();
        let evidence_variance = variance.write();
        if let Some((_, tables)) = &reduced {
            shader::RowGuardEvidenceReduced {
                p,
                original,
                black,
                weights,
                evidence_residual,
                evidence_variance,
                clipping: tables.clipping.binding(),
            }
            .dispatch_over(ctx.gpu, [columns, rows]);
        } else {
            shader::RowGuardEvidence {
                p,
                original,
                black,
                weights,
                evidence_residual,
                evidence_variance,
            }
            .dispatch_over(ctx.gpu, [columns, rows]);
        }
        shader::RowGuardProfiles {
            p,
            original,
            shield_corrected,
            black,
            spans: spans.write(),
            evidence_residual: residual.read(),
            evidence_variance: variance.read(),
        }
        .dispatch_over(ctx.gpu, [rows, span_count]);
        drop(variance);
        // The span reduction consumed the final residuals. The signal pass overwrites them.
        let mut guide = residual;
        shader::RowGuardRobust {
            p,
            spans: spans.read(),
            stats: stats.write(),
        }
        .dispatch_over(ctx.gpu, [rows, 1]);
        shader::RowGuardReliability {
            p,
            weights,
            stats: stats.read(),
            field: field.write(),
        }
        .dispatch_over(ctx.gpu, [rows, 1]);
        shader::RowGuardHighpass {
            p,
            weights,
            field: field.read(),
            guarded: highpass.write(),
        }
        .dispatch_over(ctx.gpu, [rows, 1]);
        shader::RowGuardMean {
            p,
            field: highpass.read(),
            means: means.write(),
        }
        .dispatch_over(ctx.gpu, [LAYERS, 1]);
        shader::RowGuardConfidence {
            p,
            weights,
            spans: spans.read(),
            stats: stats.read(),
            field: highpass.read(),
            guarded: guarded.write(),
            means: means.read(),
        }
        .dispatch_over(ctx.gpu, [rows, 1]);
        let final_params = Params {
            mean_pass: 1,
            ..self.params
        };
        shader::RowGuardMean {
            p: &ctx.upload_uniform(ports.final_mean, &final_params)?,
            field: guarded.read(),
            means: means.write(),
        }
        .dispatch_over(ctx.gpu, [LAYERS, 1]);
        shader::RowGuardHorizontal {
            p,
            original,
            black,
            weights,
            guide: guide.write(),
        }
        .dispatch_over(ctx.gpu, [columns, rows]);
        let guarded = guarded.read();
        let means = means.read();
        let guide = guide.read();
        let mut output = ctx.zeroed(ports.output, "Guarded sensor layers")?;
        let output_pixels = output.binding();
        if let Some((calibrated_input, tables)) = reduced {
            shader::RowGuardApplyCalibrated {
                p,
                weights,
                guarded,
                means,
                guide,
                output_pixels,
                calibration: &tables.params,
                grid_values: tables.grid.binding(),
                clipping: tables.clipping.binding(),
                calibrated_input,
            }
            .dispatch(ctx);
        } else {
            shader::RowGuardApply {
                p,
                original,
                shield_corrected,
                weights,
                guarded,
                means,
                guide,
                output_pixels,
            }
            .dispatch(ctx);
        }
        Ok(output)
    }
}

#[cfg(test)]
#[path = "row_guard_test.rs"]
mod tests;
