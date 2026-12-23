//! Filters scalar codes with continuous noise variance and a quantized range table before adaptive blending.

use crate::{
    graph::contract::{
        Builder, InitialContents::Zeroed, ReadBinding, Run, Scratch, Slot, TableSlot, UniformSlot,
    },
    recipe::{Key, RetainedBytes, Shared},
    source::Result,
};

const RANGE_LENGTH: usize = 2048;
const INTENSITY_LENGTH: usize = 14383;
const BLEND_LENGTH: usize = 16384;
const RANGE_SCALE: f32 = 255.875;

#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    shape: [u32; 4],
    controls: [f32; 4],
    noise: [[f32; 4]; 3],
}

mod shader {
    use super::Params;
    crate::gpu::bindings!(color::scalar_bilateral);
}

#[derive(Clone, Debug)]
pub(crate) struct Prepared {
    params: Params,
    intensity: Shared<f32>,
    range: Shared<f32>,
    adaptive: Shared<f32>,
}

impl Prepared {
    /// Noise coefficients are constant, linear and quadratic variance terms.
    /// Intensity weights are addressed from the bright end of the 14-bit domain.
    /// The worker retains its source outside the complete horizontal window and
    /// its four-row bottom margin. Blend weights use the filtered code value.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        extent: [u32; 2],
        kernel: u32,
        noise: [f64; 3],
        strength: f32,
        cutoff: f32,
        intensity: Vec<f32>,
        adaptive: Vec<f32>,
        code_white: f32,
    ) -> Result<Self> {
        if kernel == 0
            || kernel.is_multiple_of(2)
            || kernel > 31
            || extent.iter().any(|v| *v <= kernel + 4)
            || u64::from(extent[0]) * u64::from(extent[1]) > u64::from(u32::MAX)
            || noise.iter().any(|v| !v.is_finite() || *v < 0.)
            || !strength.is_finite()
            || strength <= 0.
            || !cutoff.is_finite()
            || !(0. ..=1.).contains(&cutoff)
            || !code_white.is_finite()
            || code_white <= 0.
            || intensity.len() < INTENSITY_LENGTH
            || intensity.iter().any(|v| !v.is_finite() || *v <= 0.)
            || adaptive.len() != BLEND_LENGTH
            || adaptive
                .iter()
                .any(|v| !v.is_finite() || !(0. ..=1.).contains(v))
        {
            return Err("invalid scalar bilateral geometry, variance or weights".into());
        }
        let noise = noise.map(|v| {
            let high = v as f32;
            [high, (v - f64::from(high)) as f32, 0., 0.]
        });
        let range = (0..RANGE_LENGTH)
            .map(|i| {
                let weight = (i as f32 * -0.0039081583_f32).exp();
                if weight >= cutoff {
                    weight
                } else {
                    0.
                }
            })
            .collect::<Vec<_>>();
        Ok(Self {
            params: Params {
                shape: [extent[0], extent[1], kernel / 2, 4],
                controls: [strength, RANGE_SCALE, BLEND_LENGTH as f32 / code_white, 0.],
                noise,
            },
            intensity: intensity.into(),
            range: range.into(),
            adaptive: adaptive.into(),
        })
    }
    pub(crate) fn extent(&self) -> [u32; 2] {
        [self.params.shape[0], self.params.shape[1]]
    }
    pub(crate) fn with_extent(mut self, extent: [u32; 2]) -> Result<Self> {
        if extent.iter().any(|v| *v <= self.params.shape[2] * 2 + 5)
            || u64::from(extent[0]) * u64::from(extent[1]) > u64::from(u32::MAX)
        {
            return Err("invalid scalar bilateral output extent".into());
        }
        self.params.shape[..2].copy_from_slice(&extent);
        Ok(self)
    }
    pub(crate) fn account(&self, bytes: &mut RetainedBytes) {
        self.intensity.account(bytes);
        self.range.account(bytes);
        self.adaptive.account(bytes);
    }

    pub(crate) fn key(&self) -> Key {
        Key::pod(&self.params)
            .with_shared(&self.intensity)
            .with_shared(&self.range)
            .with_shared(&self.adaptive)
    }

    pub(super) fn declare<P>(&self, b: &mut Builder<P>) -> Work<P> {
        Work {
            prepared: self.clone(),
            params: b.uniform(),
            intensity: b.table_slot("Scalar variance weights", self.intensity.len()),
            range: b.table_slot("Scalar range weights", self.range.len()),
            adaptive: b.table_slot("Scalar blend weights", self.adaptive.len()),
            output: b.plane(
                "Filtered scalar codes",
                Zeroed,
                foveonic_engine::Geometry::Fixed(self.extent()),
            ),
        }
    }
}

pub(super) struct Work<P> {
    prepared: Prepared,
    params: UniformSlot<P, Params>,
    intensity: TableSlot<P, f32>,
    range: TableSlot<P, f32>,
    adaptive: TableSlot<P, f32>,
    output: Slot<P, f32>,
}

impl<P> Work<P> {
    pub(super) fn apply(self, ctx: &mut Run<P>, input: ReadBinding<f32>) -> Result<Scratch<f32>> {
        let prepared = self.prepared;
        input.check_size(prepared.extent())?;
        let uniform = ctx.upload_uniform(self.params, &prepared.params)?;
        let intensity = ctx.upload_declared(self.intensity, &prepared.intensity)?;
        let range = ctx.upload_declared(self.range, &prepared.range)?;
        let adaptive = ctx.upload_declared(self.adaptive, &prepared.adaptive)?;
        let mut output = ctx.acquire(self.output)?;
        shader::ScalarBilateral {
            source: input,
            params: &uniform,
            intensity: intensity.binding(),
            range: range.binding(),
            adaptive: adaptive.binding(),
            output: output.write(),
        }
        .dispatch_over(ctx.gpu, prepared.extent());
        Ok(output)
    }
}
#[cfg(test)]
#[path = "scalar_bilateral_test.rs"]
mod tests;
