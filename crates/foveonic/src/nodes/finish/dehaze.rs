//! Estimates dark-channel haze and applies bounded correction in recipe-supplied camera RGB.

pub(crate) const ANALYSIS_OUTPUT: &str = "dehaze.analysis";

use crate::{
    color_space::{ColorSpace, TiffColorSpace},
    gpu::{Context, ReadGuard},
    graph::{
        contract::{
            Builder, DehazeAnalysis, Image, In, InitialContents::Zeroed, Linear, Out, PreparedNode,
            ReadBinding, Run, Scratch, Slot, Uniform, UniformSlot, WriteBinding,
        },
        SupportRule::{Global, Pointwise},
        Window::Whole,
    },
    recipe::{Key, NodeParameters, ParameterVisitor},
    render::ProcessingQuality,
    source::Result,
};
use foveonic_engine::Geometry::{Fixed, Inherited};
use serde::{Deserialize, Serialize};

mod correction {
    use super::{Basis, Params};
    crate::gpu::bindings!(finish::dehaze);
}
mod analysis {
    use super::{Basis, Estimate};
    crate::gpu::bindings!(finish::dehaze_estimate);
    crate::gpu::bindings!(finish::dehaze_minimum);
}

const RESULT_ROWS: u32 = 2;
pub(crate) const ANALYSIS_BYTES: u64 = RESULT_ROWS as u64 * size_of::<[f32; 4]>() as u64;
const ESTIMATE_PARTITIONS: u32 = 16;
const HISTOGRAM_BINS: u32 = 256;
// Each histogram workgroup lane clears and flushes one bin and reads one column,
// so a workgroup covers HISTOGRAM_BINS columns and HISTOGRAM_ROWS rows.
const HISTOGRAM_ROWS: u32 = 16;
const EXPANDED_MINIMUM_RADIUS: u32 = 16;

fn tail_partitions(shape: [u32; 2]) -> u32 {
    (u64::from(shape[0]) * u64::from(shape[1]))
        .div_ceil(65536)
        .next_power_of_two()
        .clamp(u64::from(ESTIMATE_PARTITIONS), 256) as u32
}

/// Manual shadow colors use normalized linear sRGB, independently of display encoding.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Controls {
    pub amount: f32,
    pub shadow: Option<[f32; 3]>,
}
impl Default for Controls {
    fn default() -> Self {
        Self {
            amount: 0.,
            shadow: Some([0.5; 3]),
        }
    }
}
impl Controls {
    pub fn validate(self) -> Result<()> {
        if !self.amount.is_finite() || !(-100. ..=100.).contains(&self.amount) {
            return Err("Dehaze amount must be between -100 and 100".into());
        }
        if self.shadow.is_some_and(|rgb| {
            rgb.iter()
                .any(|v| !v.is_finite() || !(0. ..=1.).contains(v))
                || rgb.iter().all(|v| *v == 0.)
        }) {
            return Err("Dehaze shadow tone must be a nonzero normalized linear RGB color".into());
        }
        Ok(())
    }
}

