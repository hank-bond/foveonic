//! Composes white balance, UV classification and fixed-radius range filtering in camera RGB codes.

use super::{uv_repair, FilterTarget};
use crate::{
    graph::contract::{
        Builder, InitialContents::Unspecified, ReadBinding, Run, Scratch, Slot, TableSlot,
        UniformSlot, WriteBinding,
    },
    recipe::{Key, RetainedBytes, Shared},
    source::Result,
};

// Guide thresholds are in white-balanced camera codes. The same ramp controls
// UV classification and the blend that protects the original RGB values.
const GUIDE_BLEND_START: f32 = 200.;
const GUIDE_BLEND_WIDTH: f32 = 25.;
/// The workgroup declared in rgb_prefilter_range.wgsl, which a kernel test checks.
#[cfg(test)]
pub(crate) const RANGE_WORKGROUP_WIDTH: u32 = 16;
#[cfg(test)]
pub(crate) const RANGE_WORKGROUP_HEIGHT: u32 = 8;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub(super) struct Params {
    shape: [u32; 4],
    // The range pass reads `controls[3]` as its checkerboard-taps flag.
    controls: [f32; 4],
    gains: [f32; 4],
}

pub(crate) struct Prepared {
    params: Params,
    uv: uv_repair::Prepared,
    coefficients: Shared<[f32; 2]>,
    intensity: Shared<f32>,
    range: Shared<f32>,
}

impl Prepared {
    /// Noise coefficients and variance mixing use Double preparation. The
    /// actual RGB gain application and range accumulation retain Float32 order.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        extent: [u32; 2],
        gains: [f64; 3],
        model: [f64; 9],
        variance_mix: [f64; 9],
        intensity: Vec<f32>,
        range: Vec<f32>,
        strength: f32,
        radius: u32,
    ) -> Result<Self> {
        if extent.contains(&0)
            || u64::from(extent[0]) * u64::from(extent[1]) > u64::from(u32::MAX) / 3
            || gains
                .iter()
                .any(|v| !v.is_finite() || *v <= 0. || !(*v as f32).is_finite() || *v as f32 == 0.)
            || variance_mix
                .iter()
                .any(|v| !v.is_finite() || !(*v as f32).is_finite())
            || range.len() != 2048
            || range.iter().any(|v| !v.is_finite() || *v < 0.)
            || !strength.is_finite()
            || strength <= 0.
            || !(1..=31).contains(&radius)
        {
            return Err("invalid RGB prefilter parameters".into());
        }
        let working_model = std::array::from_fn(|i| match i / 3 {
            0 => model[i] * (gains[i % 3] * gains[i % 3]),
            1 => model[i] * gains[i % 3],
            _ => model[i],
        });
        let maximum_gain = gains.into_iter().fold(f64::NEG_INFINITY, f64::max) as f32;
        let intensity = Shared::from(intensity);
        let uv = uv_repair::Prepared::new(
            extent,
            working_model,
            intensity.clone(),
            (maximum_gain * GUIDE_BLEND_START) + (maximum_gain * GUIDE_BLEND_WIDTH) * 0.5,
        )?;
        let coefficients = working_model
            .into_iter()
            .chain(variance_mix)
            .map(uv_repair::pair)
            .collect::<Vec<_>>();
        Ok(Self {
            params: Params {
                shape: [extent[0], extent[1], radius, 0],
                controls: [
                    strength,
                    maximum_gain * GUIDE_BLEND_START,
                    maximum_gain * GUIDE_BLEND_WIDTH,
                    0.,
                ],
                gains: [gains[0] as f32, gains[1] as f32, gains[2] as f32, 0.],
            },
            uv,
            coefficients: coefficients.into(),
            intensity,
            range: range.into(),
        })
    }
    pub(crate) fn extent(&self) -> [u32; 2] {
        [self.params.shape[0], self.params.shape[1]]
    }
    pub(crate) fn with_checkerboard_taps(mut self) -> Self {
        self.params.controls[3] = 1.;
        self
    }
    pub(super) fn account(&self, bytes: &mut RetainedBytes) {
        self.uv.account(bytes);
        self.coefficients.account(bytes);
        self.intensity.account(bytes);
        self.range.account(bytes);
    }
    pub(crate) fn key(&self) -> Key {
        Key::pod(&self.params)
            .join(self.uv.key())
            .with_shared(&self.coefficients)
            .with_shared(&self.intensity)
            .with_shared(&self.range)
    }
}

