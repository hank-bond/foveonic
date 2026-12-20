//! Combines full/half-resolution RGB filtering with brightness protection or edge-guided residual blending.

use super::{
    pyramid_resample::{self, Ratio},
    rgb_prefilter, uv_repair,
};
use crate::{
    graph::contract::{InitialContents::Zeroed, ReadBinding, Scratch, WriteBinding},
    graph::{
        contract::{Builder, Image, In, NodeIdentity, Out, PreparedNode, Run, Sensor},
        SupportRule::{Global, Pointwise},
        Window::Whole,
    },
    recipe::{Key, RetainedBytes, Shared},
    source::Result,
};
use foveonic_engine::Geometry::Inherited;
use std::sync::Arc;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    shape: [u32; 4],
    gains: [f32; 4],
}

pub(crate) struct Prepared {
    first: rgb_prefilter::Prepared,
    second: rgb_prefilter::Prepared,
    half: pyramid_resample::Prepared,
    double: pyramid_resample::Prepared,
    params: Params,
    brightness: Shared<f32>,
    adaptive: Option<Adaptive>,
}

struct Adaptive {
    models: [Shared<[f32; 2]>; 2],
    lookup: Shared<f32>,
    minimum: f32,
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct AdaptiveParams {
    shape: [u32; 4],
    controls: [f32; 4],
}

impl Prepared {
    /// Filtering receives fully calibrated camera RGB before white balance.
    /// The demonstrated half/double route requires each full extent divisible
    /// by four. Tail neighborhoods replicate the final valid row explicitly.
    pub(crate) fn new(
        first: rgb_prefilter::Prepared,
        second: rgb_prefilter::Prepared,
        brightness: Vec<f32>,
        gains: [f32; 3],
    ) -> Result<Self> {
        let extent = first.extent();
        if extent.iter().any(|v| *v < 4 || !v.is_multiple_of(4))
            || second.extent() != extent.map(|v| v / 2)
            || brightness.len() != 14344
            || brightness.iter().any(|v| !v.is_finite())
            || gains.iter().any(|v| !v.is_finite() || *v <= 0.)
        {
            return Err("invalid two-scale RGB filter parameters".into());
        }
        let half = pyramid_resample::Prepared::new(extent, Ratio::Half)?;
        let double = pyramid_resample::Prepared::new(second.extent(), Ratio::Double)?;
        Ok(Self {
            first,
            second,
            half,
            double,
            params: Params {
                shape: [extent[0], extent[1], 0, 0],
                gains: [gains[0], gains[1], gains[2], 0.],
            },
            brightness: brightness.into(),
            adaptive: None,
        })
    }
    /// Enables two-axis edge-guided means and residual-damped scale blending.
    /// Each noise model is in its corresponding unbalanced RGB code units.
    pub(crate) fn with_adaptive(
        mut self,
        models: [[f64; 9]; 2],
        tanh: Vec<f32>,
        minimum: f32,
    ) -> Result<Self> {
        if models.iter().flatten().any(|v| !v.is_finite())
            || tanh.len() != 1024
            || tanh
                .iter()
                .any(|v| !v.is_finite() || !(-1. ..=0.).contains(v))
            || !minimum.is_finite()
            || !(0. ..=1.).contains(&minimum)
        {
            return Err("invalid adaptive scale-filter controls".into());
        }
        let models = models.map(|model| model.map(uv_repair::pair).to_vec().into());
        let mut lookup = Vec::with_capacity(self.brightness.len() + tanh.len());
        lookup.extend_from_slice(&self.brightness);
        lookup.extend(tanh);
        self.adaptive = Some(Adaptive {
            models,
            lookup: lookup.into(),
            minimum,
        });
        Ok(self)
    }
    pub(crate) fn extent(&self) -> [u32; 2] {
        [self.params.shape[0], self.params.shape[1]]
    }
    pub(crate) fn key(&self) -> Key {
        let key = Key::pod(&self.params)
            .with_shared(&self.brightness)
            .join(self.first.key())
            .join(self.second.key())
            .join(self.half.key())
            .join(self.double.key());
        if let Some(adaptive) = &self.adaptive {
            key.with_shared(&adaptive.models[0])
                .with_shared(&adaptive.models[1])
                .with_shared(&adaptive.lookup)
                .with(&adaptive.minimum)
        } else {
            key
        }
    }
}

impl NodeIdentity for Arc<Prepared> {
    fn node_key(&self, _: &str) -> Key {
        self.key()
    }

