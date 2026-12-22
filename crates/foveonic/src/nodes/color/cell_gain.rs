//! Applies a spatial gain per pixel or two-by-two cell with Float32 horizontal recurrence.

use super::spatial_color_gain::Grid;
use crate::{
    graph::{
        contract::{
            Builder, CorrectedSensorBlue, Image, NodeIdentity, PreparedNode, Run, TableSlot,
            Transform, UniformSlot,
        },
        SupportRule::Pointwise,
        Window::Whole,
    },
    recipe::{Key, RetainedBytes, Shared},
    source::Result,
};
use foveonic_engine::Geometry::Inherited;
use std::sync::Arc;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    shape: [u32; 4],
    spacing: [u32; 4],
}

mod shader {
    use super::Params;
    crate::gpu::bindings!(color::cell_gain);
}

pub(crate) struct Prepared {
    extent: [u32; 2],
    scale: u32,
    shape: [u32; 4],
    spacing: f32,
    identity: bool,
    grid: Shared<f32>,
    rows: Shared<[u32; 4]>,
    segments: Shared<[u32; 4]>,
}

impl Prepared {
    pub(crate) fn new(extent: [u32; 2], grid: Grid) -> Result<Self> {
        Self::prepare(extent, grid, 2)
    }

    pub(crate) fn pixels(extent: [u32; 2], grid: Grid) -> Result<Self> {
        Self::prepare(extent, grid, 1)
    }

    fn prepare(extent: [u32; 2], grid: Grid, scale: u32) -> Result<Self> {
        if extent.iter().any(|v| *v < scale * 2 || v % scale != 0)
            || grid.extent.iter().any(|v| *v < 2)
            || grid.values.len() != grid.extent[0] as usize * grid.extent[1] as usize
            || grid.values.iter().any(|v| !v.is_finite())
            || u64::from(extent[0]) * u64::from(extent[1]) > u64::from(u32::MAX)
        {
            return Err("invalid spatial cell gain geometry".into());
        }
        let cell = extent.map(|v| v / scale);
        let spacing = cell[0] as f32 / (grid.extent[0] - 1) as f32;
        let mut segments = vec![[0, 0, 0, 0]; (grid.extent[0] - 1) as usize];
        let mut knot = 0_usize;
        let mut boundary = spacing;
        for x in 0..cell[0] {
            if x as f32 >= boundary {
                knot += 1;
                boundary += spacing;
            }
            let s = segments
                .get_mut(knot)
                .ok_or("cell gain knot outside grid")?;
            if s[1] == 0 {
                s[0] = x;
            }
            s[1] = x + 1;
            s[2] = knot as u32;
        }
        let rows: Vec<_> = (0..cell[1])
            .map(|y| {
                let q = (y as f32 / (cell[1] - 1) as f32) * (grid.extent[1] - 1) as f32;
                [
                    q.floor() as u32,
                    q.ceil() as u32,
                    (q - q.floor()).to_bits(),
                    0,
                ]
            })
            .collect();
        Ok(Self {
            extent,
            scale,
            shape: [cell[0], cell[1], grid.extent[0], grid.extent[1]],
            spacing,
            identity: grid.values.iter().all(|&gain| gain == 1.),
            grid: grid.values.into(),
            rows: rows.into(),
            segments: segments.into(),
        })
    }

    pub(crate) fn passes_through(&self) -> bool {
        self.identity
    }

    fn key(&self) -> Key {
        let key = Key::pod(&self.shape)
            .with(&self.spacing)
            .with_shared(&self.grid)
            .with_shared(&self.rows)
            .with_shared(&self.segments);
        // Retain the established two-by-two key. Pixel-wise gains have a distinct layout.
        if self.scale == 2 {
            key
        } else {
            key.with(&self.scale)
        }
    }
}

impl NodeIdentity for Arc<Prepared> {
    fn node_key(&self, _: &str) -> Key {
        self.key()
    }

    fn account_node(&self, bytes: &mut RetainedBytes) -> Option<()> {
        bytes.account_owner(self, |p, bytes| {
            p.grid.account(bytes);
            p.rows.account(bytes);
            p.segments.account(bytes);
        });
        Some(())
    }
}

pub(crate) struct Ports {
    pub image: Transform<Self, CorrectedSensorBlue>,
    work: Option<Work>,
}

struct Work {
    params: UniformSlot<Ports, Params>,
    grid: TableSlot<Ports, f32>,
    rows: TableSlot<Ports, [u32; 4]>,
    segments: TableSlot<Ports, [u32; 4]>,
}

impl PreparedNode for Arc<Prepared> {
    const DECLARES_SCRATCH: bool = true;
    type Ports = Ports;
    type Output = Image<CorrectedSensorBlue>;

    fn node_label(&self) -> &'static str {
        "apply gain to phase cells"
    }

    fn describe_ports(&self, b: &mut Builder<Ports>) -> Ports {
        b.require_extent(self.extent);
        let passes_through = self.passes_through();
        Ports {
            image: b.transform(
                "shading.blue",
                CorrectedSensorBlue,
                Inherited,
                Pointwise,
                Whole,
                passes_through,
            ),
            work: (!passes_through).then(|| Work {
                params: b.uniform(),
                grid: b.table_slot("Cell gain knots", self.grid.len()),
                rows: b.table_slot("Cell gain vertical interpolation", self.rows.len()),
                segments: b.table_slot("Cell gain horizontal segments", self.segments.len()),
            }),
        }
    }

    fn execute(&self, ctx: &mut Run<Ports>, ports: Ports) -> Result<Self::Output> {
        let (input, output) = match ports.image {
            Transform::Pass(pair) => return ctx.forward(pair),
            Transform::Compute { input, output } => (ctx.read(input), output),
        };
        let work = ports.work.ok_or("missing cell gain bindings")?;
        let uniform = ctx.upload_uniform(
            work.params,
            &Params {
                shape: self.shape,
                spacing: [self.spacing.to_bits(), self.scale, 0, 0],
            },
        )?;
        let grid = ctx.upload_declared(work.grid, &self.grid)?;
        let rows = ctx.upload_declared(work.rows, &self.rows)?;
        let segments = ctx.upload_declared(work.segments, &self.segments)?;
        let mut output = ctx.output(output)?;
        // Each invocation walks a horizontal knot interval on one row of cells.
        shader::CellGain {
            source: input.binding(),
            params: &uniform,
            grid: grid.binding(),
            rows: rows.binding(),
            segments: segments.binding(),
            destination: output.binding(),
        }
        .dispatch_over(ctx.gpu, [self.shape[2] - 1, self.shape[1]]);
        Ok(output)
    }
}

#[cfg(test)]
#[path = "cell_gain_test.rs"]
mod tests;
