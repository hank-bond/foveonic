//! Predicts native green-magenta row and column errors from the original shield samples.

use super::noise_model;
use crate::graph::{
    contract::{
        BlackLevels, Builder, Image, In, InitialContents::Zeroed, NodeIdentity, Out, PreparedNode,
        ReadBinding, Run, Scratch, SensorLayers, Uniform,
    },
    SupportRule::{Global, Pointwise},
    Window::Whole,
};
use crate::{
    gpu::Context,
    recipe::{Key, Shared},
    source::{Metadata, Result},
};
use std::sync::Arc;

#[derive(Clone, Copy)]
pub(crate) struct Regions {
    pub active: [u32; 4],
    pub bottom: [u32; 4],
    pub right: [u32; 4],
}

impl Regions {
    pub(crate) fn from_metadata(metadata: &Metadata) -> Result<Self> {
        let active = metadata.record.extent.window;
        let shield =
            super::areas::rectangle(metadata, metadata.record.extent.stored, "DarkShieldTop")?;
        // DP Merrill stores this region below the active image. SD1 uses the
        // literal top edge, so select its separate lower shield for columns.
        let bottom = if shield[1] >= active[3] {
            shield
        } else {
            super::areas::rectangle(metadata, metadata.record.extent.stored, "DarkShieldBottom")?
        };
        let ranges = metadata.fixed::<4>("DarkShieldColRange")?;
        if ranges
            .iter()
            .any(|v| !v.is_finite() || *v < 0. || v.fract() != 0.)
            || ranges[2] > ranges[3]
            || ranges[3] >= metadata.width() as f64
        {
            return Err("invalid right dark-shield bounds".into());
        }
        Ok(Self {
            active,
            bottom: [active[0], bottom[1], active[2], bottom[3]],
            right: [ranges[2] as u32, active[1], ranges[3] as u32 + 1, active[3]],
        })
    }
}

const LAYERS: u32 = 3;
const AXES: u32 = 2;
const HISTOGRAM_BINS: u32 = 4096;
use noise_model::{COLUMN_REFERENCE_LENGTH, MODEL_FLOATS};
const BASIS_MINIMUM: f32 = 1e-6;
const DIRECTION_SUM_TOLERANCE: f32 = 1e-5;

// Little-endian Float32 tables contain five coefficient sets, four normalized
// Gaussian kernels and two scalar column reference curves. The sets are Rows,
// Full low/high rows and Full low/high columns. Adjacent band coefficients are
// differenced so identity and Gaussian profiles compose the same prediction.
// The selected calibration supplies additive-error coefficients and reference curves.

#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    source: [u32; 4],
    area: [u32; 4],
    bottom: [u32; 4],
    right: [u32; 4],
    direction: [f32; 4],
}

impl Params {
    fn new(extent: [u32; 2], regions: Regions, columns: bool) -> Result<Self> {
        let Regions {
            active,
            bottom,
            right,
        } = regions;
        let valid =
            |r: [u32; 4]| r[0] < r[2] && r[1] < r[3] && r[2] <= extent[0] && r[3] <= extent[1];
        if columns && active[2].saturating_sub(active[0]) != COLUMN_REFERENCE_LENGTH as u32 {
            return Err("Rows + Columns cleanup currently requires a full-resolution Merrill RAW. Choose Camera or Multiscale: Rows for this file.".into());
        }
        if !valid(active)
            || !valid(bottom)
            || !valid(right)
            || active[2] - active[0] < 2
            || active[3] - active[1] < 2
            || bottom[0] != active[0]
            || bottom[2] != active[2]
            || bottom[1] < active[3]
            || right[1] != active[1]
            || right[3] != active[3]
            || right[0] < active[2]
            || u64::from(extent[0]) * u64::from(extent[1]) > u64::from(u32::MAX) / u64::from(LAYERS)
        {
            return Err("invalid shield-noise geometry".into());
        }
        let maximum = (active[2] - active[0]).max(active[3] - active[1]);
        Ok(Self {
            source: [extent[0], extent[1], maximum, u32::from(columns)],
            area: active,
            bottom,
            right,
            direction: [0.; 4],
        })
    }
}

