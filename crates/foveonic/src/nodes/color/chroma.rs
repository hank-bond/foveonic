//! Applies signed-code chroma smoothing with caller-selected support and tapered correction tables.

use crate::{
    graph::{
        contract::{
            Builder, CalibratedLayers, Image, In, InitialContents::Zeroed, LinearCodeRgb,
            NodeIdentity, Out, PreparedNode, Run, Slot, TableSlot, UniformSlot,
        },
        SupportRule, Window,
    },
    recipe::{Key, RetainedBytes, Shared},
    source::Result,
};
use foveonic_engine::Geometry::{Fixed, Inherited};

mod shader {
    use super::Params;
    crate::gpu::bindings!(color::chroma);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Support {
    Binomial3 = 0,
    Box5 = 1,
}

const RECURSIVE: u32 = 2;
const COARSE_GROUP: u32 = 4;

#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    /// Width, height, support selector, per-channel lookup length.
    shape: [u32; 4],
    /// Brightness regularizer, common-channel right shift, preview divisor and coarse group.
    correction: [u32; 4],
    /// Horizontal alpha/beta and vertical alpha/beta in Q8.
    decay: [i32; 4],
    /// Coarse vertical alpha/beta in Q8, then reserved words.
    coarse_decay: [i32; 4],
}

pub(crate) fn correction_tables(amplitude: [f64; 3], slope: [f64; 3]) -> Result<Vec<i32>> {
    if amplitude
        .iter()
        .chain(&slope)
        .any(|v| !v.is_finite() || *v <= 0.)
    {
        return Err("invalid signed chroma parameters".into());
    }
    let frequency = 0.25
        / amplitude
            .iter()
            .zip(slope)
            .map(|(a, b)| a / b)
            .fold(0_f64, f64::max);
    // Recovered full table phase support, distinct from a rounded 2*pi.
    const TABLE_PHASE_SUPPORT: f64 = 6.2853;
    let requested = (TABLE_PHASE_SUPPORT / frequency) as usize;
    let length = [512, 1024, 2048, 4096]
        .into_iter()
        .find(|n| requested <= *n)
        .unwrap_or(8192);
    let mut tables = vec![0; length * 3];
    for c in 0..3 {
        for i in 0..length / 2 {
            let angle = frequency * i as f64;
            // The reference window cutoff is the literal 3.1416, rather than pi.
            let window = if angle < f64::from_bits(0x4009_21ff_2e48_e8a7) {
                (angle.cos() + 1.) * 0.5
            } else {
                0.
            };
            tables[c * length + i] =
                ((slope[c] * i as f64 / amplitude[c]).tanh() * amplitude[c] * window + 0.5) as i32;
        }
        for i in 1..length / 2 {
            tables[c * length + length - i] = -tables[c * length + i];
        }
        tables[c * length + length / 2] = tables[c * length + length / 2 + 1];
    }
    Ok(tables)
}

#[derive(Clone)]
pub struct Prepared<T> {
    params: Params,
    tables: Shared<i32>,
    signal: T,
}

pub(crate) type Tapered = Prepared<CalibratedLayers>;
pub(crate) type Recursive = Prepared<LinearCodeRgb>;

impl Tapered {
    pub(crate) fn new(
        extent: [u32; 2],
        amplitude: [f64; 3],
        slope: [f64; 3],
        regularizer: u32,
        shift: u32,
        support: Support,
    ) -> Result<Self> {
        Self::prepare(
            extent,
            amplitude,
            slope,
            regularizer,
            shift,
            support as u32,
            CalibratedLayers,
        )
    }
}

impl Recursive {
    pub(crate) fn new(
        extent: [u32; 2],
        amplitude: [f64; 3],
        slope: [f64; 3],
        regularizer: u32,
        shift: u32,
    ) -> Result<Self> {
        Self::prepare(
            extent,
            amplitude,
            slope,
            regularizer,
            shift,
            RECURSIVE,
            LinearCodeRgb,
        )
    }
}

