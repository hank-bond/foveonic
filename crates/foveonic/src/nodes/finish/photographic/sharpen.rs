//! Sharpens square-root brightness with independent threshold and halo restraint.

use super::{luminance, Params, Ports};
use crate::{
    color_space::ColorSpace,
    graph::contract::{Builder, Image, InitialContents, Linear, PreparedNode, Run},
    source::Result,
};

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

impl PreparedNode for Prepared {
    type Ports = Ports<Linear>;
    type Output = Image<Linear>;
    const LOCAL_TRACE_PASSES: Option<u32> = Some(4);

    fn node_label(&self) -> &'static str {
        "linear.sharpen"
    }

    fn describe_ports(&self, b: &mut Builder<Self::Ports>) -> Self::Ports {
        Ports::spatial(b, self.node_label(), self.space, self.support())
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
        let mut signal =
            ctx.scratch_plane::<f32>("Sharpen brightness", InitialContents::Unspecified)?;
        shader::SharpExtract {
            source: input.binding(),
            p: &ctx.uniform(&p)?,
            scalar_output: signal.write(),
        }
        .dispatch(ctx);

        let mut horizontal =
            ctx.scratch_plane::<f32>("Sharpen horizontal base", InitialContents::Unspecified)?;
        let mut base = ctx.scratch_plane::<f32>("Sharpen base", InitialContents::Unspecified)?;
        let mut blur = p;
        blur.shape[2] = self.blur_radius();
        blur.values[0] = self.sigma;
        shader::SharpBlur {
            p: &ctx.uniform(&blur)?,
            scalar: signal.read(),
            scalar_output: horizontal.write(),
        }
        .dispatch(ctx);
        blur.shape[3] = 1;
        shader::SharpBlur {
            p: &ctx.uniform(&blur)?,
            scalar: horizontal.read(),
            scalar_output: base.write(),
        }
        .dispatch(ctx);

        shader::UniversalSharpen {
            source: input.binding(),
            p: &ctx.uniform(&p)?,
            output: output.binding(),
            scalar: base.read(),
        }
        .dispatch(ctx);
        Ok(output)
    }
}
