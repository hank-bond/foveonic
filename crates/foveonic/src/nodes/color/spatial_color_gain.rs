//! Multiplies red and blue by prepared spatial gains while preserving green.

use crate::{
    graph::{
        contract::{
            Builder, Image, NodeIdentity, PreparedNode, Run, Sensor, TableSlot, Transform,
            UniformSlot,
        },
        SupportRule::Pointwise,
        Window::Whole,
    },
    recipe::{Key, RetainedBytes, Shared},
    source::Result,
};
use foveonic_engine::Geometry::Inherited;

mod shader {
    use super::{Axis, Params};
    crate::gpu::bindings!(color::spatial_color_gain);
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    shape: [u32; 4],
    spacing: [u32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Axis {
    knot: [u32; 4],
}

pub(crate) struct Grid {
    pub extent: [u32; 2],
    pub values: Vec<f32>,
}

#[derive(Clone)]
pub(crate) struct Prepared {
    shape: [u32; 4],
    tables: Shared<f32>,
    axes: Shared<Axis>,
    inverse_spacing: [f32; 2],
    identity: bool,
}

pub(crate) struct Named {
    gain: Prepared,
    output: &'static str,
}

fn pair(v: f64) -> [f32; 2] {
    let h = v as f32;
    [h, (v - f64::from(h)) as f32]
}
impl Prepared {
    pub(crate) fn new(extent: [u32; 2], red: Grid, blue: Grid) -> Result<Self> {
        if extent.iter().any(|v| *v < 2)
            || red.extent != blue.extent
            || red.extent.iter().any(|v| *v < 2)
            || u64::from(extent[0]) * u64::from(extent[1]) > u64::from(u32::MAX) / 3
            || red.values.len() != red.extent[0] as usize * red.extent[1] as usize
            || blue.values.len() != red.values.len()
            || red
                .values
                .iter()
                .chain(&blue.values)
                .any(|v| !v.is_finite())
        {
            return Err("invalid spatial color-gain grids".into());
        }
        let spacing = f64::from(extent[0]) / f64::from(red.extent[0] - 1);
        let mut boundary = spacing;
        let mut knot = 0_u32;
        let mut start = 0_u32;
        let mut axes = Vec::with_capacity((extent[0] + extent[1]) as usize);
        for x in 0..extent[0] {
            if f64::from(x) >= boundary {
                knot += 1;
                start = x;
                boundary += spacing;
            }
            if knot + 1 >= red.extent[0] {
                return Err("spatial color-gain knot outside grid".into());
            }
            axes.push(Axis {
                knot: [knot, x - start, 0, 0],
            });
        }
        for y in 0..extent[1] {
            let q = (y as f32 / (extent[1] - 1) as f32) * (red.extent[1] - 1) as f32;
            let low = q.floor() as u32;
            let high = q.ceil() as u32;
            axes.push(Axis {
                knot: [low, high, (q - low as f32).to_bits(), 0],
            });
        }
        let mut tables = red.values;
        tables.extend(blue.values);
        Ok(Self {
            identity: tables.iter().all(|&gain| gain == 1.),
            shape: [extent[0], extent[1], red.extent[0], red.extent[1]],
            tables: tables.into(),
            axes: axes.into(),
            inverse_spacing: pair(1. / spacing),
        })
    }

    pub(crate) fn named(self, output: &'static str) -> Named {
        Named { gain: self, output }
    }

    /// Sample the existing native gain field at each pooled cell's center.
    /// Edge padding repeats the gain of the same completed sensor cell.
    pub(crate) fn on_grid(mut self, grid: crate::render::WorkingGrid) -> Result<Self> {
        if grid.native != self.shape[..2] {
            return Err("spatial color-gain working grid differs from source".into());
        }
        let coordinate = |axis: usize, pixel: u32| {
            let cell = pixel
                .saturating_sub(grid.origin[axis])
                .min(grid.logical[axis] - 1);
            let first = u64::from(cell) * u64::from(grid.scale.divisor());
            let end = (first + u64::from(grid.scale.divisor())).min(u64::from(grid.native[axis]));
            ((first + end - 1) / 2) as usize
        };
        let mut axes = Vec::with_capacity((grid.extent[0] + grid.extent[1]) as usize);
        for x in 0..grid.extent[0] {
            axes.push(self.axes[coordinate(0, x)]);
        }
        for y in 0..grid.extent[1] {
            axes.push(self.axes[self.shape[0] as usize + coordinate(1, y)]);
        }
        self.axes = axes.into();
        self.shape[..2].copy_from_slice(&grid.extent);
        Ok(self)
    }
}

impl Named {
    pub(crate) fn passes_through(&self) -> bool {
        self.gain.identity
    }
}

impl NodeIdentity for Named {
    fn node_key(&self, _: &str) -> Key {
        Key::pod(&self.gain.shape)
            .with_shared(&self.gain.tables)
            .with_shared(&self.gain.axes)
            .with(&self.gain.inverse_spacing)
    }

    fn account_node(&self, bytes: &mut RetainedBytes) -> Option<()> {
        self.gain.tables.account(bytes);
        self.gain.axes.account(bytes);
        Some(())
    }
}

pub(crate) struct Ports {
    pub image: Transform<Self, Sensor>,
    work: Option<Work>,
}

struct Work {
    params: UniformSlot<Ports, Params>,
    tables: TableSlot<Ports, f32>,
    axes: TableSlot<Ports, Axis>,
}

impl PreparedNode for Named {
    const DECLARES_SCRATCH: bool = true;
    type Ports = Ports;
    type Output = Image<Sensor>;

    fn node_label(&self) -> &'static str {
        "apply spatial color gain"
    }

    fn describe_ports(&self, b: &mut Builder<Ports>) -> Ports {
        b.require_extent([self.gain.shape[0], self.gain.shape[1]]);
        let passes_through = self.passes_through();
        Ports {
            image: b.transform(
                self.output,
                Sensor,
                Inherited,
                Pointwise,
                Whole,
                passes_through,
            ),
            work: (!passes_through).then(|| Work {
                params: b.uniform(),
                tables: b.table_slot("Spatial color gain knots", self.gain.tables.len()),
                axes: b.table_slot("Spatial color gain axes", self.gain.axes.len()),
            }),
        }
    }

    fn execute(&self, ctx: &mut Run<Ports>, ports: Ports) -> Result<Self::Output> {
        let gain = &self.gain;
        let (input, output) = match ports.image {
            Transform::Pass(pair) => return ctx.forward(pair),
            Transform::Compute { input, output } => (ctx.read(input), output),
        };
        let work = ports.work.ok_or("missing spatial gain bindings")?;
        let [hi, lo] = gain.inverse_spacing;
        let params = ctx.upload_uniform(
            work.params,
            &Params {
                shape: gain.shape,
                spacing: [hi.to_bits(), lo.to_bits(), 0, 0],
            },
        )?;
        let tables = ctx.upload_declared(work.tables, &gain.tables)?;
        let axes = ctx.upload_declared(work.axes, &gain.axes)?;
        let mut output = ctx.output(output)?;
        shader::SpatialColorGain {
            source: input.binding(),
            params: &params,
            tables: tables.binding(),
            axes: axes.binding(),
            destination: output.binding(),
        }
        .dispatch(ctx);
        Ok(output)
    }
}

#[cfg(test)]
#[path = "spatial_color_gain_test.rs"]
mod tests;
