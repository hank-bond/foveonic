//! Refreshes RGB blue from four spatial blue phases while preserving red and green.
//!
//! The reference callback also visits one padding column. This operation processes
//! logical pixels only, so it never relies on accessible memory beyond an image row.

use crate::{
    graph::{
        contract::{Builder, CorrectedSensorBlue, Image, In, Out, PreparedNode, Run, Sensor},
        SupportRule, Window,
    },
    recipe::NodeParameters,
    source::Result,
};
use foveonic_engine::Geometry::Inherited;

mod shader {
    use super::Params;
    crate::gpu::bindings!(sensor::blue_refresh);
}

impl NodeParameters for Params {
    fn visit(&self, visitor: &mut impl crate::recipe::ParameterVisitor) {
        visitor.scalar(self);
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Params {
    /// RGB width and height, then reserved words. Blue has twice each dimension.
    shape: [u32; 4],
}

impl Params {
    pub(crate) fn new(extent: [u32; 2]) -> Result<Self> {
        let [width, height] = extent;
        if extent.contains(&0)
            || width > u32::MAX / 2
            || height > u32::MAX / 2
            || u64::from(width) * u64::from(height) > u64::from(u32::MAX) / 4
        {
            return Err("invalid blue refresh extent".into());
        }
        Ok(Self {
            shape: [width, height, 0, 0],
        })
    }

    pub(crate) fn extent(&self) -> [u32; 2] {
        [self.shape[0], self.shape[1]]
    }
}

pub(crate) struct Ports {
    pub rgb: In<Self, Sensor>,
    pub blue: In<Self, CorrectedSensorBlue>,
    pub output: Out<Self, Sensor>,
}

impl PreparedNode for Params {
    type Ports = Ports;
    type Output = Image<Sensor>;
    const LOCAL_TRACE_PASSES: Option<u32> = Some(1);
    fn node_label(&self) -> &'static str {
        "refresh RGB blue from spatial phases"
    }

    fn describe_ports(&self, b: &mut Builder<Ports>) -> Ports {
        Ports {
            rgb: b.input(Sensor, SupportRule::Pointwise, Window::Whole),
            blue: b.input(CorrectedSensorBlue, SupportRule::Global, Window::Whole),
            output: b.output("blue-refresh.rgb", Sensor, Inherited),
        }
    }

    fn execute(&self, ctx: &mut Run<Ports>, ports: Ports) -> Result<Self::Output> {
        let rgb = ctx.read(ports.rgb);
        let blue = ctx.read(ports.blue);
        if self.extent() != ctx.extent || blue.extent() != ctx.extent.map(|d| d * 2) {
            return Err("blue refresh requires RGB cells and a doubled blue plane".into());
        }
        let [width, height] = ctx.extent;
        let cells = u64::from(width) * u64::from(height);
        if rgb.buffer().size() != cells * 12 || blue.buffer().size() != cells * 16 {
            return Err("blue refresh inputs do not match their extents".into());
        }
        let mut output = ctx.output(ports.output)?;
        shader::BlueRefresh {
            rgb: rgb.binding(),
            blue: blue.binding(),
            params: &ctx.uniform(self)?,
            destination: output.binding(),
        }
        .dispatch(ctx);
        Ok(output)
    }
}

#[cfg(test)]
#[path = "blue_refresh_test.rs"]
mod tests;
