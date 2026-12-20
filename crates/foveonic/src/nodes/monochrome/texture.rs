//! Restores Fine and Coarse monochrome texture independently of noise cleanup.

use crate::{
    graph::{
        contract::{
            Builder, Image, InitialContents, Monochrome, PreparedNode, Run, Scratch, Transform,
            Unary,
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

type Ports = Unary<Monochrome>;

impl PreparedNode for Prepared {
    type Ports = Ports;
    type Output = Image<Monochrome>;

    fn node_label(&self) -> &'static str {
        "submit monochrome texture"
    }

    fn describe_ports(&self, b: &mut Builder<Ports>) -> Ports {
        Unary {
            image: b.transform(
                "mono.texture",
                Monochrome,
                Inherited,
                SupportRule::Halo {
                    radius: self.support(),
                    alignment: 1,
                },
                Window::Whole,
                self.is_identity(),
            ),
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
        let mut log = ctx.scratch_plane("Monochrome log signal", InitialContents::Unspecified)?;
        shader::MonoTextureExtract {
            src: input.binding(),
            p: &ctx.uniform(&params)?,
            dst: log.write(),
        }
        .dispatch(ctx);
        let steps = self.steps();
        let (fine_steps, coarse_steps) = steps.split_at(FINE_BOUNDARY_STEP + 1);
        let fine = blur(ctx, &log, params, fine_steps)?;
        let coarse = blur(ctx, &fine, params, coarse_steps)?;
        let mut output = ctx.output(output)?;
        shader::MonoTextureApply {
            src: input.binding(),
            p: &ctx.uniform(&params)?,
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
    input: &Scratch<f32>,
    mut params: Params,
    steps: &[f32],
) -> Result<Scratch<f32>> {
    let mut current = None;
    for &step in steps {
        params.values[2] = step;
        for axis in 0..2 {
            params.shape[3] = axis;
            let mut next =
                ctx.scratch_plane("Monochrome texture blur", InitialContents::Unspecified)?;
            shader::MonoTextureBlur {
                src: current.as_ref().unwrap_or(input).read(),
                p: &ctx.uniform(&params)?,
                dst: next.write(),
            }
            .dispatch(ctx);
            current = Some(next);
        }
    }
    Ok(current.expect("each texture band has a blur step"))
}

#[cfg(test)]
#[test]
#[ignore = "gpu"]
fn mono_texture_overwrites_recycled_planes_and_forwards_neutral_controls() {
    use crate::graph::contract::run_for_test;
    // Each scalar plane must exceed the 1 MiB recycling threshold.
    let extent = [529, 501];
    let count = (extent[0] * extent[1]) as usize;
    let gpu = crate::gpu::Gpu::new().unwrap().into_test_context();
    let device = gpu.executor();
    let _scope = device.reuse_scope();
    let dirty = gpu.upload("Dirty signal", &vec![8_f32; count]).unwrap();
    let signal = gpu.upload("Unit signal", &vec![1_f32; count]).unwrap();
    let apply = |source, controls| {
        run_for_test(
            device,
            "MonoTexture",
            &Prepared {
                controls,
                scale: 0.5,
            },
            extent,
            &[source],
            &mut Default::default(),
        )
        .unwrap()
    };
    let active = TextureControls {
        fine: 1.5,
        coarse: 0.25,
        ..Default::default()
    };
    drop(apply(&dirty, active));
    let before = device.activity();
    let output = apply(&signal, active);
    let work = device.activity().since(before);
    assert_eq!(work.dispatches, 10);
    assert_eq!(work.submissions, work.dispatches);
    assert_eq!(work.reused_bytes, signal.size() * work.dispatches);
    assert_eq!(
        gpu.readback(output.buffer()).unwrap(),
        gpu.readback(&signal).unwrap()
    );
    let before = device.activity();
    let neutral = apply(&signal, TextureControls::default());
    assert!(neutral.buffer().shares_storage(&signal));
    assert_eq!(device.activity().since(before).dispatches, 0);
}
