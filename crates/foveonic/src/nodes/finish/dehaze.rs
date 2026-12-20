//! Estimates dark-channel haze and applies bounded correction in recipe-supplied camera RGB.

use crate::{
    color_space::{ColorSpace, TiffColorSpace},
    gpu::{Context, ReadGuard},
    graph::{
        contract::{
            Builder, DehazeAnalysis, Image, In, InitialContents::Zeroed, Linear, Out, PreparedNode,
            ReadBinding, Run, Scratch, Uniform, WriteBinding,
        },
        SupportRule::{Global, Pointwise},
        Window::Whole,
    },
    recipe::{Key, NodeParameters, ParameterVisitor},
    render::ProcessingQuality,
    source::Result,
};
use foveonic_engine::Geometry::Inherited;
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
const BRIGHTNESS_BYTES: u64 = HISTOGRAM_BINS as u64 * 3 * 4;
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

    fn partition_bytes(self) -> u64 {
        let [w, h] = self.heap_extent();
        let heaps = u64::from(w) * u64::from(h) * 16;
        heaps + u64::from(self.partitions[0]) * (u64::from(HISTOGRAM_BINS) * 16 + 4)
    }

    fn offsets(self) -> Option<Vec<u32>> {
        let radius = self.selection[0];
        (radius > EXPANDED_MINIMUM_RADIUS).then(|| minimum_offsets(radius))
    }

    pub(crate) fn scratch_bytes(self) -> Option<u64> {
        let params = size_of::<Self>() as u64;
        if !self.estimates_color() {
            return Some(params + BRIGHTNESS_BYTES);
        }
        // One RGBA image and two scalar minima can still be in flight at selection.
        let images = crate::render::allocation::image_bytes(self.analysis_extent(), 6)?;
        let steps = self
            .offsets()
            .map_or(0, |v| v.len() * size_of::<[u32; 4]>());
        images.checked_add(params + steps as u64 + self.partition_bytes())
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
    pub input: In<Self, Linear>,
    pub output: Out<Self, DehazeAnalysis>,
}
impl PreparedNode for Analysis {
    type Ports = AnalysisPorts;
    type Output = Image<DehazeAnalysis>;
    fn node_label(&self) -> &'static str {
        "estimate haze color"
    }
    fn describe_ports(&self, b: &mut Builder<AnalysisPorts>) -> AnalysisPorts {
        let [w, h, ..] = self.params.shape;
        b.require_extent([w, h]);
        AnalysisPorts {
            input: b.input(Linear(self.space), Global, Whole),
            output: b.output("dehaze.analysis", DehazeAnalysis, Inherited),
        }
    }
    fn execute(&self, ctx: &mut Run<AnalysisPorts>, ports: AnalysisPorts) -> Result<Self::Output> {
        let mut output = ctx.zeroed(ports.output, "Dehaze estimate")?;
        estimate_into(
            ctx.gpu,
            ctx.read(ports.input).binding(),
            self.params,
            output.binding(),
        )?;
        Ok(output)
    }
}

/// The picker runs the same analysis directly on a held image.
pub(crate) fn pick(gpu: &Context, input: ReadBinding<f32>, p: Estimate) -> Result<ReadGuard> {
    let mut output = Scratch::plane(gpu, "Dehaze estimate", Zeroed, [RESULT_ROWS, 1])?;
    estimate_into(gpu, input, p, output.write())?;
    Ok(output.buffer().clone())
}

fn estimate_into(
    gpu: &Context,
    src: ReadBinding<f32>,
    params: Estimate,
    result: WriteBinding<[f32; 4]>,
) -> Result<()> {
    if params.estimates_color() {
        return estimate_color(gpu, src, params, params.offsets().as_deref(), result);
    }
    let p = &Uniform::new(gpu, &params)?;
    let mut histogram = Scratch::plane(
        gpu,
        "Dehaze brightness histogram",
        Zeroed,
        [HISTOGRAM_BINS, 3],
    )?;
    let [w, h] = params.analysis_extent();
    analysis::DehazeBrightnessHistogram {
        src,
        p,
        brightness_counts: histogram.write(),
    }
    .dispatch_groups(
        gpu,
        analysis::DehazeBrightnessHistogram::groups([w, h.div_ceil(HISTOGRAM_ROWS)]),
    );
    analysis::DehazeBrightnessEstimate {
        p,
        result,
        brightness_counts: histogram.read(),
    }
    .dispatch_groups(gpu, [1, 1]);
    Ok(())
}

