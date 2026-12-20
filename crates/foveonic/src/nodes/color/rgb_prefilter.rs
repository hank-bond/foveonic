//! Composes white balance, UV classification and fixed-radius range filtering in camera RGB codes.

use super::uv_repair;
use crate::{
    graph::contract::{InitialContents::Unspecified, ReadBinding, Run, Scratch, WriteBinding},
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
struct Params {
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

pub(super) struct Filtered {
    pub rgb: Scratch<f32>,
    pub balanced: Scratch<f32>,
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
fn gain(
    ctx: &mut Run<impl Sized>,
    source: ReadBinding<f32>,
    destination: WriteBinding<f32>,
    prepared: &Prepared,
    inverse: bool,
) -> Result<()> {
    let mut params = prepared.params;
    params.shape[3] = u32::from(inverse);
    shader::RgbPrefilterGain {
        source,
        params: &ctx.uniform(&params)?,
        destination,
    }
    .dispatch_over(ctx.gpu, prepared.extent());
    Ok(())
}
pub(super) fn undo_gain(
    ctx: &mut Run<impl Sized>,
    balanced: Scratch<f32>,
    output: WriteBinding<f32>,
    prepared: &Prepared,
) -> Result<()> {
    gain(ctx, balanced.read(), output, prepared, true)
}
pub(super) fn apply(
    ctx: &mut Run<impl Sized>,
    input: ReadBinding<f32>,
    prepared: &Prepared,
) -> Result<Filtered> {
    let [width, height] = prepared.extent();
    input.check_size([width, height, 3])?;
    let extent = prepared.extent();
    let mut balanced = ctx
        .scratch_plane_over::<[f32; 3]>("Camera RGB gain", Unspecified, extent)?
        .flatten();
    gain(ctx, input, balanced.write(), prepared, false)?;
    let yuv = uv_repair::convert(ctx, balanced.read(), extent, uv_repair::RGB_TO_YUV)?;
    let classified = uv_repair::apply(ctx, balanced.read(), yuv.read(), &prepared.uv)?;
    let restored = uv_repair::convert_into(
        ctx,
        classified.yuv.read(),
        yuv,
        extent,
        uv_repair::YUV_TO_RGB,
    )?;
    let params = &ctx.uniform(&prepared.params)?;
    let mut repaired = classified.yuv;
    shader::RgbPrefilterBlend {
        original: restored.read(),
        filtered: balanced.read(),
        guide: classified.guide.read(),
        mask: classified.mask.read(),
        params,
        destination: repaired.write(),
    }
    .dispatch_over(ctx.gpu, extent);
    drop(classified.guide);
    let mut filtered = restored;
    shader::RgbPrefilterRange {
        source: repaired.read(),
        mask: classified.mask.read(),
        params,
        coefficients: ctx
            .upload_table(
                "Range filter model and variance mixing",
                &prepared.coefficients,
            )?
            .binding(),
        intensity: ctx
            .upload_table("Range intensity conditioning", &prepared.intensity)?
            .binding(),
        range_weights: ctx
            .upload_table("Range weights", &prepared.range)?
            .binding(),
        destination: filtered.write(),
    }
    .dispatch_over(ctx.gpu, extent);
    drop(classified.mask);
    undo_gain(ctx, filtered, repaired.write(), prepared)?;
    Ok(Filtered {
        rgb: repaired,
        balanced,
    })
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

pub(crate) fn apply_range(
    ctx: &mut Run<impl Sized>,
    source: ReadBinding<f32>,
    prepared: &RangePrepared,
    destination: WriteBinding<f32>,
) -> Result<()> {
    let [width, height] = prepared.extent();
    source.check_size([width, height, 3])?;
    shader::RgbPrefilterRange {
        source,
        // Standalone filtering never reads this binding.
        mask: source,
        params: &ctx.uniform(&prepared.params)?,
        coefficients: ctx
            .upload_table("Standalone RGB range noise model", &prepared.model)?
            .binding(),
        intensity: ctx
            .upload_table("Standalone RGB range conditioning", &prepared.intensity)?
            .binding(),
        range_weights: ctx
            .upload_table("Standalone RGB range weights", &prepared.range)?
            .binding(),
        destination,
    }
    .dispatch_over(ctx.gpu, prepared.extent());
    Ok(())
}