mod shader {
    use super::Params;
    crate::gpu::bindings!(color::rgb_prefilter_gain);
    crate::gpu::bindings!(color::rgb_prefilter_range);
    crate::gpu::bindings!(color::rgb_prefilter_blend);
}
pub(super) struct Balance<P> {
    plane: Slot<P, [f32; 3]>,
    params: UniformSlot<P, Params>,
}

pub(super) struct Filter<P> {
    to_yuv: uv_repair::Conversion<P>,
    classification: uv_repair::Work<P>,
    to_rgb: uv_repair::Conversion<P>,
    params: UniformSlot<P, Params>,
    coefficients: TableSlot<P, [f32; 2]>,
    intensity: TableSlot<P, f32>,
    range: TableSlot<P, f32>,
    inverse: UniformSlot<P, Params>,
}
impl Prepared {
    pub(super) fn balance<P>(&self, b: &mut Builder<P>) -> Balance<P> {
        Balance {
            plane: b.plane(
                "Camera RGB gain",
                Unspecified,
                foveonic_engine::Geometry::Fixed(self.extent()),
            ),
            params: b.uniform(),
        }
    }

    pub(super) fn filter<P>(&self, b: &mut Builder<P>) -> Filter<P> {
        Filter {
            to_yuv: uv_repair::Conversion::declare(b),
            classification: self.uv.declare(b),
            to_rgb: uv_repair::Conversion::declare(b),
            params: b.uniform(),
            coefficients: b.table_slot(
                "Range filter model and variance mixing",
                self.coefficients.len(),
            ),
            intensity: b.table_slot("Range intensity conditioning", self.intensity.len()),
            range: b.table_slot("Range weights", self.range.len()),
            inverse: b.uniform(),
        }
    }
}
fn gain<P>(
    ctx: &mut Run<P>,
    slot: UniformSlot<P, Params>,
    source: ReadBinding<f32>,
    destination: WriteBinding<f32>,
    prepared: &Prepared,
    inverse: bool,
) -> Result<()> {
    let mut params = prepared.params;
    params.shape[3] = u32::from(inverse);
    shader::RgbPrefilterGain {
        source,
        params: &ctx.upload_uniform(slot, &params)?,
        destination,
    }
    .dispatch_over(ctx.gpu, prepared.extent());
    Ok(())
}
pub(super) fn undo_gain<P>(
    ctx: &mut Run<P>,
    slot: UniformSlot<P, Params>,
    balanced: ReadBinding<f32>,
    output: WriteBinding<f32>,
    prepared: &Prepared,
) -> Result<()> {
    gain(ctx, slot, balanced, output, prepared, true)
}
impl<P> Balance<P> {
    pub(super) fn apply(
        self,
        ctx: &mut Run<P>,
        input: ReadBinding<f32>,
        prepared: &Prepared,
    ) -> Result<Scratch<f32>> {
        let [w, h] = prepared.extent();
        input.check_size([w, h, 3])?;
        let mut balanced = ctx.acquire(self.plane)?.flatten();
        gain(ctx, self.params, input, balanced.write(), prepared, false)?;
        Ok(balanced)
    }
}

impl<P> Filter<P> {
    pub(super) fn apply(
        self,
        ctx: &mut Run<P>,
        balanced: ReadBinding<f32>,
        plane: &mut impl FilterTarget,
        prepared: &Prepared,
    ) -> Result<Scratch<f32>> {
        let extent = prepared.extent();
        let dimensions = [extent[0], extent[1], 3];
        balanced.check_size(dimensions)?;
        plane.read().check_size(dimensions)?;
        uv_repair::convert_into(
            ctx,
            self.to_yuv,
            balanced,
            plane.write(),
            extent,
            uv_repair::RGB_TO_YUV,
        )?;
        let classified = uv_repair::classify(
            ctx,
            self.classification,
            balanced,
            plane.read(),
            &prepared.uv,
        )?;
        uv_repair::convert_into(
            ctx,
            self.to_rgb,
            classified.yuv.read(),
            plane.write(),
            extent,
            uv_repair::YUV_TO_RGB,
        )?;
        let params = &ctx.upload_uniform(self.params, &prepared.params)?;
        let mut repaired = classified.yuv;
        shader::RgbPrefilterBlend {
            original: plane.read(),
            filtered: balanced,
            guide: classified.guide.read(),
            mask: classified.mask.read(),
            params,
            destination: repaired.write(),
        }
        .dispatch_over(ctx.gpu, extent);
        drop(classified.guide);
        shader::RgbPrefilterRange {
            source: repaired.read(),
            mask: classified.mask.read(),
            params,
            coefficients: ctx
                .upload_declared(self.coefficients, &prepared.coefficients)?
                .binding(),
            intensity: ctx
                .upload_declared(self.intensity, &prepared.intensity)?
                .binding(),
            range_weights: ctx.upload_declared(self.range, &prepared.range)?.binding(),
            destination: plane.write(),
        }
        .dispatch_over(ctx.gpu, extent);
        drop(classified.mask);
        undo_gain(ctx, self.inverse, plane.read(), repaired.write(), prepared)?;
        Ok(repaired)
    }
}
#[cfg(test)]
#[path = "rgb_prefilter_test.rs"]
mod tests;

