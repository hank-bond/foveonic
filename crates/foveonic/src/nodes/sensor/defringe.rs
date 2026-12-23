//! Reduces the color fringes that alignment leaves by matching the Merrill layers' local position and sharpness.

use super::{
    layer_differences::{self, Map},
    layer_offsets::BLOCK,
};
use crate::{
    graph::{
        contract::{
            Builder, CalibratedLayers, Image, InitialContents::Unspecified, PreparedNode, Run,
            Slot, TableSlot, Transform, UniformSlot,
        },
        SupportRule, Window,
    },
    recipe::{NodeParameters, Shared},
    render::WorkingGrid,
    source::Result,
};
use foveonic_engine::Geometry::Inherited;

mod shader {
    use super::Params;
    crate::gpu::bindings!(sensor::defringe);
}

/// Displacements are limited to this many cells along each axis.
const MAXIMUM_DISPLACEMENT: u32 = 1;
/// The interpolation reads two cells beyond a displaced position.
const INTERPOLATION_RADIUS: u32 = 2;
/// These two match the constants of the same names in the shader.
const BLUR_RADIUS: u32 = 2;
const WINDOW_RADIUS: u32 = 3;
/// Each pass reads the result of the one before.
const SUPPORT: u32 = MAXIMUM_DISPLACEMENT + INTERPOLATION_RADIUS + BLUR_RADIUS + WINDOW_RADIUS;

#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    // Working extent, then the map's columns and rows.
    source: [u32; 4],
    // Half-open image frame in working cells. Everything outside is copied.
    area: [u32; 4],
    // Native pixels per cell, then the native x and y of the first cell's center.
    sampling: [f32; 4],
    // Native position of the first block's center, one over a block's side, and
    // the largest displacement in cells along each axis.
    blocks: [f32; 4],
}

impl NodeParameters for Params {
    fn visit(&self, visitor: &mut impl crate::recipe::ParameterVisitor) {
        visitor.scalar(self);
    }
}

#[derive(Clone, Debug, NodeParameters)]
pub struct Prepared {
    params: Params,
    // Displacement along x and y and extra blur, for two layers in each block.
    differences: Shared<[f32; 4]>,
}
impl Prepared {
    /// `area` is a half-open rectangle on the stored sensor.
    pub(crate) fn new(extent: [u32; 2], area: [u32; 4], map: &Map) -> Result<Self> {
        if area[0] >= area[2]
            || area[1] >= area[3]
            || area[2] > extent[0]
            || area[3] > extent[1]
            || u64::from(extent[0]) * u64::from(extent[1]) > u64::from(u32::MAX) / 3
            || map.iter().any(|value| !value.is_finite())
        {
            return Err("invalid defringe geometry or layer differences".into());
        }
        let [x, y] = layer_differences::origin();
        let (values, _) = map.as_chunks::<{ layer_differences::VALUES }>();
        let differences: Vec<_> = values
            .iter()
            .map(|&[x, y, blur]| [x as f32, y as f32, blur as f32, 0.])
            .collect();
        Ok(Self {
            params: Params {
                source: [
                    extent[0],
                    extent[1],
                    layer_differences::COLUMNS as u32,
                    layer_differences::ROWS as u32,
                ],
                area,
                sampling: [1., 0., 0., 0.],
                blocks: [
                    x as f32,
                    y as f32,
                    1. / BLOCK as f32,
                    MAXIMUM_DISPLACEMENT as f32,
                ],
            },
            differences: differences.into(),
        })
    }

    /// Without measured differences every sample stays as it is.
    pub(crate) fn is_identity(&self) -> bool {
        self.differences.iter().all(|values| *values == [0.; 4])
    }

    /// Correct area means on a reduced grid by the same native differences.
    pub(crate) fn on_grid(mut self, grid: Option<WorkingGrid>) -> Self {
        if let Some(grid) = grid {
            let [[scale, _, x], [_, _, y]] = grid.native_mapping();
            self.params.source[..2].copy_from_slice(&grid.extent);
            self.params.area = grid.bounds(self.params.area);
            self.params.sampling = [scale as f32, x as f32, y as f32, 0.];
        }
        self
    }

    pub(crate) fn extent(&self) -> [u32; 2] {
        [self.params.source[0], self.params.source[1]]
    }
}

pub(crate) struct Ports {
    pub layers: Transform<Self, CalibratedLayers>,
    work: Option<Work>,
}

struct Work {
    moved: Slot<Ports, [f32; 3]>,
    /// What each cell's two softer layers lost, how far those layers confirm
    /// it, and which layer the cell compared them with.
    compared: Slot<Ports, [f32; 5]>,
    params: UniformSlot<Ports, Params>,
    differences: TableSlot<Ports, [f32; 4]>,
}

impl PreparedNode for Prepared {
    const DECLARES_SCRATCH: bool = true;
    type Ports = Ports;
    type Output = Image<CalibratedLayers>;

    fn node_label(&self) -> &'static str {
        "match local position and sharpness of sensor layers"
    }

    fn describe_ports(&self, b: &mut Builder<Ports>) -> Ports {
        b.require_extent(self.extent());
        let pass = self.is_identity();
        Ports {
            layers: b.transform(
                "defringe.layers",
                CalibratedLayers,
                Inherited,
                SupportRule::Halo {
                    radius: SUPPORT,
                    alignment: 1,
                },
                Window::Whole,
                pass,
            ),
            work: (!pass).then(|| Work {
                moved: b.plane("Locally moved sensor layers", Unspecified, Inherited),
                compared: b.plane(
                    "Detail lost by softer sensor layers",
                    Unspecified,
                    Inherited,
                ),
                params: b.uniform(),
                differences: b.table_slot("Layer differences", self.differences.len()),
            }),
        }
    }

    fn execute(&self, ctx: &mut Run<Ports>, ports: Ports) -> Result<Self::Output> {
        let (input, output) = match ports.layers {
            Transform::Pass(pair) => return ctx.forward(pair),
            Transform::Compute { input, output } => (ctx.read(input), output),
        };
        let work = ports.work.ok_or("missing defringe work")?;
        let p = &ctx.upload_uniform(work.params, &self.params)?;
        let differences = ctx.bind_shared(work.differences, &self.differences)?;
        let differences = differences.binding();
        let mut moved = ctx.acquire(work.moved)?.flatten();
        shader::DefringeMove {
            p,
            differences,
            input_layers: input.binding(),
            output_layers: moved.write(),
        }
        .dispatch(ctx);
        let mut compared = ctx.acquire(work.compared)?.flatten();
        shader::DefringeCompare {
            p,
            differences,
            input_layers: moved.read(),
            output_layers: compared.write(),
        }
        .dispatch(ctx);
        let mut output = ctx.output(output)?;
        shader::DefringeRestore {
            p,
            differences,
            input_layers: moved.read(),
            compared: compared.read(),
            output_layers: output.binding(),
        }
        .dispatch(ctx);
        Ok(output)
    }
}

#[cfg(test)]
#[path = "defringe_test.rs"]
mod tests;
