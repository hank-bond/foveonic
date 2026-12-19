//! Converts a byte mask into a binary floating image for inspection.

use crate::{
    graph::{
        contract::{Builder, Image, In, Mask, Out, PreparedNode, Run, SensorMask},
        SupportRule, Window,
    },
    recipe::{NodeParameters, ParameterVisitor},
    source::Result,
};
use foveonic_engine::Geometry::Inherited;

mod shader {
    use super::Params;
    crate::gpu::bindings!(finish::mask_image);
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    shape: [u32; 4],
}

pub(crate) struct Prepared {
    params: Params,
    output: &'static str,
}

impl Prepared {
    pub(crate) fn new(extent: [u32; 2], output: &'static str) -> Result<Self> {
        if extent.contains(&0) || u64::from(extent[0]) * u64::from(extent[1]) > u64::from(u32::MAX)
        {
            return Err("invalid mask image extent".into());
        }
        Ok(Self {
            params: Params {
                shape: [extent[0], extent[1], 0, 0],
            },
            output,
        })
    }
}

impl NodeParameters for Prepared {
    fn visit(&self, visitor: &mut impl ParameterVisitor) {
        visitor.scalar(&self.params);
    }
}

pub(crate) struct Ports {
    pub input: In<Self, Mask>,
    pub output: Out<Self, SensorMask>,
}

impl PreparedNode for Prepared {
    type Ports = Ports;
    type Output = Image<SensorMask>;
    const LOCAL_TRACE_PASSES: Option<u32> = Some(1);

    fn node_label(&self) -> &'static str {
        "display byte mask"
    }

    fn describe_ports(&self, b: &mut Builder<Ports>) -> Ports {
        Ports {
            input: b.input(Mask, SupportRule::Pointwise, Window::Whole),
            output: b.output(self.output, SensorMask, Inherited),
        }
    }

    fn execute(&self, ctx: &mut Run<Ports>, ports: Ports) -> Result<Self::Output> {
        let input = ctx.read(ports.input);
        if self.params.shape[..2] != ctx.extent || !input.matches_grid(Mask, ctx.extent) {
            return Err("mask image geometry mismatch".into());
        }
        let params = ctx.uniform(&self.params)?;
        let mut output = ctx.output(ports.output)?;
        shader::MaskImage {
            source: input.binding(),
            params: &params,
            destination: output.binding(),
        }
        .dispatch(ctx);
        Ok(output)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        gpu::Context,
        graph::{contract::run_for_test, Operation, RenderNode},
        nodes::sensor::byte_mask,
        recipe::Key,
    };

    #[test]
    fn inspection_inherits_the_packed_grid_and_returns_floats() {
        let extent = [13, 5];
        let op = Operation::from(Prepared::new(extent, "inspection").unwrap());
        let ports = op.ports();
        let port = &ports.outputs[0];
        assert_eq!(port.name, "inspection");
        assert_eq!(ports.inputs[0].byte_len(extent).unwrap().exact(), Some(80));
        assert_eq!(port.geometry, Inherited);
        assert_eq!(port.data.byte_len(extent).unwrap().exact(), Some(260));
        assert_eq!(op.key(port.name), Key::pod(&[13_u32, 5, 0, 0]));
        let input = &op.region_requirements().inputs[0];
        assert_eq!(input.support_rule, SupportRule::Pointwise);
        assert_eq!(input.window, Window::Whole);
    }

    #[test]
    #[ignore = "gpu"]
    fn each_pixel_shows_whether_its_own_byte_is_set() {
        let gpu = Context::test();
        // A width that is not a whole number of words.
        let extent = [13, 5];
        let values: Vec<u32> = (0..13 * 5).map(|i| (i % 3) * 7).collect();
        let input = gpu
            .upload("Byte mask", &byte_mask::pack(&values, extent))
            .unwrap();
        let output = run_for_test(
            gpu.executor(),
            "MaskImage",
            &Prepared::new(extent, "inspection").unwrap(),
            extent,
            &[&input],
            &mut Default::default(),
        )
        .unwrap();
        let expected: Vec<f32> = values.iter().map(|v| f32::from(*v != 0)).collect();
        assert_eq!(
            gpu.readback(output.buffer()).unwrap(),
            bytemuck::cast_slice::<f32, u8>(&expected)
        );
    }
}
