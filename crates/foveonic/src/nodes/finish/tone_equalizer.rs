//! Prepares coordinated HDR ranges and a reusable multiscale log-brightness base.
//!
//! Response and edge coefficients follow the inspected coordinated spatial HDR operation.
//! The floating GPU filter uses our working-space luminance and box boundaries.

use super::image_region;
use crate::{
    color_space::ColorSpace,
    graph::{
        contract::{
            BrightnessGuide, Builder, Image, In, InitialContents::Unspecified, Linear,
            NodeIdentity, Out, PreparedNode, Read, Run, ScalarField, Scratch, Slot, Transform,
            Uniform, UniformSlot,
        },
        StoredRegion,
        SupportRule::{Global, Halo, Pointwise},
        Window,
    },
    recipe::{Key, NodeParameters, ParameterVisitor},
    source::Result,
};
use foveonic_engine::Geometry::Fixed;

mod shader {
    use super::{Adjustment, Guide, GuideSampling as BrightnessGuideSampling};
    crate::gpu::bindings!(finish::tone_equalizer);
}

/// Half-grid brightness cells and gain anchors use fourfold coefficient
/// reduction at broad scales. Regional crops preserve that lattice.
pub(crate) const GUIDE_SCALE: u32 = 2;
pub(crate) const GUIDE_ALIGNMENT: u32 = GUIDE_SCALE * COARSE_SCALE;
const COARSE_SCALE: u32 = 4;
const COARSE_THRESHOLD: u32 = 15;
const NATIVE_RADIUS: u32 = 384;
const PIVOT_OUTPUT: f32 = 0.25;
const NOMINAL_WHITE: f32 = 4095.;
const EDGE_SIGMA_EV: f32 = 0.45;
const BROAD_EDGE_SIGMA_EV: f32 = 0.9;

#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Controls {
    pub blacks: f32,
    pub shadows: f32,
    pub highlights: f32,
    pub whites: f32,
}
impl Controls {
    pub const MAX_AMOUNT: f32 = 1.;
    pub fn is_neutral(self) -> bool {
        self.amounts() == [0.; 4]
    }
    pub(crate) fn amounts(self) -> [f32; 4] {
        [self.blacks, self.shadows, self.highlights, self.whites]
    }
    pub(crate) fn validate(self) -> Result<()> {
        if self
            .amounts()
            .iter()
            .any(|v| !v.is_finite() || v.abs() > Self::MAX_AMOUNT)
        {
            return Err("HDR range adjustments must be between -1 and +1".into());
        }
        Ok(())
    }
}

/// Match spatial support to the actual working grid, including arbitrary output sizing.
pub(crate) fn radius_for_scale(scale: f32) -> u32 {
    (NATIVE_RADIUS as f32 * scale)
        .round()
        .clamp(1., NATIVE_RADIUS as f32) as u32
}

/// Coefficients depend on the unchanged guide, so support is the largest
/// neighborhood, not the sum of every iteration's radii. Include the residual
/// neighborhood, coefficient mean, reduced cell footprint and interpolation.
pub(crate) fn support() -> u32 {
    let r = NATIVE_RADIUS / GUIDE_SCALE / COARSE_SCALE;
    (2 * r + r / 2 + 2) * GUIDE_ALIGNMENT
}

fn luminance(space: ColorSpace) -> Result<[f32; 4]> {
    match space {
        ColorSpace::Srgb => Ok([0.2126, 0.7152, 0.0722, 0.]),
        ColorSpace::AdobeRgb => Ok([0.297361, 0.627355, 0.075284, 0.]),
        ColorSpace::ProPhotoRgb => Ok([0.28804, 0.71187, 0.00009, 0.]),
    }
}

/// Invert our camera curve at the researched rendered pivot, then undo the
/// exposure applied after HDR. This operates on a numerical table, not pixels.
pub(crate) fn pivot(curve: &[f32], exposure: f32) -> Result<f32> {
    if curve.len() < 2 || !exposure.is_finite() || curve.iter().any(|v| !v.is_finite()) {
        return Err("invalid HDR pivot curve or exposure".into());
    }
    pivot_with_white(curve, exposure, NOMINAL_WHITE)
}

