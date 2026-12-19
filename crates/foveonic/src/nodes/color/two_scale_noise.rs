//! Combines full/half-resolution RGB filtering with brightness protection or edge-guided residual blending.

use super::{
    pyramid_resample::{self, Ratio},
    rgb_prefilter, uv_repair,
};
use crate::gpu::shader::color::{
    two_scale_noise_blend as blend, two_scale_noise_guide as guide, two_scale_noise_map as map,
    two_scale_noise_recursive as recursive, two_scale_noise_residual as residual,
};
use crate::{
    gpu::{
        Binding::{Read, Write},
        Context, ReadGuard, WriteGuard,
    },
    graph::{
        contract::{Builder, Image, In, NodeIdentity, Out, PreparedNode, Run, Sensor},
        SupportRule::{Global, Pointwise},
        Window::Whole,
    },
    profile::Profile,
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
        if !input.matches_grid(Sensor, self.extent()) {
            return Err("two-scale RGB filter extent mismatch".into());
        }
        let gpu = ctx.gpu;
        let first = rgb_prefilter::apply(gpu, input.buffer(), &self.first, ctx.profile)?;
        let mut source = ctx.output(ports.source_after)?;
        rgb_prefilter::undo_gain(
            gpu,
            first.balanced,
            source.write(),
            &self.first,
            ctx.profile,
        )?;
        let current = if let Some(adaptive) = &self.adaptive {
            guided_mean(
                gpu,
                first.rgb,
                source.buffer(),
                self.extent(),
                &adaptive.models[0],
                ctx.profile,
            )?
        } else {
            first.rgb
        };
        let half = pyramid_resample::apply(gpu, source.buffer(), &self.half, ctx.profile)?;
        let second = self.coarse(gpu, half, ctx.profile)?;
        let candidate = pyramid_resample::apply(gpu, &second, &self.double, ctx.profile)?;
        drop(second);
        let mut rgb = ctx.output(ports.rgb)?;
        if let Some(adaptive) = &self.adaptive {
            residual_blend(
                gpu,
                &current,
                &candidate,
                self.extent(),
                adaptive,
                rgb.write(),
                ctx.profile,
            )?;
        } else {
            self.protect(
                gpu,
                &current,
                &candidate,
                source.buffer(),
                rgb.write(),
                ctx.profile,
            )?;
        }
        Ok((rgb, source))
    }
}

impl Prepared {
    fn coarse(
        &self,
        gpu: &Context,
        mut half: ReadGuard,
        profile: &mut Profile,
    ) -> Result<ReadGuard> {
        let second = rgb_prefilter::apply(gpu, &half, &self.second, profile)?;
        let Some(adaptive) = &self.adaptive else {
            return Ok(second.rgb);
        };
        rgb_prefilter::undo_gain(gpu, second.balanced, half.write(), &self.second, profile)?;
        guided_mean(
            gpu,
            second.rgb,
            &half,
            self.second.extent(),
            &adaptive.models[1],
            profile,
        )
    }

    fn protect(
        &self,
        gpu: &Context,
        current: &ReadGuard,
        candidate: &ReadGuard,
        original: &ReadGuard,
        output: WriteGuard,
        profile: &mut Profile,
    ) -> Result<()> {
        let extent = self.extent();
        let bytes = original.size();
        if [current, candidate].iter().any(|v| v.size() != bytes) {
            return Err("RGB protection inputs have different extents".into());
        }
        let uniform = gpu.uniform(&self.params)?;
        let mut weights = gpu.storage("RGB filter protection weights", bytes / 3)?;
        let brightness = gpu.upload("Filter brightness protection", &self.brightness)?;
        let mut trace = gpu.trace(profile.mode.gpu(), 2);
        gpu.dispatch(
            map::NOISE_PROTECTION_MAP,
            &mut [
                (0, Read(current)),
                (1, Read(&uniform)),
                (2, Write(weights.write())),
            ],
            [extent[0].div_ceil(8), extent[1].div_ceil(8)],
            &mut trace,
        );
        gpu.dispatch(
            blend::NOISE_PROTECTION_BLEND,
            &mut [
                (0, Read(current)),
                (1, Read(candidate)),
                (2, Read(original)),
                (3, Read(&weights)),
                (4, Read(&uniform)),
                (5, Read(&brightness)),
                (6, Write(output)),
            ],
            [extent[0].div_ceil(8), extent[1].div_ceil(8)],
            &mut trace,
        );
        gpu.finish_trace(&trace, profile)
    }
}

