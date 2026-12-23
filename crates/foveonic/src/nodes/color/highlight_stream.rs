//! Executes delayed five-row highlight neutralization with explicit threshold controls.

use crate::{
    graph::{
        contract::{
            Builder, CalibratedLayers, Image, In, InitialContents::Zeroed, Out, PreparedNode, Run,
            Slot, UniformSlot,
        },
        SupportRule, Window,
    },
    recipe::{NodeParameters, ParameterVisitor},
    source::Result,
};
use foveonic_engine::Geometry::{Fixed, Inherited};

mod shader {
    use super::Params;
    crate::gpu::bindings!(color::highlight_stream);
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    size: [u32; 4],
    fix: [i32; 4],
    apriori: [i32; 4],
    scaled: [i32; 4],
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Prepared {
    pub extent: [u32; 2],
    pub fix: [i32; 3],
    pub apriori: [i32; 3],
    pub scaled: [i32; 3],
    pub bulb: bool,
}
impl Prepared {
    /// Prepare functional neutralization thresholds. The recipe supplies its
    /// calibrated saturation levels and selects exposure-dependent controls.
    pub(crate) fn new(
        extent: [u32; 2],
        neutral: [f64; 3],
        saturation: [i32; 3],
        shutter: f32,
        gain: f32,
        bulb: bool,
    ) -> Result<Self> {
        if extent.contains(&0)
            || neutral.iter().any(|v| !v.is_finite() || *v <= 0.)
            || saturation.iter().any(|v| *v <= 0)
            || !shutter.is_finite()
            || !gain.is_finite()
        {
            return Err("invalid highlight neutralization controls".into());
        }
        let minimum = (0..3)
            .map(|c| f64::from(saturation[c] + (saturation[c] >> 3)) / neutral[c])
            .fold(f64::INFINITY, f64::min);
        let apriori = neutral.map(|v| (v * minimum + 0.5) as i32);
        let total: i32 = apriori.iter().sum();
        let scaled =
            apriori.map(|v| (f64::from(v.wrapping_shl(12)) / f64::from(total) + 0.5) as i32);
        let half = *apriori.iter().min().unwrap() / 2;
        let mut fix = apriori
            .map(|v| (f64::from(v - half) * if gain >= 1. { 1.8 } else { 1.6 } + 0.5) as i32);
        if shutter > 2. {
            fix = fix.map(|v| (f64::from(v) * 0.5 + 0.5) as i32);
        } else if shutter > 1. {
            let factor = (shutter - 1.) * -0.5 + 1.;
            fix = fix.map(|v| (v as f32 * factor + 0.5) as i32);
        }
        Ok(Self {
            extent,
            fix,
            apriori,
            scaled,
            bulb,
        })
    }
}

impl NodeParameters for Prepared {
    fn visit(&self, visitor: &mut impl ParameterVisitor) {
        visitor.scalar(&self.extent);
        visitor.scalar(&self.fix);
        visitor.scalar(&self.apriori);
        visitor.scalar(&self.scaled);
        visitor.scalar(&u32::from(self.bulb));
    }
}

pub(crate) struct Ports {
    pub input: In<Self, CalibratedLayers>,
    pub output: Out<Self, CalibratedLayers>,
    history: Option<Slot<Self, u32>>,
    scratch: Slot<Self, [i32; 3]>,
    params: [UniformSlot<Self, Params>; 2],
}

impl PreparedNode for Prepared {
    const DECLARES_SCRATCH: bool = true;
    type Ports = Ports;
    type Output = Image<CalibratedLayers>;

    fn node_label(&self) -> &'static str {
        "submit streaming signed highlight neutralization"
    }

    fn describe_ports(&self, b: &mut Builder<Ports>) -> Ports {
        b.require_extent(self.extent);
        Ports {
            input: b.input(CalibratedLayers, SupportRule::Global, Window::Whole),
            output: b.output("highlight.layers", CalibratedLayers, Inherited),
            history: b.over_grid(|b, [w, h]| {
                let words = 2 * u64::from(h) + (u64::from(w) * u64::from(h)).div_ceil(32);
                Ok(b.plane(
                    "Highlight flag bits and row bounds",
                    Zeroed,
                    Fixed([words.try_into()?, 1]),
                ))
            }),
            scratch: b.plane(
                "Highlight three-row RGB",
                Zeroed,
                Fixed([self.extent[0], 3]),
            ),
            params: [b.uniform(), b.uniform()],
        }
    }

