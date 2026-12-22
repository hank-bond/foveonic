//! Applies prepared chroma-sector matrices without selecting a camera or color mode.

use crate::{
    graph::{
        contract::{Builder, Image, In, Out, PreparedNode, Run, Sensor, TableSlot, UniformSlot},
        SupportRule, Window,
    },
    recipe::{NodeParameters, Shared},
    source::Result,
};
use foveonic_engine::Geometry::Inherited;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    shape: [u32; 4],
}

mod shader {
    use super::Params;
    crate::gpu::bindings!(color::sector_color);
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Sector {
    pub matrix: [f32; 9],
    pub quadrant: u32,
    pub bin: u32,
}

#[derive(NodeParameters)]
pub struct Prepared {
    tables: Shared<f32>,
}

impl Prepared {
    pub(crate) fn new(
        chroma: [f32; 9],
        boundaries: [f32; 6],
        sectors: [Sector; 20],
    ) -> Result<Self> {
        if chroma.iter().chain(&boundaries).any(|v| !v.is_finite())
            || boundaries.windows(2).any(|v| v[0] < v[1])
            || sectors.iter().any(|s| {
                !(1..=4).contains(&s.quadrant)
                    || !(1..=5).contains(&s.bin)
                    || s.matrix.iter().any(|v| !v.is_finite())
            })
        {
            return Err("invalid chroma-sector matrices".into());
        }
        let mut tables = chroma.to_vec();
        tables.extend(boundaries);
        for sector in sectors {
            tables.extend(sector.matrix);
            tables.push(f32::from_bits(sector.quadrant));
            tables.push(f32::from_bits(sector.bin));
        }
        Ok(Self {
            tables: tables.into(),
        })
    }
}

pub(crate) struct Ports {
    params: UniformSlot<Self, Params>,
    tables: TableSlot<Self, f32>,
    pub input: In<Self, Sensor>,
    pub output: Out<Self, Sensor>,
}

impl PreparedNode for Prepared {
    const DECLARES_SCRATCH: bool = true;
    type Ports = Ports;
    type Output = Image<Sensor>;

    fn node_label(&self) -> &'static str {
        "apply chroma-sector matrices"
    }
    fn describe_ports(&self, b: &mut Builder<Ports>) -> Ports {
        Ports {
            params: b.uniform(),
            tables: b.table_slot("Prepared chroma-sector matrices", self.tables.len()),
            input: b.input(Sensor, SupportRule::Pointwise, Window::Whole),
            output: b.output("sector-color.rgb", Sensor, Inherited),
        }
    }
    fn execute(&self, ctx: &mut Run<Ports>, ports: Ports) -> Result<Self::Output> {
        let source = ctx.read(ports.input);
        if ctx.extent.contains(&0)
            || u64::from(ctx.extent[0]) * u64::from(ctx.extent[1]) > u64::from(u32::MAX) / 3
        {
            return Err("chroma-sector input geometry differs".into());
        }
        let [w, h] = ctx.extent;
        let params = ctx.upload_uniform(
            ports.params,
            &Params {
                shape: [w, h, 0, 0],
            },
        )?;
        let tables = ctx.upload_declared(ports.tables, &self.tables)?;
        let mut output = ctx.output(ports.output)?;
        shader::SectorColor {
            source: source.binding(),
            params: &params,
            tables: tables.binding(),
            destination: output.binding(),
        }
        .dispatch(ctx);
        Ok(output)
    }
}

#[cfg(test)]
#[path = "sector_color_test.rs"]
mod tests;