fn guided_mean(
    gpu: &Context,
    input: ReadGuard,
    original: &ReadGuard,
    extent: [u32; 2],
    model: &[[f32; 2]],
    profile: &mut Profile,
) -> Result<ReadGuard> {
    let bytes = u64::from(extent[0]) * u64::from(extent[1]) * 4;
    let params = AdaptiveParams {
        shape: [extent[0], extent[1], 0, 0],
        controls: [0.9, 0., 0., 0.],
    };
    let guide = {
        let uniform = gpu.uniform(&params)?;
        let model = gpu.upload("Edge-guide variance model", model)?;
        let mut guide = gpu.storage("Edge-guide weights", bytes)?;
        gpu.dispatch_profiled(
            guide::NOISE_EDGE_GUIDE,
            &mut [
                (0, Read(original)),
                (1, Read(&uniform)),
                (2, Read(&model)),
                (3, Write(guide.write())),
            ],
            [extent[0].div_ceil(8), extent[1].div_ceil(8)],
            profile,
        )?;
        guide
    };
    let (horizontal, transposed_guide) = recursive_mean(gpu, &input, &guide, extent, profile)?;
    drop(input);
    drop(guide);
    let (result, _) = recursive_mean(
        gpu,
        &horizontal,
        &transposed_guide,
        [extent[1], extent[0]],
        profile,
    )?;
    Ok(result)
}

fn recursive_mean(
    gpu: &Context,
    input: &ReadGuard,
    guide: &ReadGuard,
    extent: [u32; 2],
    profile: &mut Profile,
) -> Result<(ReadGuard, ReadGuard)> {
    let bytes = u64::from(extent[0]) * u64::from(extent[1]) * 4;
    let uniform = gpu.uniform(&AdaptiveParams {
        shape: [extent[0], extent[1], 0, 0],
        controls: [0.9, 0., 0., 0.],
    })?;
    let mut output = gpu.storage("Transposed recursive RGB mean", bytes * 3)?;
    let mut transposed = gpu.storage("Transposed edge guide", bytes)?;
    let mut scratch = gpu.storage("Recursive forward RGB and weight", bytes * 4)?;
    gpu.dispatch_profiled(
        recursive::NOISE_RECURSIVE_MEAN,
        &mut [
            (0, Read(input)),
            (1, Read(guide)),
            (2, Read(&uniform)),
            (3, Write(output.write())),
            (4, Write(transposed.write())),
            (5, Write(scratch.write())),
        ],
        [extent[1].div_ceil(64), 1],
        profile,
    )?;
    Ok((output, transposed))
}

fn residual_blend(
    gpu: &Context,
    current: &ReadGuard,
    candidate: &ReadGuard,
    extent: [u32; 2],
    adaptive: &Adaptive,
    output: WriteGuard,
    profile: &mut Profile,
) -> Result<()> {
    let uniform = gpu.uniform(&AdaptiveParams {
        shape: [extent[0], extent[1], 0, 0],
        controls: [0., adaptive.minimum, 0., 0.],
    })?;
    let lookup = gpu.upload("Residual brightness and damping", &adaptive.lookup)?;
    gpu.dispatch_profiled(
        residual::NOISE_RESIDUAL_BLEND,
        &mut [
            (0, Read(current)),
            (1, Read(candidate)),
            (2, Read(&uniform)),
            (3, Read(&lookup)),
            (4, Write(output)),
        ],
        [extent[0].div_ceil(8), extent[1].div_ceil(8)],
        profile,
    )
}

#[cfg(test)]
#[path = "two_scale_noise_test.rs"]
mod tests;
