//! Applies a bounded Q12 gain to signed linear RGB codes independently of filtering.

use crate::{
    graph::{
        contract::{Builder, Image, In, LinearCodeRgb, NormalizedCodeRgb, Out, PreparedNode, Run},
        SupportRule, Window,
    },
    source::Result,
};

use foveonic_engine::Geometry::Inherited;

mod shader {
    use super::Prepared as Params;
    crate::gpu::bindings!(color::code_gain);
}

const Q12_UNIT: f32 = 4096.;

#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Prepared {
    /// Width, height, truncated Q12 gain, reserved.
    shape: [u32; 4],
}

impl Prepared {
    /// Gains are positive and at most 64. Input codes must fit a signed 16-bit word.
    pub(crate) fn new(extent: [u32; 2], gain: f32) -> Result<Self> {
        if extent.contains(&0) || !gain.is_finite() || gain <= 0. || gain > 64. {
            return Err("invalid signed code gain".into());
        }
        Ok(Self {
            shape: [extent[0], extent[1], (gain * Q12_UNIT) as u32, 0],
        })
    }

    pub(crate) fn with_extent(mut self, extent: [u32; 2]) -> Result<Self> {
        if extent.contains(&0) {
            return Err("invalid signed code gain extent".into());
        }
        self.shape[..2].copy_from_slice(&extent);
        Ok(self)
    }
}

pub(crate) struct Ports {
    pub input: In<Self, NormalizedCodeRgb>,
    pub output: Out<Self, LinearCodeRgb>,
}

impl crate::recipe::NodeParameters for Prepared {
    fn visit(&self, visitor: &mut impl crate::recipe::ParameterVisitor) {
        visitor.scalar(self);
    }
}

impl PreparedNode for Prepared {
    fn node_label(&self) -> &'static str {
        "submit signed code gain"
    }
    type Ports = Ports;
    type Output = Image<LinearCodeRgb>;
    const LOCAL_TRACE_PASSES: Option<u32> = Some(1);

    fn describe_ports(&self, b: &mut Builder<Ports>) -> Ports {
        Ports {
            input: b.input(NormalizedCodeRgb, SupportRule::Pointwise, Window::Whole),
            output: b.output("color.gained-codes", LinearCodeRgb, Inherited),
        }
    }

    fn execute(&self, ctx: &mut Run<Ports>, ports: Ports) -> Result<Self::Output> {
        if self.shape[..2] != ctx.extent {
            return Err("signed code gain extent mismatch".into());
        }
        let mut gained = ctx.zeroed(ports.output, "Gained signed RGB codes")?;
        shader::Main {
            source: ctx.read(ports.input).binding(),
            params: &ctx.uniform(self)?,
            destination: gained.binding(),
        }
        .dispatch(ctx);
        Ok(gained)
    }
}

#[cfg(test)]
#[path = "code_gain_test.rs"]
mod tests;