impl<T> Prepared<T> {
    fn prepare(
        extent: [u32; 2],
        amplitude: [f64; 3],
        slope: [f64; 3],
        regularizer: u32,
        shift: u32,
        support: u32,
        signal: T,
    ) -> Result<Self> {
        if extent.contains(&0) || shift > 15 || regularizer > 65535 {
            return Err("invalid signed chroma parameters".into());
        }
        let tables = correction_tables(amplitude, slope)?;
        let length = tables.len() / 3;
        Ok(Self {
            params: Params {
                shape: [extent[0], extent[1], support, length as u32],
                correction: [regularizer, shift, 0, 0],
                // Each recurrence coefficient is independently rounded to Q8.
                decay: {
                    const DECAY_LENGTH: f64 = 5.;
                    let beta = (-1. / DECAY_LENGTH).exp();
                    let a = ((1. - beta) * 256. + 0.5) as i32;
                    let b = (beta * 256. + 0.5) as i32;
                    [a, 256 - a, a, b]
                },
                coarse_decay: {
                    const DECAY_LENGTH: f64 = 5.;
                    let beta = (-4. / DECAY_LENGTH).exp();
                    [
                        ((1. - beta) * 256. + 0.5) as i32,
                        (beta * 256. + 0.5) as i32,
                        0,
                        0,
                    ]
                },
            },
            tables: tables.into(),
            signal,
        })
    }
    /// Preserve filter variance in native pixels when calibrated codes are pooled.
    /// Short kernels use a three-tap working-grid approximation with the same
    /// second moment. The caller supplies lookup amplitudes in input-noise units.
    pub(crate) fn on_grid(mut self, extent: [u32; 2], divisor: u32) -> Result<Self> {
        crate::render::Scale::new(divisor)?;
        if extent.contains(&0) {
            return Err("unsupported reduced signed chroma support".into());
        }
        self.params.shape[..2].copy_from_slice(&extent);
        self.params.correction[2] = divisor;
        if self.params.shape[2] == RECURSIVE && divisor > 1 {
            let group = (COARSE_GROUP / divisor).max(1);
            self.params.correction[3] = group;
            // Each working pixel spans divisor native pixels. Retain the same
            // physical IIR decay instead of widening it with the reduced grid.
            let beta = (-f64::from(divisor) / 5.).exp();
            let a = ((1. - beta) * 256. + 0.5) as i32;
            let b = (beta * 256. + 0.5) as i32;
            self.params.decay = [a, 256 - a, a, b];
            let coarse_beta = (-f64::from(group * divisor) / 5.).exp();
            self.params.coarse_decay = [
                ((1. - coarse_beta) * 256. + 0.5) as i32,
                (coarse_beta * 256. + 0.5) as i32,
                0,
                0,
            ];
        }
        Ok(self)
    }
}

impl<T> NodeIdentity for Prepared<T> {
    fn node_key(&self, _: &str) -> Key {
        Key::pod(&self.params).with_shared(&self.tables)
    }

    fn account_node(&self, bytes: &mut RetainedBytes) -> Option<()> {
        self.tables.account(bytes);
        Some(())
    }
}

pub(crate) struct TaperedPorts {
    pub input: In<Self, CalibratedLayers>,
    pub output: Out<Self, CalibratedLayers>,
    horizontal: Slot<Self, [i32; 3]>,
    params: UniformSlot<Self, Params>,
    tables: TableSlot<Self, i32>,
}

impl PreparedNode for Tapered {
    const DECLARES_SCRATCH: bool = true;
    type Ports = TaperedPorts;
    type Output = Image<CalibratedLayers>;

