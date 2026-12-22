//! Converts a rectangle of calibrated layers to linear RGB.
use crate::{
    color_space::ColorSpace,
    graph::{
        contract::{
            Builder, CalibratedLayers, Image, In, Linear, NodeIdentity, Out, PreparedNode, Run,
            UniformSlot,
        },
        SupportRule, Window,
    },
    nodes::sensor::calibration::ColorParams,
    recipe::{Key, RetainedBytes},
    source::Result,
};
use foveonic_engine::Geometry;

mod shader {
    use super::Params;
    crate::gpu::bindings!(color::matrix);
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    source: [u32; 4],
    origin: [u32; 4],
    matrix: [[f32; 4]; 3],
}

pub(crate) struct Prepared {
    pub params: ColorParams,
    pub rectangle: Option<[u32; 4]>,
    pub space: ColorSpace,
}

impl Prepared {
    fn geometry(&self) -> Geometry {
        self.rectangle.map_or(Geometry::Inherited, |[l, t, r, b]| {
            Geometry::Fixed([r.saturating_sub(l), b.saturating_sub(t)])
        })
    }
    pub(crate) fn set_input_bounds(&mut self, bounds: [u32; 4]) -> Result<()> {
        if let Some(rectangle) = &mut self.rectangle {
            if rectangle[0] < bounds[0]
                || rectangle[1] < bounds[1]
                || rectangle[2] > bounds[2]
                || rectangle[3] > bounds[3]
            {
                return Err("color conversion rectangle exceeds its available input".into());
            }
            *rectangle = std::array::from_fn(|i| rectangle[i] - bounds[i % 2]);
        }
        Ok(())
    }
}

impl NodeIdentity for Prepared {
    fn node_key(&self, _: &str) -> Key {
        let key = Key::pod(&self.params);
        if let Some(rectangle) = self.rectangle {
            key.with(&rectangle)
        } else {
            key
        }
    }
    fn account_node(&self, _: &mut RetainedBytes) -> Option<()> {
        Some(())
    }
}

pub(crate) struct Ports {
    params: UniformSlot<Self, Params>,
    pub input: In<Self, CalibratedLayers>,
    pub output: Out<Self, Linear>,
}
impl PreparedNode for Prepared {
    const DECLARES_SCRATCH: bool = true;
    type Ports = Ports;
    type Output = Image<Linear>;
    fn node_label(&self) -> &'static str {
        "submit color"
    }
    fn describe_ports(&self, b: &mut Builder<Ports>) -> Ports {
        let input = match self.rectangle {
            None => b.input(CalibratedLayers, SupportRule::Pointwise, Window::Whole),
            Some(rect) => b.input(CalibratedLayers, SupportRule::Fixed(rect), Window::Reads),
        };
        Ports {
            params: b.uniform(),
            input,
            output: b.output("color.rgb", Linear(self.space), self.geometry()),
        }
    }
    fn execute(&self, ctx: &mut Run<Ports>, p: Ports) -> Result<Self::Output> {
        let [w, h] = ctx.extent;
        let [left, top, right, bottom] = self.rectangle.unwrap_or([0, 0, w, h]);
        if left >= right || top >= bottom || right > w || bottom > h {
            return Err("color conversion rectangle lies outside its input".into());
        }
        let extent = self.geometry().resolve(ctx.extent);
        let mut output = ctx.output(p.output)?;
        let params = ctx.upload_uniform(
            p.params,
            &Params {
                source: [extent[0], extent[1], w, 0],
                origin: [left, top, 0, 0],
                matrix: self.params.matrix,
            },
        )?;
        shader::Main {
            input_pixels: ctx.read(p.input).binding(),
            params: &params,
            output_pixels: output.binding(),
        }
        .dispatch_over(ctx.gpu, extent);
        Ok(output)
    }
}
