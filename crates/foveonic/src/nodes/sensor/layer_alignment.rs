//! Moves the middle and bottom Merrill layers onto the top layer along measured center-to-corner curves.

use super::layer_offsets::{self, Offsets};
use crate::{
    graph::{
        contract::{Builder, CalibratedLayers, Image, PreparedNode, Run, Transform, UniformSlot},
        SupportRule, Window,
    },
    recipe::NodeParameters,
    render::WorkingGrid,
    source::Result,
};

mod shader {
    use super::Params;
    crate::gpu::bindings!(sensor::layer_alignment);
}

/// Displacements are limited to this many cells along each axis.
pub(super) const MAXIMUM_OFFSET: u32 = 2;
/// The four-sample interpolation reads two cells beyond a displaced position.
const SUPPORT: u32 = MAXIMUM_OFFSET + 2;

#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    // Working extent, then two unused words.
    source: [u32; 4],
    // Half-open image frame in working cells. Everything outside is copied.
    area: [u32; 4],
    // Native pixels per cell, then the native x and y of the first cell's center.
    sampling: [f32; 4],
    // Photograph center in native pixels, then one over half its diagonal.
    frame: [f32; 4],
    // Linear and cubic radial terms and the center displacement along x and y.
    curves: [[f32; 4]; 2],
    // Radius each curve was measured to, the width of the fade beyond it, and
    // the largest displacement in cells.
    limits: [f32; 4],
}
impl NodeParameters for Params {
    fn visit(&self, visitor: &mut impl crate::recipe::ParameterVisitor) {
        visitor.scalar(self);
    }
}

#[derive(Clone, Debug, NodeParameters)]
pub struct Prepared {
    params: Params,
}
impl Prepared {
    /// `area` and `window` are half-open rectangles on the stored sensor.
    pub(crate) fn new(
        extent: [u32; 2],
        area: [u32; 4],
        window: [u32; 4],
        offsets: Offsets,
    ) -> Result<Self> {
        let inside =
            |r: [u32; 4]| r[0] < r[2] && r[1] < r[3] && r[2] <= extent[0] && r[3] <= extent[1];
        if !inside(area)
            || !inside(window)
            || u64::from(extent[0]) * u64::from(extent[1]) > u64::from(u32::MAX) / 3
            || bytemuck::cast::<_, layer_offsets::Values>(offsets)
                .iter()
                .any(|value| !value.is_finite())
        {
            return Err("invalid layer alignment geometry or offsets".into());
        }
        let (center, radius) = layer_offsets::frame(window);
        Ok(Self {
            params: Params {
                source: [extent[0], extent[1], 0, 0],
                area,
                sampling: [1., 0., 0., 0.],
                frame: [center[0] as f32, center[1] as f32, (1. / radius) as f32, 0.],
                curves: offsets.0.map(|curve| {
                    [
                        curve.radial[0] as f32,
                        curve.radial[1] as f32,
                        curve.center[0] as f32,
                        curve.center[1] as f32,
                    ]
                }),
                limits: [
                    offsets.0[0].reach as f32,
                    offsets.0[1].reach as f32,
                    layer_offsets::FADE as f32,
                    MAXIMUM_OFFSET as f32,
                ],
            },
        })
    }

    /// Align area means on a reduced grid by the same native displacement.
    pub(crate) fn on_grid(mut self, grid: Option<WorkingGrid>) -> Self {
        if let Some(grid) = grid {
            let [[scale, _, x], [_, _, y]] = grid.native_mapping();
            self.params.source[..2].copy_from_slice(&grid.extent);
            self.params.area = grid.bounds(self.params.area);
            self.params.sampling = [scale as f32, x as f32, y as f32, 0.];
        }
        self
    }

    /// Without measured offsets every sample stays where it is.
    pub(crate) fn is_identity(&self) -> bool {
        self.params.curves == [[0.; 4]; 2]
    }

    pub(crate) fn extent(&self) -> [u32; 2] {
        [self.params.source[0], self.params.source[1]]
    }
}

pub(crate) struct Ports {
    pub layers: Transform<Self, CalibratedLayers>,
    params: Option<UniformSlot<Self, Params>>,
}

impl PreparedNode for Prepared {
    const DECLARES_SCRATCH: bool = true;
    type Ports = Ports;
    type Output = Image<CalibratedLayers>;

    fn node_label(&self) -> &'static str {
        "align lower sensor layers with the top layer"
    }

    fn describe_ports(&self, b: &mut Builder<Ports>) -> Ports {
        b.require_extent(self.extent());
        let pass = self.is_identity();
        Ports {
            layers: b.transform(
                "aligned.layers",
                CalibratedLayers,
                foveonic_engine::Geometry::Inherited,
                SupportRule::Halo {
                    radius: SUPPORT,
                    alignment: 1,
                },
                Window::Whole,
                pass,
            ),
            params: (!pass).then(|| b.uniform()),
        }
    }

    fn execute(&self, ctx: &mut Run<Ports>, ports: Ports) -> Result<Self::Output> {
        let (input, output) = match ports.layers {
            Transform::Pass(pair) => return ctx.forward(pair),
            Transform::Compute { input, output } => (ctx.read(input), output),
        };
        let params = ports.params.ok_or("missing layer alignment parameters")?;
        let mut output = ctx.output(output)?;
        shader::LayerAlignment {
            p: &ctx.upload_uniform(params, &self.params)?,
            input_layers: input.binding(),
            output_layers: output.binding(),
        }
        .dispatch(ctx);
        Ok(output)
    }
}

#[cfg(test)]
#[path = "layer_alignment_test.rs"]
mod tests;