fn prepare_analysis_pixels(
    gpu: &Context,
    src: ReadBinding<f32>,
    params: Estimate,
    p: &Uniform<Estimate>,
) -> Result<Scratch<[u32; 4]>> {
    let extent = params.analysis_extent();
    let mut pixels = Scratch::plane(gpu, "Dehaze analysis pixels", Zeroed, extent)?;
    analysis::DehazePrepare {
        src,
        p,
        pixels: pixels.write(),
    }
    .dispatch_groups(gpu, analysis::DehazePrepare::groups(extent));
    Ok(pixels)
}

fn estimate_color(
    gpu: &Context,
    src: ReadBinding<f32>,
    params: Estimate,
    offsets: Option<&[u32]>,
    result: WriteBinding<[f32; 4]>,
) -> Result<()> {
    let p = &Uniform::new(gpu, &params)?;
    let pixels = prepare_analysis_pixels(gpu, src, params, p)?;
    let pixels = pixels.read();
    let dark = neighborhood_minimum(gpu, pixels, params, p, offsets)?;
    let partitions = params.partitions[0];
    let mut heaps = Scratch::plane(
        gpu,
        "haze candidate selection",
        Zeroed,
        params.heap_extent(),
    )?;
    let mut histograms = Scratch::plane(
        gpu,
        "haze partial histograms",
        Zeroed,
        [HISTOGRAM_BINS, partitions],
    )?;
    let mut counts = Scratch::plane(gpu, "haze candidate counts", Zeroed, [partitions, 1])?;
    if params.partitions[1] != 0 {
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
    } else {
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
    }
    Ok(())
}

// A radius-r minimum expanded at offsets {-d, 0, d} covers every sample
// through radius r+d when d <= 2*r+1. The final step overlaps as needed.
fn minimum_offsets(radius: u32) -> Vec<u32> {
    let mut covered = radius.min(1);
    let mut offsets = vec![covered];
    while covered < radius {
        let offset = covered
            .saturating_mul(2)
            .saturating_add(1)
            .min(radius - covered);
        offsets.push(offset);
        covered += offset;
    }
    offsets
}

fn neighborhood_minimum(
    gpu: &Context,
    pixels: ReadBinding<[u32; 4]>,
    params: Estimate,
    p: &Uniform<Estimate>,
    offsets: Option<&[u32]>,
) -> Result<Scratch<u32>> {
    let extent = params.analysis_extent();
    let mut dark = Scratch::plane(gpu, "Dehaze neighborhood minimum", Zeroed, extent)?;
    let mut horizontal = Scratch::plane(gpu, "Dehaze horizontal minimum", Zeroed, extent)?;
    if let Some(offsets) = offsets {
        let step = |offset| Uniform::new(gpu, &[extent[0], extent[1], offset, 0]);
        analysis::DehazeMinimumPrepare {
            p: &step(offsets[0])?,
            pixels,
            output: dark.write(),
        }
        .dispatch_groups(gpu, analysis::DehazeMinimumPrepare::groups(extent));
        for &offset in &offsets[1..] {
            analysis::DehazeMinimumExpand {
                p: &step(offset)?,
                previous: dark.read(),
                output: horizontal.write(),
            }
            .dispatch_groups(gpu, analysis::DehazeMinimumExpand::groups(extent));
            std::mem::swap(&mut dark, &mut horizontal);
        }
    } else {
        analysis::DehazeHorizontal {
            p,
            pixels,
            horizontal: horizontal.write(),
        }
        .dispatch_groups(gpu, analysis::DehazeHorizontal::groups(extent));
        analysis::DehazeVertical {
            p,
            horizontal: horizontal.read(),
            dark: dark.write(),
        }
        .dispatch_groups(gpu, analysis::DehazeVertical::groups(extent));
    }
    Ok(dark)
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
    pub rgb: In<Self, Linear>,
    pub analysis: In<Self, DehazeAnalysis>,
    pub output: Out<Self, Linear>,
}
impl PreparedNode for Correction {
    type Ports = CorrectionPorts;
    type Output = Image<Linear>;
    fn node_label(&self) -> &'static str {
        "Dehaze"
    }
    fn describe_ports(&self, b: &mut Builder<CorrectionPorts>) -> CorrectionPorts {
        let [w, h, ..] = self.params.shape;
        b.require_extent([w, h]);
        CorrectionPorts {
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
        let p = &ctx.uniform(&self.params)?;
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
