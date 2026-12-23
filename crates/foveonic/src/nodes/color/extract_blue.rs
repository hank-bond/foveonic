//! Copies the blue component of immutable RGB codes into a same-size scalar plane.

use crate::{
    graph::{
        contract::{
            Builder, CorrectedSensorBlue, Image, In, Out, PreparedNode, Run, Sensor, UniformSlot,
        },
        SupportRule, Window,
    },
    recipe::NodeParameters,
    source::Result,
};
use foveonic_engine::Geometry::Inherited;

#[derive(NodeParameters)]
pub struct Prepared(pub(crate) [u32; 2]);

pub(crate) struct Ports {
    params: UniformSlot<Self, Params>,
    pub input: In<Self, Sensor>,
    pub output: Out<Self, CorrectedSensorBlue>,
}

impl PreparedNode for Prepared {
    fn node_label(&self) -> &'static str {
        "extract blue channel"
    }
    const DECLARES_SCRATCH: bool = true;
    type Ports = Ports;
    type Output = Image<CorrectedSensorBlue>;
    fn describe_ports(&self, b: &mut Builder<Ports>) -> Ports {
        b.require_extent(self.0);
        Ports {
            params: b.uniform(),
            input: b.input(Sensor, SupportRule::Pointwise, Window::Whole),
            output: b.output("blue-channel.codes", CorrectedSensorBlue, Inherited),
        }
    }
    fn execute(&self, ctx: &mut Run<Ports>, ports: Ports) -> Result<Self::Output> {
        let input = ctx.read(ports.input);
        let [w, h] = ctx.extent;
        if ctx.extent.contains(&0) {
            return Err("blue-channel extraction input geometry mismatch".into());
        }
        let mut blue = ctx.zeroed(ports.output, "Extracted blue channel")?;
        let uniform = ctx.upload_uniform(
            ports.params,
            &Params {
                shape: [w, h, 0, 0],
            },
        )?;
        ExtractBlue {
            source: input.binding(),
            extract_params: &uniform,
            blue: blue.binding(),
        }
        .dispatch(ctx);
        Ok(blue)
    }
}
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub(super) struct Params {
    pub shape: [u32; 4],
}
crate::gpu::bindings!(color::extract_blue);

#[test]
#[ignore = "gpu"]
fn extracts_only_blue_from_each_rgb_triplet() {
    let gpu = crate::gpu::Context::test();
    let extent = [2, 1];
    let rgb = gpu
        .upload("Two RGB cells", &[1_f32, 2., 3., 4., 5., 6.])
        .unwrap();
    let blue = crate::graph::contract::check_allocation(
        gpu.executor(),
        "ExtractBlue",
        &Prepared(extent),
        extent,
        &[(&rgb, extent)],
        &[true],
    );
    assert_eq!(
        gpu.readback(blue.buffer()).unwrap(),
        bytemuck::cast_slice::<f32, u8>(&[3., 6.])
    );
}
