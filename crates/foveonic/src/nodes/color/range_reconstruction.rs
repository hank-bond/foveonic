//! Reconstructs linear RGB with range filtering, guided means, and deterministic residual diffusion.

use crate::{
    graph::{
        contract::{
            Builder, CalibratedLayers, Image, In, InitialContents::Unspecified, LinearCodeRgb,
            NodeIdentity, Out, PreparedNode, Run,
        },
        SupportRule, Window,
    },
    recipe::{Key, RetainedBytes, Shared},
    source::Result,
};
use foveonic_engine::Geometry::Inherited;
use std::sync::Arc;

mod shader {
    use super::Params;
    crate::gpu::bindings!(color::range_reconstruction);
}

/// Functional controls supplied by the recipe, independent of camera identity.
#[derive(Clone, Debug)]
pub(crate) struct Controls {
    pub enabled: bool,
    pub downsample: u32,
    pub window: u32,
    pub subsample: bool,
    pub noise_scaling: f32,
    pub edge_strength: f32,
    pub local_decay: f32,
    pub local_iterations: u32,
    pub dark_low: f32,
    pub dark_high: f32,
    /// Signal-dependent diffusion, descriptor offset 0x64.
    pub diffusion_iterations: u32,
    /// Optional constant-threshold diffusion, descriptor offset 0x60.
    pub constant_iterations: u32,
    pub diffusion_k: f32,
    pub diffusion_step: f32,
    pub residual_strength: f32,
    pub residual_epsilon: f32,
    /// Constant and linear descriptor rows. The reference stores a third row,
    /// but its range and edge kernels read only these six coefficients.
    pub color_noise: [[f32; 3]; 2],
    /// The reference diffusion kernel reads only the first two descriptor
    /// coefficients, even when metadata supplies a nonzero third value.
    pub intensity_noise: [f32; 2],
    pub luma_weights: [f32; 3],
    /// White-normalized camera-to-working matrix, including output gain.
    pub matrix: [f64; 9],
    pub channel_noise: [f64; 3],
    pub digital_gain: f32,
}

impl Controls {
    /// Keep sensor-code units while adapting physical support and independent
    /// noise energy to the calibrated sensor sampler.
    pub(crate) fn on_grid(mut self, scale: crate::render::Scale) -> Self {
        if scale.is_native() {
            return self;
        }
        let divisor = scale.divisor();
        let sigma = f64::from(crate::nodes::sensor::pool::independent_noise_std(scale));
        let variance = sigma * sigma;
        self.window = 2 * (self.window / 2).div_ceil(divisor).max(1) + 1;
        self.local_decay = f64::from(self.local_decay).powf(f64::from(divisor)) as f32;
        for row in &mut self.color_noise {
            for value in row {
                *value *= variance as f32;
            }
        }
        for value in &mut self.intensity_noise {
            *value *= sigma as f32;
        }
        self.channel_noise = self.channel_noise.map(|value| value * sigma);
        self.diffusion_k *= sigma as f32;
        self.diffusion_step *= scale.factor().powi(2);
        self
    }

    /// The bilateral stage runs on its own downsampled grid and deliberately
    /// leaves an exterior column unwritten. Keep that boundary and the following
    /// diffusion stencil outside the logical photograph.
    pub(crate) fn required_halo(&self) -> u32 {
        self.downsample * (self.window / 2 + 2)
            + self.diffusion_iterations
            + self.constant_iterations
            + 2
    }
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    shape: [u32; 4],
    support: [u32; 4],
    noise_a: [f32; 4],
    noise_b: [f32; 4],
    guide: [f32; 4],
    residual: [f32; 4],
    weights: [f32; 4],
    matrix: [[f32; 4]; 3],
    channel_noise: [f32; 4],
}

