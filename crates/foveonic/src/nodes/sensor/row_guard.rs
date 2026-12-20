//! Bounds row offsets with scale-aware image evidence, Gaussian supports and layer covariance.

use super::calibration::{Calibration, Layers, BLACK_GRID};
use super::noise_model;
use crate::graph::{
    contract::{
        BlackLevels, Builder, CalibratedLayers, Image, In, InitialContents::Zeroed, NodeIdentity,
        Out, PreparedNode, Run, SensorLayers,
    },
    SupportRule::{Global, Pointwise},
    Window::Whole,
};
use crate::{
    recipe::{Key, NodeParameters},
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
    weights: Vec<f32>,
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
        let covariance = model.row_inverse_covariance(iso);
        let mut weights = Vec::new();
        let mut offsets = [0; 4];
        for (i, (sigma, radius)) in GAUSSIANS.into_iter().enumerate() {
            offsets[i] = weights.len() as u32;
            weights.extend(gaussian(sigma, radius));
        }
        Ok(Self {
            params: Params {
                source: [extent[0], extent[1], area[2] - area[0], area[3] - area[1]],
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
                radii: GAUSSIANS.map(|(_, radius)| radius as u32),
                offsets,
                sampling: [1, SPANS, 0, 0],
                limits: [1e-5, 1e-6, 0.05, 1.],
            },
            weights,
            working: None,
        })
    }

    pub(crate) fn on_grid(mut self, grid: WorkingGrid, calibration: Arc<Calibration>) -> Self {
        let d = grid.scale.divisor();
        let native_energy = highpass_energy(&self.weights[..2 * GAUSSIANS[0].1 + 1]);
        self.params.source[..2].copy_from_slice(&grid.extent);
        self.params.area = grid.bounds(self.params.area);
        self.params.source[2] = self.params.area[2] - self.params.area[0];
        self.params.source[3] = self.params.area[3] - self.params.area[1];
        self.params.sampling = [
            d,
            SPANS.min(self.params.source[2]),
            grid.origin[0],
            grid.origin[1],
        ];
        let pixels = (u64::from(d) * u64::from(d)) as f32;
        for row in &mut self.params.noise {
            for coefficient in &mut row[..3] {
                *coefficient /= pixels;
            }
        }
        self.params.limits = [1e-5 / pixels, 1e-6 / pixels, 0.05 / d as f32, pixels];
        self.weights.clear();
        for (i, (sigma, radius)) in GAUSSIANS.into_iter().enumerate() {
            let radius = (radius as u32).div_ceil(d).max(1);
            self.params.radii[i] = radius;
            self.params.offsets[i] = self.weights.len() as u32;
            self.weights
                .extend(gaussian((sigma / f64::from(d)).max(0.5), radius as usize));
        }
        // Training measures high-pass row offsets. Horizontal averaging does
        // not reduce a coherent row. Vertical averaging reduces its variance
        // by d, with the discrete high-pass response converted as well.
        let energy = highpass_energy(&self.weights[..2 * self.params.radii[0] as usize + 1]);
        let inverse_factor = f64::from(d) * native_energy / energy;
        for row in &mut self.params.inverse_covariance {
            for value in &mut row[..3] {
                *value = (f64::from(*value) * inverse_factor) as f32;
            }
        }
        self.working = Some((grid, calibration));
        self
    }

    pub(crate) fn grid(&self) -> Option<WorkingGrid> {
        self.working.as_ref().map(|(grid, _)| *grid)
    }

    pub(crate) fn extent(&self) -> [u32; 2] {
        [self.params.source[0], self.params.source[1]]
    }

    pub(crate) fn key(&self) -> Key {
        let mut key = Key::pod(&self.params).slice(&self.weights);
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
            bytes.add_bytes(prepared.weights.capacity() * size_of::<f32>());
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
}

