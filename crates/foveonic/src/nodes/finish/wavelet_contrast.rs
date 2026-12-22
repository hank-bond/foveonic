//! Adjusts packed-Lab lightness through scale-aware lifting levels and bounded detail gains.
mod shader {
    use super::Params;
    crate::gpu::bindings!(finish::wavelet_contrast);
}
use crate::{
    graph::{
        contract::{
            Builder, Image, In, InitialContents::Unspecified, Out, PreparedNode, Run, Slot,
            TableSlot, UniformSlot,
        },
        SupportRule, Window,
    },
    nodes::color::packed_lab::Codes,
    recipe::NodeParameters,
    source::Result,
};
use foveonic_engine::Geometry::Fixed;
use std::sync::Arc;

const LEVELS: u32 = 6;
const TRANSFORM_DIVISOR: u32 = 1 << LEVELS;
#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    shape: [u32; 4],
    crop: [u32; 4],
    controls: [f32; 4],
    levels: [u32; 4],
}
#[derive(Clone, Copy, Debug)]
pub(crate) struct BandControl {
    pub gain: f32,
    pub limit: f32,
    pub slope: f32,
}
#[derive(Clone, Debug)]
pub struct Prepared {
    params: Params,
    gains: [[f32; 4]; 6],
    kernel: [f32; 9],
}
impl Prepared {
    /// Padded dimensions retain the crop's original phase. Each dimension must be
    /// divisible by64. The first packed component is lightness in unsigned16 codes.
    pub(crate) fn new(
        extent: [u32; 2],
        padded: [u32; 2],
        crop: [u32; 4],
        bands: [BandControl; 6],
        mut kernel: [f32; 9],
        bound: f32,
    ) -> Result<Self> {
        let [w, h] = extent;
        let [pw, ph] = padded;
        let [left, top, right, bottom] = crop;
        if w == 0
            || h == 0
            || pw < w
            || ph < h
            || pw % TRANSFORM_DIVISOR != 0
            || ph % TRANSFORM_DIVISOR != 0
            || left >= right
            || top >= bottom
            || right > w
            || bottom > h
            || u64::from(pw) * u64::from(ph) > u64::from(u32::MAX) / 3
            || kernel.iter().any(|v| !v.is_finite())
            || bands.iter().any(|b| {
                ![b.gain, b.limit, b.slope].iter().all(|v| v.is_finite())
                    || !(1. ..=10.).contains(&b.gain)
                    || b.limit < 0.
                    || b.slope < 0.
            })
            || !(0. ..=1.).contains(&bound)
        {
            return Err("invalid six-level wavelet contrast controls".into());
        }
        // The reference mutates a shared kernel in every lowest-band worker. Normalize
        // one owned copy for deterministic processing, including level6's oscillation.
        let sum = kernel.iter().fold(0_f32, |sum, v| sum + v);
        if sum > 0. && sum != 1. {
            kernel = kernel.map(|v| v / sum);
        }
        let inverse = 1_f64 / f64::from(std::f32::consts::SQRT_2);
        let high = inverse as f32;
        Ok(Self {
            params: Params {
                shape: [pw, ph, w, h],
                levels: [LEVELS, 0, 0, 0],
                crop,
                controls: [
                    bound,
                    std::f32::consts::SQRT_2,
                    high,
                    (inverse - f64::from(high)) as f32,
                ],
            },
            gains: bands.map(|b| [b.gain, b.limit, b.slope, 0.]),
            kernel,
        })
    }
    /// Preserve native band support when pixels represent pooled sensor cells.
    pub(crate) fn on_sensor_scale(mut self, divisor: u32) -> Result<Self> {
        if !divisor.is_power_of_two() {
            return Err("invalid wavelet sensor scale".into());
        }
        self.params.levels[0] = LEVELS.saturating_sub(divisor.ilog2());
        for band in &mut self.gains {
            band[1] /= divisor as f32;
        }
        Ok(self)
    }
    pub(crate) fn extent(&self) -> [u32; 2] {
        [self.params.shape[2], self.params.shape[3]]
    }
    /// A level-l coefficient reads 2^(l+1) - 2 samples each side through the
    /// forward 5/3 lifting, the coarsest band adds a 3x3 kernel of 2^L, and the
    /// inverse reaches as far as the forward transform.
    pub(crate) fn support(&self) -> u32 {
        let coarsest = 1 << self.params.levels[0];
        5 * coarsest - 4
    }
    /// Levels keep the transform's global phase.
    pub(crate) fn alignment(&self) -> u32 {
        TRANSFORM_DIVISOR
    }
    /// Preserve global lifting phase and physical-edge padding in a cropped plane.
    pub(crate) fn on_region(mut self, rect: [u32; 4]) -> Result<Self> {
        let [left, top, right, bottom] = rect;
        let [pw, ph, w, h] = self.params.shape;
        if left >= right
            || top >= bottom
            || right > w
            || bottom > h
            || left % TRANSFORM_DIVISOR != 0
            || top % TRANSFORM_DIVISOR != 0
        {
            return Err("unaligned wavelet preview region".into());
        }
        let extent = [right - left, bottom - top];
        self.params.shape = [
            if right == w {
                pw - left
            } else {
                right.div_ceil(TRANSFORM_DIVISOR) * TRANSFORM_DIVISOR - left
            },
            if bottom == h {
                ph - top
            } else {
                bottom.div_ceil(TRANSFORM_DIVISOR) * TRANSFORM_DIVISOR - top
            },
            extent[0],
            extent[1],
        ];
        self.params.crop = [
            self.params.crop[0].saturating_sub(left).min(extent[0]),
            self.params.crop[1].saturating_sub(top).min(extent[1]),
            self.params.crop[2].saturating_sub(left).min(extent[0]),
            self.params.crop[3].saturating_sub(top).min(extent[1]),
        ];
        if self.params.crop[0] >= self.params.crop[2] || self.params.crop[1] >= self.params.crop[3]
        {
            return Err("regional wavelet crop misses active image".into());
        }
        Ok(self)
    }
}