pub(crate) fn pivot_with_white(curve: &[f32], exposure: f32, white: f32) -> Result<f32> {
    if !exposure.is_finite() {
        return Err("invalid HDR pivot exposure".into());
    }
    Ok(input_exposure_for_output(curve, PIVOT_OUTPUT, white)? - exposure)
}

/// Invert a metadata tone table at a linear output brightness, in stops from nominal white.
pub(crate) fn input_exposure_for_output(curve: &[f32], output: f32, white: f32) -> Result<f32> {
    if curve.len() < 2
        || white <= 0.
        || !white.is_finite()
        || !output.is_finite()
        || output <= 0.
        || curve.iter().any(|v| !v.is_finite())
    {
        return Err("invalid HDR pivot context".into());
    }
    let upper = curve
        .partition_point(|v| *v < output)
        .clamp(1, curve.len() - 1);
    let lower = upper - 1;
    let span = curve[upper] - curve[lower];
    let fraction = if span > 0. {
        ((output - curve[lower]) / span).clamp(0., 1.)
    } else {
        0.
    };
    Ok(((lower as f32 + fraction) / white)
        .max(2_f32.powi(-16))
        .log2())
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct Guide {
    shape: [u32; 4],
    sampling: [u32; 4],
    smoothing: [f32; 4],
    luma: [f32; 4],
}
impl Guide {
    /// The maximum radius is measured in working RGB pixels.
    pub(crate) fn new(extent: [u32; 2], radius: u32, space: ColorSpace) -> Result<Self> {
        if extent.contains(&0)
            || radius == 0
            || radius > NATIVE_RADIUS
            || u64::from(extent[0]) * u64::from(extent[1]) > u64::from(u32::MAX) / 3
        {
            return Err("invalid HDR mask geometry".into());
        }
        let step = GUIDE_SCALE;
        Ok(Self {
            shape: [
                extent[0],
                extent[1],
                extent[0].div_ceil(step),
                extent[1].div_ceil(step),
            ],
            sampling: [extent[0].div_ceil(step), extent[1].div_ceil(step), step, 0],
            smoothing: [radius as f32, 0., 0., step as f32],
            luma: luminance(space)?,
        })
    }
    pub(crate) fn with_white(mut self, white: f32) -> Self {
        if white == NOMINAL_WHITE {
            return self;
        }
        self.luma = self.luma.map(|v| v * NOMINAL_WHITE / white);
        self
    }
    /// Keep the established guide lattice when its RGB backing becomes compact.
    pub(crate) fn with_input_bounds(self, bounds: [u32; 4]) -> Result<Self> {
        let alignment = GUIDE_ALIGNMENT;
        if !bounds[0].is_multiple_of(alignment)
            || !bounds[1].is_multiple_of(alignment)
            || bounds[0] >= bounds[2]
            || bounds[1] >= bounds[3]
            || bounds[2] > self.shape[0]
            || bounds[3] > self.shape[1]
        {
            return Err("compact HDR backing does not preserve the guide lattice".into());
        }
        let extent = [bounds[2] - bounds[0], bounds[3] - bounds[1]];
        let step = self.cell_step();
        let half = extent.map(|v| v.div_ceil(step));
        Ok(Self {
            shape: [extent[0], extent[1], half[0], half[1]],
            sampling: [half[0], half[1], step, 0],
            ..self
        })
    }

    pub(crate) fn storage_extent(self) -> [u32; 2] {
        [self.shape[2], self.shape[3]]
    }
    pub(crate) fn extent(self) -> [u32; 2] {
        [self.shape[0], self.shape[1]]
    }
    pub(crate) fn cell_step(self) -> u32 {
        self.smoothing[3] as u32
    }
    fn stages(self) -> impl ExactSizeIterator<Item = (u32, u32)> {
        let maximum = self.smoothing[0] as u32;
        let radius = (maximum as f32 / GUIDE_SCALE as f32).round().max(1.) as u32;
        (0..(radius.ilog2() + 1) as usize).rev().map(move |level| {
            let r = radius >> level;
            (r * GUIDE_SCALE, (r / 2) * GUIDE_SCALE)
        })
    }
    fn at_scale(mut self, coarse: bool, radius: u32, residual: u32, largest: bool) -> Self {
        let step = self.cell_step();
        let sample = step * if coarse { COARSE_SCALE } else { 1 };
        let radius = radius / sample;
        let residual = if coarse {
            radius / 2
        } else {
            residual / sample
        };
        self.sampling = [
            self.shape[0].div_ceil(sample),
            self.shape[1].div_ceil(sample),
            sample,
            0,
        ];
        // Native sigma codes are 0.9 and 0.45 stops. Use EV² directly rather
        // than quantizing moments into the original unsigned fixed-point grid.
        self.smoothing = [
            radius as f32,
            if largest {
                BROAD_EDGE_SIGMA_EV * BROAD_EDGE_SIGMA_EV
            } else {
                EDGE_SIGMA_EV * EDGE_SIGMA_EV
            },
            residual as f32,
            step as f32,
        ];
        self
    }
}

/// One encoded Float32 cell represents each covered image block.
pub(crate) fn guide_storage_bytes(extent: [u32; 2], step: u32) -> Option<u64> {
    let [w, h] = extent.map(|n| u64::from(n.div_ceil(step)));
    (w * h).checked_mul(size_of::<f32>() as u64)
}

struct GuideStage {
    guide: Guide,
    phases: [UniformSlot<GuidePorts, Guide>; 3],
    reduce: Option<Slot<GuidePorts, [f32; 4]>>,
}

impl Guide {
    fn with_phase(mut self, phase: u32) -> Self {
        self.sampling[3] = phase;
        self
    }

    fn declare_stages(self, b: &mut Builder<GuidePorts>) -> Vec<GuideStage> {
        let stages = self.stages();
        let count = stages.len();
        let mut coarse = false;
        let mut work = Vec::with_capacity(count);
        for (index, (radius, residual)) in stages.enumerate() {
            let reduced = radius / GUIDE_SCALE > COARSE_THRESHOLD;
            let guide = self.at_scale(reduced, radius, residual, index + 1 == count);
            // Radii increase, so the first coarse stage prepares the signal for all wider stages.
            let reduce = (reduced && !coarse).then(|| {
                let [w, h, ..] = guide.sampling;
                b.plane("HDR original coarse guide", Unspecified, Fixed([w, h]))
            });
            coarse = reduced;
            work.push(GuideStage {
                guide,
                phases: std::array::from_fn(|_| b.uniform()),
                reduce,
            });
        }
        work
    }

    fn ports(
        self,
        b: &mut Builder<GuidePorts>,
        space: ColorSpace,
        name: &'static str,
        window: Window,
    ) -> GuidePorts {
        b.require_extent(self.extent());
        let fine = Fixed(self.storage_extent());
        GuidePorts {
            guide: b.uniform(),
            fine: b.plane("HDR original fine guide", Unspecified, fine),
            statistics: b.plane("HDR statistics and coefficients", Unspecified, fine),
            horizontal: b.plane("HDR horizontal means", Unspecified, fine),
            stages: b
                .over_grid(|b, _| Ok(self.declare_stages(b)))
                .unwrap_or_default(),
            input: b.input(
                Linear(space),
                Halo {
                    radius: support(),
                    alignment: GUIDE_ALIGNMENT,
                },
                window,
            ),
            output: b.output(name, BrightnessGuide, Fixed(self.extent())),
        }
    }

    fn build(self, ctx: &mut Run<GuidePorts>, ports: GuidePorts) -> Result<Image<BrightnessGuide>> {
        let rgb = ctx.read(ports.input).binding();
        let mut output = ctx.output(ports.output)?;
        let guide = &ctx.upload_uniform(ports.guide, &self)?;
        let mut signal = ctx.acquire(ports.fine)?;
        shader::ReduceGuide {
            rgb,
            guide,
            filtered: signal.write(),
            output_mask: output.binding(),
        }
        .dispatch_over(ctx.gpu, self.storage_extent());

        let mut statistics = ctx.acquire(ports.statistics)?;
        let mut horizontal = ctx.acquire(ports.horizontal)?;
        for stage in ports.stages {
            let [base, residual, coefficients] = stage.phases;
            let params = &ctx.upload_uniform(base, &stage.guide)?;
            let [w, h, ..] = stage.guide.sampling;
            if let Some(coarse) = stage.reduce {
                signal = ctx.acquire(coarse)?;
                shader::ReduceGuide {
                    rgb,
                    guide: params,
                    filtered: signal.write(),
                    output_mask: output.binding(),
                }
                .dispatch_over(ctx.gpu, [w, h]);
            }
            // Coarse stages overwrite only the cells within their own grid.
            shader::MeanHorizontal {
                guide: params,
                moments: signal.read(),
                filtered: horizontal.write(),
            }
            .dispatch_over(ctx.gpu, [w, h]);
            shader::Statistics {
                guide: params,
                moments: horizontal.read(),
                filtered: statistics.write(),
                original: signal.read(),
            }
            .dispatch_over(ctx.gpu, [w, h]);
            shader::MeanHorizontal {
                guide: &ctx.upload_uniform(residual, &stage.guide.with_phase(1))?,
                moments: statistics.read(),
                filtered: horizontal.write(),
            }
            .dispatch_over(ctx.gpu, [w, h]);
            shader::Coefficients {
                guide: params,
                moments: horizontal.read(),
                filtered: statistics.write(),
            }
            .dispatch_over(ctx.gpu, [w, h]);
            shader::MeanHorizontal {
                guide: &ctx.upload_uniform(coefficients, &stage.guide.with_phase(2))?,
                moments: statistics.read(),
                filtered: horizontal.write(),
            }
            .dispatch_over(ctx.gpu, [w, h]);
            shader::MeanVertical {
                guide: params,
                moments: horizontal.read(),
                filtered: statistics.write(),
            }
            .dispatch_over(ctx.gpu, [w, h]);
            shader::UpdateBase {
                guide: params,
                moments: statistics.read(),
                output_mask: output.binding(),
            }
            .dispatch_over(ctx.gpu, self.storage_extent());
        }
        shader::FinishMask {
            guide,
            output_mask: output.binding(),
        }
        .dispatch_over(ctx.gpu, self.storage_extent());
        Ok(output)
    }
}

pub(crate) struct GuidePorts {
    guide: UniformSlot<Self, Guide>,
    fine: Slot<Self, [f32; 4]>,
    statistics: Slot<Self, [f32; 4]>,
    horizontal: Slot<Self, [f32; 4]>,
    stages: Vec<GuideStage>,
    pub input: In<Self, Linear>,
    pub output: Out<Self, BrightnessGuide>,
}

#[derive(Clone, Copy)]
pub(crate) struct AdaptiveGuide {
    pub guide: Guide,
    pub space: ColorSpace,
}

impl NodeParameters for AdaptiveGuide {
    fn visit(&self, v: &mut impl ParameterVisitor) {
        v.scalar(&self.guide);
    }
}
impl PreparedNode for AdaptiveGuide {
    const DECLARES_SCRATCH: bool = true;
    type Ports = GuidePorts;
    type Output = Image<BrightnessGuide>;
    fn node_label(&self) -> &'static str {
        "prepare adaptive base guide"
    }
    fn describe_ports(&self, b: &mut Builder<GuidePorts>) -> GuidePorts {
        self.guide
            .ports(b, self.space, "base-response.guide", Window::Whole)
    }
    fn execute(&self, ctx: &mut Run<GuidePorts>, ports: GuidePorts) -> Result<Self::Output> {
        self.guide.build(ctx, ports)
    }
}

