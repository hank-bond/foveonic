//! Converts unsigned RGB code triples to packed Lab codes and back with supplied matrices.

use crate::{
    graph::{
        contract::{Builder, Image, Kind, PreparedNode, Rewrite, Run, UniformSlot},
        DataType, SupportRule, Window,
    },
    source::Result,
};
use foveonic_engine::Geometry::Fixed;

mod shader {
    use super::Prepared as Params;
    crate::gpu::bindings!(color::packed_lab);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Codes {
    Rgb,
    Lab,
}
impl Kind for Codes {
    type Element = f32;
    fn data(self) -> DataType {
        match self {
            Self::Rgb => DataType::UnsignedCodeRgb,
            Self::Lab => DataType::PackedLabCodes,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct Prepared {
    shape: [u32; 4],
    matrix: [[f32; 4]; 6],
}

impl Prepared {
    pub(crate) fn new(extent: [u32; 2], destination: Codes, matrix: [f64; 9]) -> Result<Self> {
        if extent.contains(&0) || matrix.iter().any(|v| !v.is_finite()) {
            return Err("invalid packed Lab conversion controls".into());
        }
        let mut split = [[0.; 4]; 6];
        for row in 0..3 {
            for column in 0..3 {
                let value = matrix[row * 3 + column];
                split[row * 2][column] = value as f32;
                split[row * 2 + 1][column] = (value - f64::from(value as f32)) as f32;
            }
        }
        Ok(Self {
            shape: [
                extent[0],
                extent[1],
                u32::from(matches!(destination, Codes::Rgb)),
                0,
            ],
            matrix: split,
        })
    }
    pub(crate) fn extent(&self) -> [u32; 2] {
        [self.shape[0], self.shape[1]]
    }
    pub(crate) fn destination(&self) -> Codes {
        if self.shape[2] == 0 {
            Codes::Lab
        } else {
            Codes::Rgb
        }
    }
}

impl crate::recipe::NodeParameters for Prepared {
    fn visit(&self, visitor: &mut impl crate::recipe::ParameterVisitor) {
        visitor.scalar(self);
    }
}

pub(crate) struct Ports {
    pub codes: Rewrite<Self, Codes>,
    params: UniformSlot<Self, Prepared>,
}

impl PreparedNode for Prepared {
    const DECLARES_SCRATCH: bool = true;
    type Ports = Ports;
    type Output = Image<Codes>;

    fn node_label(&self) -> &'static str {
        match self.destination() {
            Codes::Lab => "convert RGB codes to packed Lab",
            Codes::Rgb => "convert packed Lab to RGB codes",
        }
    }

    fn describe_ports(&self, b: &mut Builder<Ports>) -> Ports {
        b.require_extent(self.extent());
        let output = self.destination();
        let (name, input) = match output {
            Codes::Lab => ("local-contrast.lab", Codes::Rgb),
            Codes::Rgb => ("local-contrast.rgb", Codes::Lab),
        };
        Ports {
            params: b.uniform(),
            codes: b.rewrite_as(
                name,
                input,
                output,
                Fixed(self.extent()),
                SupportRule::Pointwise,
                Window::Whole,
            ),
        }
    }

    fn execute(&self, ctx: &mut Run<Ports>, ports: Ports) -> Result<Self::Output> {
        let params = ctx.upload_uniform(ports.params, self)?;
        let mut output = ctx.rewrite(ports.codes)?;
        shader::PackedLab {
            params: &params,
            destination: output.binding(),
        }
        .dispatch(ctx);
        Ok(output)
    }
}

#[cfg(test)]
#[path = "packed_lab_test.rs"]
mod tests;
