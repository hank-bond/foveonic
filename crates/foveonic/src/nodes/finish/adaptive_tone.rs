//! Fits regional visibility and rescues structured near-black detail through one spatial RGB gain.

use super::{
    base_response::{BaseResponse, Tuning},
    image_region, photographic, tone_equalizer,
};
#[cfg(test)]
use crate::gpu::{Context, ReadGuard};
use crate::{
    color_space::ColorSpace,
    graph::{
        contract::{
            AdaptiveToneFit, BrightnessGuide, Builder, Image, In, InitialContents::Zeroed, Linear,
            Out, PreparedNode, Run, Scratch, Table,
        },
        StoredRegion,
        SupportRule::{Global, Halo},
        Window::Whole,
    },
    recipe::{NodeParameters, ParameterVisitor, Shared},
    source::Result,
};
use foveonic_engine::Geometry::{Fixed, Inherited};

mod fit {
    use super::{
        tone_equalizer::GuideSampling as BrightnessGuideSampling, Params as Context, Region,
    };
    crate::gpu::bindings!(finish::adaptive_tone);
}
mod gain {
    use super::{tone_equalizer::GuideSampling as BrightnessGuideSampling, Params as Context};
    crate::gpu::bindings!(finish::adaptive_gain);
}
mod same_grid {
    use super::{tone_equalizer::GuideSampling as BrightnessGuideSampling, Params as Context};
    crate::gpu::bindings!(finish::adaptive_gain_same_grid);
}

/// Native RGB supports the fine structure probe and half-grid gain interpolation.
/// The broad probe samples an independently prepared whole-photo guide.
pub(crate) const REGIONAL_SUPPORT: u32 = 2 + 2;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct Params {
    // RGB extent, then the analysis lattice.
    shape: [u32; 4],
    // Guide step, gain step, reserved, same-grid mapped application.
    sampling: [u32; 4],
    bounds: [u32; 4],
    luma: [f32; 4],
    values: [f32; 4],
    analysis: [f32; 4],
    limits: [f32; 4],
    natural_limits: [f32; 4],
    toe: [f32; 4],
    guide: tone_equalizer::GuideSampling,
}
impl Params {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        extent: [u32; 2],
        bounds: [u32; 4],
        white: f32,
        space: ColorSpace,
        response: BaseResponse,
        tuning: Tuning,
        curve: &[f32],
    ) -> Result<Self> {
        tuning.validate()?;
        if extent.contains(&0)
            || bounds[0] >= bounds[2]
            || bounds[1] >= bounds[3]
            || bounds[2] > extent[0]
            || bounds[3] > extent[1]
            || u64::from(extent[0]) * u64::from(extent[1]) > u64::from(u32::MAX) / 3
        {
            return Err("invalid adaptive tone geometry".into());
        }
        let pivot = tone_equalizer::pivot_with_white(curve, 0., white)?;
        let encoded_toe = 0.025 + response.strength() * 0.01;
        let linear_toe =
            crate::color_space::TransferFunction::from(crate::render::TiffColorSpace::Srgb)
                .decode(f64::from(encoded_toe)) as f32;
        let toe = tone_equalizer::input_exposure_for_output(curve, linear_toe, white)?;
        let toe_slope = if curve[0] < linear_toe {
            0.3 + 0.1 * response.strength()
        } else {
            0.
        };
        let step = tone_equalizer::GUIDE_SCALE;
        Ok(Self {
            shape: [extent[0], extent[1], ANALYSIS_LATTICE, ANALYSIS_LATTICE],
            sampling: [step, step, 0, 0],
            bounds,
            luma: photographic::luminance(space),
            values: [white, pivot, response.strength(), 1.],
            analysis: [0.; 4],
            limits: tuning.for_response(response).values(),
            natural_limits: tuning.natural.values(),
            toe: [toe, toe_slope, 2., 8.],
            guide: Default::default(),
        })
    }
    pub(crate) fn with_exposure(mut self, exposure: f32) -> Result<Self> {
        let gain = exposure.exp2();
        if !exposure.is_finite() || !gain.is_finite() || gain <= 0. {
            return Err("invalid adaptive tone exposure".into());
        }
        self.values[1] -= exposure;
        self.values[3] = gain;
        self.toe[0] -= exposure;
        Ok(self)
    }
    pub(crate) fn with_geometry(
        mut self,
        extent: [u32; 2],
        bounds: [u32; 4],
        scale: f32,
    ) -> Result<Self> {
        if extent.contains(&0)
            || bounds[0] >= bounds[2]
            || bounds[1] >= bounds[3]
            || bounds[2] > extent[0]
            || bounds[3] > extent[1]
            || u64::from(extent[0]) * u64::from(extent[1]) > u64::from(u32::MAX) / 3
            || !scale.is_finite()
            || scale <= 0.
        {
            return Err("invalid adaptive analysis geometry".into());
        }
        self.shape[..2].copy_from_slice(&extent);
        self.bounds = bounds;
        // A zero-distance probe compares a pixel with itself and erases every
        // structure score. Keep the smallest usable neighborhood on coarse grids.
        self.toe[2] = (2. * scale).round().max(1.);
        self.toe[3] = (8. * scale).round().max(1.);
        Ok(self)
    }
    /// Map main RGB sample centers to sample centers in a separate guide image.
    /// The guide carries its own encoded-cell lattice. Same-grid application
    /// preserves Whole padding anchors and nearest-cell structure probes.
    pub(crate) fn with_application_guide(
        mut self,
        guide: Self,
        mapping: [[f32; 4]; 2],
        same_grid: bool,
    ) -> Result<Self> {
        self.sampling[3] = u32::from(same_grid);
        self.guide = tone_equalizer::GuideSampling::new(
            guide.extent(),
            guide.bounds,
            mapping,
            guide.sampling[0],
            self.sampling[1],
        )?;
        Ok(self)
    }

    fn guide_extent(self) -> [u32; 2] {
        if !self.guide.is_mapped() {
            self.extent()
        } else {
            self.guide.extent()
        }
    }

    pub(crate) fn extent(self) -> [u32; 2] {
        [self.shape[0], self.shape[1]]
    }

    pub(crate) fn aligned_output(self, bounds: [u32; 4]) -> Result<[u32; 4]> {
        let alignment = tone_equalizer::GUIDE_ALIGNMENT;
        if bounds[0] >= bounds[2] || bounds[1] >= bounds[3] {
            return Err("invalid adaptive output bounds".into());
        }
        Ok([
            bounds[0] / alignment * alignment,
            bounds[1] / alignment * alignment,
            bounds[2]
                .div_ceil(alignment)
                .saturating_mul(alignment)
                .min(self.shape[0]),
            bounds[3]
                .div_ceil(alignment)
                .saturating_mul(alignment)
                .min(self.shape[1]),
        ])
    }

    #[cfg(test)]
    pub(crate) fn key(self) -> crate::recipe::Key {
        crate::recipe::Key::pod(&self)
    }
}

