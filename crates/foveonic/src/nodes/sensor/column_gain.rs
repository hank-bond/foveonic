//! Applies per-column affine gains while preserving triplet or six-channel sensor storage.

use super::Cells;
use crate::{
    graph::{
        contract::{Builder, Image, In, Out, PreparedNode, Run, TableSlot, UniformSlot},
        SupportRule, Window,
    },
    recipe::{NodeParameters, Shared},
    source::Result,
};
use foveonic_engine::Geometry::Inherited;

mod shader {
    use super::Params;
    crate::gpu::bindings!(sensor::column_gain);
}

impl NodeParameters for Params {
    fn visit(&self, visitor: &mut impl crate::recipe::ParameterVisitor) {
        visitor.scalar(self);
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    shape: [u32; 4],
    controls: [f32; 4],
}

#[derive(Clone, Debug, NodeParameters)]
pub struct Prepared {
    params: Params,
    gains: Shared<f32>,
}

impl Prepared {
    /// Gains are interleaved by physical column, then the six packed channels.
    pub(crate) fn new(extent: [u32; 2], offset: u32, gains: Vec<f32>) -> Result<Self> {
        Self::prepare(extent, offset, gains, false)
    }

    pub(crate) fn triplets(extent: [u32; 2], offset: u32, gains: Vec<f32>) -> Result<Self> {
        Self::prepare(extent, offset, gains, true)
    }

    fn prepare(extent: [u32; 2], offset: u32, gains: Vec<f32>, triplets: bool) -> Result<Self> {
        let components = if triplets { 3 } else { 6 };
        if extent.contains(&0)
            || offset > 65535
            || gains.len() != extent[0] as usize * components
            || gains.iter().any(|v| !v.is_finite())
        {
            return Err("invalid column-gain geometry or coefficients".into());
        }
        Ok(Self {
            params: Params {
                shape: [extent[0], extent[1], if triplets { 3 } else { 0 }, 0],
                controls: [offset as f32, 0., 0., 0.],
            },
            gains: gains.into(),
        })
    }

    fn extent(&self) -> [u32; 2] {
        [self.params.shape[0], self.params.shape[1]]
    }

    fn is_triplets(&self) -> bool {
        self.params.shape[2] == 3
    }
}

pub(crate) struct Ports {
    pub input: In<Self, Cells>,
    pub output: Out<Self, Cells>,
    params: UniformSlot<Self, Params>,
    gains: TableSlot<Self, f32>,
}

impl PreparedNode for Prepared {
    const DECLARES_SCRATCH: bool = true;
    type Ports = Ports;
    type Output = Image<Cells>;

    fn node_label(&self) -> &'static str {
        "correct packed sensor columns"
    }

    fn describe_ports(&self, b: &mut Builder<Ports>) -> Ports {
        b.require_extent(self.extent());
        let triplets = self.is_triplets();
        let name = if triplets {
            "column-gain.layers"
        } else {
            "column-gain.phase-cells"
        };
        Ports {
            input: b.input(Cells { triplets }, SupportRule::Pointwise, Window::Whole),
            output: b.output(name, Cells { triplets }, Inherited),
            params: b.uniform(),
            gains: b.table_slot("Column gain coefficients", self.gains.len()),
        }
    }

    fn execute(&self, ctx: &mut Run<Ports>, ports: Ports) -> Result<Self::Output> {
        let input = ctx.read(ports.input);
        let mut output = ctx.output(ports.output)?;
        let gains = ctx.upload_declared(ports.gains, &self.gains)?;
        shader::ColumnGain {
            source: input.binding(),
            p: &ctx.upload_uniform(ports.params, &self.params)?,
            gains: gains.binding(),
            destination: output.binding(),
        }
        .dispatch(ctx);
        Ok(output)
    }
}

#[cfg(test)]
#[path = "column_gain_test.rs"]
mod tests;