#[derive(Clone, Copy)]
pub(crate) struct ToneMask {
    pub guide: Guide,
    pub space: ColorSpace,
}
impl ToneMask {
    pub(crate) fn set_input_bounds(&mut self, bounds: [u32; 4]) -> Result<()> {
        self.guide = self.guide.with_input_bounds(bounds)?;
        Ok(())
    }
}
impl NodeParameters for ToneMask {
    fn visit(&self, v: &mut impl ParameterVisitor) {
        v.scalar(&self.guide);
    }
}
impl PreparedNode for ToneMask {
    const DECLARES_SCRATCH: bool = true;
    type Ports = GuidePorts;
    type Output = Image<BrightnessGuide>;
    fn node_label(&self) -> &'static str {
        "submit tonal brightness mask"
    }
    fn describe_ports(&self, b: &mut Builder<GuidePorts>) -> GuidePorts {
        self.guide
            .ports(b, self.space, "tonal-ranges.guide", Window::Keeps)
    }
    fn execute(&self, ctx: &mut Run<GuidePorts>, ports: GuidePorts) -> Result<Self::Output> {
        self.guide.build(ctx, ports)
    }
}

/// Materialize the full-image scalar inspection without retaining it in edits.
#[derive(Clone, Copy)]
pub(crate) struct Expand {
    pub guide: Guide,
    pub output: &'static str,
}
pub(crate) struct ExpandPorts {
    guide: UniformSlot<Self, Guide>,
    pub input: In<Self, BrightnessGuide>,
    pub output: Out<Self, ScalarField>,
}
impl NodeParameters for Expand {
    fn visit(&self, v: &mut impl ParameterVisitor) {
        v.scalar(&self.guide);
    }
}
impl PreparedNode for Expand {
    const DECLARES_SCRATCH: bool = true;
    type Ports = ExpandPorts;
    type Output = Image<ScalarField>;
    fn node_label(&self) -> &'static str {
        "expand brightness guide for inspection"
    }
    fn describe_ports(&self, b: &mut Builder<ExpandPorts>) -> ExpandPorts {
        b.require_extent(self.guide.extent());
        ExpandPorts {
            guide: b.uniform(),
            input: b.input(
                BrightnessGuide,
                Halo {
                    radius: 0,
                    alignment: GUIDE_SCALE,
                },
                Window::Whole,
            ),
            output: b.output(self.output, ScalarField, Fixed(self.guide.extent())),
        }
    }
    fn execute(&self, ctx: &mut Run<ExpandPorts>, ports: ExpandPorts) -> Result<Self::Output> {
        let mut output = ctx.output(ports.output)?;
        shader::ExpandMask {
            guide: &ctx.upload_uniform(ports.guide, &self.guide)?,
            brightness_mask: ctx.read(ports.input).binding(),
            output_mask: output.binding(),
        }
        .dispatch(ctx);
        Ok(output)
    }
}

