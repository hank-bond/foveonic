//! Converts RGB/YUV and classifies radius-one chroma neighborhoods against a supplied noise model.
//!
//! Arithmetic and border contracts follow the reference implementation's
//! XDoRGB2YUV, XDoYUV2RGB and XDoUV_Filter callbacks.

use crate::{
    graph::contract::{InitialContents::Unspecified, ReadBinding, Run, Scratch},
    recipe::{Key, RetainedBytes, Shared},
    source::Result,
};

/// The conversion and classification shaders use this workgroup.
#[cfg(test)]
pub(crate) const WORKGROUP_WIDTH: u32 = 16;
#[cfg(test)]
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
    pub(crate) yuv: Scratch<f32>,
    /// Signed sixteen-bit guide values widened to i32 storage.
    pub(crate) guide: Scratch<i32>,
    /// Classification zero, one or two, widened to f32 storage.
    pub(crate) mask: Scratch<f32>,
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
    ctx: &mut Run<impl Sized>,
    input: ReadBinding<f32>,
    extent: [u32; 2],
    matrix: [f64; 9],
) -> Result<Scratch<f32>> {
    let output = ctx
        .scratch_plane_over::<[f32; 3]>("RGB/YUV conversion", Unspecified, extent)?
        .flatten();
    convert_into(ctx, input, output, extent, matrix)
}
pub(super) fn convert_into(
    ctx: &mut Run<impl Sized>,
    source: ReadBinding<f32>,
    mut output: Scratch<f32>,
    extent: [u32; 2],
    matrix: [f64; 9],
) -> Result<Scratch<f32>> {
    let [width, height] = extent;
    source.check_size([width, height, 3])?;
    output.read().check_size([width, height, 3])?;
    let matrix = ctx.upload_table("RGB/YUV double coefficients", &matrix.map(pair))?;
    UvConvert {
        source,
        params: &ctx.uniform(&conversion_params(extent)?)?,
        matrix: matrix.binding(),
        destination: output.write(),
    }
    .dispatch_over(ctx.gpu, extent);
    Ok(output)
}
pub(crate) fn apply(
    ctx: &mut Run<impl Sized>,
    rgb: ReadBinding<f32>,
    yuv: ReadBinding<f32>,
    prepared: &Prepared,
) -> Result<Classification> {
    let [width, height] = prepared.extent();
    rgb.check_size([width, height, 3])?;
    yuv.check_size([width, height, 3])?;
    let extent = prepared.extent();
    let params = &ctx.uniform(&prepared.params)?;
    let model = ctx.upload_table("UV quadratic model", &prepared.model)?;
    let intensity = ctx.upload_table("UV intensity conditioning", &prepared.intensity)?;
    let mut result = Classification {
        yuv: ctx
            .scratch_plane_over::<[f32; 3]>("Classified YUV", Unspecified, extent)?
            .flatten(),
        guide: ctx.scratch_plane_over("UV signed guide", Unspecified, extent)?,
        mask: ctx.scratch_plane_over("UV classes", Unspecified, extent)?,
    };
    UvClassify {
        rgb,
        yuv,
        params,
        model: model.binding(),
        intensity: intensity.binding(),
        destination: result.yuv.write(),
        guide: result.guide.write(),
        mask: result.mask.write(),
    }
    .dispatch_over(ctx.gpu, extent);
    Ok(result)
}
#[cfg(test)]
#[path = "uv_repair_test.rs"]
mod tests;