/// One fitted response holds three amounts, its score and the neutral score.
const RESPONSE_VALUES: u32 = 5;
const RESPONSE_BYTES: u64 = RESPONSE_VALUES as u64 * size_of::<f32>() as u64;
/// The scene fit: selected, shadow-reference and initial global responses.
pub(crate) const FIT_BYTES: u64 = 3 * RESPONSE_BYTES;
/// The fit samples the whole photo at this many midpoints per axis.
const ANALYSIS_LATTICE: u32 = 256;
/// Sample counts and summed structure for each of 4096 joint bins.
const HISTOGRAM: [u32; 2] = [4096, 2];
const HISTOGRAM_BYTES: u64 = HISTOGRAM[0] as u64 * HISTOGRAM[1] as u64 * size_of::<u32>() as u64;
/// Coarse-lattice and refinement trials. Match `CANDIDATES` and `trial_count()`
/// in adaptive_tone.wgsl; one workgroup scores each trial.
const CANDIDATES: u32 = 96;
const REFINE_TRIALS: u32 = 29;
const CANDIDATE_BYTES: u64 = CANDIDATES as u64 * 16;
/// Overlapping analysis windows. Match `REGION_COUNT` in adaptive_tone_regions.wgsl.
const REGION_COUNT: u32 = 1235;
const REGION_BYTES: u64 = REGION_COUNT as u64 * size_of::<Region>() as u64;
/// Each analysis sample keeps light, base, peak offset and structure.
const SAMPLE_BYTES: u64 = ANALYSIS_LATTICE as u64 * ANALYSIS_LATTICE as u64 * 16;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Region {
    all: [f32; 4],
    bright: [f32; 4],
    dark: [f32; 4],
    support: [f32; 4],
}