/// Map RGB sample centers into an independently prepared compact brightness guide.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct GuideSampling {
    pub(super) shape: [u32; 4],
    pub(super) bounds: [u32; 4],
    pub(super) mapping: [[f32; 4]; 2],
}
impl GuideSampling {
    pub(crate) fn new(
        extent: [u32; 2],
        bounds: [u32; 4],
        mapping: [[f32; 4]; 2],
        cell_step: u32,
        gain_step: u32,
    ) -> Result<Self> {
        if extent.contains(&0)
            || bounds[0] >= bounds[2]
            || bounds[1] >= bounds[3]
            || bounds[2] > extent[0]
            || bounds[3] > extent[1]
            || ![1, 2].contains(&cell_step)
            || ![1, 2].contains(&gain_step)
            || mapping.iter().flatten().any(|v| !v.is_finite())
        {
            return Err("invalid brightness guide sampling".into());
        }
        Ok(Self {
            shape: [extent[0], extent[1], cell_step, gain_step],
            bounds,
            mapping,
        })
    }
    pub(crate) fn with_input_origin(mut self, origin: [u32; 2]) -> Self {
        for row in &mut self.mapping {
            row[2] += row[0] * origin[0] as f32 + row[1] * origin[1] as f32;
        }
        self
    }
    pub(crate) fn key(self) -> Key {
        Key::pod(&self)
    }
    pub(crate) fn extent(self) -> [u32; 2] {
        [self.shape[0], self.shape[1]]
    }

