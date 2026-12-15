//! Computes the signed high-pass signal and the edge margin needed for regional sharpening.

use crate::{
    color_space::ColorSpace,
    gpu::{
        Binding::{Read, Write},
        Kernel,
    },
    graph::{
        contract::{Builder, Detail, Image, In, Linear, Out, PreparedNode, Run},
        Footprint, Window,
    },
    source::Result,
};
use foveonic_engine::Geometry::Inherited;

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
    pub source: In<Self, Linear>,
    detail: Out<Self, Detail>,
}

impl PreparedNode for SharpSignal {
    type Ports = SignalPorts;
    type Output = Image<Detail>;

    fn describe_ports(&self, builder: &mut Builder<SignalPorts>) -> SignalPorts {
        let halo = Footprint::Halo {
            radius: signal_margin(self.scale),
            alignment: 1,
        };
        SignalPorts {
            source: builder.input(Linear(self.space), halo, Window::Whole),
            detail: builder.primary("detail.signal", Detail, Inherited),
        }
    }

    fn execute(&self, ctx: &mut Run<SignalPorts>, ports: SignalPorts) -> Result<Image<Detail>> {
        if !self.scale.is_finite() || self.scale <= 0. || self.scale > 1. {
            return Err("invalid high-pass working scale".into());
        }
        let source = ctx.read(ports.source);
        let mut detail = ctx.output(ports.detail)?;
        let uniform = ctx.params([self.scale, signal_margin(self.scale) as f32, 0., 0.])?;
        ctx.dispatch(
            Kernel::SharpSignal,
            &mut [
                (0, Read(source.buffer())),
                (2, Read(&uniform)),
                (3, Write(detail.write())),
            ],
        );
        Ok(detail)
    }
}