#[derive(Clone)]
pub struct Prepared {
    params: Params,
    tables: Shared<i32>,
    iterations: [u32; 3],
}
impl Prepared {
    pub(crate) fn new(extent: [u32; 2], c: Controls) -> Result<Self> {
        if extent.iter().any(|n| *n < 8)
            || ![1, 2, 4].contains(&c.downsample)
            || c.window < 3
            || c.window > 31
            || c.window.is_multiple_of(2)
            || c.local_iterations > 16
            || c.diffusion_iterations > 32
            || c.constant_iterations > 32
            || !(0.0..1.0).contains(&c.local_decay)
            || c.dark_high <= c.dark_low
            || c.diffusion_k <= 0.0
            || c.residual_epsilon <= 0.0
            || c.channel_noise.iter().any(|x| !x.is_finite() || *x <= 0.0)
            || c.matrix.iter().any(|x| !x.is_finite())
        {
            return Err("invalid range reconstruction controls".into());
        }
        let amplitude = c
            .channel_noise
            .map(|x| x * f64::from(c.digital_gain.min(8.0)));
        let tables = super::chroma::correction_tables(amplitude, [0.8; 3])?;
        let length = tables.len() / 3;
        let params = Params {
            shape: [
                extent[0],
                extent[1],
                extent[0] / c.downsample,
                extent[1] / c.downsample,
            ],
            support: [
                c.downsample,
                c.window,
                u32::from(c.subsample),
                length as u32,
            ],
            noise_a: [
                c.color_noise[0][0],
                c.color_noise[0][1],
                c.color_noise[0][2],
                c.noise_scaling,
            ],
            noise_b: [
                c.color_noise[1][0],
                c.color_noise[1][1],
                c.color_noise[1][2],
                c.edge_strength,
            ],
            guide: [c.local_decay, c.dark_low, c.dark_high, c.diffusion_step],
            residual: [
                c.intensity_noise[0],
                c.intensity_noise[1],
                c.diffusion_k,
                c.residual_strength,
            ],
            weights: [
                c.luma_weights[0],
                c.luma_weights[1],
                c.luma_weights[2],
                c.residual_epsilon,
            ],
            matrix: std::array::from_fn(|r| {
                [
                    c.matrix[r * 3] as f32,
                    c.matrix[r * 3 + 1] as f32,
                    c.matrix[r * 3 + 2] as f32,
                    0.0,
                ]
            }),
            channel_noise: [
                c.channel_noise[0] as f32,
                c.channel_noise[1] as f32,
                c.channel_noise[2] as f32,
                f32::from(u8::from(c.enabled)),
            ],
        };
        let values: &[f32] = bytemuck::cast_slice(&bytemuck::bytes_of(&params)[32..]);
        if values.iter().any(|x| !x.is_finite())
            || !c.digital_gain.is_finite()
            || c.digital_gain <= 0.0
            || c.diffusion_step < 0.0
            || c.diffusion_step > 0.25
        {
            return Err("nonfinite or unstable range reconstruction controls".into());
        }
        Ok(Self {
            params,
            tables: tables.into(),
            iterations: [
                c.local_iterations,
                c.diffusion_iterations,
                c.constant_iterations,
            ],
        })
    }
}

impl NodeIdentity for Arc<Prepared> {
    fn node_key(&self, _: &str) -> Key {
        Key::pod(&self.params)
            .with_shared(&self.tables)
            .with(&self.iterations)
    }

    fn account_node(&self, bytes: &mut RetainedBytes) -> Option<()> {
        bytes.account_owner(self, |prepared, bytes| prepared.tables.account(bytes));
        Some(())
    }
}

pub(crate) struct Ports {
    pub input: In<Self, CalibratedLayers>,
    pub output: Out<Self, LinearCodeRgb>,
}

impl PreparedNode for Arc<Prepared> {
    type Ports = Ports;
    type Output = Image<LinearCodeRgb>;

