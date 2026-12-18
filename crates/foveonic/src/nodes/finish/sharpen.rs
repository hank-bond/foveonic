//! Computes the signed high-pass signal and the edge margin needed for regional sharpening.

use crate::{
    color_space::ColorSpace,
    graph::{
        contract::{Builder, Detail, Image, In, Linear, Out, PreparedNode, Run},
        SupportRule, Window,
    },
    source::Result,
};
use foveonic_engine::Geometry::Inherited;

/// A nonpositive amount leaves the RGB input untouched. Dispatching the
/// kernel at zero would still clamp signed values.
pub(crate) fn is_identity(amount: f32) -> bool {
    amount <= 0.
}

mod shader {
    use crate::graph::contract::ScalarParams;
    crate::gpu::bindings!(finish::sharp_signal);
}

/// The high-pass is zero within this many samples of the image edge and
/// otherwise reads its 3x3 neighbourhood, so a sample this far inside every
/// edge of a rectangle matches the whole image.
pub(crate) fn signal_margin(scale: f32) -> u32 {
    (2. * scale).ceil().max(1.) as u32
}

pub(crate) struct SharpSignal {
    pub space: ColorSpace,
    /// One preserves the full-resolution high-pass kernel.
    pub scale: f32,
}

pub(crate) struct SignalPorts {
    pub input: In<Self, Linear>,
    pub output: Out<Self, Detail>,
}

impl crate::recipe::NodeParameters for SharpSignal {
    fn visit(&self, visitor: &mut impl crate::recipe::ParameterVisitor) {
        visitor.scalar(&self.scale);
    }
}

impl PreparedNode for SharpSignal {
    fn node_label(&self) -> &'static str {
        "submit native high-pass"
    }
    type Ports = SignalPorts;
    type Output = Image<Detail>;

    fn describe_ports(&self, builder: &mut Builder<SignalPorts>) -> SignalPorts {
        let halo = SupportRule::Halo {
            radius: signal_margin(self.scale),
            alignment: 1,
        };
        SignalPorts {
            input: builder.input(Linear(self.space), halo, Window::Whole),
            output: builder.output("detail.signal", Detail, Inherited),
        }
    }

    fn execute(&self, ctx: &mut Run<SignalPorts>, ports: SignalPorts) -> Result<Image<Detail>> {
        if !self.scale.is_finite() || self.scale <= 0. || self.scale > 1. {
            return Err("invalid high-pass working scale".into());
        }
        let source = ctx.read(ports.input);
        let mut detail = ctx.output(ports.output)?;
        let params = ctx.params([self.scale, signal_margin(self.scale) as f32, 0., 0.])?;
        shader::Signal {
            rgb: source.binding(),
            params: &params,
            output_pixels: detail.binding(),
        }
        .dispatch(ctx);
        Ok(detail)
    }
}
