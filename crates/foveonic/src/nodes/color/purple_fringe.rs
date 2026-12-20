//! Corrects spatial green fringes through three immutable, brightness-preserving RGB passes.

use crate::{
    graph::{
        contract::{
            Builder, Image, In, InitialContents, NodeIdentity, Out, PreparedNode, ReadBinding, Run,
            Sensor, WriteBinding,
        },
        SupportRule, Window,
    },
    recipe::{Key, RetainedBytes, Shared},
    source::Result,
};
use foveonic_engine::Geometry::Inherited;
use std::sync::Arc;

mod shader {
    use super::Params;
    crate::gpu::bindings!(color::purple_fringe);
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    shape: [u32; 4],
    bounds: [u32; 4],
    gains: [f32; 4],
}

pub(crate) struct Prepared {
    params: Params,
    tables: Shared<f32>,
    matrix: [[f32; 2]; 9],
}

fn pair(value: f64) -> [f32; 2] {
    let high = value as f32;
    [high, (value - f64::from(high)) as f32]
}

// The horizontal and vertical passes each read one neighbour toward the centre.
const SUPPORT: u32 = 1;
// Spatial correction grows away from the optical center. The hue pass only
// activates near the outside of that weight range.
const SPATIAL_DISTANCE_SQUARED_SCALE: f64 = 1_000_000.;
const MAX_SPATIAL_WEIGHT: f32 = 0.2;
const HUE_WEIGHT_START: f32 = 0.120_000_005;
const HUE_WEIGHT_WIDTH: f32 = 0.08;

// The reference fills two mirrored half-axes. An odd final slot is unwritten.
fn spatial(extent: u32) -> Vec<f32> {
    let half = i64::from(extent / 2);
    (1 - half..=0)
        .chain(0..half)
        .map(|distance| {
            let exponent = (-(distance * distance) as f64 / SPATIAL_DISTANCE_SQUARED_SCALE) as f32;
            (1. - exponent.exp()) * MAX_SPATIAL_WEIGHT
        })
        .collect()
}

impl Prepared {
    /// Bounds use an exclusive right edge and an inclusive bottom edge.
    /// Gains and matrix project camera RGB only when evaluating the correction.
    pub(crate) fn new(
        extent: [u32; 2],
        active: [u32; 4],
        gains: [f32; 3],
        matrix: [f64; 9],
    ) -> Result<Self> {
        let [width, height] = extent;
        let [left, top, right, bottom] = active;
        if width < 2
            || height < 2
            || u64::from(width) * u64::from(height) > u64::from(u32::MAX) / 3
            || left >= right
            || top > bottom
            || right > width / 2 * 2
            || bottom >= height / 2 * 2
            || gains.iter().any(|v| !v.is_finite() || *v <= 0.)
            || matrix
                .iter()
                .any(|v| !v.is_finite() || !(*v as f32).is_finite())
        {
            return Err("invalid spatial fringe geometry, gains or matrix".into());
        }
        // Neighbor selection uses absolute coordinates against the active extent.
        // Verify the selected neighbor is owned, including rectangles at the edges.
        let middle_x = (right - left) / 2;
        let middle_y = (bottom - top) / 2;
        if (right == width && right - 1 <= middle_x) || (bottom == height - 1 && bottom <= middle_y)
        {
            return Err("spatial fringe neighbor outside image".into());
        }
        let mut horizontal = spatial(width);
        horizontal.resize(width as usize, 0.);
        let hue: Vec<f32> = horizontal
            .iter()
            .map(|v| (v - HUE_WEIGHT_START).max(0.) / HUE_WEIGHT_WIDTH)
            .collect();
        let mut vertical = spatial(height);
        vertical.resize(height as usize, 0.);
        let mut tables = horizontal;
        tables.extend(hue);
        tables.extend(vertical);
        Ok(Self {
            params: Params {
                shape: [width, height, 0, 0],
                bounds: active,
                gains: [gains[0], gains[1], gains[2], 0.],
            },
            tables: tables.into(),
            matrix: matrix.map(pair),
        })
    }

    pub(crate) fn extent(&self) -> [u32; 2] {
        [self.params.shape[0], self.params.shape[1]]
    }
}

impl NodeIdentity for Arc<Prepared> {
    fn node_key(&self, _: &str) -> Key {
        Key::pod(&self.params)
            .with_shared(&self.tables)
            .with(&self.matrix)
    }

    fn account_node(&self, bytes: &mut RetainedBytes) -> Option<()> {
        bytes.account_owner(self, |prepared, bytes| prepared.tables.account(bytes));
        Some(())
    }
}

pub(crate) struct Ports {
    pub input: In<Self, Sensor>,
    pub output: Out<Self, Sensor>,
}

impl PreparedNode for Arc<Prepared> {
    type Ports = Ports;
    type Output = Image<Sensor>;
    const LOCAL_TRACE_PASSES: Option<u32> = Some(3);

    fn node_label(&self) -> &'static str {
        "correct spatial purple fringes"
    }

    fn describe_ports(&self, b: &mut Builder<Ports>) -> Ports {
        b.require_extent(self.extent());
        let halo = SupportRule::Halo {
            radius: SUPPORT,
            alignment: 1,
        };
        Ports {
            input: b.input(Sensor, halo, Window::Whole),
            output: b.output("purple-fringe.rgb", Sensor, Inherited),
        }
    }

    fn execute(&self, ctx: &mut Run<Ports>, ports: Ports) -> Result<Self::Output> {
        let input = ctx.read(ports.input);
        let tables = ctx.upload_table("Spatial fringe axes", &self.tables)?;
        let matrix = ctx.upload_table("Spatial fringe projection", &self.matrix)?;
        let original = input.binding();
        let dispatch = |ctx: &mut Run<Ports>,
                        pass,
                        source: ReadBinding<f32>,
                        baseline: ReadBinding<f32>,
                        destination: WriteBinding<f32>|
         -> Result<()> {
            let mut params = self.params;
            params.shape[2] = pass;
            shader::PurpleFringe {
                source,
                params: &ctx.uniform(&params)?,
                tables: tables.binding(),
                matrix: matrix.binding(),
                original,
                baseline,
                destination,
            }
            .dispatch(ctx);
            Ok(())
        };
        let mut first = ctx
            .scratch_plane::<[f32; 3]>("Spatial fringe pass", InitialContents::Zeroed)?
            .flatten();
        dispatch(ctx, 0, original, original, first.write())?;
        let mut second = ctx
            .scratch_plane::<[f32; 3]>("Spatial fringe pass", InitialContents::Zeroed)?
            .flatten();
        dispatch(ctx, 1, first.read(), original, second.write())?;
        let mut output = ctx.zeroed(ports.output, "Spatial fringe pass")?;
        dispatch(ctx, 2, second.read(), first.read(), output.binding())?;
        Ok(output)
    }
}

#[cfg(test)]
#[path = "purple_fringe_test.rs"]
mod tests;