/// White-normalized camera coordinates supplied by the photographic recipe.
/// Storage colors remain linear sRGB. Pixel processing uses the camera basis.
#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct Basis {
    to_camera: [[f32; 4]; 3],
    from_camera: [[f32; 4]; 3],
    to_srgb: [[f32; 4]; 3],
    from_srgb: [[f32; 4]; 3],
    luma: [f32; 4],
}
impl Basis {
    pub fn new(space: ColorSpace, camera: [f64; 9], luma: [f32; 3]) -> Result<Self> {
        let inverse = crate::color_space::inverse(camera);
        let white: [f64; 3] = std::array::from_fn(|r| inverse[r * 3..r * 3 + 3].iter().sum());
        if camera.iter().chain(inverse.iter()).any(|v| !v.is_finite())
            || white.iter().any(|v| !v.is_finite() || *v <= 0.)
            || luma.iter().any(|v| !v.is_finite() || *v < 0.)
            || (luma.iter().sum::<f32>() - 1.).abs() > 1e-5
        {
            return Err("invalid Dehaze camera basis".into());
        }
        // Camera calibration can include ISO gain. Normalize its neutral white
        // so histogram thresholds and manual colors share the same signal scale.
        let camera = std::array::from_fn(|i| camera[i] * white[i % 3]);
        let inverse = crate::color_space::inverse(camera);
        let padded = |m: [f64; 9]| {
            std::array::from_fn(|r| {
                [
                    m[r * 3] as f32,
                    m[r * 3 + 1] as f32,
                    m[r * 3 + 2] as f32,
                    0.,
                ]
            })
        };
        let product = |a: [[f32; 4]; 3], b: [[f32; 4]; 3]| {
            std::array::from_fn(|r| {
                std::array::from_fn(|c| {
                    if c == 3 {
                        0.
                    } else {
                        (0..3).map(|k| a[r][k] * b[k][c]).sum()
                    }
                })
            })
        };
        let from_camera = padded(camera);
        let to_camera = padded(inverse);
        let to_srgb = product(TiffColorSpace::Srgb.transform(space), from_camera);
        let from_srgb = product(
            to_camera,
            TiffColorSpace::from(space).transform(ColorSpace::Srgb),
        );
        let basis = Self {
            to_camera,
            from_camera,
            to_srgb,
            from_srgb,
            luma: [luma[0], luma[1], luma[2], 0.],
        };
        if bytemuck::cast_slice::<Self, f32>(&[basis])
            .iter()
            .any(|v| !v.is_finite())
        {
            return Err("unrepresentable Dehaze camera basis".into());
        }
        Ok(basis)
    }
    pub fn monochrome() -> Self {
        Self::new(
            ColorSpace::Srgb,
            [1., 0., 0., 0., 1., 0., 0., 0., 1.],
            [0.2126, 0.7152, 0.0722],
        )
        .unwrap()
    }
    pub fn key(self) -> Key {
        Key::pod(&self)
    }
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct Estimate {
    shape: [u32; 4],
    region: [u32; 4],
    selection: [u32; 4],
    // Partition count, Quality tail averaging, reserved.
    partitions: [u32; 4],
    normalization: [f32; 4],
    basis: Basis,
}
impl Estimate {
    pub fn new(
        extent: [u32; 2],
        basis: Basis,
        white: f32,
        mono: bool,
        crop: [u32; 4],
        quality: ProcessingQuality,
    ) -> Self {
        let width = (crop[2] - crop[0]).max(1);
        let height = (crop[3] - crop[1]).max(1);
        let step = width.max(height).div_ceil(512).max(1);
        let virtual_shape = [width.div_ceil(step), height.div_ceil(step)];
        let virtual_radius = virtual_shape[0].min(virtual_shape[1]).min(64) / 4;
        let virtual_count = u64::from(virtual_shape[0]) * u64::from(virtual_shape[1]);
        let virtual_candidates = (virtual_count / 1000).clamp(100, 1000);
        let ([w, h], radius, candidates) = match quality {
            ProcessingQuality::Speed => (virtual_shape, virtual_radius, virtual_candidates as u32),
            ProcessingQuality::Quality => {
                let radius = virtual_radius * step;
                let count = u64::from(width) * u64::from(height);
                let eligible = u64::from(width.saturating_sub(2 * radius))
                    * u64::from(height.saturating_sub(2 * radius));
                // Preserve the overview's selected fraction when every working sample participates.
                let candidates = (virtual_candidates * count)
                    .div_ceil(virtual_count)
                    .min(eligible);
                ([width, height], radius, candidates as u32)
            }
        };
        Self {
            shape: [extent[0], extent[1], w, h],
            region: [crop[0], crop[1], width, height],
            selection: [radius, 16384, candidates, u32::from(mono)],
            partitions: [
                if quality == ProcessingQuality::Quality {
                    tail_partitions([w, h])
                } else {
                    ESTIMATE_PARTITIONS
                },
                u32::from(quality == ProcessingQuality::Quality),
                0,
                0,
            ],
            normalization: [1. / white, 0., 0., 0.],
            basis,
        }
    }
    pub fn patch(
        extent: [u32; 2],
        basis: Basis,
        white: f32,
        mono: bool,
        pixel: [u32; 2],
        crop: [u32; 4],
    ) -> Self {
        let mut region = [0; 4];
        for axis in 0..2 {
            let size = (crop[axis + 2] - crop[axis]).min(133);
            region[axis] = pixel[axis]
                .saturating_sub(size / 2)
                .clamp(crop[axis], crop[axis + 2] - size);
            region[axis + 2] = region[axis] + size;
        }
        let mut params = Self::new(
            extent,
            basis,
            white,
            mono,
            region,
            ProcessingQuality::Quality,
        );
        params.selection[1] = 65535;
        params.partitions[0] = ESTIMATE_PARTITIONS;
        params.partitions[1] = 0;
        params
    }
    fn analysis_extent(self) -> [u32; 2] {
        [self.shape[2], self.shape[3]]
    }