/// Standalone RGB bilateral filtering with optional intensity-dependent strength.
/// It applies no white-balance conversion or UV classification.
pub(crate) struct RangePrepared {
    params: Params,
    model: Shared<[f32; 2]>,
    intensity: Shared<f32>,
    range: Shared<f32>,
}

impl RangePrepared {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        extent: [u32; 2],
        model: [f64; 9],
        intensity: Vec<f32>,
        range: Vec<f32>,
        strength: f32,
        radius: u32,
        adaptive: Option<Vec<f32>>,
    ) -> Result<Self> {
        if extent.contains(&0)
            || u64::from(extent[0]) * u64::from(extent[1]) > u64::from(u32::MAX) / 3
            || model
                .iter()
                .any(|v| !v.is_finite() || !(*v as f32).is_finite())
            || intensity.len() != 14385
            || intensity.iter().any(|v| !v.is_finite() || *v <= 0.)
            || range.len() != 2048
            || range.iter().any(|v| !v.is_finite() || *v < 0.)
            || !strength.is_finite()
            || strength <= 0.
            || !(1..=31).contains(&radius)
            || adaptive
                .as_ref()
                .is_some_and(|v| v.len() != 16384 || v.iter().any(|x| !x.is_finite() || *x <= 0.))
        {
            return Err("invalid standalone RGB range filter controls".into());
        }
        let mode = if adaptive.is_some() { 1 } else { 2 };
        let mut tables = intensity;
        if let Some(adaptive) = adaptive {
            tables.extend(adaptive);
        }
        Ok(Self {
            params: Params {
                shape: [extent[0], extent[1], radius, mode],
                controls: [strength, 0., 0., 0.],
                gains: [1., 1., 1., 0.],
            },
            model: model.map(uv_repair::pair).to_vec().into(),
            intensity: tables.into(),
            range: range.into(),
        })
    }
    pub(crate) fn extent(&self) -> [u32; 2] {
        [self.params.shape[0], self.params.shape[1]]
    }
    pub(super) fn account(&self, bytes: &mut RetainedBytes) {
        self.intensity.account(bytes);
        self.range.account(bytes);
        self.model.account(bytes);
    }
    pub(crate) fn key(&self) -> Key {
        Key::pod(&self.params)
            .with_shared(&self.model)
            .with_shared(&self.intensity)
            .with_shared(&self.range)
    }
}

pub(super) struct RangeWork<P> {
    params: UniformSlot<P, Params>,
    model: TableSlot<P, [f32; 2]>,
    intensity: TableSlot<P, f32>,
    range: TableSlot<P, f32>,
}

impl RangePrepared {
    pub(super) fn declare<P>(&self, b: &mut Builder<P>) -> RangeWork<P> {
        RangeWork {
            params: b.uniform(),
            model: b.table_slot("Standalone RGB range noise model", self.model.len()),
            intensity: b.table_slot("Standalone RGB range conditioning", self.intensity.len()),
            range: b.table_slot("Standalone RGB range weights", self.range.len()),
        }
    }

    pub(super) fn apply<P>(
        &self,
        ctx: &mut Run<P>,
        work: RangeWork<P>,
        source: ReadBinding<f32>,
        destination: WriteBinding<f32>,
    ) -> Result<()> {
        let [width, height] = self.extent();
        source.check_size([width, height, 3])?;
        shader::RgbPrefilterRange {
            source,
            // Standalone filtering never reads this binding.
            mask: source,
            params: &ctx.upload_uniform(work.params, &self.params)?,
            coefficients: ctx.upload_declared(work.model, &self.model)?.binding(),
            intensity: ctx
                .upload_declared(work.intensity, &self.intensity)?
                .binding(),
            range_weights: ctx.upload_declared(work.range, &self.range)?.binding(),
            destination,
        }
        .dispatch_over(ctx.gpu, self.extent());
        Ok(())
    }
}
