//! Transfers a known scalar brightness edit between two linear RGB representations.

use super::linear_basis::DngSamples;
use crate::{
    color_space::ColorSpace,
    graph::{
        contract::{Builder, Image, In, Linear, Out, PreparedNode, Run, UniformSlot},
        SupportRule, Window,
    },
    source::Result,
};
use foveonic_engine::Geometry::Inherited;

mod shader {
    crate::gpu::bindings!(finish::linear_gain);
}

pub(crate) struct Prepared {
    pub samples: DngSamples,
    pub space: ColorSpace,
}

/// `after` must be `before` multiplied by a per-pixel scalar in the same RGB basis.
pub(crate) struct Ports {
    pub source: In<Self, DngSamples>,
    pub before: In<Self, Linear>,
    pub after: In<Self, Linear>,
    pub output: Out<Self, DngSamples>,
    shape: UniformSlot<Self, [u32; 4]>,
}

impl crate::recipe::NodeParameters for Prepared {
    fn visit(&self, _: &mut impl crate::recipe::ParameterVisitor) {}
}

impl PreparedNode for Prepared {
    const DECLARES_SCRATCH: bool = true;
    type Ports = Ports;
    type Output = Image<DngSamples>;

    fn node_label(&self) -> &'static str {
        "bake linear brightness edits"
    }

    fn describe_ports(&self, b: &mut Builder<Ports>) -> Ports {
        Ports {
            shape: b.uniform(),
            source: b.input(self.samples, SupportRule::Pointwise, Window::Whole),
            before: b.input(Linear(self.space), SupportRule::Pointwise, Window::Whole),
            after: b.input(Linear(self.space), SupportRule::Pointwise, Window::Whole),
            output: b.output("dng.linear-edits", self.samples, Inherited),
        }
    }

    fn execute(&self, ctx: &mut Run<Ports>, ports: Ports) -> Result<Self::Output> {
        let [w, h] = ctx.extent;
        let mut output = ctx.output(ports.output)?;
        shader::TransferLinearGain {
            source: ctx.read(ports.source).binding(),
            before: ctx.read(ports.before).binding(),
            after: ctx.read(ports.after).binding(),
            shape: &ctx.upload_uniform(ports.shape, &[w, h, 0, 0])?,
            output: output.binding(),
        }
        .dispatch(ctx);
        Ok(output)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::{
        contract::{check_allocation, run_for_test, InputGrid},
        DataType,
    };

    #[test]
    fn gain_transfer_requires_three_matching_grids() {
        let extent = [5, 3];
        let node = Prepared {
            samples: DngSamples::new(DataType::LinearRgb(ColorSpace::AdobeRgb)).unwrap(),
            space: ColorSpace::Srgb,
        };
        for swapped in 0..3 {
            let result = node.bind(extent, &|_| true, &|slot| InputGrid {
                planned: extent,
                stored: if slot == swapped { [3, 5] } else { extent },
                bytes: 180,
            });
            assert!(result.is_err());
        }
    }

    #[test]
    #[ignore = "gpu"]
    fn gain_transfer_preserves_signed_samples_and_handles_zero_luminance() {
        let gpu = crate::gpu::Context::test();
        let source = [
            [-5_f32, 10., 20.],
            [100., 200., 300.],
            [0., -50., 0.],
            [2., 3., 4.],
            [5000., -200., 100.],
        ];
        let before = [
            [-1_f32, 1., 0.],
            [1e-8, 1e-7, -3e-6],
            [0., 0., -200.],
            [0.; 3],
            [9000., 10., 50.],
        ];
        let gains = [2_f32, 0.125, 4., 1., 0.];
        let after: Vec<[f32; 3]> = before
            .iter()
            .zip(gains)
            .map(|(v, g)| v.map(|v| v * g))
            .collect();
        let input = gpu.upload("Signed DNG source", &source).unwrap();
        let reference = gpu.upload("Unedited reference", &before).unwrap();
        let edited = gpu.upload("Scalar-edited reference", &after).unwrap();
        let node = Prepared {
            samples: DngSamples::new(DataType::LinearCodeRgb).unwrap(),
            space: ColorSpace::Srgb,
        };
        let extent = [5, 1];
        let inputs = [&input, &reference, &edited];
        let result = check_allocation(
            gpu.executor(),
            "TransferLinearGain",
            &node,
            extent,
            &inputs.map(|input| (input, extent)),
            &[true],
        );
        let bytes = gpu.readback(result.buffer()).unwrap();
        let values: &[[f32; 3]] = bytemuck::cast_slice(&bytes);
        for i in 0..5 {
            for c in 0..3 {
                let expected = source[i][c] * gains[i];
                assert!((values[i][c] - expected).abs() < 0.00001 + expected.abs() * 0.000002);
            }
        }
        assert_eq!(
            gpu.readback(&input).unwrap(),
            bytemuck::cast_slice::<[f32; 3], u8>(&source)
        );
        assert!(run_for_test(
            gpu.executor(),
            "TransferLinearGain",
            &node,
            [4, 1],
            &inputs,
            &mut Default::default(),
        )
        .is_err());
    }
}