#[derive(Clone)]
pub(crate) struct Fit {
    pub analysis: Params,
    pub curve: Shared<f32>,
    pub space: ColorSpace,
}
pub(crate) struct FitPorts {
    pub rgb: In<Self, Linear>,
    pub guide: In<Self, BrightnessGuide>,
    pub output: Out<Self, AdaptiveToneFit>,
}

impl Fit {
    /// The scene fit's result and working buffers. Only the uploaded tone curve
    /// varies in size.
    pub(crate) fn allocation(
        &self,
        output_bytes: u64,
    ) -> Option<crate::render::allocation::GpuAllocation> {
        crate::render::allocation::GpuAllocation::new(
            output_bytes,
            crate::render::allocation::uploaded_bytes::<f32>(self.curve.len())?.checked_add(
                SAMPLE_BYTES
                    + HISTOGRAM_BYTES
                    + CANDIDATE_BYTES
                    + REGION_BYTES
                    + 3 * RESPONSE_BYTES,
            )?,
        )
    }
}

impl NodeParameters for Fit {
    fn visit(&self, v: &mut impl ParameterVisitor) {
        v.scalar(&self.analysis);
        v.shared(&self.curve);
    }
}
impl PreparedNode for Fit {
    type Ports = FitPorts;
    type Output = Image<AdaptiveToneFit>;
    fn node_label(&self) -> &'static str {
        "fit whole-photo base response"
    }
    fn describe_ports(&self, b: &mut Builder<FitPorts>) -> FitPorts {
        b.require_extent(self.analysis.extent());
        FitPorts {
            rgb: b.input(Linear(self.space), Global, Whole),
            guide: b.input_grid(
                BrightnessGuide,
                Fixed(self.analysis.guide_extent()),
                Global,
                Whole,
            ),
            output: b.output("base-response.fit", AdaptiveToneFit, Inherited),
        }
    }
    fn execute(&self, ctx: &mut Run<FitPorts>, ports: FitPorts) -> Result<Self::Output> {
        let params = self.analysis;
        let source_rgb = ctx.read(ports.rgb).binding();
        let base_mask = ctx.read(ports.guide).binding();
        let curve = ctx.table("adaptive tone parameters", &self.curve)?;
        let mut buffers = FitBuffers {
            curve,
            histogram: ctx.scratch_plane_over("adaptive joint histogram", Zeroed, HISTOGRAM)?,
            candidates: ctx.scratch_plane_over(
                "adaptive candidate scores",
                Zeroed,
                [CANDIDATES, 1],
            )?,
            chosen: ctx.scratch_plane_over(
                "adaptive selected response",
                Zeroed,
                [RESPONSE_VALUES, 1],
            )?,
            reference: ctx.scratch_plane_over(
                "adaptive reference response",
                Zeroed,
                [RESPONSE_VALUES, 1],
            )?,
            global_reference: ctx.scratch_plane_over(
                "adaptive initial response",
                Zeroed,
                [RESPONSE_VALUES, 1],
            )?,
            regions: ctx.scratch_plane_over(
                "adaptive region summaries",
                Zeroed,
                [REGION_COUNT, 1],
            )?,
        };
        let lattice = [ANALYSIS_LATTICE; 2];
        let mut samples = ctx.scratch_plane_over("adaptive regional samples", Zeroed, lattice)?;
        let context = &ctx.uniform(&params)?;
        fit::Histogram {
            source_rgb,
            base_mask,
            context,
            counts: buffers.histogram.write(),
        }
        .dispatch_over(ctx.gpu, lattice);
        fit::SampleRegions {
            source_rgb,
            base_mask,
            context,
            samples: samples.write(),
        }
        .dispatch_over(ctx.gpu, lattice);
        fit::SummarizeRegions {
            tone_curve: buffers.curve.binding(),
            context,
            samples: samples.read(),
            regions: buffers.regions.write(),
        }
        .dispatch_groups(ctx.gpu, [REGION_COUNT, 1]);
        let natural = Params {
            values: [params.values[0], params.values[1], 0., params.values[3]],
            limits: params.natural_limits,
            ..params
        };
        buffers.search(ctx, natural, false)?;
        buffers
            .global_reference
            .copy_from(ctx.gpu, buffers.chosen.read());
        buffers.checkpoint(ctx);
        buffers.search(ctx, natural, true)?;
        if params.values[2] > 0. {
            buffers.checkpoint(ctx);
            buffers.search(ctx, params, true)?;
        }
        let mut fitted = ctx.zeroed(ports.output, "adaptive scene fit")?;
        // This order matches FITTED_SELECTED, FITTED_REFERENCE and FITTED_INITIAL.
        for (index, response) in [
            &buffers.chosen,
            &buffers.reference,
            &buffers.global_reference,
        ]
        .into_iter()
        .enumerate()
        {
            ctx.gpu.copy_ranges(
                response.buffer(),
                fitted.write(),
                [[0, index as u64 * RESPONSE_BYTES, RESPONSE_BYTES]],
            );
        }
        Ok(fitted)
    }
}
struct FitBuffers {
    curve: Table<f32>,
    histogram: Scratch<u32>,
    candidates: Scratch<[f32; 4]>,
    chosen: Scratch<f32>,
    reference: Scratch<f32>,
    global_reference: Scratch<f32>,
    regions: Scratch<Region>,
}
impl FitBuffers {
    fn checkpoint(&mut self, ctx: &Run<FitPorts>) {
        self.reference.copy_from(ctx.gpu, self.chosen.read());
    }

