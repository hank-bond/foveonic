//! Combines full/half-resolution RGB filtering with brightness protection or edge-guided residual blending.

use super::{
    pyramid_resample::{self, Ratio},
    rgb_prefilter, uv_repair,
};
use crate::{
    graph::contract::{
        InitialContents::Zeroed, ReadBinding, Scratch, Slot, TableSlot, UniformSlot, WriteBinding,
    },
    graph::{
        contract::{Builder, Image, In, NodeIdentity, Out, PreparedNode, Run, Sensor},
        SupportRule::{Global, Pointwise},
        Window::Whole,
    },
    recipe::{Key, RetainedBytes, Shared},
    source::Result,
};
use foveonic_engine::Geometry::{Fixed, Inherited};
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
    balance: rgb_prefilter::Balance<Self>,
    undo: UniformSlot<Self, rgb_prefilter::Params>,
    filter: Option<(rgb_prefilter::Filter<Self>, Pyramid)>,
}

struct Pyramid {
    half: pyramid_resample::Work<Ports>,
    coarse: Slot<Ports, [f32; 3]>,
    balance: rgb_prefilter::Balance<Ports>,
    second: rgb_prefilter::Filter<Ports>,
    double: pyramid_resample::Work<Ports>,
    full_guide: Option<Guide>,
    half_guide: Option<(Guide, UniformSlot<Ports, rgb_prefilter::Params>)>,
    blend: Blend,
}

enum Blend {
    Protected(Protection),
    Adaptive(Residual<Ports>),
}

struct Protection {
    params: UniformSlot<Ports, Params>,
    weights: Slot<Ports, f32>,
    brightness: TableSlot<Ports, f32>,
}
struct Guide {
    params: UniformSlot<Ports, AdaptiveParams>,
    model: Shared<[f32; 2]>,
    coefficients: TableSlot<Ports, [f32; 2]>,
    guide: Slot<Ports, f32>,
    vertical: UniformSlot<Ports, AdaptiveParams>,
    transposed: Slot<Ports, f32>,
    scratch: Slot<Ports, [f32; 4]>,
}
struct Residual<P> {
    params: UniformSlot<P, AdaptiveParams>,
    table: TableSlot<P, f32>,
    lookup: Shared<f32>,
    minimum: f32,
}
impl Adaptive {
    fn residual<P>(&self, b: &mut Builder<P>) -> Residual<P> {
        Residual {
            params: b.uniform(),
            minimum: self.minimum,
            lookup: self.lookup.clone(),
            table: b.table_slot("Residual brightness and damping", self.lookup.len()),
        }
    }
}
impl Guide {
    fn declare(b: &mut Builder<Ports>, extent: [u32; 2], model: &Shared<[f32; 2]>) -> Self {
        Self {
            params: b.uniform(),
            model: model.clone(),
            coefficients: b.table_slot("Edge-guide variance model", model.len()),
            guide: b.plane("Edge-guide weights", Zeroed, Fixed(extent)),
            vertical: b.uniform(),
            transposed: b.plane(
                "Transposed edge guide",
                Zeroed,
                Fixed([extent[1], extent[0]]),
            ),
            scratch: b.plane("Recursive forward RGB and weight", Zeroed, Fixed(extent)),
        }
    }
}

impl PreparedNode for Arc<Prepared> {
    const DECLARES_SCRATCH: bool = true;
    type Ports = Ports;
    type Output = (Option<Image<Sensor>>, Image<Sensor>);

    fn node_label(&self) -> &'static str {
        "filter RGB at two scales"
    }

    fn describe_ports(&self, b: &mut Builder<Ports>) -> Ports {
        b.require_extent(self.extent());
        let input = b.input(Sensor, Global, Whole);
        let rgb = b.output("noise.rgb", Sensor, Inherited);
        let source_after =
            b.output_with_support_rule("noise.source-after", Sensor, Inherited, Pointwise);
        // The filter reads the restored source even for an RGB-only request.
        b.always_written(&source_after);
        let filter = b
            .needed(&rgb)
            .then(|| (self.first.filter(b), self.pyramid(b)));
        Ports {
            input,
            rgb,
            source_after,
            balance: self.first.balance(b),
            undo: b.uniform(),
            filter,
        }
    }

    fn execute(&self, ctx: &mut Run<Ports>, ports: Ports) -> Result<Self::Output> {
        let input = ctx.read(ports.input);
        let balanced = ports.balance.apply(ctx, input.binding(), &self.first)?;
        let mut source = ctx.output(ports.source_after)?;

        // The first gain round trip changes some samples. The source output
        // can hold the color conversions until we restore those samples.
        let filtered = if let Some((full, pyramid)) = ports.filter {
            let current = full.apply(ctx, balanced.read(), &mut source, &self.first)?;
            Some((current, pyramid))
        } else {
            None
        };
        rgb_prefilter::undo_gain(
            ctx,
            ports.undo,
            balanced.read(),
            source.binding(),
            &self.first,
        )?;
        let Some((mut current, work)) = filtered else {
            return Ok((None, source));
        };
        // The balance plane holds the horizontal mean, then the upsampled candidate.
        let mut candidate = balanced;
        if let Some(guide) = work.full_guide {
            guide.apply(
                ctx,
                &mut current,
                &mut candidate,
                source.read(),
                self.extent(),
            )?;
        }
        let mut coarse = ctx.acquire(work.coarse)?.flatten();
        work.half
            .resample(ctx, source.read(), &self.half, &mut coarse)?;
        let mut balanced = work.balance.apply(ctx, coarse.read(), &self.second)?;
        let mut filtered = work
            .second
            .apply(ctx, balanced.read(), &mut coarse, &self.second)?;
        if let Some((guide, undo)) = work.half_guide {
            rgb_prefilter::undo_gain(ctx, undo, balanced.read(), coarse.write(), &self.second)?;
            guide.apply(
                ctx,
                &mut filtered,
                &mut balanced,
                coarse.read(),
                self.second.extent(),
            )?;
        }
        drop((coarse, balanced));
        work.double
            .resample(ctx, filtered.read(), &self.double, &mut candidate)?;
        drop(filtered);
        let mut rgb = ctx.output(ports.rgb)?;
        match work.blend {
            Blend::Adaptive(work) => blend_residual(
                ctx,
                work,
                current.read(),
                candidate.read(),
                self.extent(),
                rgb.binding(),
            )?,
            Blend::Protected(work) => self.protect(
                ctx,
                work,
                current.read(),
                candidate.read(),
                source.read(),
                rgb.binding(),
            )?,
        }
        Ok((Some(rgb), source))
    }
}