#[derive(Clone, Debug)]
pub struct Prepared {
    params: Params,
    model: Shared<f32>,
}

impl Prepared {
    /// Rectangles are half-open sensor coordinates. The direction must preserve
    /// the native layer sum. Its magnitude is normalized to the trained axis.
    pub(crate) fn new(
        extent: [u32; 2],
        active: [u32; 4],
        bottom: [u32; 4],
        right: [u32; 4],
        direction: [f32; 3],
        columns: bool,
        calibration: &noise_model::Model,
    ) -> Result<Self> {
        let mut params = Params::new(
            extent,
            Regions {
                active,
                bottom,
                right,
            },
            columns,
        )?;
        if direction.iter().any(|v| !v.is_finite()) {
            return Err("invalid shield-noise direction".into());
        }
        let projection = direction
            .iter()
            .zip(calibration.shield_color_axis())
            .map(|(a, b)| a * b)
            .sum::<f32>();
        if !projection.is_finite() || projection.abs() < BASIS_MINIMUM {
            return Err("shield-noise direction has no trained color projection".into());
        }
        let direction = direction.map(|v| v / projection);
        if direction.iter().sum::<f32>().abs() > DIRECTION_SUM_TOLERANCE {
            return Err("shield-noise direction must preserve the native layer sum".into());
        }
        let model = calibration.shield_tables.clone();
        if model.len() != MODEL_FLOATS || model.iter().any(|v| !v.is_finite()) {
            return Err("invalid shield-noise model tables".into());
        }
        params.direction = [direction[0], direction[1], direction[2], 0.];
        Ok(Self {
            params,
            model: model.into(),
        })
    }

    pub(crate) fn extent(&self) -> [u32; 2] {
        [self.params.source[0], self.params.source[1]]
    }
}

struct Measurement {
    uniform: Uniform<Params>,
    profiles: Scratch<f32>,
    means: Scratch<f32>,
}

fn measure(gpu: &Context, original: ReadBinding<'_, f32>, params: &Params) -> Result<Measurement> {
    let maximum = params.source[2];
    let axes = if params.source[3] != 0 { AXES } else { 1 };
    let uniform = Uniform::new(gpu, params)?;
    let mut histogram = Scratch::plane(
        gpu,
        "Shield sample histograms",
        Zeroed,
        [HISTOGRAM_BINS, AXES * LAYERS],
    )?;
    let mut guards = Scratch::<[f32; 2]>::plane(
        gpu,
        "Shield median and guard widths",
        Zeroed,
        [LAYERS, AXES],
    )?
    .flatten();
    let mut profiles = Scratch::<[f32; LAYERS as usize]>::plane(
        gpu,
        "Original shield profiles",
        Zeroed,
        [maximum, AXES],
    )?
    .flatten();
    let mut means = Scratch::plane(gpu, "Shield profile means", Zeroed, [LAYERS, AXES])?;
    let count = |r: [u32; 4]| (r[2] - r[0]) * (r[3] - r[1]);
    let samples = count(params.right).max(if axes == AXES {
        count(params.bottom)
    } else {
        0
    });
    shader::ShieldHistogram {
        p: &uniform,
        original,
        histogram: histogram.write(),
    }
    .dispatch_over(gpu, [samples, axes]);
    shader::ShieldGuard {
        p: &uniform,
        histogram: histogram.read(),
        guards: guards.write(),
    }
    .dispatch_over(gpu, [LAYERS, axes]);
    shader::ShieldProfile {
        p: &uniform,
        original,
        guards: guards.read(),
        profiles: profiles.write(),
    }
    .dispatch_over(gpu, [maximum, axes]);
    shader::ShieldCenter {
        p: &uniform,
        profiles: profiles.read(),
        means: means.write(),
    }
    .dispatch_over(gpu, [LAYERS, axes]);
    Ok(Measurement {
        uniform,
        profiles,
        means,
    })
}

