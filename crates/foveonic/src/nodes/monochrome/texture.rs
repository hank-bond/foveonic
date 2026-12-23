//! Restores Fine and Coarse monochrome texture independently of noise cleanup.

use crate::{
    graph::{
        contract::{
            Builder, Image, InitialContents::Unspecified, Monochrome, PreparedNode, Run, Scratch,
            Slot, Transform, UniformSlot,
        },
        SupportRule, Window,
    },
    nodes::color::texture::{FINE_BOUNDARY_STEP, NATIVE_STEPS},
    noise::TextureControls,
    source::Result,
};
use foveonic_engine::Geometry::Inherited;

mod shader {
    use super::Params;
    crate::gpu::bindings!(monochrome::texture);
}

pub(crate) struct Prepared {
    pub controls: TextureControls,
    pub scale: f32,
}

impl Prepared {
    pub(crate) fn is_identity(&self) -> bool {
        self.controls.is_neutral()
    }

    fn steps(&self) -> [f32; NATIVE_STEPS.len()] {
        std::array::from_fn(|i| {
            let size = if i <= FINE_BOUNDARY_STEP {
                self.controls.fine_size
            } else {
                self.controls.coarse_size
            };
            NATIVE_STEPS[i] as f32 * self.scale * size
        })
    }

    /// Each step blurs both axes with five taps two steps apart, interpolated
    /// between neighbouring samples.
    fn support(&self) -> u32 {
        if self.is_identity() {
            return 0;
        }
        self.steps()
            .into_iter()
            .map(|step| (2. * step).floor() as u32 + 1)
            .sum()
    }
}

impl crate::recipe::NodeParameters for Prepared {
    fn visit(&self, visitor: &mut impl crate::recipe::ParameterVisitor) {
        let c = self.controls;
        visitor.scalar(&[c.fine, c.coarse, c.fine_size, c.coarse_size, self.scale]);
    }
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    /// Width, height, reserved and blur axis.
    shape: [u32; 4],
    /// Fine amount, coarse amount, binomial step and reserved.
    values: [f32; 4],
}

pub(crate) struct Ports {
    pub image: Transform<Self, Monochrome>,
    work: Option<Work>,
}

struct Work {
    log: Slot<Ports, f32>,
    fine: Slot<Ports, f32>,
    coarse: Slot<Ports, f32>,
    params: UniformSlot<Ports, Params>,
    blur: [[UniformSlot<Ports, Params>; 2]; NATIVE_STEPS.len()],
}

impl PreparedNode for Prepared {
    const DECLARES_SCRATCH: bool = true;
    type Ports = Ports;
    type Output = Image<Monochrome>;

    fn node_label(&self) -> &'static str {
        "submit monochrome texture"
    }

    fn describe_ports(&self, b: &mut Builder<Ports>) -> Ports {
        let neutral = self.is_identity();
        Ports {
            image: b.transform(
                "mono.texture",
                Monochrome,
                Inherited,
                SupportRule::Halo {
                    radius: self.support(),
                    alignment: 1,
                },
                Window::Whole,
                neutral,
            ),
            work: (!neutral).then(|| Work {
                log: b.plane("Monochrome log signal", Unspecified, Inherited),
                fine: b.plane("Monochrome fine base", Unspecified, Inherited),
                coarse: b.plane("Monochrome coarse base", Unspecified, Inherited),
                params: b.uniform(),
                blur: NATIVE_STEPS.map(|_| [b.uniform(), b.uniform()]),
            }),
        }
    }

    fn execute(&self, ctx: &mut Run<Ports>, ports: Ports) -> Result<Self::Output> {
        if !self.scale.is_finite() || self.scale <= 0. {
            return Err("invalid monochrome texture scale".into());
        }
        let (input, output) = match ports.image {
            Transform::Pass(pair) => return ctx.forward(pair),
            Transform::Compute { input, output } => (ctx.read(input), output),
        };
        crate::noise::Controls {
            texture: self.controls,
            ..Default::default()
        }
        .validate()?;
        let [w, h] = ctx.extent;
        let params = Params {
            shape: [w, h, 0, 0],
            values: [self.controls.fine, self.controls.coarse, 0., 0.],
        };
        let work = ports.work.ok_or("missing monochrome texture bindings")?;
        let uniform = ctx.upload_uniform(work.params, &params)?;
        let mut log = ctx.acquire(work.log)?;
        shader::MonoTextureExtract {
            src: input.binding(),
            p: &uniform,
            dst: log.write(),
        }
        .dispatch(ctx);
        // Each vertical pass consumes the horizontal result before the next step.
        let mut output = ctx.output(output)?;
        let mut steps = self.steps().into_iter().zip(work.blur);
        let fine = blur(
            ctx,
            &mut output,
            params,
            &log,
            work.fine,
            steps.by_ref().take(FINE_BOUNDARY_STEP + 1),
        )?;
        let coarse = blur(ctx, &mut output, params, &fine, work.coarse, steps)?;
        shader::MonoTextureApply {
            src: input.binding(),
            p: &uniform,
            dst: output.binding(),
            log_signal: log.read(),
            fine_base: fine.read(),
            coarse_base: coarse.read(),
        }
        .dispatch(ctx);
        Ok(output)
    }
}