    /// One coarse lattice pass and two refinements, each followed by selection.
    fn search(
        &mut self,
        ctx: &mut Run<FitPorts>,
        mut params: Params,
        regional: bool,
    ) -> Result<()> {
        params.analysis[3] = f32::from(regional);
        for step in [0., 0.16, 0.06] {
            params.analysis[2] = step;
            let context = &ctx.uniform(&params)?;
            let tone_curve = self.curve.binding();
            let counts = self.histogram.read();
            let candidates = self.candidates.write();
            let chosen = self.chosen.read();
            let reference = self.reference.read();
            if step > 0. {
                fit::Refine {
                    tone_curve,
                    context,
                    counts,
                    candidates,
                    chosen,
                    reference,
                    regions: self.regions.read(),
                }
                .dispatch_groups(ctx.gpu, [REFINE_TRIALS, 1]);
            } else if regional {
                fit::FitRegions {
                    tone_curve,
                    context,
                    counts,
                    candidates,
                    chosen,
                    reference,
                    regions: self.regions.read(),
                }
                .dispatch_groups(ctx.gpu, [CANDIDATES, 1]);
            } else {
                fit::Fit {
                    tone_curve,
                    context,
                    counts,
                    candidates,
                    chosen,
                    reference,
                }
                .dispatch_groups(ctx.gpu, [CANDIDATES, 1]);
            }
            fit::SelectFit {
                context,
                candidates: self.candidates.read(),
                chosen: self.chosen.write(),
            }
            .dispatch_over(ctx.gpu, [1, 1]);
        }
        Ok(())
    }
}

#[derive(Clone)]
pub(crate) struct Apply {
    pub window: image_region::Window,
    pub params: Params,
    pub curve: Shared<f32>,
    pub space: ColorSpace,
}

impl Apply {
    pub(crate) fn prepare_region(&self, bounds: [u32; 4]) -> Result<Option<(Self, StoredRegion)>> {
        let [w, h] = self.params.extent();
        let bounds = self.params.aligned_output(bounds)?;
        if bounds == [0, 0, w, h] {
            return Ok(None);
        }
        let mut node = self.clone();
        node.window.output = Some(bounds);
        Ok(Some((
            node,
            StoredRegion {
                bounds,
                restart_from_inputs: false,
            },
        )))
    }
}
pub(crate) struct ApplyPorts {
    gains: Option<tone_equalizer::Gains<Self>>,
    curve: crate::graph::contract::TableSlot<Self, f32>,
    params: crate::graph::contract::UniformSlot<Self, Params>,
    pub rgb: In<Self, Linear>,
    pub guide: In<Self, BrightnessGuide>,
    pub fit: In<Self, AdaptiveToneFit>,
    pub output: Out<Self, Linear>,
}

impl NodeParameters for Apply {
    fn visit(&self, v: &mut impl ParameterVisitor) {
        v.scalar(&self.params);
        v.shared(&self.curve);
        if let Some(bounds) = self.window.output {
            v.scalar(&bounds);
        }
    }
}

