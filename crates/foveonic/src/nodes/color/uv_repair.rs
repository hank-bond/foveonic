//! Converts RGB/YUV and classifies radius-one chroma neighborhoods against a supplied noise model.
//!
//! Arithmetic and border contracts follow the reference implementation's
//! XDoRGB2YUV, XDoYUV2RGB and XDoUV_Filter callbacks.

use crate::gpu::shader::color::{uv_repair_classify as classify, uv_repair_convert as convert};
use crate::{
    gpu::{
        Binding::{Read, Write},
        Context, ReadGuard,
    },
    profile::Profile,
    recipe::{Key, RetainedBytes, Shared},
    source::Result,
};

/// The conversion and classification shaders use this workgroup.
pub(crate) const WORKGROUP_WIDTH: u32 = 16;
pub(crate) const WORKGROUP_HEIGHT: u32 = 8;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub(super) struct Params {
    shape: [u32; 4],
    controls: [f32; 4],
    dark: [f32; 4],
}

crate::gpu::bindings!(color::uv_repair_classify);
crate::gpu::bindings!(color::uv_repair_convert);
crate::gpu::bindings!(color::raw_color_blend_chroma);

pub(crate) struct Prepared {
    params: Params,
    model: Shared<[f32; 2]>,
    intensity: Shared<f32>,
}

pub(crate) struct Classification {
    pub(crate) yuv: ReadGuard,
    /// Signed sixteen-bit guide values widened to i32 storage.
    pub(crate) guide: ReadGuard,
    /// Classification zero, one or two, widened to u32 storage.
    pub(crate) mask: ReadGuard,
}

fn shape(extent: [u32; 2]) -> Result<[u32; 4]> {
    if extent.contains(&0) || u64::from(extent[0]) * u64::from(extent[1]) > u64::from(u32::MAX) / 3
    {
        return Err("invalid UV image extent".into());
    }
    Ok([extent[0], extent[1], 0, 0])
}

pub(super) fn pair(value: f64) -> [f32; 2] {
    let high = value as f32;
    [high, (value - f64::from(high)) as f32]
}

impl Prepared {
    /// The model stores constant R/G/B, linear R/G/B and quadratic R/G/B.
    /// The supplied intensity table uses the reversed, floored camera-code index.
    pub(crate) fn new(
        extent: [u32; 2],
        model: [f64; 9],
        intensity: impl Into<Shared<f32>>,
        threshold: f32,
    ) -> Result<Self> {
        let intensity = intensity.into();
        let shape = shape(extent)?;
        if model
            .iter()
            .any(|v| !v.is_finite() || !(*v as f32).is_finite())
            || model[0] < 0.
            || intensity.len() != 14385
            || intensity.iter().any(|v| !v.is_finite() || *v <= 0.)
            || !threshold.is_finite()
        {
            return Err("invalid UV noise model, intensity table or threshold".into());
        }
        let dark = pair(6. * model[0].sqrt());
        Ok(Self {
            params: Params {
                shape,
                controls: [threshold, 0., 0., 0.],
                dark: [dark[0], dark[1], 0., 0.],
            },
            model: model.map(pair).to_vec().into(),
            intensity,
        })
    }

    pub(crate) fn extent(&self) -> [u32; 2] {
        [self.params.shape[0], self.params.shape[1]]
    }

    pub(super) fn account(&self, bytes: &mut RetainedBytes) {
        self.model.account(bytes);
        self.intensity.account(bytes);
    }

    pub(crate) fn key(&self) -> Key {
        Key::pod(&self.params)
            .with_shared(&self.model)
            .with_shared(&self.intensity)
    }
}

pub(crate) const RGB_TO_YUV: [f64; 9] = [
    0.299, 0.587, 0.114, -0.14713, -0.28886, 0.436, 0.615, -0.51499, -0.10001,
];
pub(crate) const YUV_TO_RGB: [f64; 9] = [1., 0., 1.13983, 1., -0.39465, -0.5806, 1., 2.03211, 0.];

pub(super) fn conversion_params(extent: [u32; 2]) -> Result<Params> {
    Ok(Params {
        shape: shape(extent)?,
        controls: [0.; 4],
        dark: [0.; 4],
    })
}

pub(crate) fn convert(
    gpu: &Context,
    input: &ReadGuard,
    extent: [u32; 2],
    matrix: [f64; 9],
    profile: &mut Profile,
) -> Result<ReadGuard> {
    let output = gpu.output_storage("RGB/YUV conversion", input.size())?;
    convert_into(gpu, input, output, extent, matrix, profile)
}

pub(super) fn convert_into(
    gpu: &Context,
    input: &ReadGuard,
    mut output: ReadGuard,
    extent: [u32; 2],
    matrix: [f64; 9],
    profile: &mut Profile,
) -> Result<ReadGuard> {
    let params = conversion_params(extent)?;
    let bytes = u64::from(extent[0]) * u64::from(extent[1]) * 12;
    if input.size() != bytes || output.size() != bytes {
        return Err("UV conversion buffers must match the working extent".into());
    }
    let matrix = gpu.upload("RGB/YUV double coefficients", &matrix.map(pair))?;
    let uniform = gpu.uniform(&params)?;

    gpu.dispatch_profiled(
        convert::UV_CONVERT,
        &mut [
            (0, Read(input)),
            (1, Read(&uniform)),
            (2, Read(&matrix)),
            (3, Write(output.write())),
        ],
        [
            extent[0].div_ceil(WORKGROUP_WIDTH),
            extent[1].div_ceil(WORKGROUP_HEIGHT),
        ],
        profile,
    )?;
    Ok(output)
}

/// Preserves Y and all borders; accepted interior pixels replace U/V by box means.
/// Classification and guide storage are initialized to zero on the borders.
pub(crate) fn apply(
    gpu: &Context,
    rgb: &ReadGuard,
    yuv: &ReadGuard,
    prepared: &Prepared,
    profile: &mut Profile,
) -> Result<Classification> {
    let extent = prepared.extent();
    let pixels = u64::from(extent[0]) * u64::from(extent[1]);
    if rgb.size() != pixels * 12 || yuv.size() != pixels * 12 {
        return Err("UV classifier input size does not match its extent".into());
    }
    let uniform = gpu.uniform(&prepared.params)?;
    let model = gpu.upload("UV quadratic model", &prepared.model)?;
    let intensity = gpu.upload("UV intensity conditioning", &prepared.intensity)?;
    let mut result = Classification {
        yuv: gpu.output_storage("Classified YUV", pixels * 12)?,
        guide: gpu.output_storage("UV signed guide", pixels * 4)?,
        mask: gpu.output_storage("UV classes", pixels * 4)?,
    };
    gpu.dispatch_profiled(
        classify::UV_CLASSIFY,
        &mut [
            (0, Read(rgb)),
            (1, Read(yuv)),
            (2, Read(&uniform)),
            (3, Read(&model)),
            (4, Read(&intensity)),
            (5, Write(result.yuv.write())),
            (6, Write(result.guide.write())),
            (7, Write(result.mask.write())),
        ],
        [
            extent[0].div_ceil(WORKGROUP_WIDTH),
            extent[1].div_ceil(WORKGROUP_HEIGHT),
        ],
        profile,
    )?;
    Ok(result)
}

#[cfg(test)]
#[path = "uv_repair_test.rs"]
mod tests;