impl NodeParameters for Prepared {
    fn visit(&self, visitor: &mut impl crate::recipe::ParameterVisitor) {
        visitor.scalar(&self.params);
        visitor.scalar(&self.gains);
        visitor.scalar(&self.kernel);
    }
}

type StepSlot = UniformSlot<Ports, [u32; 4]>;

pub(crate) struct Ports {
    pub input: In<Self, Codes>,
    pub output: Out<Self, Codes>,
    first: Slot<Self, f32>,
    second: Slot<Self, f32>,
    params: UniformSlot<Self, Params>,
    gains: TableSlot<Self, [f32; 4]>,
    kernel: TableSlot<Self, f32>,
    steps: [Option<[StepSlot; 2]>; LEVELS as usize],
}

impl PreparedNode for Arc<Prepared> {
    const DECLARES_SCRATCH: bool = true;
    type Ports = Ports;
    type Output = Image<Codes>;

    fn node_label(&self) -> &'static str {
        "apply wavelet local contrast"
    }

    fn describe_ports(&self, b: &mut Builder<Ports>) -> Ports {
        b.require_extent(self.extent());
        let [pw, ph, _, _] = self.params.shape;
        let padded = Fixed([pw, ph]);
        Ports {
            // Extraction fills the first plane. The first lift or gain fills the second.
            first: b.plane("Wavelet first plane", Unspecified, padded),
            second: b.plane("Wavelet second plane", Unspecified, padded),
            params: b.uniform(),
            gains: b.table_slot("Wavelet detail gains", self.gains.len()),
            kernel: b.table_slot("Lowest-band sharpening kernel", self.kernel.len()),
            steps: std::array::from_fn(|level| {
                (level < self.params.levels[0] as usize).then(|| [b.uniform(), b.uniform()])
            }),
            input: b.input(
                Codes::Lab,
                SupportRule::Halo {
                    radius: self.support(),
                    alignment: self.alignment(),
                },
                Window::Whole,
            ),
            output: b.output(
                "local-contrast.filtered-lab",
                Codes::Lab,
                Fixed(self.extent()),
            ),
        }
    }

    fn execute(&self, ctx: &mut Run<Ports>, ports: Ports) -> Result<Self::Output> {
        let input = ctx.read(ports.input);
        let [pw, ph, _, _] = self.params.shape;
        let mut a = ctx.acquire(ports.first)?;
        let mut b = ctx.acquire(ports.second)?;
        let p = &ctx.upload_uniform(ports.params, &self.params)?;
        let gains = ctx.upload_declared(ports.gains, &self.gains)?;
        let kernel = ctx.upload_declared(ports.kernel, &self.kernel)?;
        shader::DwtExtract {
            packed: input.binding(),
            p,
            destination: a.write(),
        }
        .dispatch_over(ctx.gpu, [pw, ph]);
        const COLUMN: u32 = 1;
        const ROW: u32 = 0;
        // Only the low/low area shrinks. The first plane keeps completed bands.
        let mut steps = Vec::with_capacity(self.params.levels[0] as usize);
        for (level, [column, row]) in ports.steps.into_iter().flatten().enumerate() {
            let width = pw >> level;
            let height = ph >> level;
            let extent = [width, height];
            let column = ctx.upload_uniform(column, &[width, height, COLUMN, 0])?;
            let row = ctx.upload_uniform(row, &[width, height, ROW, 0])?;
            shader::DwtForward {
                p,
                source: a.read(),
                destination: b.write(),
                step: &column,
            }
            .dispatch_over(ctx.gpu, extent);
            shader::DwtForward {
                p,
                source: b.read(),
                destination: a.write(),
                step: &row,
            }
            .dispatch_over(ctx.gpu, extent);
            steps.push((extent, column, row));
        }
        shader::DwtGain {
            p,
            source: a.read(),
            destination: b.write(),
            bands: gains.binding(),
            kernel: kernel.binding(),
        }
        .dispatch_over(ctx.gpu, [pw, ph]);
        // Reconstruct in reverse order with completed bands in the second plane.
        for (extent, column, row) in steps.into_iter().rev() {
            shader::DwtInverse {
                p,
                source: b.read(),
                destination: a.write(),
                step: &row,
            }
            .dispatch_over(ctx.gpu, extent);
            shader::DwtInverse {
                p,
                source: a.read(),
                destination: b.write(),
                step: &column,
            }
            .dispatch_over(ctx.gpu, extent);
        }
        drop(a);
        let mut output = ctx.output(ports.output)?;
        shader::DwtCopyback {
            packed: input.binding(),
            p,
            source: b.read(),
            destination: output.binding(),
        }
        .dispatch(ctx);
        Ok(output)
    }
}
#[cfg(test)]
#[path = "wavelet_contrast_test.rs"]
mod tests;