    fn node_label(&self) -> &'static str {
        "submit signed chroma smoothing"
    }

    fn describe_ports(&self, b: &mut Builder<Self::Ports>) -> Self::Ports {
        b.require_extent([self.params.shape[0], self.params.shape[1]]);
        let (radius, name) = if self.params.shape[2] == Support::Binomial3 as u32 {
            (1, "chroma.small-layers")
        } else {
            (2, "chroma.layers")
        };
        let halo = SupportRule::Halo {
            radius,
            alignment: 1,
        };
        TaperedPorts {
            input: b.input(self.signal, halo, Window::Whole),
            output: b.output(name, self.signal, Inherited),
            horizontal: b.plane("Signed chroma horizontal", Zeroed, Inherited),
            params: b.uniform(),
            tables: b.table_slot("Tapered signed chroma correction", self.tables.len()),
        }
    }

    fn execute(&self, ctx: &mut Run<Self::Ports>, ports: Self::Ports) -> Result<Self::Output> {
        let source = ctx.read(ports.input);
        let mut horizontal = ctx.acquire(ports.horizontal)?.flatten();
        let mut output = ctx.zeroed(ports.output, "Signed chroma output")?;
        let params = ctx.upload_uniform(ports.params, &self.params)?;
        let tables = ctx.upload_declared(ports.tables, &self.tables)?;
        shader::Horizontal {
            source: source.binding(),
            params: &params,
            blurred: horizontal.write(),
        }
        .dispatch(ctx);
        shader::Apply {
            source: source.binding(),
            params: &params,
            blurred: horizontal.read(),
            table: tables.binding(),
            destination: output.binding(),
        }
        .dispatch(ctx);
        Ok(output)
    }
}

pub(crate) struct RecursivePorts {
    pub input: In<Self, LinearCodeRgb>,
    pub output: Out<Self, LinearCodeRgb>,
    coarse_extent: [u32; 2],
    coarse: Slot<Self, [i32; 3]>,
    horizontal: Slot<Self, [i32; 3]>,
    params: UniformSlot<Self, Params>,
    tables: TableSlot<Self, i32>,
}

impl PreparedNode for Recursive {
    const DECLARES_SCRATCH: bool = true;
    type Ports = RecursivePorts;
    type Output = Image<LinearCodeRgb>;

    fn node_label(&self) -> &'static str {
        "submit signed chroma smoothing"
    }

    fn describe_ports(&self, b: &mut Builder<Self::Ports>) -> Self::Ports {
        let [width, height, _, _] = self.params.shape;
        b.require_extent([width, height]);
        let group = match self.params.correction[3] {
            0 => COARSE_GROUP,
            group => group,
        };
        let coarse_extent = [width, height].map(|n| n.div_ceil(group));
        RecursivePorts {
            input: b.input(self.signal, SupportRule::Global, Window::Whole),
            output: b.output("chroma.rgb-codes", self.signal, Inherited),
            coarse_extent,
            coarse: b.plane("Recursive chroma coarse", Zeroed, Fixed(coarse_extent)),
            horizontal: b.plane(
                "Recursive chroma horizontal",
                Zeroed,
                Fixed([width, coarse_extent[1]]),
            ),
            params: b.uniform(),
            tables: b.table_slot("Recursive chroma lookup", self.tables.len()),
        }
    }

    fn execute(&self, ctx: &mut Run<Self::Ports>, ports: Self::Ports) -> Result<Self::Output> {
        let source = ctx.read(ports.input);
        let [coarse_width, coarse_height] = ports.coarse_extent;
        let mut coarse = ctx.acquire(ports.coarse)?.flatten();
        let mut horizontal = ctx.acquire(ports.horizontal)?.flatten();
        let mut output = ctx.zeroed(ports.output, "Recursive chroma output")?;
        let params = ctx.upload_uniform(ports.params, &self.params)?;
        let tables = ctx.upload_declared(ports.tables, &self.tables)?;
        shader::RecursiveInit {
            source: source.binding(),
            params: &params,
            blurred: coarse.write(),
        }
        .dispatch_over(ctx.gpu, [coarse_width, 1]);
        shader::RecursiveHorizontalPass {
            params: &params,
            blurred: coarse.read(),
            recursive_horizontal: horizontal.write(),
        }
        .dispatch_over(ctx.gpu, [coarse_height, 1]);
        shader::RecursiveApply {
            source: source.binding(),
            params: &params,
            table: tables.binding(),
            destination: output.binding(),
            recursive_horizontal: horizontal.read(),
        }
        .dispatch_over(ctx.gpu, [ctx.extent[0], 1]);
        Ok(output)
    }
}

#[cfg(test)]
#[path = "chroma_test.rs"]
mod tests;