fn blur(
    ctx: &mut Run<Ports>,
    horizontal: &mut Image<Monochrome>,
    mut params: Params,
    input: &Scratch<f32>,
    base: Slot<Ports, f32>,
    steps: impl Iterator<Item = (f32, [UniformSlot<Ports, Params>; 2])>,
) -> Result<Scratch<f32>> {
    let mut base = ctx.acquire(base)?;
    for (i, (step, [x, y])) in steps.enumerate() {
        params.values[2] = step;
        params.shape[3] = 0;
        shader::MonoTextureBlur {
            src: if i == 0 { input.read() } else { base.read() },
            p: &ctx.upload_uniform(x, &params)?,
            dst: horizontal.binding(),
        }
        .dispatch(ctx);
        params.shape[3] = 1;
        shader::MonoTextureBlur {
            src: horizontal.read(),
            p: &ctx.upload_uniform(y, &params)?,
            dst: base.write(),
        }
        .dispatch(ctx);
    }
    Ok(base)
}

#[cfg(test)]
#[test]
#[ignore = "gpu"]
fn mono_texture_overwrites_recycled_planes_and_forwards_neutral_controls() {
    use crate::graph::contract::{check_allocation, run_for_test, test_outputs};
    // Each scalar plane must exceed the 1 MiB recycling threshold.
    let extent = [529, 501];
    let count = (extent[0] * extent[1]) as usize;
    let gpu = crate::gpu::Gpu::new().unwrap().into_test_context();
    let device = gpu.executor();
    let _scope = device.reuse_scope();
    let mut impulse = vec![8_f32; count];
    impulse[count / 2] = 16.;
    let dirty = gpu.upload("Dirty signal", &impulse).unwrap();
    let signal = gpu.upload("Unit signal", &vec![1_f32; count]).unwrap();
    let active = Prepared {
        controls: TextureControls {
            fine: 1.5,
            coarse: 0.25,
            ..Default::default()
        },
        scale: 0.5,
    };
    let apply = |source| {
        check_allocation(
            device,
            "MonoTexture",
            &active,
            extent,
            &[(source, extent)],
            &[true],
        )
    };
    let bytes = gpu.readback(apply(&dirty).buffer()).unwrap();
    let center = bytemuck::cast_slice::<u8, f32>(&bytes)[count / 2];
    // A unit impulse in log space. The half-step has taps [3, 10, 3] / 16.
    // Convolving at steps 1, 2 and 4 gives these center weights on each axis.
    let fine = (84_f32 / 256.).powi(2);
    let coarse = (5456_f32 / 65536.).powi(2);
    let expected = 16. * (0.5 * (1. - fine) - 0.75 * (fine - coarse)).exp2();
    assert!((center - expected).abs() < 0.0001);
    let before = device.activity();
    let output = apply(&signal);
    let work = device.activity().since(before);
    assert_eq!(work.dispatches, 10);
    assert_eq!(work.submissions, work.dispatches);
    assert_eq!(work.reused_bytes, signal.size() * 4);
    assert_eq!(
        gpu.readback(output.buffer()).unwrap(),
        gpu.readback(&signal).unwrap()
    );
    let before = device.activity();
    let identity = Prepared {
        controls: TextureControls::default(),
        ..active
    };
    assert_eq!(
        identity.declared_scratch_bytes(extent, &[true], &test_outputs(&identity, extent)),
        Some(0)
    );
    let neutral = run_for_test(
        device,
        "MonoTexture",
        &identity,
        extent,
        &[&signal],
        &mut Default::default(),
    )
    .unwrap();
    assert!(neutral.buffer().shares_storage(&signal));
    assert_eq!(device.activity().since(before).dispatches, 0);
}
