//! Composes white balance, UV classification and fixed-radius range filtering in camera RGB codes.

use super::uv_repair;
use crate::gpu::shader::color::{
    rgb_prefilter_blend as blend, rgb_prefilter_gain as gain, rgb_prefilter_range as range,
};
use crate::{
    gpu::{
        Binding::{Read, Write},
        Context, ReadGuard, WriteGuard,
    },
    profile::Profile,
    recipe::{Key, RetainedBytes, Shared},
    source::Result,
};

// Guide thresholds are in white-balanced camera codes. The same ramp controls
// UV classification and the blend that protects the original RGB values.
const GUIDE_BLEND_START: f32 = 200.;
const GUIDE_BLEND_WIDTH: f32 = 25.;
/// The workgroup declared in rgb_prefilter_range.wgsl, which a kernel test checks.
pub(crate) const RANGE_WORKGROUP_WIDTH: u32 = 16;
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
    pub rgb: ReadGuard,
    pub balanced: ReadGuard,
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

fn gain(
    gpu: &Context,
    input: &ReadGuard,
    output: WriteGuard,
    prepared: &Prepared,
    inverse: bool,
    profile: &mut Profile,
) -> Result<()> {
    let mut params = prepared.params;
    params.shape[3] = u32::from(inverse);
    let uniform = gpu.uniform(&params)?;
    gpu.dispatch_unary_image(
        gain::RGB_PREFILTER_GAIN,
        input,
        &uniform,
        output,
        [params.shape[0], params.shape[1]],
        profile,
    )
}

pub(super) fn undo_gain(
    gpu: &Context,
    balanced: ReadGuard,
    output: WriteGuard,
    prepared: &Prepared,
    profile: &mut Profile,
) -> Result<()> {
    gain(gpu, &balanced, output, prepared, true, profile)
}

pub(super) fn apply(
    gpu: &Context,
    input: &ReadGuard,
    prepared: &Prepared,
    profile: &mut Profile,
) -> Result<Filtered> {
    let extent = prepared.extent();
    if input.size() != u64::from(extent[0]) * u64::from(extent[1]) * 12 {
        return Err("RGB prefilter input does not match its extent".into());
    }
    let mut balanced = gpu.output_storage("Camera RGB gain", input.size())?;
    gain(gpu, input, balanced.write(), prepared, false, profile)?;

    // Alternate the two conversion buffers once each pass has read its input.
    let yuv = uv_repair::convert(gpu, &balanced, extent, uv_repair::RGB_TO_YUV, profile)?;
    let classified = uv_repair::apply(gpu, &balanced, &yuv, &prepared.uv, profile)?;
    let restored = uv_repair::convert_into(
        gpu,
        &classified.yuv,
        yuv,
        extent,
        uv_repair::YUV_TO_RGB,
        profile,
    )?;
    let uniform = gpu.uniform(&prepared.params)?;
    let mut repaired = classified.yuv;
    let mut trace = gpu.trace(profile.mode.gpu(), 2);
    gpu.dispatch(
        blend::RGB_PREFILTER_BLEND,
        &mut [
            (0, Read(&restored)),
            (1, Read(&balanced)),
            (2, Read(&classified.guide)),
            (3, Read(&classified.mask)),
            (4, Read(&uniform)),
            (5, Write(repaired.write())),
        ],
        [extent[0].div_ceil(8), extent[1].div_ceil(8)],
        &mut trace,
    );
    drop(classified.guide);
    let coefficients = gpu.upload(
        "Range filter model and variance mixing",
        &prepared.coefficients,
    )?;
    let intensity = gpu.upload("Range intensity conditioning", &prepared.intensity)?;
    let range = gpu.upload("Range weights", &prepared.range)?;
    let mut filtered = restored;
    gpu.dispatch(
        range::RGB_PREFILTER_RANGE,
        &mut [
            (0, Read(&repaired)),
            (1, Read(&classified.mask)),
            (2, Read(&uniform)),
            (3, Read(&coefficients)),
            (4, Read(&intensity)),
            (5, Read(&range)),
            (6, Write(filtered.write())),
        ],
        [
            extent[0].div_ceil(RANGE_WORKGROUP_WIDTH),
            extent[1].div_ceil(RANGE_WORKGROUP_HEIGHT),
        ],
        &mut trace,
    );
    drop(classified.mask);
    gpu.finish_trace(&trace, profile)?;
    undo_gain(gpu, filtered, repaired.write(), prepared, profile)?;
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
    gpu: &Context,
    input: &ReadGuard,
    prepared: &RangePrepared,
    output: WriteGuard,
    profile: &mut Profile,
) -> Result<()> {
    let extent = prepared.extent();
    let bytes = u64::from(extent[0]) * u64::from(extent[1]) * 12;
    if input.size() != bytes {
        return Err("standalone RGB range input size does not match extent".into());
    }
    let uniform = gpu.uniform(&prepared.params)?;
    let model = gpu.upload("Standalone RGB range noise model", &prepared.model)?;
    let intensity = gpu.upload("Standalone RGB range conditioning", &prepared.intensity)?;
    let range = gpu.upload("Standalone RGB range weights", &prepared.range)?;

    // The standalone mode never reads the mask binding; reuse immutable source
    // backing instead of allocating an unused full-image zero mask.
    gpu.dispatch_profiled(
        range::RGB_PREFILTER_RANGE,
        &mut [
            (0, Read(input)),
            (1, Read(input)),
            (2, Read(&uniform)),
            (3, Read(&model)),
            (4, Read(&intensity)),
            (5, Read(&range)),
            (6, Write(output)),
        ],
        [
            extent[0].div_ceil(RANGE_WORKGROUP_WIDTH),
            extent[1].div_ceil(RANGE_WORKGROUP_HEIGHT),
        ],
        profile,
    )?;
    Ok(())
}