    fn node_label(&self) -> &'static str {
        "submit range reconstruction"
    }

    fn describe_ports(&self, b: &mut Builder<Ports>) -> Ports {
        b.require_extent([self.params.shape[0], self.params.shape[1]]);
        Ports {
            input: b.input(CalibratedLayers, SupportRule::Global, Window::Whole),
            output: b.output("reconstruction.codes", LinearCodeRgb, Inherited),
        }
    }

    fn execute(&self, ctx: &mut Run<Ports>, ports: Ports) -> Result<Self::Output> {
        let input = ctx.read(ports.input).binding();
        let params = ctx.uniform(&self.params)?;
        let tables = ctx.upload_table("Range tapered color lookup", &self.tables)?;
        let tables = tables.binding();
        let p = &params;
        if self.params.channel_noise[3] == 0.0 {
            let black = ctx.upload_table("Floating color zero offset", &[0_f32; 4])?;
            let mut packed = ctx
                .scratch_plane::<[f32; 4]>("Floating color input", Unspecified)?
                .flatten();
            let mut output = ctx.output(ports.output)?;
            shader::Pack {
                src: input,
                p,
                dst: packed.write(),
            }
            .dispatch(ctx);
            shader::Finish {
                src: packed.read(),
                p,
                other: packed.read(),
                dst: output.binding(),
                tables,
                black: black.binding(),
            }
            .dispatch(ctx);
            return Ok(output);
        }
        let [_, _, rw, rh] = self.params.shape;
        let reduced = [rw, rh];
        let [local_iterations, noise_iterations, constant_iterations] = self.iterations;
        let mut a = ctx
            .scratch_plane_over::<[f32; 4]>("Range reduced RGB", Unspecified, reduced)?
            .flatten();
        let mut b = ctx
            .scratch_plane_over::<[f32; 4]>("Range filtered RGB", Unspecified, reduced)?
            .flatten();
        let mut guide = ctx.scratch_plane_over("Range fixed edge guide", Unspecified, reduced)?;
        let mut scratch = ctx
            .scratch_plane_over::<[f32; 4]>("Range recursive scratch", Unspecified, reduced)?
            .flatten();
        let mut black = ctx
            .scratch_plane_over::<[f32; 4]>("Range damped black estimate", Unspecified, [1, 1])?
            .flatten();

        shader::Reduce {
            src: input,
            p,
            dst: a.write(),
        }
        .dispatch_over(ctx.gpu, reduced);
        shader::EstimateBlack {
            src: a.read(),
            p,
            dst: black.write(),
        }
        .dispatch_over(ctx.gpu, [1, 1]);
        shader::Bilateral {
            src: a.read(),
            p,
            dst: b.write(),
        }
        .dispatch_over(ctx.gpu, reduced);
        shader::EdgeGuide {
            src: b.read(),
            p,
            dst: guide.write(),
        }
        .dispatch_over(ctx.gpu, reduced);
        shader::Neutralize {
            src: b.read(),
            p,
            dst: a.write(),
        }
        .dispatch_over(ctx.gpu, reduced);
        for _ in 0..local_iterations {
            shader::MeanHorizontal {
                src: a.read(),
                p,
                other: guide.read(),
                dst: scratch.write(),
            }
            .dispatch_over(ctx.gpu, [rh, 1]);
            shader::MeanVertical {
                src: scratch.read(),
                p,
                other: guide.read(),
                dst: b.write(),
            }
            .dispatch_over(ctx.gpu, [rw, 1]);
            std::mem::swap(&mut a, &mut b);
        }
        let mut expanded = ctx
            .scratch_plane::<[f32; 4]>("Range expanded RGB", Unspecified)?
            .flatten();
        shader::Expand {
            src: a.read(),
            p,
            dst: expanded.write(),
        }
        .dispatch(ctx);
        // Let the recycler reuse reduced planes for full-resolution luminance and output.
        drop((a, b, guide, scratch));
        let mut lum_a = ctx.scratch_plane("Range original luminance", Unspecified)?;
        let mut lum_b = ctx.scratch_plane("Range diffused luminance", Unspecified)?;
        shader::Luminance {
            src: input,
            p,
            dst: lum_a.write(),
        }
        .dispatch(ctx);
        // Every iteration owns a complete immutable input. The reference implementation's
        // overlapping worker strips race across iterations, so it has no unique target.
        for _ in 0..noise_iterations {
            shader::DiffuseNoise {
                src: lum_a.read(),
                p,
                dst: lum_b.write(),
            }
            .dispatch(ctx);
            std::mem::swap(&mut lum_a, &mut lum_b);
        }
        for _ in 0..constant_iterations {
            shader::DiffuseConstant {
                src: lum_a.read(),
                p,
                dst: lum_b.write(),
            }
            .dispatch(ctx);
            std::mem::swap(&mut lum_a, &mut lum_b);
        }
        shader::Extrema {
            src: lum_a.read(),
            p,
            dst: lum_b.write(),
        }
        .dispatch(ctx);
        drop(lum_a);
        let mut output = ctx.output(ports.output)?;
        shader::Finish {
            src: expanded.read(),
            p,
            other: lum_b.read(),
            dst: output.binding(),
            tables,
            black: black.read(),
        }
        .dispatch(ctx);
        Ok(output)
    }
}

#[cfg(test)]
#[path = "range_reconstruction_test.rs"]
mod tests;