impl PreparedNode for Arc<Prepared> {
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
        Ports {
            calibrated,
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
        let clipping;
        let reduced = if let Some(input) = ports.calibrated {
            let flags = super::highlight::clipping_flags(ctx, self.grid())?;
            clipping = ctx.upload_table("Row guard clipping evidence", &flags)?;
            Some((ctx.read(input).binding(), clipping.binding()))
        } else {
            None
        };
        let [_, _, columns, rows] = self.params.source;
        let span_count = self.params.sampling[1];
        let mut spans = ctx.scratch_plane_over(
            "Independent row spans",
            Zeroed,
            [rows, span_count * SPAN_COMPONENTS],
        )?;
        let mut stats =
            ctx.scratch_plane_over("Robust row statistics", Zeroed, [rows, ROW_COMPONENTS])?;
        let mut field = ctx.scratch_plane_over("Row reliability field", Zeroed, [rows, LAYERS])?;
        let mut highpass = ctx.scratch_plane_over("Row high-pass field", Zeroed, [rows, LAYERS])?;
        let mut guarded = ctx.scratch_plane_over("Guarded row field", Zeroed, [rows, LAYERS])?;
        let mut means = ctx.scratch_plane_over("Row field means", Zeroed, [2, LAYERS])?;
        let mut output = ctx.zeroed(ports.output, "Guarded sensor layers")?;
        let weights = ctx.upload_table("Row Gaussian weights", &self.weights)?;
        let weights = weights.binding();
        let p = &ctx.uniform(&self.params)?;
        let mut residual = ctx.scratch_plane_over(
            "Row evidence and signal workspace",
            Zeroed,
            [columns * LAYERS, rows],
        )?;
        let mut variance =
            ctx.scratch_plane_over("Row pixel variances", Zeroed, [columns * LAYERS, rows])?;
        let evidence_residual = residual.write();
        let evidence_variance = variance.write();
        if let Some((_, clipping)) = reduced {
            shader::RowGuardEvidenceReduced {
                p,
                original,
                black,
                weights,
                evidence_residual,
                evidence_variance,
                clipping,
            }
            .dispatch_over(ctx, [columns, rows]);
        } else {
            shader::RowGuardEvidence {
                p,
                original,
                black,
                weights,
                evidence_residual,
                evidence_variance,
            }
            .dispatch_over(ctx, [columns, rows]);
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
        .dispatch_over(ctx, [rows, span_count]);
        drop(variance);
        // The span reduction consumed the final residuals. The signal pass overwrites them.
        let mut guide = residual;
        shader::RowGuardRobust {
            p,
            spans: spans.read(),
            stats: stats.write(),
        }
        .dispatch_over(ctx, [rows, 1]);
        shader::RowGuardReliability {
            p,
            weights,
            stats: stats.read(),
            field: field.write(),
        }
        .dispatch_over(ctx, [rows, 1]);
        shader::RowGuardHighpass {
            p,
            weights,
            field: field.read(),
            guarded: highpass.write(),
        }
        .dispatch_over(ctx, [rows, 1]);
        shader::RowGuardMean {
            p,
            field: highpass.read(),
            means: means.write(),
        }
        .dispatch_over(ctx, [LAYERS, 1]);
        shader::RowGuardConfidence {
            p,
            weights,
            spans: spans.read(),
            stats: stats.read(),
            field: highpass.read(),
            guarded: guarded.write(),
            means: means.read(),
        }
        .dispatch_over(ctx, [rows, 1]);
        let final_params = Params {
            mean_pass: 1,
            ..self.params
        };
        shader::RowGuardMean {
            p: &ctx.uniform(&final_params)?,
            field: guarded.read(),
            means: means.write(),
        }
        .dispatch_over(ctx, [LAYERS, 1]);
        shader::RowGuardHorizontal {
            p,
            original,
            black,
            weights,
            guide: guide.write(),
        }
        .dispatch_over(ctx, [columns, rows]);
        let guarded = guarded.read();
        let means = means.read();
        let guide = guide.read();
        let output_pixels = output.binding();
        if let Some((calibrated_input, clipping)) = reduced {
            let (_, c) = self.working.as_ref().unwrap();
            let calibration = ctx.uniform(&c.params)?;
            let grid = ctx.upload_table("Row guard spatial calibration", &c.grid_values)?;
            shader::RowGuardApplyCalibrated {
                p,
                weights,
                guarded,
                means,
                guide,
                output_pixels,
                calibration: &calibration,
                grid_values: grid.binding(),
                clipping,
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
