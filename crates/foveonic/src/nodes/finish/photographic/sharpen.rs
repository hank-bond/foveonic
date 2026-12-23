//! Sharpens square-root brightness with independent threshold and halo restraint.

use super::{luminance, spatial, Params};
use crate::{
    color_space::ColorSpace,
    graph::contract::{
        Builder, Image, In, InitialContents::Unspecified, Linear, Out, PreparedNode, Run, Slot,
        UniformSlot,
    },
    source::Result,
};
use foveonic_engine::Geometry::Inherited;

mod shader {
    use super::Params;
    crate::gpu::bindings!(finish::photographic::sharpen);
}

#[derive(foveonic_derive::NodeParameters)]
pub(crate) struct Prepared {
    space: ColorSpace,
    luma: [f32; 4],
    amount: f32,
    threshold: f32,
    halo_suppression: f32,
    sigma: f32,
}

impl Prepared {
    pub(crate) fn new(
        space: ColorSpace,
        controls: super::Sharpening,
        sampling: f32,
        white: f32,
    ) -> Self {
        const MIN_SIGMA: f32 = 0.3;
        Self {
            space,
            luma: luminance(space).map(|v| v / white),
            amount: controls.amount,
            threshold: controls.threshold,
            halo_suppression: controls.halo_suppression,
            sigma: (controls.radius * sampling).max(MIN_SIGMA),
        }
    }

    fn blur_radius(&self) -> u32 {
        const GAUSSIAN_SUPPORT_SIGMAS: f32 = 3.;
        (GAUSSIAN_SUPPORT_SIGMAS * self.sigma).ceil() as u32
    }

    /// Include the 3 × 3 extrema clamp around the source pixel.
    fn support(&self) -> u32 {
        self.blur_radius() + 1
    }
}

pub(crate) struct Ports {
    pub input: In<Self, Linear>,
    pub output: Out<Self, Linear>,
    signal: Slot<Self, f32>,
    horizontal: Slot<Self, f32>,
    params: [UniformSlot<Self, Params>; 4],
    base: Slot<Self, f32>,
}

impl PreparedNode for Prepared {
    const DECLARES_SCRATCH: bool = true;
    type Ports = Ports;
    type Output = Image<Linear>;

    fn node_label(&self) -> &'static str {
        "linear.sharpen"
    }

    fn describe_ports(&self, b: &mut Builder<Self::Ports>) -> Self::Ports {
        let (input, output) = spatial(b, self.node_label(), self.space, self.support());
        Ports {
            input,
            output,
            signal: b.plane("Sharpen brightness", Unspecified, Inherited),
            horizontal: b.plane("Sharpen horizontal base", Unspecified, Inherited),
            params: std::array::from_fn(|_| b.uniform()),
            base: b.plane("Sharpen base", Unspecified, Inherited),
        }
    }

    fn execute(&self, ctx: &mut Run<Self::Ports>, ports: Self::Ports) -> Result<Self::Output> {
        let input = ctx.read(ports.input);
        let mut output = ctx.output(ports.output)?;
        let [width, height] = ctx.extent;

        let p = Params {
            shape: [width, height, 0, 0],
            values: [
                self.amount,
                self.threshold,
                self.halo_suppression,
                self.sigma,
            ],
            luma: self.luma,
        };
        let [extract, blur_x, blur_y, apply] = ports.params;
        let mut signal = ctx.acquire(ports.signal)?;
        shader::SharpExtract {
            source: input.binding(),
            p: &ctx.upload_uniform(extract, &p)?,
            scalar_output: signal.write(),
        }
        .dispatch(ctx);

        let mut horizontal = ctx.acquire(ports.horizontal)?;
        let mut base = ctx.acquire(ports.base)?;
        let mut blur = p;
        blur.shape[2] = self.blur_radius();
        blur.values[0] = self.sigma;
        shader::SharpBlur {
            p: &ctx.upload_uniform(blur_x, &blur)?,
            scalar: signal.read(),
            scalar_output: horizontal.write(),
        }
        .dispatch(ctx);
        blur.shape[3] = 1;
        shader::SharpBlur {
            p: &ctx.upload_uniform(blur_y, &blur)?,
            scalar: horizontal.read(),
            scalar_output: base.write(),
        }
        .dispatch(ctx);

        shader::UniversalSharpen {
            source: input.binding(),
            p: &ctx.upload_uniform(apply, &p)?,
            output: output.binding(),
            scalar: base.read(),
        }
        .dispatch(ctx);
        Ok(output)
    }
}