impl Prepared {
    fn pyramid(&self, b: &mut Builder<Ports>) -> Pyramid {
        let (full_guide, half_guide, blend) = if let Some(adaptive) = &self.adaptive {
            (
                Some(Guide::declare(b, self.first.extent(), &adaptive.models[0])),
                Some((
                    Guide::declare(b, self.second.extent(), &adaptive.models[1]),
                    b.uniform(),
                )),
                Blend::Adaptive(adaptive.residual(b)),
            )
        } else {
            (
                None,
                None,
                Blend::Protected(Protection {
                    params: b.uniform(),
                    weights: b.plane("RGB filter protection weights", Zeroed, Inherited),
                    brightness: b.table_slot("Filter brightness protection", self.brightness.len()),
                }),
            )
        };
        Pyramid {
            half: self.half.declare(b),
            coarse: b.plane(
                "Resampled RGB pyramid",
                Zeroed,
                Fixed(self.half.output_extent()),
            ),
            balance: self.second.balance(b),
            second: self.second.filter(b),
            double: self.double.declare(b),
            full_guide,
            half_guide,
            blend,
        }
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
    fn protect(
        &self,
        ctx: &mut Run<Ports>,
        work: Protection,
        current: ReadBinding<f32>,
        candidate: ReadBinding<f32>,
        original: ReadBinding<f32>,
        destination: WriteBinding<f32>,
    ) -> Result<()> {
        let [width, height] = self.extent();
        current.check_size([width, height, 3])?;
        candidate.check_size([width, height, 3])?;
        original.check_size([width, height, 3])?;
        let params = &ctx.upload_uniform(work.params, &self.params)?;
        let mut weights = ctx.acquire(work.weights)?;
        let brightness = ctx.upload_declared(work.brightness, &self.brightness)?;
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
impl Guide {
    fn apply(
        self,
        ctx: &mut Run<Ports>,
        filtered: &mut Scratch<f32>,
        horizontal: &mut Scratch<f32>,
        original: ReadBinding<f32>,
        extent: [u32; 2],
    ) -> Result<()> {
        let params = AdaptiveParams {
            shape: [extent[0], extent[1], 0, 0],
            controls: [0.9, 0., 0., 0.],
        };
        let horizontal_params = ctx.upload_uniform(self.params, &params)?;
        let mut guide = {
            let model = ctx.upload_declared(self.coefficients, &self.model)?;
            let mut guide = ctx.acquire(self.guide)?;
            adaptive::NoiseEdgeGuide {
                original,
                params: &horizontal_params,
                model: model.binding(),
                guide: guide.write(),
            }
            .dispatch_over(ctx.gpu, extent);
            guide
        };
        let mut transposed = ctx.acquire(self.transposed)?;
        let mut scratch = ctx.acquire(self.scratch)?;
        adaptive::NoiseRecursiveMean {
            source: filtered.read(),
            guide: guide.read(),
            params: &horizontal_params,
            destination: horizontal.write(),
            transposed_guide: transposed.write(),
            scratch: scratch.write(),
        }
        .dispatch_over(ctx.gpu, [extent[1], 1]);
        let vertical_params = ctx.upload_uniform(
            self.vertical,
            &AdaptiveParams {
                shape: [extent[1], extent[0], 0, 0],
                ..params
            },
        )?;
        adaptive::NoiseRecursiveMean {
            source: horizontal.read(),
            guide: transposed.read(),
            params: &vertical_params,
            destination: filtered.write(),
            transposed_guide: guide.write(),
            scratch: scratch.write(),
        }
        .dispatch_over(ctx.gpu, [extent[0], 1]);
        Ok(())
    }
}

fn blend_residual<P>(
    ctx: &mut Run<P>,
    work: Residual<P>,
    current: ReadBinding<f32>,
    candidate: ReadBinding<f32>,
    extent: [u32; 2],
    destination: WriteBinding<f32>,
) -> Result<()> {
    let params = &ctx.upload_uniform(
        work.params,
        &AdaptiveParams {
            shape: [extent[0], extent[1], 0, 0],
            controls: [0., work.minimum, 0., 0.],
        },
    )?;
    let lookup = ctx.upload_declared(work.table, &work.lookup)?;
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