    fn execute(&self, ctx: &mut Run<Ports>, ports: Ports) -> Result<Self::Output> {
        const INITIALIZE: u32 = 0;
        const ORDERED_SWEEP: u32 = 1;
        let [w, h] = ctx.extent;
        let input = ctx.read(ports.input);
        let pad = |[r, g, b]: [i32; 3]| [r, g, b, 0];
        let mut output = ctx.zeroed(ports.output, "Highlight neutralized signed RGB")?;
        let mut history = ctx.acquire(ports.history.ok_or("missing highlight history")?)?;
        let mut scratch = ctx.acquire(ports.scratch)?.flatten();

        let [initialize, sweep] = ports.params;
        for (stage, extent, slot) in [
            (INITIALIZE, [w, h], initialize),
            (ORDERED_SWEEP, [1, 1], sweep),
        ] {
            let params = ctx.upload_uniform(
                slot,
                &Params {
                    size: [w, h, u32::from(self.bulb), stage],
                    fix: pad(self.fix),
                    apriori: pad(self.apriori),
                    scaled: pad(self.scaled),
                },
            )?;
            shader::Main {
                params: &params,
                input_rgb: input.binding(),
                rgb: output.binding(),
                history: history.write(),
                scratch: scratch.write(),
            }
            .dispatch_over(ctx.gpu, extent);
        }
        Ok(output)
    }
}

#[cfg(test)]
#[test]
#[ignore = "gpu"]
fn gpu_stream_keeps_its_stateful_output() {
    use crate::test_fixtures::{self, fixture};
    let cases = fixture!("highlight-stream.json");
    let gpu = crate::gpu::Context::test();
    let mut outputs = Vec::new();
    for case in cases.as_array().unwrap() {
        let p = Prepared {
            extent: std::array::from_fn(|i| case["extent"][i].as_u64().unwrap() as u32),
            fix: [100, 200, 50],
            apriori: [300, 400, 250],
            scaled: [1024, 2048, 1024],
            bulb: case["bulb"].as_bool().unwrap(),
        };
        let source: Vec<f32> = case["source"]
            .as_array()
            .unwrap()
            .iter()
            .map(|x| x.as_f64().unwrap() as f32)
            .collect();
        let input = gpu.upload("Highlight stream fixture", &source).unwrap();
        let output = crate::graph::contract::check_allocation(
            gpu.executor(),
            "HighlightStream",
            &p,
            p.extent,
            &[(&input, p.extent)],
            &[true],
        );
        assert_eq!(output.buffer().size(), source.len() as u64 * 4);
        let actual =
            bytemuck::cast_slice::<u8, f32>(&gpu.readback(output.buffer()).unwrap()).to_vec();
        assert_eq!(
            gpu.readback(&input).unwrap(),
            bytemuck::cast_slice::<f32, u8>(&source)
        );
        outputs.push(actual);
    }
    if test_fixtures::updating() {
        return test_fixtures::update("highlight-stream.json", |f| {
            for (case, output) in f.as_array_mut().unwrap().iter_mut().zip(&outputs) {
                case["expected"] = serde_json::json!(output);
            }
        });
    }
    for (case, output) in cases.as_array().unwrap().iter().zip(&outputs) {
        let label = format!("extent {} bulb {}", case["extent"], case["bulb"]);
        test_fixtures::assert_near(&label, output, &case["expected"], 0.);
    }
}

#[cfg(test)]
#[test]
fn actual_sd15_thresholds_match_captured_caller() {
    let p = Prepared::new(
        [2652, 1760],
        [1.; 3],
        [5491, 4362, 4556],
        0.003_01,
        0.772_003_6,
        false,
    )
    .unwrap();
    assert_eq!(p.fix, [3926; 3]);
    assert_eq!(p.apriori, [4907; 3]);
    assert_eq!(p.scaled, [1365; 3]);
}
