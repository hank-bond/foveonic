//! Removes isolated RGB excursions using immutable five-by-five neighborhoods.

use crate::{
    graph::{
        contract::{Builder, Image, In, Out, PreparedNode, Run, Sensor, TableSlot, UniformSlot},
        SupportRule, Window,
    },
    recipe::NodeParameters,
    source::Result,
};

mod shader {
    use super::Params;
    crate::gpu::bindings!(sensor::rgb_despeckle);
}

const NATIVE_RADIUS: u32 = 2;

#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    extent: [u32; 2],
    strength: f32,
    radius: u32,
    bright_only: u32,
    pad0: u32,
    pad1: u32,
    pad2: u32,
}
impl NodeParameters for Params {
    fn visit(&self, visitor: &mut impl crate::recipe::ParameterVisitor) {
        visitor.scalar(self);
    }
}

#[derive(Clone, Debug, NodeParameters)]
pub struct Prepared {
    params: Params,
    noise: [f32; 9],
    projection: [[f32; 2]; 18],
}
impl Prepared {
    /// This contract uses ordinary first extrema. The separate long-exposure
    /// second-extrema branch requires a different masked-neighbor contract.
    pub(crate) fn new(
        extent: [u32; 2],
        noise: [f32; 9],
        strength: f32,
        matrix: [f64; 9],
    ) -> Result<Self> {
        if extent.iter().any(|&v| v < 5)
            || u64::from(extent[0]) * u64::from(extent[1]) > u64::from(u32::MAX) / 3
            || noise.iter().any(|v| !v.is_finite())
            || !strength.is_finite()
            || strength < 0.
            || matrix.iter().any(|v| !v.is_finite())
        {
            return Err("invalid RGB despeckle controls".into());
        }
        Ok(Self {
            params: Params {
                extent,
                strength,
                radius: NATIVE_RADIUS,
                bright_only: 0,
                pad0: 0,
                pad1: 0,
                pad2: 0,
            },
            noise,
            projection: super::chroma_repair::projection(matrix)?,
        })
    }
    pub(crate) fn extent(&self) -> [u32; 2] {
        self.params.extent
    }
    /// Pooling changes independent noise and the physical neighborhood pitch.
    /// Reduced detection repairs isolated bright excursions without treating
    /// naturally darker pooled details as sensor defects.
    pub(crate) fn on_grid(mut self, grid: crate::render::WorkingGrid, energy: f64) -> Result<Self> {
        if grid.native != self.extent() || !energy.is_finite() || energy <= 0. || energy > 1. {
            return Err("invalid RGB despeckle working grid".into());
        }
        self.params.extent = grid.extent;
        self.params.radius = NATIVE_RADIUS.div_ceil(grid.scale.divisor()).max(1);
        self.params.bright_only = u32::from(grid.scale.is_reduced());
        for coefficient in &mut self.noise {
            *coefficient *= energy as f32;
        }
        Ok(self)
    }
}

pub(crate) struct Ports {
    pub input: In<Self, Sensor>,
    pub output: Out<Self, Sensor>,
    params: UniformSlot<Self, Params>,
    noise: TableSlot<Self, f32>,
    projection: TableSlot<Self, [f32; 2]>,
}

impl PreparedNode for std::sync::Arc<Prepared> {
    const DECLARES_SCRATCH: bool = true;
    type Ports = Ports;
    type Output = Image<Sensor>;

    fn node_label(&self) -> &'static str {
        "filter camera RGB speckles"
    }

    fn describe_ports(&self, builder: &mut Builder<Ports>) -> Ports {
        builder.require_extent(self.extent());
        Ports {
            params: builder.uniform(),
            noise: builder.table_slot("RGB despeckle noise", self.noise.len()),
            projection: builder.table_slot("RGB despeckle projection", self.projection.len()),
            input: builder.input(
                Sensor,
                SupportRule::Halo {
                    radius: self.params.radius,
                    alignment: 1,
                },
                Window::Whole,
            ),
            output: builder.output(
                "chroma-despeckle.rgb",
                Sensor,
                foveonic_engine::Geometry::Inherited,
            ),
        }
    }

    fn execute(&self, ctx: &mut Run<Ports>, ports: Ports) -> Result<Self::Output> {
        let mut output = ctx.output(ports.output)?;
        shader::RgbDespeckle {
            pixels: ctx.read(ports.input).binding(),
            p: &ctx.upload_uniform(ports.params, &self.params)?,
            noise: ctx.upload_declared(ports.noise, &self.noise)?.binding(),
            matrix: ctx
                .upload_declared(ports.projection, &self.projection)?
                .binding(),
            output: output.binding(),
        }
        .dispatch(ctx);
        Ok(output)
    }
}

#[cfg(test)]
#[path = "rgb_despeckle_test.rs"]
mod tests;