    fn heap_extent(self) -> [u32; 2] {
        let partitions = self.partitions[0];
        if self.partitions[1] != 0 {
            // Each tail bin stores a count and a two-word sum per channel.
            [HISTOGRAM_BINS * 2, partitions]
        } else {
            [self.selection[2].max(1), partitions + 1]
        }
    }

    pub fn estimates_color(self) -> bool {
        self.normalization[1] == 0.
    }
    pub fn with_color_estimation(mut self, enabled: bool) -> Self {
        self.normalization[1] = f32::from(!enabled);
        self
    }
    #[cfg(test)]
    pub fn key(self) -> Key {
        Key::pod(&self)
    }
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct Params {
    shape: [u32; 4],
    /// Signed amount, code white, reserved.
    values: [f32; 4],
    manual: [f32; 4],
    basis: Basis,
}
impl Params {
    pub fn new(extent: [u32; 2], basis: Basis, white: f32, mono: bool, controls: Controls) -> Self {
        let mut manual = [0.; 4];
        if let Some(rgb) = controls.shadow {
            manual[..3].copy_from_slice(&rgb);
            manual[3] = 1.;
        }
        Self {
            shape: [extent[0], extent[1], u32::from(mono), 0],
            values: [controls.amount / 100., white, 0., 0.],
            manual,
            basis,
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Analysis {
    pub params: Estimate,
    pub space: ColorSpace,
}
impl NodeParameters for Analysis {
    fn visit(&self, v: &mut impl ParameterVisitor) {
        v.scalar(&self.params);
    }
}
pub(crate) struct AnalysisPorts {
    params: UniformSlot<Self, Estimate>,
    work: EstimateWork<Self>,
    pub input: In<Self, Linear>,
    pub output: Out<Self, DehazeAnalysis>,
}
impl PreparedNode for Analysis {
    const DECLARES_SCRATCH: bool = true;
    type Ports = AnalysisPorts;
    type Output = Image<DehazeAnalysis>;
    fn node_label(&self) -> &'static str {
        "estimate haze color"
    }
    fn describe_ports(&self, b: &mut Builder<AnalysisPorts>) -> AnalysisPorts {
        let [w, h, ..] = self.params.shape;
        b.require_extent([w, h]);
        AnalysisPorts {
            params: b.uniform(),
            work: EstimateWork::declare(b, self.params),
            input: b.input(Linear(self.space), Global, Whole),
            output: b.output(ANALYSIS_OUTPUT, DehazeAnalysis, Inherited),
        }
    }
    fn execute(&self, ctx: &mut Run<AnalysisPorts>, ports: AnalysisPorts) -> Result<Self::Output> {
        let mut output = ctx.zeroed(ports.output, "Dehaze estimate")?;
        let src = ctx.read(ports.input).binding();
        let p = ctx.upload_uniform(ports.params, &self.params)?;
        ports
            .work
            .estimate(ctx, src, self.params, &p, output.binding())?;
        Ok(output)
    }
}

/// The picker runs the same analysis directly on a held image.
pub(crate) fn pick(gpu: &Context, input: ReadBinding<f32>, p: Estimate) -> Result<ReadGuard> {
    let extent = p.analysis_extent();
    let mut b = Builder::kernel(extent);
    let work = EstimateWork::declare(&mut b, p);
    let mut copies = Vec::new();
    let ctx = Run::kernel(gpu, extent, &mut copies);
    let mut output = ctx.acquire(b.plane("Dehaze estimate", Zeroed, Fixed([RESULT_ROWS, 1])))?;
    work.estimate(
        &ctx,
        input,
        p,
        &ctx.upload_uniform(b.uniform(), &p)?,
        output.write(),
    )?;
    Ok(output.into_buffer())
}

enum EstimateWork<P> {
    Brightness(Slot<P, u32>),
    Color(ColorWork<P>),
}

impl<P> EstimateWork<P> {
    fn declare(b: &mut Builder<P>, params: Estimate) -> Self {
        if params.estimates_color() {
            let radius = params.selection[0];
            let expanded = (radius > EXPANDED_MINIMUM_RADIUS).then_some(radius);
            Self::Color(ColorWork::declare(b, params, expanded))
        } else {
            Self::Brightness(b.plane(
                "Dehaze brightness histogram",
                Zeroed,
                Fixed([HISTOGRAM_BINS, 3]),
            ))
        }
    }

    fn estimate(
        self,
        ctx: &Run<P>,
        src: ReadBinding<f32>,
        params: Estimate,
        p: &Uniform<Estimate>,
        result: WriteBinding<[f32; 4]>,
    ) -> Result<()> {
        let mut histogram = match self {
            Self::Color(work) => return work.estimate(ctx, src, params, p, result),
            Self::Brightness(slot) => ctx.acquire(slot)?,
        };
        let gpu = ctx.gpu;
        let [w, h] = params.analysis_extent();
        analysis::DehazeBrightnessHistogram {
            src,
            p,
            brightness_counts: histogram.write(),
        }
        .dispatch_over(gpu, [w, h.div_ceil(HISTOGRAM_ROWS)]);
        analysis::DehazeBrightnessEstimate {
            p,
            result,
            brightness_counts: histogram.read(),
        }
        .dispatch_groups(gpu, [1, 1]);
        Ok(())
    }
}

struct ColorWork<P> {
    pixels: Slot<P, [u32; 4]>,
    minimum: Minimum<P>,
    heaps: Slot<P, [u32; 4]>,
    histograms: Slot<P, [u32; 4]>,
    counts: Option<Slot<P, u32>>,
}

impl<P> ColorWork<P> {
    fn declare(b: &mut Builder<P>, params: Estimate, expanded_radius: Option<u32>) -> Self {
        let partitions = params.partitions[0];
        let extent = params.analysis_extent();
        Self {
            pixels: b.plane("Dehaze analysis pixels", Zeroed, Fixed(extent)),
            minimum: Minimum::declare(b, extent, expanded_radius),
            heaps: b.plane(
                "haze candidate selection",
                Zeroed,
                Fixed(params.heap_extent()),
            ),
            histograms: b.plane(
                "haze partial histograms",
                Zeroed,
                Fixed([HISTOGRAM_BINS, partitions]),
            ),
            counts: (params.partitions[1] == 0)
                .then(|| b.plane("haze candidate counts", Zeroed, Fixed([partitions, 1]))),
        }
    }

    fn estimate(
        self,
        ctx: &Run<P>,
        src: ReadBinding<f32>,
        params: Estimate,
        p: &Uniform<Estimate>,
        result: WriteBinding<[f32; 4]>,
    ) -> Result<()> {
        let gpu = ctx.gpu;
        let extent = params.analysis_extent();
        let pixels = prepare_analysis_pixels(gpu, src, extent, p, ctx.acquire(self.pixels)?);
        let pixels = pixels.read();
        let dark = self.minimum.run(ctx, pixels, extent, p)?;
        let partitions = params.partitions[0];
        let mut heaps = ctx.acquire(self.heaps)?;
        let mut histograms = ctx.acquire(self.histograms)?;
        if let Some(counts) = self.counts {
            let mut counts = ctx.acquire(counts)?;
            analysis::DehazePartition {
                p,
                pixels,
                dark: dark.read(),
                partial_heap: heaps.write(),
                partial_hist: histograms.write(),
                partial_count: counts.write(),
            }
            .dispatch_groups(gpu, [partitions, 1]);
            analysis::DehazeMerge {
                p,
                pixels,
                result,
                partial_heap: heaps.write(),
                partial_hist: histograms.read(),
                partial_count: counts.read(),
            }
            .dispatch_groups(gpu, [1, 1]);
        } else {
            analysis::DehazeTailPartition {
                p,
                pixels,
                dark: dark.read(),
                partial_heap: heaps.write(),
                partial_hist: histograms.write(),
            }
            .dispatch_groups(gpu, [partitions, 1]);
            analysis::DehazeTailMerge {
                p,
                result,
                partial_heap: heaps.read(),
                partial_hist: histograms.read(),
            }
            .dispatch_groups(gpu, [1, 1]);
        }
        Ok(())
    }
}

fn prepare_analysis_pixels(
    gpu: &Context,
    src: ReadBinding<f32>,
    extent: [u32; 2],
    p: &Uniform<Estimate>,
    mut pixels: Scratch<[u32; 4]>,
) -> Scratch<[u32; 4]> {
    analysis::DehazePrepare {
        src,
        p,
        pixels: pixels.write(),
    }
    .dispatch_over(gpu, extent);
    pixels
}

struct Minimum<P> {
    dark: Slot<P, u32>,
    horizontal: Slot<P, u32>,
    steps: Vec<(u32, UniformSlot<P, [u32; 4]>)>,
}

impl<P> Minimum<P> {
    fn declare(b: &mut Builder<P>, extent: [u32; 2], expanded_radius: Option<u32>) -> Self {
        let mut steps = Vec::new();
        if let Some(radius) = expanded_radius {
            let mut covered = radius.min(1);
            steps.push((covered, b.uniform()));
            // Expanding by d <= 2r+1 covers every sample through r+d without gaps.
            while covered < radius {
                let offset = covered
                    .saturating_mul(2)
                    .saturating_add(1)
                    .min(radius - covered);
                steps.push((offset, b.uniform()));
                covered += offset;
            }
        }
        Self {
            dark: b.plane("Dehaze neighborhood minimum", Zeroed, Fixed(extent)),
            horizontal: b.plane("Dehaze horizontal minimum", Zeroed, Fixed(extent)),
            steps,
        }
    }
    fn run(
        self,
        ctx: &Run<P>,
        pixels: ReadBinding<[u32; 4]>,
        extent: [u32; 2],
        p: &Uniform<Estimate>,
    ) -> Result<Scratch<u32>> {
        let gpu = ctx.gpu;
        let mut dark = ctx.acquire(self.dark)?;
        let mut horizontal = ctx.acquire(self.horizontal)?;
        let mut steps = self
            .steps
            .into_iter()
            .map(|(offset, slot)| ctx.upload_uniform(slot, &[extent[0], extent[1], offset, 0]));
        if let Some(first) = steps.next() {
            analysis::DehazeMinimumPrepare {
                p: &first?,
                pixels,
                output: dark.write(),
            }
            .dispatch_over(gpu, extent);
            for step in steps {
                analysis::DehazeMinimumExpand {
                    p: &step?,
                    previous: dark.read(),
                    output: horizontal.write(),
                }
                .dispatch_over(gpu, extent);
                std::mem::swap(&mut dark, &mut horizontal);
            }
        } else {
            analysis::DehazeHorizontal {
                p,
                pixels,
                horizontal: horizontal.write(),
            }
            .dispatch_over(gpu, extent);
            analysis::DehazeVertical {
                p,
                horizontal: horizontal.read(),
                dark: dark.write(),
            }
            .dispatch_over(gpu, extent);
        }
        Ok(dark)
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Correction {
    pub params: Params,
    pub space: ColorSpace,
}
impl NodeParameters for Correction {
    fn visit(&self, v: &mut impl ParameterVisitor) {
        v.scalar(&self.params);
    }
}
pub(crate) struct CorrectionPorts {
    params: UniformSlot<Self, Params>,
    pub rgb: In<Self, Linear>,
    pub analysis: In<Self, DehazeAnalysis>,
    pub output: Out<Self, Linear>,
}
impl PreparedNode for Correction {
    const DECLARES_SCRATCH: bool = true;
    type Ports = CorrectionPorts;
    type Output = Image<Linear>;
    fn node_label(&self) -> &'static str {
        "Dehaze"
    }
    fn describe_ports(&self, b: &mut Builder<CorrectionPorts>) -> CorrectionPorts {
        let [w, h, ..] = self.params.shape;
        b.require_extent([w, h]);
        CorrectionPorts {
            params: b.uniform(),
            rgb: b.input(Linear(self.space), Pointwise, Whole),
            analysis: b.input(DehazeAnalysis, Global, Whole),
            output: b.output("dehaze.rgb", Linear(self.space), Inherited),
        }
    }
    fn execute(
        &self,
        ctx: &mut Run<CorrectionPorts>,
        ports: CorrectionPorts,
    ) -> Result<Self::Output> {
        let p = &ctx.upload_uniform(ports.params, &self.params)?;
        let mut output = ctx.output(ports.output)?;
        correction::DehazeApply {
            src: ctx.read(ports.rgb).binding(),
            p,
            analysis: ctx.read(ports.analysis).binding(),
            dst: output.binding(),
        }
        .dispatch(ctx);
        Ok(output)
    }
}

#[cfg(test)]
#[path = "dehaze_test.rs"]
mod tests;