    fn account_node(&self, bytes: &mut RetainedBytes) -> Option<()> {
        bytes.account_owner(self, |prepared, bytes| {
            prepared.first.account(bytes);
            prepared.second.account(bytes);
            prepared.brightness.account(bytes);
            if let Some(adaptive) = &prepared.adaptive {
                for model in &adaptive.models {
                    model.account(bytes);
                }
                adaptive.lookup.account(bytes);
            }
        });
        Some(())
    }
}

pub(crate) struct Ports {
    pub input: In<Self, Sensor>,
    pub rgb: Out<Self, Sensor>,
    /// The source after its first Float32 white balance round trip.
    pub source_after: Out<Self, Sensor>,
}

impl PreparedNode for Arc<Prepared> {
    type Ports = Ports;
    type Output = (Image<Sensor>, Image<Sensor>);

    fn node_label(&self) -> &'static str {
        "filter RGB at two scales"
    }

    fn describe_ports(&self, b: &mut Builder<Ports>) -> Ports {
        b.require_extent(self.extent());
        Ports {
            input: b.input(Sensor, Global, Whole),
            rgb: b.output("noise.rgb", Sensor, Inherited),
            source_after: b.output_with_support_rule(
                "noise.source-after",
                Sensor,
                Inherited,
                Pointwise,
            ),
        }
    }

