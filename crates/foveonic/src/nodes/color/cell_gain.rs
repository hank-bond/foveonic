//! Applies a spatial gain per pixel or two-by-two cell with Float32 horizontal recurrence.

use super::spatial_color_gain::Grid;
use crate::gpu::shader::color::cell_gain as shader;
use crate::{
    gpu::Binding::{Read, Write},
    graph::{
        contract::{
            Builder, CorrectedSensorBlue, Image, In, NodeIdentity, Out, PreparedNode, Rewrite, Run,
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

mod layout {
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

pub(crate) enum Ports {
    Pass(Rewrite<Self, CorrectedSensorBlue>),
    Compute {
        input: In<Self, CorrectedSensorBlue>,
        output: Out<Self, CorrectedSensorBlue>,
    },
}

impl Ports {
    pub(crate) fn input(&self) -> &In<Self, CorrectedSensorBlue> {
        match self {
            Self::Pass(pair) => pair.input(),
            Self::Compute { input, .. } => input,
        }
    }

    pub(crate) fn output(&self) -> &Out<Self, CorrectedSensorBlue> {
        match self {
            Self::Pass(pair) => pair.output(),
            Self::Compute { output, .. } => output,
        }
    }
}

impl PreparedNode for Arc<Prepared> {
    type Ports = Ports;
    type Output = Image<CorrectedSensorBlue>;

    fn node_label(&self) -> &'static str {
        "apply gain to phase cells"
    }

    fn describe_ports(&self, b: &mut Builder<Ports>) -> Ports {
        let name = "shading.blue";
        if self.passes_through() {
            return Ports::Pass(b.rewrite(name, CorrectedSensorBlue, Inherited, Pointwise, Whole));
        }
        Ports::Compute {
            input: b.input(CorrectedSensorBlue, Pointwise, Whole),
            output: b.output(name, CorrectedSensorBlue, Inherited),
        }
    }

    fn execute(&self, ctx: &mut Run<Ports>, ports: Ports) -> Result<Self::Output> {
        if self.extent != ctx.extent {
            return Err("cell gain input extent mismatch".into());
        }
        let (input, output) = match ports {
            Ports::Pass(pair) => return ctx.forward(pair),
            Ports::Compute { input, output } => (ctx.read(input), output),
        };
        if input.buffer().size() != u64::from(self.extent[0]) * u64::from(self.extent[1]) * 4 {
            return Err("cell gain input extent mismatch".into());
        }

        let input = input.buffer();
        let gpu = ctx.gpu;
        let uniform = gpu.uniform(&Params {
            shape: self.shape,
            spacing: [self.spacing.to_bits(), self.scale, 0, 0],
        })?;
        let grid = gpu.upload("Cell gain knots", &self.grid)?;
        let rows = gpu.upload("Cell gain vertical interpolation", &self.rows)?;
        let segments = gpu.upload("Cell gain horizontal segments", &self.segments)?;
        let mut output = ctx.output(output)?;
        // Each invocation walks a horizontal knot interval on one row of cells.
        gpu.dispatch_profiled(
            shader::CELL_GAIN,
            &mut [
                (0, Read(input)),
                (1, Read(&uniform)),
                (2, Read(&grid)),
                (3, Read(&rows)),
                (4, Read(&segments)),
                (5, Write(output.write())),
            ],
            [(self.shape[2] - 1).div_ceil(8), self.shape[1].div_ceil(8)],
            ctx.profile,
        )?;
        Ok(output)
    }
}

#[cfg(test)]
#[path = "cell_gain_test.rs"]
mod tests;
