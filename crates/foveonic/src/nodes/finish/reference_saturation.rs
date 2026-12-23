//! Applies camera saturation after tone mapping with optional clipping protection.

use crate::{
    color_space::ColorSpace,
    graph::{
        contract::{Builder, Image, In, Mapped, Out, PreparedNode, Run, UniformSlot},
        SupportRule, Window,
    },
    nodes::sensor::calibration::ColorParams,
    recipe::{NodeParameters, ParameterVisitor},
    source::Result,
};
use foveonic_engine::Geometry::Inherited;

mod shader {
    use super::ColorParams as Params;
    crate::gpu::bindings!(finish::reference_saturation);
}

pub(crate) fn is_identity(factor: f32) -> bool {
    factor == 1.
}

pub(crate) struct Prepared {
    space: ColorSpace,
    matrix: [[f32; 4]; 3],
    protect: u32,
}

impl Prepared {
    pub(crate) fn new(space: ColorSpace, factor: f32, protect: bool) -> Self {
        // Fixed reference saturation weights are independent of the working primaries.
        let weights = [0.299, 0.587, 0.114];
        let matrix = std::array::from_fn(|row| {
            std::array::from_fn(|col| {
                if col == 3 {
                    0.
                } else {
                    (1. - factor) * weights[col] + if row == col { factor } else { 0. }
                }
            })
        });
        Self {
            space,
            matrix,
            protect: u32::from(protect && factor > 1.),
        }
    }

    #[cfg(test)]
    pub(crate) fn scale_rgb(factor: f32) -> Self {
        Self {
            space: ColorSpace::Srgb,
            protect: 0,
            matrix: [
                [factor, 0., 0., 0.],
                [0., factor, 0., 0.],
                [0., 0., factor, 0.],
            ],
        }
    }
}

impl NodeParameters for Prepared {
    fn visit(&self, visitor: &mut impl ParameterVisitor) {
        visitor.scalar(&self.matrix);
        visitor.scalar(&self.protect);
    }
}

pub(crate) struct Ports {
    params: UniformSlot<Self, ColorParams>,
    pub input: In<Self, Mapped>,
    pub output: Out<Self, Mapped>,
}

impl PreparedNode for Prepared {
    const DECLARES_SCRATCH: bool = true;
    type Ports = Ports;
    type Output = Image<Mapped>;

    fn node_label(&self) -> &'static str {
        "submit saturation"
    }

    fn describe_ports(&self, builder: &mut Builder<Ports>) -> Ports {
        Ports {
            params: builder.uniform(),
            input: builder.input(Mapped(self.space), SupportRule::Pointwise, Window::Keeps),
            output: builder.output("saturation.rgb", Mapped(self.space), Inherited),
        }
    }

    fn execute(&self, ctx: &mut Run<Ports>, ports: Ports) -> Result<Self::Output> {
        let mut output = ctx.output(ports.output)?;
        let [w, h] = ctx.extent;
        let params = ColorParams {
            source: [w, h, self.protect, 0],
            matrix: self.matrix,
        };
        shader::Main {
            input_pixels: ctx.read(ports.input).binding(),
            params: &ctx.upload_uniform(ports.params, &params)?,
            output_pixels: output.binding(),
        }
        .dispatch(ctx);
        Ok(output)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "gpu"]
    fn protected_saturation_preserves_gray() {
        let gpu = crate::gpu::Context::test();
        let extent = [5, 3];
        let input = gpu.upload("Gray", &[0.5_f32; 45]).unwrap();
        let output = crate::graph::contract::check_allocation(
            gpu.executor(),
            "Saturation",
            &Prepared::new(ColorSpace::Srgb, 2., true),
            extent,
            &[(&input, extent)],
            &[true],
        );
        let pixels = gpu.readback(output.buffer()).unwrap();
        assert!(bytemuck::cast_slice::<_, f32>(&pixels)
            .iter()
            .all(|v| (v - 0.5).abs() < 1e-6));
    }

    #[test]
    fn saturation_matrices_preserve_gray() {
        let apply = |factor, rgb: [f32; 3]| -> [f32; 3] {
            Prepared::new(ColorSpace::Srgb, factor, false)
                .matrix
                .map(|row| (0..3).map(|c| row[c] * rgb[c]).sum())
        };
        assert_eq!(apply(1., [1., 0.25, 0.5]), [1., 0.25, 0.5]);
        assert_eq!(apply(0., [1., 0., 0.]), [0.299; 3]);
        for factor in [0., 1., 2.] {
            for value in apply(factor, [0.42; 3]) {
                assert!((value - 0.42).abs() < 1e-6);
            }
        }
    }

    #[test]
    fn saturation_key_uses_the_effective_guard_and_matrix() {
        let key =
            |factor, protect| Prepared::new(ColorSpace::Srgb, factor, protect).parameter_key();
        assert_eq!(key(0.5, false), key(0.5, true));
        assert_ne!(key(1.5, false), key(1.5, true));
        assert_ne!(key(1.5, false), key(2., false));
    }
}