    pub(crate) fn cell_step(self) -> u32 {
        self.shape[2]
    }
    pub(crate) fn gain_step(self) -> u32 {
        self.shape[3]
    }
    pub(crate) fn is_mapped(self) -> bool {
        self.shape[2] != 0
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Ranges {
    pub sampling: Option<GuideSampling>,
    pub window: image_region::Window,
    pub white: f32,
    pub controls: Controls,
    pub pivot: f32,
    pub space: ColorSpace,
}

impl Ranges {
    pub(crate) fn prepare_region(&self, bounds: [u32; 4]) -> (Self, StoredRegion) {
        let mut node = *self;
        node.window.output = Some(bounds);
        (
            node,
            StoredRegion {
                bounds,
                restart_from_inputs: false,
            },
        )
    }

    pub(crate) fn set_input_bounds(&mut self, bounds: [u32; 4]) {
        if let Some(mapping) = &mut self.sampling {
            *mapping = mapping.with_input_origin([bounds[0], bounds[1]]);
        }
        self.window.input = Some(bounds);
    }

    pub(crate) fn passes_through(&self) -> bool {
        self.controls.is_neutral()
            && (self.window.output.is_none() || self.window.input == self.window.output)
    }
}
impl NodeIdentity for Ranges {
    fn node_key(&self, _: &str) -> Key {
        let key = Key::pod(&self.controls.amounts())
            .with(&self.pivot)
            .with(&self.white);
        self.window.key(if let Some(sampling) = self.sampling {
            key.join(sampling.key())
        } else {
            key
        })
    }
    fn account_node(&self, _: &mut crate::recipe::RetainedBytes) -> Option<()> {
        Some(())
    }
}

pub(super) struct Gains<P> {
    pub half: [u32; 2],
    pub plane: Slot<P, f32>,
    pub adjustment: UniformSlot<P, Adjustment>,
    pub crop: Option<(image_region::Prepared, Slot<P, [f32; 3]>)>,
}

impl<P> Gains<P> {
    pub(super) fn declare(
        b: &mut Builder<P>,
        extent: [u32; 2],
        step: u32,
        crop: Option<image_region::Prepared>,
        name: &'static str,
    ) -> Self {
        let half = extent.map(|n| n.div_ceil(step));
        Self {
            half,
            plane: b.plane(name, Unspecified, Fixed(half)),
            adjustment: b.uniform(),
            crop: crop.map(|op| {
                (
                    op,
                    b.plane("Full RGB before crop", Unspecified, Fixed(extent)),
                )
            }),
        }
    }
}
enum Work {
    Copy(Option<image_region::Prepared>),
    Adjust(Gains<RangePorts>, UniformSlot<RangePorts, GuideSampling>),
}
pub(crate) struct RangePorts {
    work: Option<Work>,
    pub image: Transform<Self, Linear>,
    pub guide: In<Self, BrightnessGuide>,
}

impl PreparedNode for Ranges {
    const DECLARES_SCRATCH: bool = true;
    type Ports = RangePorts;
    type Output = Image<Linear>;
    fn node_label(&self) -> &'static str {
        "submit tonal range exposure"
    }
    fn describe_ports(&self, b: &mut Builder<RangePorts>) -> RangePorts {
        let cell = GUIDE_SCALE;
        let support = if self.sampling.is_some() {
            Halo {
                radius: cell,
                alignment: cell,
            }
        } else {
            Pointwise
        };
        let image = b.transform(
            "tonal-ranges.rgb",
            Linear(self.space),
            self.window.geometry(),
            support,
            Window::Keeps,
            self.passes_through(),
        );
        let guide = match self.sampling {
            None => b.input(
                BrightnessGuide,
                Halo {
                    radius: cell,
                    alignment: 1,
                },
                Window::Keeps,
            ),
            Some(mapping) => b.input_grid(
                BrightnessGuide,
                Fixed(mapping.extent()),
                Global,
                Window::Whole,
            ),
        };
        let work = b.over_grid(|b, extent| {
            let crop = self.window.crop(extent)?;
            Ok(if self.controls.is_neutral() {
                Work::Copy(crop)
            } else {
                Work::Adjust(
                    Gains::declare(b, extent, GUIDE_SCALE, crop, "HDR range gains"),
                    b.uniform(),
                )
            })
        });
        RangePorts { image, guide, work }
    }
    fn execute(&self, ctx: &mut Run<RangePorts>, ports: RangePorts) -> Result<Self::Output> {
        self.controls.validate()?;
        if ctx.extent.contains(&0)
            || self
                .sampling
                .is_some_and(|s| s.cell_step() != GUIDE_SCALE || s.gain_step() != GUIDE_SCALE)
            || !self.pivot.is_finite()
        {
            return Err("invalid HDR input geometry or pivot".into());
        }
        let (input, output) = match ports.image {
            Transform::Pass(pair) => return ctx.forward(pair),
            Transform::Compute { input, output } => (ctx.read(input), output),
        };
        let (gains, sampling) = match ports.work.ok_or("missing tonal range geometry")? {
            Work::Adjust(g, s) => (g, s),
            Work::Copy(crop) => {
                let mut result = ctx.output(output)?;
                if let Some(crop) = crop {
                    crop.copy(ctx.gpu, input.buffer(), result.write());
                } else {
                    ctx.gpu
                        .copy(input.buffer(), result.write(), input.buffer().size());
                }
                return Ok(result);
            }
        };
        let [w, h] = ctx.extent;
        let half = gains.half;
        let adjustment = &ctx.upload_uniform(
            gains.adjustment,
            &Adjustment {
                shape: [w, h, half[0], half[1]],
                amounts: self.controls.amounts(),
                luma: luminance(self.space)?.map(|v| v * NOMINAL_WHITE / self.white),
                pivot: [self.pivot, GUIDE_SCALE as f32, 0., 0.],
            },
        )?;
        let mut gain = ctx.acquire(gains.plane)?;
        shader::CalculateGain {
            rgb: input.binding(),
            brightness_mask: ctx.read(ports.guide).binding(),
            adjustment,
            output_gain: gain.write(),
            guide_sampling: &ctx.upload_uniform(sampling, &self.sampling.unwrap_or_default())?,
        }
        .dispatch_over(ctx.gpu, half);
        apply_gain(ctx, input, output, adjustment, &gain, gains.crop)
    }
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub(super) struct Adjustment {
    pub shape: [u32; 4],
    pub amounts: [f32; 4],
    pub luma: [f32; 4],
    pub pivot: [f32; 4],
}

pub(super) fn apply_gain<P>(
    ctx: &mut Run<P>,
    input: Read<Linear>,
    output: Out<P, Linear>,
    adjustment: &Uniform<Adjustment>,
    gain: &Scratch<f32>,
    crop: Option<(image_region::Prepared, Slot<P, [f32; 3]>)>,
) -> Result<Image<Linear>> {
    let mut full = match crop {
        Some((region, slot)) => Some((region, ctx.acquire(slot)?.flatten())),
        None => None,
    };
    let mut result = ctx.output(output)?;
    let output_rgb = match &mut full {
        Some((_, buffer)) => buffer.write(),
        None => result.binding(),
    };
    shader::ApplyRanges {
        rgb: input.binding(),
        adjustment,
        output_rgb,
        gains: gain.read(),
    }
    .dispatch(ctx);
    if let Some((crop, buffer)) = full {
        crop.copy(ctx.gpu, buffer.buffer(), result.write());
    }
    Ok(result)
}

#[cfg(test)]
pub(crate) fn build_guide(
    gpu: &crate::gpu::Context,
    input: &crate::gpu::ReadGuard,
    guide: Guide,
) -> Result<crate::gpu::ReadGuard> {
    let image = crate::graph::contract::check_allocation(
        gpu.executor(),
        "ToneMask",
        &ToneMask {
            guide,
            space: ColorSpace::Srgb,
        },
        guide.extent(),
        &[(input, guide.extent())],
        &[true],
    );
    Ok(image.buffer().clone())
}

#[cfg(test)]
#[path = "tone_equalizer_test.rs"]
mod tests;
