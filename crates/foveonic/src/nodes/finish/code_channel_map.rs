//! Mixes integral RGB codes with normalized channel weights or copies selected channels.

use crate::{
    graph::{
        contract::{
            Builder, Image, In, Out, PreparedNode, Run, TableSlot, UniformSlot, UnsignedCodeRgb,
        },
        SupportRule, Window,
    },
    recipe::{NodeParameters, ParameterVisitor},
    source::Result,
};
use foveonic_engine::Geometry::Fixed;

mod shader {
    use super::Params;
    crate::gpu::bindings!(finish::code_channel_map);
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    shape: [u32; 4],
}

pub(crate) struct Prepared {
    params: Params,
    coefficients: [[f32; 2]; 9],
}

impl Prepared {
    pub(crate) fn mix(extent: [u32; 2], mut weights: [f64; 3]) -> Result<Self> {
        if weights.iter().any(|v| !v.is_finite()) {
            return Err("invalid channel mixing weights".into());
        }
        let sum = weights.iter().sum::<f64>();
        if sum == 0. {
            weights = [1. / 3.; 3];
        } else if sum as f32 != 1. {
            weights = weights.map(|v| v / sum);
        }
        let mut prepared = Self::matrix(
            extent,
            std::array::from_fn(|i| weights[i % weights.len()]),
            true,
        )?;
        // An exact integer mean avoids a downward bias at integer ties from
        // the paired Float32 approximation of one third. Native Double sums
        // can still differ by one code at those ties.
        prepared.params.shape[3] = u32::from(weights == [1. / 3.; 3]);
        Ok(prepared)
    }

    pub(crate) fn copy_red_to_blue(extent: [u32; 2]) -> Result<Self> {
        Self::matrix(extent, [1., 0., 0., 0., 1., 0., 1., 0., 0.], false)
    }

    fn matrix(extent: [u32; 2], matrix: [f64; 9], replicate: bool) -> Result<Self> {
        if extent.contains(&0)
            || u64::from(extent[0]) * u64::from(extent[1]) > u64::from(u32::MAX) / 3
            || matrix
                .iter()
                .any(|v| !v.is_finite() || !(*v as f32).is_finite())
        {
            return Err("invalid integral channel mapping".into());
        }
        Ok(Self {
            params: Params {
                shape: [extent[0], extent[1], u32::from(replicate), 0],
            },
            coefficients: matrix.map(|v| {
                let high = v as f32;
                [high, (v - f64::from(high)) as f32]
            }),
        })
    }

    fn extent(&self) -> [u32; 2] {
        [self.params.shape[0], self.params.shape[1]]
    }
}

impl NodeParameters for Prepared {
    fn visit(&self, visitor: &mut impl ParameterVisitor) {
        visitor.scalar(&self.params);
        visitor.scalar(&self.coefficients);
    }
}

pub(crate) struct Ports {
    pub input: In<Self, UnsignedCodeRgb>,
    pub output: Out<Self, UnsignedCodeRgb>,
    params: UniformSlot<Self, Params>,
    coefficients: TableSlot<Self, [f32; 2]>,
}

impl PreparedNode for Prepared {
    const DECLARES_SCRATCH: bool = true;
    type Ports = Ports;
    type Output = Image<UnsignedCodeRgb>;

    fn node_label(&self) -> &'static str {
        "map integral color channels"
    }

    fn describe_ports(&self, b: &mut Builder<Ports>) -> Ports {
        b.require_extent(self.extent());
        Ports {
            input: b.input(UnsignedCodeRgb, SupportRule::Pointwise, Window::Whole),
            output: b.output("channel-map.rgb", UnsignedCodeRgb, Fixed(self.extent())),
            params: b.uniform(),
            coefficients: b.table_slot(
                "Integral channel mixing coefficients",
                self.coefficients.len(),
            ),
        }
    }

    fn execute(&self, ctx: &mut Run<Ports>, ports: Ports) -> Result<Self::Output> {
        let input = ctx.read(ports.input);
        let uniform = ctx.upload_uniform(ports.params, &self.params)?;
        let weights = ctx.upload_declared(ports.coefficients, &self.coefficients)?;
        let mut output = ctx.output(ports.output)?;
        shader::CodeChannelMap {
            source: input.binding(),
            p: &uniform,
            weights: weights.binding(),
            output: output.binding(),
        }
        .dispatch(ctx);
        Ok(output)
    }
}

#[cfg(test)]
#[path = "code_channel_map_test.rs"]
mod tests;