    fn execute(&self, ctx: &mut Run<Ports>, ports: Ports) -> Result<Self::Output> {
        let input = ctx.read(ports.input);
        let first = rgb_prefilter::apply(ctx, input.binding(), &self.first)?;
        let mut source = ctx.output(ports.source_after)?;
        rgb_prefilter::undo_gain(ctx, first.balanced, source.binding(), &self.first)?;
        let current = if let Some(adaptive) = &self.adaptive {
            guided_mean(
                ctx,
                first.rgb,
                source.read(),
                self.extent(),
                &adaptive.models[0],
            )?
        } else {
            first.rgb
        };
        let half = pyramid_resample::apply(ctx, source.read(), &self.half)?;
        let second = self.coarse(ctx, half)?;
        let candidate = pyramid_resample::apply(ctx, second.read(), &self.double)?;
        drop(second);
        let mut rgb = ctx.output(ports.rgb)?;
        if let Some(adaptive) = &self.adaptive {
            residual_blend(
                ctx,
                current.read(),
                candidate.read(),
                self.extent(),
                adaptive,
                rgb.binding(),
            )?;
        } else {
            self.protect(
                ctx,
                current.read(),
                candidate.read(),
                source.read(),
                rgb.binding(),
            )?;
        }
        Ok((rgb, source))
    }
}
mod shader {
    use super::Params;
    crate::gpu::bindings!(color::two_scale_noise_blend);
    crate::gpu::bindings!(color::two_scale_noise_map);
}
mod adaptive {
    use super::AdaptiveParams as Params;
    crate::gpu::bindings!(color::two_scale_noise_guide);
    crate::gpu::bindings!(color::two_scale_noise_recursive);
    crate::gpu::bindings!(color::two_scale_noise_residual);
}
impl Prepared {
    fn coarse(&self, ctx: &mut Run<Ports>, mut half: Scratch<f32>) -> Result<Scratch<f32>> {
        let second = rgb_prefilter::apply(ctx, half.read(), &self.second)?;
        let Some(adaptive) = &self.adaptive else {
            return Ok(second.rgb);
        };
        rgb_prefilter::undo_gain(ctx, second.balanced, half.write(), &self.second)?;
        guided_mean(
            ctx,
            second.rgb,
            half.read(),
            self.second.extent(),
            &adaptive.models[1],
        )
    }
    fn protect(
        &self,
        ctx: &mut Run<Ports>,
        current: ReadBinding<f32>,
        candidate: ReadBinding<f32>,
        original: ReadBinding<f32>,
        destination: WriteBinding<f32>,
    ) -> Result<()> {
        let [width, height] = self.extent();
        current.check_size([width, height, 3])?;
        candidate.check_size([width, height, 3])?;
        original.check_size([width, height, 3])?;
        let params = &ctx.uniform(&self.params)?;
        let mut weights = ctx.scratch_plane("RGB filter protection weights", Zeroed)?;
        let brightness = ctx.upload_table("Filter brightness protection", &self.brightness)?;
        shader::NoiseProtectionMap {
            source: current,
            params,
            destination: weights.write(),
        }
        .dispatch(ctx);
        shader::NoiseProtectionBlend {
            current,
            candidate,
            original,
            weights: weights.read(),
            params,
            brightness: brightness.binding(),
            destination,
        }
        .dispatch(ctx);
        Ok(())
    }
}
fn guided_mean(
    ctx: &mut Run<Ports>,
    input: Scratch<f32>,
    original: ReadBinding<f32>,
    extent: [u32; 2],
    model: &[[f32; 2]],
) -> Result<Scratch<f32>> {
    let params = AdaptiveParams {
        shape: [extent[0], extent[1], 0, 0],
        controls: [0.9, 0., 0., 0.],
    };
    let guide = {
        let params = &ctx.uniform(&params)?;
        let model = ctx.upload_table("Edge-guide variance model", model)?;
        let mut guide = ctx.scratch_plane_over("Edge-guide weights", Zeroed, extent)?;
        adaptive::NoiseEdgeGuide {
            original,
            params,
            model: model.binding(),
            guide: guide.write(),
        }
        .dispatch_over(ctx.gpu, extent);
        guide
    };
    let (horizontal, transposed_guide) = recursive_mean(ctx, input.read(), guide.read(), extent)?;
    drop(input);
    drop(guide);
    let (result, _) = recursive_mean(
        ctx,
        horizontal.read(),
        transposed_guide.read(),
        [extent[1], extent[0]],
    )?;
    Ok(result)
}
fn recursive_mean(
    ctx: &mut Run<Ports>,
    source: ReadBinding<f32>,
    guide: ReadBinding<f32>,
    extent: [u32; 2],
) -> Result<(Scratch<f32>, Scratch<f32>)> {
    let params = &ctx.uniform(&AdaptiveParams {
        shape: [extent[0], extent[1], 0, 0],
        controls: [0.9, 0., 0., 0.],
    })?;
    let mut output = ctx
        .scratch_plane_over::<[f32; 3]>("Transposed recursive RGB mean", Zeroed, extent)?
        .flatten();
    let mut transposed = ctx.scratch_plane_over("Transposed edge guide", Zeroed, extent)?;
    let mut scratch = ctx.scratch_plane_over("Recursive forward RGB and weight", Zeroed, extent)?;
    adaptive::NoiseRecursiveMean {
        source,
        guide,
        params,
        destination: output.write(),
        transposed_guide: transposed.write(),
        scratch: scratch.write(),
    }
    .dispatch_over(ctx.gpu, [extent[1], 1]);
    Ok((output, transposed))
}
fn residual_blend(
    ctx: &mut Run<impl Sized>,
    current: ReadBinding<f32>,
    candidate: ReadBinding<f32>,
    extent: [u32; 2],
    adaptive: &Adaptive,
    destination: WriteBinding<f32>,
) -> Result<()> {
    let params = &ctx.uniform(&AdaptiveParams {
        shape: [extent[0], extent[1], 0, 0],
        controls: [0., adaptive.minimum, 0., 0.],
    })?;
    let lookup = ctx.upload_table("Residual brightness and damping", &adaptive.lookup)?;
    adaptive::NoiseResidualBlend {
        current,
        candidate,
        params,
        lookup: lookup.binding(),
        destination,
    }
    .dispatch_over(ctx.gpu, extent);
    Ok(())
}
#[cfg(test)]
#[path = "two_scale_noise_test.rs"]
mod tests;
