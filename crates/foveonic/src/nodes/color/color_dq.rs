//! Builds reference-derived ColorDQ lookup tables with an explicitly selected gain.
//!
//! Table construction is adapted from Foveonic's ColorDQ generator. Automatic gain selection in the reference depends on its noise setup.

use crate::{
    color_space::ColorSpace,
    graph::{
        contract::{
            Builder, Image, In, Linear, NodeIdentity, Out, PreparedNode, Run, TableSlot,
            UniformSlot,
        },
        SupportRule, Window,
    },
    recipe::{Key, RetainedBytes, Shared},
    source::Result,
};
use foveonic_engine::Geometry::Inherited;

mod shader {
    use super::Params;
    crate::gpu::bindings!(color::color_dq);
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    source: [u32; 4],
}

pub(crate) struct Prepared {
    space: ColorSpace,
    values: Shared<i32>,
}

impl Prepared {
    fn period(&self) -> u32 {
        (self.values.len() / 3) as u32
    }
}

impl NodeIdentity for Prepared {
    fn node_key(&self, _: &str) -> Key {
        Key::pod(&self.period()).with_shared(&self.values)
    }

    fn account_node(&self, bytes: &mut RetainedBytes) -> Option<()> {
        self.values.account(bytes);
        Some(())
    }
}

pub(crate) struct Ports {
    params: UniformSlot<Self, Params>,
    lookup: TableSlot<Self, i32>,
    pub input: In<Self, Linear>,
    pub output: Out<Self, Linear>,
}

impl PreparedNode for Prepared {
    const DECLARES_SCRATCH: bool = true;
    type Ports = Ports;
    type Output = Image<Linear>;

    fn node_label(&self) -> &'static str {
        "submit ColorDQ"
    }

    fn describe_ports(&self, builder: &mut Builder<Ports>) -> Ports {
        Ports {
            params: builder.uniform(),
            lookup: builder.table_slot("ColorDQ lookup", self.values.len()),
            input: builder.input(Linear(self.space), SupportRule::Pointwise, Window::Whole),
            output: builder.output("color-dq.rgb", Linear(self.space), Inherited),
        }
    }

    fn execute(&self, ctx: &mut Run<Ports>, ports: Ports) -> Result<Self::Output> {
        let [width, height] = ctx.extent;
        let mut output = ctx.output(ports.output)?;
        let lookup = ctx.upload_declared(ports.lookup, &self.values)?;
        shader::Main {
            input_pixels: ctx.read(ports.input).binding(),
            table: lookup.binding(),
            params: &ctx.upload_uniform(
                ports.params,
                &Params {
                    source: [width, height, self.period(), 0],
                },
            )?,
            output_pixels: output.binding(),
        }
        .dispatch(ctx);
        Ok(output)
    }
}

