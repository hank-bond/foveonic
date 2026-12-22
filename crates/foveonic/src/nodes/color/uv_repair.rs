//! Converts RGB/YUV and classifies radius-one chroma neighborhoods against a supplied noise model.
//!
//! Arithmetic and border contracts follow the reference implementation's
//! XDoRGB2YUV, XDoYUV2RGB and XDoUV_Filter callbacks.

use crate::{
    graph::contract::{
        Builder, InitialContents::Unspecified, ReadBinding, Run, Scratch, Slot, TableSlot,
        UniformSlot, WriteBinding,
    },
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

pub(super) struct Conversion<P> {
    matrix: TableSlot<P, [f32; 2]>,
    params: UniformSlot<P, Params>,
}
impl<P> Conversion<P> {
    pub(super) fn declare(b: &mut Builder<P>) -> Self {
        Self {
            matrix: b.table_slot("RGB/YUV double coefficients", RGB_TO_YUV.len()),
            params: b.uniform(),
        }
    }
}
pub(super) struct Work<P> {
    params: UniformSlot<P, Params>,
    model: TableSlot<P, [f32; 2]>,
    intensity: TableSlot<P, f32>,
    yuv: Slot<P, [f32; 3]>,
    guide: Slot<P, i32>,
    mask: Slot<P, f32>,
}
impl Prepared {
    pub(super) fn declare<P>(&self, b: &mut Builder<P>) -> Work<P> {
        let grid = foveonic_engine::Geometry::Fixed(self.extent());
        Work {
            params: b.uniform(),
            model: b.table_slot("UV quadratic model", self.model.len()),
            intensity: b.table_slot("UV intensity conditioning", self.intensity.len()),
            yuv: b.plane("Classified YUV", Unspecified, grid),
            guide: b.plane("UV signed guide", Unspecified, grid),
            mask: b.plane("UV classes", Unspecified, grid),
        }
    }
}
#[cfg(test)]
pub(crate) fn convert(
    ctx: &mut Run<()>,
    input: ReadBinding<f32>,
    extent: [u32; 2],
    matrix: [f64; 9],
) -> Result<Scratch<f32>> {
    let b = &mut Builder::kernel_test(extent);
    let mut output = ctx
        .acquire(b.plane::<[f32; 3]>(
            "RGB/YUV conversion",
            Unspecified,
            foveonic_engine::Geometry::Fixed(extent),
        ))?
        .flatten();
    convert_into(
        ctx,
        Conversion::declare(b),
        input,
        output.write(),
        extent,
        matrix,
    )?;
    Ok(output)
}
pub(super) fn convert_into<P>(
    ctx: &mut Run<P>,
    work: Conversion<P>,
    source: ReadBinding<f32>,
    output: WriteBinding<f32>,
    extent: [u32; 2],
    matrix: [f64; 9],
) -> Result<()> {
    let [width, height] = extent;
    source.check_size([width, height, 3])?;
    let matrix = ctx.upload_declared(work.matrix, &matrix.map(pair))?;
    UvConvert {
        source,
        params: &ctx.upload_uniform(work.params, &conversion_params(extent)?)?,
        matrix: matrix.binding(),
        destination: output,
    }
    .dispatch_over(ctx.gpu, extent);
    Ok(())
}
pub(super) fn classify<P>(
    ctx: &mut Run<P>,
    work: Work<P>,
    rgb: ReadBinding<f32>,
    yuv: ReadBinding<f32>,
    prepared: &Prepared,
) -> Result<Classification> {
    let [width, height] = prepared.extent();
    rgb.check_size([width, height, 3])?;
    yuv.check_size([width, height, 3])?;
    let extent = prepared.extent();
    let params = &ctx.upload_uniform(work.params, &prepared.params)?;
    let model = ctx.upload_declared(work.model, &prepared.model)?;
    let intensity = ctx.upload_declared(work.intensity, &prepared.intensity)?;
    let mut result = Classification {
        yuv: ctx.acquire(work.yuv)?.flatten(),
        guide: ctx.acquire(work.guide)?,
        mask: ctx.acquire(work.mask)?,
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