// Fifth-degree gain corrections in log spatial scale, one row per LCE level.
const LEVEL_POLYNOMIALS: [[f64; 6]; 7] = [
    [
        0.994647332,
        0.113350012,
        -0.032330066,
        0.00445408,
        -0.000281684,
        0.00000681,
    ],
    [
        1.099293936,
        0.358326532,
        -0.668526998,
        0.635982596,
        -0.279390474,
        0.046667511,
    ],
    [
        1.121630917,
        0.459364101,
        -0.8892682,
        0.865612984,
        -0.385829071,
        0.064953153,
    ],
    [
        1.144235149,
        0.56701199,
        -1.129763281,
        1.120466442,
        -0.505730121,
        0.085778859,
    ],
    [
        1.156549415,
        0.662350458,
        -1.403245496,
        1.473314702,
        -0.693200928,
        0.12130233,
    ],
    [
        1.167312141,
        0.717966942,
        -1.537551333,
        1.626538431,
        -0.769130554,
        0.135002203,
    ],
    [
        1.176575234,
        0.766115226,
        -1.653807682,
        1.759424184,
        -0.83512344,
        0.146938793,
    ],
];

/// Camera-independent response gains ordered from the coarsest lifting band
/// to the finest, matching the packed transform's gain pass.
pub(crate) fn level_gains(level: usize, portrait: bool) -> crate::source::Result<[f32; 6]> {
    let polynomial = *LEVEL_POLYNOMIALS
        .get(level)
        .ok_or("unsupported local contrast level")?;
    Ok(std::array::from_fn(|i| {
        let x = (2. * ((1_u32 << (i + 1)) - 1) as f64).sqrt().ln();
        let mut correction = polynomial[0];
        for (power, coefficient) in polynomial.iter().enumerate().skip(1) {
            correction = x.powf(power as f64).mul_add(*coefficient, correction);
        }
        let correction = correction as f32;
        let correction = if portrait {
            (correction - 1.).mul_add(if i < 5 { 0.9 } else { 0.5 }, 1.)
        } else {
            correction
        };
        correction.clamp(1., 10.)
    }))
}
pub(crate) fn photographic_gains() -> [f32; 6] {
    // The final reference level is a validated entry, independent of metadata.
    level_gains(6, false).expect("constant local contrast level")
}

#[cfg(test)]
mod preview_grid_tests {
    use super::*;
    #[test]
    fn small_wavelets_keep_native_band_support() {
        let p = Prepared::new(
            [128, 96],
            [128, 128],
            [0, 0, 128, 96],
            [BandControl {
                gain: 1.2,
                limit: 100.,
                slope: 0.5,
            }; 6],
            [0., 0., 0., 0., 1., 0., 0., 0., 0.],
            0.35,
        )
        .unwrap();
        for divisor in [2_u32, 4, 8, 16, 64, 1 << 31] {
            let small = p.clone().on_sensor_scale(divisor).unwrap();
            assert_eq!(
                small.params.levels[0],
                6_u32.saturating_sub(divisor.ilog2())
            );
            assert_eq!(small.gains[0], [1.2, 100. / divisor as f32, 0.5, 0.]);
            assert!(p.parameter_key() != small.parameter_key());
        }
        assert_eq!(p.params.levels[0], 6);
    }
}