pub(crate) fn prepare(space: ColorSpace, amplitudes: [f64; 3], gain: f32) -> Result<Prepared> {
    let amplitude = amplitudes.map(|v| v * f64::from(gain));
    if amplitude
        .iter()
        .any(|v| !v.is_finite() || *v <= 0. || *v > 256.)
    {
        return Err("ColorDQ amplitudes must be positive and at most 256 codes".into());
    }
    let tanh_slope = 0.8;
    let window_period_angle = f64::from_bits(0x40192425aee631f9);
    let window_cutoff_angle = f64::from_bits(0x400921ff2e48e8a7);
    let maximum = amplitude
        .iter()
        .map(|v| v / tanh_slope)
        .fold(0_f64, f64::max);
    let scale = 0.25 / maximum;
    let span = (window_period_angle / scale) as usize;
    let period = [512, 1024, 2048, 4096, 8192]
        .into_iter()
        .find(|p| *p >= span)
        .unwrap_or(8192);
    let mut values = vec![0_i32; period * 3];
    for i in 0..period / 2 {
        let angle = scale * i as f64;
        let window = if angle < window_cutoff_angle {
            (angle.cos() + 1.) * 0.5
        } else {
            0.
        };
        for c in 0..3 {
            let curved = (tanh_slope * i as f64 / amplitude[c]).tanh();
            values[i * 3 + c] = (amplitude[c] * window * curved + 0.5) as i32;
        }
    }
    for i in 1..period / 2 {
        for c in 0..3 {
            values[(period - i) * 3 + c] = -values[i * 3 + c];
        }
    }
    for c in 0..3 {
        values[period / 2 * 3 + c] = values[(period / 2 + 1) * 3 + c];
    }
    Ok(Prepared {
        space,
        values: values.into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lookup_is_signed_and_periodic() {
        let amplitudes = [8., 12., 16.];
        let lookup = |gain| prepare(ColorSpace::Srgb, amplitudes, gain);
        let table = lookup(1.).unwrap();
        let period = table.period() as usize;
        assert!(period.is_power_of_two());
        for i in 1..period / 2 {
            for c in 0..3 {
                assert_eq!(table.values[i * 3 + c], -table.values[(period - i) * 3 + c]);
            }
        }
        assert!(prepare(ColorSpace::Srgb, [0., 8., 8.], 1.).is_err());
        assert_eq!(
            lookup(2.).unwrap().values,
            prepare(ColorSpace::Srgb, [16., 24., 32.], 1.)
                .unwrap()
                .values
        );
        for gain in [0., -1., f32::NAN, f32::INFINITY, 100.] {
            assert!(lookup(gain).is_err());
        }
    }

    #[test]
    fn key_shares_the_lookup_and_preserves_its_bytes() {
        let lookup = |gain| prepare(ColorSpace::Srgb, [8., 12., 16.], gain).unwrap();
        let prepared = lookup(1.);
        let key = prepared.node_key("color-dq.rgb");
        assert_eq!(key, Key::pod(&512u32).slice(&prepared.values));
        assert_eq!(key, lookup(1.).node_key("color-dq.rgb"));
        assert_ne!(key, lookup(0.5).node_key("color-dq.rgb"));
        let mut retained = RetainedBytes::default();
        prepared.account_node(&mut retained).unwrap();
        key.account(&mut retained);
        assert_eq!(retained.payload_bytes(), 512 * 3 * 4 + 4);
    }

    #[test]
    #[ignore = "gpu"]
    fn shader_color_dq_matches_signed_lookup_math() {
        let gpu = crate::gpu::Context::test();
        let table = prepare(ColorSpace::Srgb, [8., 12., 16.], 1.).unwrap();
        let pixels = [
            [0_f32, 0., 0.],
            [16., 16., 16.],
            [16., -2., 0.],
            [-20., -40., 60.],
            [1000., 1800., 2000.],
            [-0.5, 0.5, 10.5],
        ]
        .concat();
        let input = gpu.upload("ColorDQ input", &pixels).unwrap();
        let output = crate::graph::contract::check_allocation(
            gpu.executor(),
            "ColorDq",
            &table,
            [3, 2],
            &[(&input, [3, 2])],
            &[true],
        );
        let bytes = gpu.readback(output.buffer()).unwrap();
        assert_eq!(bytes.len(), 3 * 2 * 12);
        let result = bytemuck::cast_slice::<u8, f32>(&bytes);
        let mask = table.period() as i32 - 1;
        for (actual, original) in result
            .as_chunks::<3>()
            .0
            .iter()
            .zip(pixels.as_chunks::<3>().0)
        {
            let residual: [i32; 3] = std::array::from_fn(|c| {
                let n = (original[c] + 0.5).floor() as i32;
                n - table.values[(n & mask) as usize * 3 + c]
            });
            let mean = (residual[0] + 2 * residual[1] + residual[2]) >> 2;
            for c in 0..3 {
                assert_eq!(
                    actual[c],
                    original[c]
                        - table.values[((residual[c] - mean) & mask) as usize * 3 + c] as f32
                );
            }
        }
    }
}