pub(crate) fn training_profiles(
    gpu: &Context,
    original: ReadBinding<'_, f32>,
    extent: [u32; 2],
    regions: Regions,
) -> Result<[Vec<[f64; 3]>; 2]> {
    let params = Params::new(extent, regions, true)?;
    let measured = measure(gpu, original, &params)?;
    let bytes = gpu.readback(measured.profiles.buffer())?;
    let values: Vec<_> = bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|v| f32::from_le_bytes(*v))
        .collect();
    let lengths = [
        params.area[3] - params.area[1],
        params.area[2] - params.area[0],
    ];
    Ok(std::array::from_fn(|axis| {
        (0..lengths[axis] as usize)
            .map(|i| {
                std::array::from_fn(|c| {
                    f64::from(values[(axis * params.source[2] as usize + i) * 3 + c])
                })
            })
            .collect()
    }))
}

mod shader {
    use super::Params;
    crate::gpu::bindings!(sensor::shield_noise);
}

impl NodeIdentity for Arc<Prepared> {
    fn node_key(&self, _: &str) -> Key {
        Key::pod(&self.params).with_shared(&self.model)
    }

    fn account_node(&self, bytes: &mut crate::recipe::RetainedBytes) -> Option<()> {
        bytes.account_owner(self, |prepared, bytes| {
            prepared.model.account(bytes);
        });
        Some(())
    }
}

pub(crate) struct Ports {
    pub layers: In<Self, SensorLayers>,
    pub original: In<Self, SensorLayers>,
    pub black: In<Self, BlackLevels>,
    pub output: Out<Self, SensorLayers>,
}

impl PreparedNode for Arc<Prepared> {
    type Ports = Ports;
    type Output = Image<SensorLayers>;
    fn node_label(&self) -> &'static str {
        "correct shield-predicted native color errors"
    }

    fn describe_ports(&self, b: &mut Builder<Ports>) -> Ports {
        b.require_extent(self.extent());
        Ports {
            layers: b.input(SensorLayers, Pointwise, Whole),
            original: b.input(SensorLayers, Global, Whole),
            black: b.input_grid(BlackLevels, super::calibration::BLACK_GRID, Global, Whole),
            output: b.output(
                "shield-noise.layers",
                SensorLayers,
                foveonic_engine::Geometry::Fixed(self.extent()),
            ),
        }
    }

    fn execute(&self, ctx: &mut Run<Ports>, p: Ports) -> Result<Self::Output> {
        let gpu = ctx.gpu;
        let original = ctx.read(p.original).binding();
        let black = ctx.read(p.black).binding();
        let input = ctx.read(p.layers).binding();

        let maximum = self.params.source[2];
        let axes = if self.params.source[3] != 0 { AXES } else { 1 };

        let Measurement {
            uniform,
            profiles,
            means,
        } = measure(gpu, original, &self.params)?;
        let model = ctx.upload_table("Shield-noise model", &self.model)?;
        let mut predictions =
            ctx.scratch_plane_over("Predicted shield color errors", Zeroed, [maximum, AXES])?;
        let mut prediction_means =
            ctx.scratch_plane_over("Shield prediction means", Zeroed, [1, AXES])?;
        let mut output = ctx.zeroed(p.output, "Shield-corrected native layers")?;
        shader::ShieldPredict {
            p: &uniform,
            black,
            model: model.binding(),
            profiles: profiles.read(),
            means: means.read(),
            predictions: predictions.write(),
        }
        .dispatch_over(ctx.gpu, [maximum, axes]);
        shader::ShieldReduce {
            p: &uniform,
            predictions: predictions.read(),
            prediction_means: prediction_means.write(),
        }
        .dispatch_over(ctx.gpu, [1, axes]);
        shader::ShieldApply {
            p: &uniform,
            input_pixels: input,
            original,
            predictions: predictions.read(),
            prediction_means: prediction_means.read(),
            output_pixels: output.binding(),
        }
        .dispatch(ctx);
        Ok(output)
    }
}

#[cfg(test)]
#[path = "shield_noise_test.rs"]
mod tests;
