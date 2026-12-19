//! Repairs odd-phase blue runs, counting each column's run from zero.
use crate::gpu::shader::sensor::blue_mismatch as shader;
use crate::{
    gpu::Binding::{Read, Write},
    graph::{
        contract::{Builder, CorrectedSensorBlue, Image, In, Out, PreparedNode, Run},
        SupportRule, Window,
    },
    recipe::NodeParameters,
    source::Result,
};
use foveonic_engine::Geometry::Inherited;

mod layout {
    use super::Params;
    crate::gpu::bindings!(sensor::blue_mismatch);
}

/// Column scans over every second row and column reach five samples (blue_mismatch.wgsl).
const SUPPORT: u32 = 5;
/// The scans visit every second row and column.
const PHASE: u32 = 2;
const MAXIMUM_NEIGHBOR_DEFICIT: f32 = 2000.;
#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct Params {
    extent: [u32; 4],
    rectangle: [u32; 4],
    controls: [f32; 4],
}

impl NodeParameters for Params {
    fn visit(&self, visitor: &mut impl crate::recipe::ParameterVisitor) {
        visitor.scalar(self);
    }
}

impl Params {
    /// Rectangle coordinates are physical samples. Left/top start the selected odd
    /// phase. Right/bottom are exclusive and retain the worker's two-sample step.
    pub(crate) fn new(extent: [u32; 2], rectangle: [u32; 4], threshold: f32) -> Result<Self> {
        let [w, h] = extent;
        let [left, top, right, bottom] = rectangle;
        if w < 7
            || h < 7
            || left < 3
            || top < 1
            || left % 2 != 1
            || top % 2 != 1
            || right > w - 2
            || bottom > h - 1
            || left >= right
            || top >= bottom
            || !threshold.is_finite()
            || threshold <= 0.
            || u64::from(w) * u64::from(h) > u64::from(u32::MAX)
        {
            return Err("invalid blue mismatch scan geometry".into());
        }
        Ok(Self {
            extent: [w, h, 0, 0],
            rectangle,
            controls: [threshold, MAXIMUM_NEIGHBOR_DEFICIT, 0., 0.],
        })
    }
}

pub(crate) struct Ports {
    pub input: In<Self, CorrectedSensorBlue>,
    pub output: Out<Self, CorrectedSensorBlue>,
}

impl PreparedNode for Params {
    type Ports = Ports;
    type Output = Image<CorrectedSensorBlue>;

    fn node_label(&self) -> &'static str {
        "repair highlight blue mismatch"
    }

    fn describe_ports(&self, b: &mut Builder<Ports>) -> Ports {
        let support = SupportRule::Halo {
            radius: SUPPORT,
            alignment: PHASE,
        };
        Ports {
            input: b.input(CorrectedSensorBlue, support, Window::Whole),
            output: b.output("blue-mismatch.blue", CorrectedSensorBlue, Inherited),
        }
    }

    fn execute(&self, ctx: &mut Run<Ports>, ports: Ports) -> Result<Self::Output> {
        let input = ctx.read(ports.input);
        if self.extent[..2] != ctx.extent {
            return Err("blue mismatch extent does not match its input".into());
        }
        let mut output = ctx.output(ports.output)?;
        let input = input.buffer();
        if input.size() != output.buffer().size() {
            return Err("blue mismatch input geometry mismatch".into());
        }
        let gpu = ctx.gpu;
        gpu.copy(input, output.write(), input.size());
        let params = gpu.uniform(self)?;
        // Each invocation scans an entire odd-phase column of the rectangle.
        let columns = (self.rectangle[2] - self.rectangle[0]).div_ceil(PHASE);
        gpu.dispatch_profiled(
            shader::BLUE_MISMATCH,
            &mut [
                (0, Read(input)),
                (1, Read(&params)),
                (2, Write(output.write())),
            ],
            [columns.div_ceil(64), 1],
            ctx.profile,
        )?;
        Ok(output)
    }
}

#[cfg(test)]
#[path = "blue_mismatch_test.rs"]
mod tests;