impl PreparedNode for Apply {
    const DECLARES_SCRATCH: bool = true;
    type Ports = ApplyPorts;
    type Output = Image<Linear>;
    fn node_label(&self) -> &'static str {
        "apply regional base response"
    }
    fn describe_ports(&self, b: &mut Builder<ApplyPorts>) -> ApplyPorts {
        b.require_extent(self.params.extent());
        let support = Halo {
            radius: REGIONAL_SUPPORT,
            alignment: tone_equalizer::GUIDE_SCALE,
        };
        ApplyPorts {
            gains: b.over_grid(|b, grid| {
                Ok(tone_equalizer::Gains::declare(
                    b,
                    grid,
                    self.params.sampling[1],
                    self.window.crop(grid)?,
                    "adaptive HDR gains",
                ))
            }),
            curve: b.table_slot("adaptive tone parameters", self.curve.len()),
            params: b.uniform(),
            rgb: b.input(Linear(self.space), support, Whole),
            guide: b.input_grid(
                BrightnessGuide,
                Fixed(self.params.guide_extent()),
                Global,
                Whole,
            ),
            fit: b.input(AdaptiveToneFit, Global, Whole),
            output: b.output(
                "base-response.rgb",
                Linear(self.space),
                self.window.geometry(),
            ),
        }
    }
    fn execute(&self, ctx: &mut Run<ApplyPorts>, ports: ApplyPorts) -> Result<Self::Output> {
        let gains = ports.gains.ok_or("missing adaptive gain geometry")?;
        let input = ctx.read(ports.rgb);
        let source_rgb = input.binding();
        let base_mask = ctx.read(ports.guide).binding();
        let fitted = ctx.read(ports.fit).binding();
        let [w, h] = ctx.extent;
        let curve = ctx.bind_shared(ports.curve, &self.curve)?;
        let tone_curve = curve.binding();
        let step = self.params.sampling[1];
        let half = gains.half;
        let mut gain = ctx.acquire(gains.plane)?;
        let gains_out = gain.write();
        let context = &ctx.upload_uniform(ports.params, &self.params)?;
        if self.params.sampling[3] != 0 {
            same_grid::Main {
                source_rgb,
                base_mask,
                tone_curve,
                context,
                fitted,
                gains_out,
            }
            .dispatch_over(ctx.gpu, half);
        } else {
            gain::Main {
                source_rgb,
                base_mask,
                tone_curve,
                context,
                fitted,
                gains_out,
            }
            .dispatch_over(ctx.gpu, half);
        }
        let adjustment = ctx.upload_uniform(
            gains.adjustment,
            &tone_equalizer::Adjustment {
                shape: [w, h, half[0], half[1]],
                amounts: [0.; 4],
                luma: [0.; 4],
                pivot: [self.params.values[1], step as f32, 0., 0.],
            },
        )?;
        tone_equalizer::apply_gain(ctx, input, ports.output, &adjustment, &gain, gains.crop)
    }
}

#[cfg(test)]
pub(crate) struct Samples<'a> {
    pub rgb: &'a ReadGuard,
    pub mask: &'a ReadGuard,
}
#[cfg(test)]
pub(crate) fn fit_scene(
    gpu: &Context,
    input: Samples<'_>,
    curve: &Shared<f32>,
    analysis: Params,
) -> Result<ReadGuard> {
    let node = Fit {
        analysis,
        curve: curve.clone(),
        space: ColorSpace::Srgb,
    };
    let output = crate::graph::contract::run_for_test_with_grids(
        gpu.executor(),
        "AdaptiveToneFit",
        &node,
        analysis.extent(),
        &[
            (input.rgb, analysis.extent()),
            (input.mask, analysis.guide_extent()),
        ],
        &mut Default::default(),
    )?;
    Ok(output.buffer().clone())
}
#[cfg(test)]
pub(crate) fn apply_response(
    gpu: &Context,
    input: Samples<'_>,
    fit: &ReadGuard,
    curve: &Shared<f32>,
    params: Params,
) -> Result<ReadGuard> {
    let node = Apply {
        window: Default::default(),
        params,
        curve: curve.clone(),
        space: ColorSpace::Srgb,
    };
    let output = crate::graph::contract::run_for_test_with_grids(
        gpu.executor(),
        "AdaptiveTone",
        &node,
        params.extent(),
        &[
            (input.rgb, params.extent()),
            (input.mask, params.guide_extent()),
            (fit, params.extent()),
        ],
        &mut Default::default(),
    )?;
    Ok(output.buffer().clone())
}

#[cfg(test)]
#[path = "adaptive_tone_test.rs"]
mod tests;
