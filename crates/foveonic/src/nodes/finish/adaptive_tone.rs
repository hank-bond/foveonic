//! Fits regional visibility and rescues structured near-black detail through one spatial RGB gain.

use super::{
    base_response::{BaseResponse, Tuning},
    photographic, tone_equalizer,
};
use crate::gpu::shader::finish::{
    adaptive_gain, adaptive_gain_same_grid, adaptive_tone, tone_equalizer as equalizer,
};
use crate::{
    color_space::ColorSpace,
    gpu::{
        Binding::{Read, Write},
        Context, ReadGuard,
    },
    profile::Profile,
    recipe::Key,
    source::Result,
};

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

    pub(crate) fn key(self) -> Key {
        Key::pod(&self)
    }
}

/// The scene fit's result and working buffers. Only the uploaded tone curve
/// varies in size.
pub(crate) fn fit_allocation(curve: usize) -> Option<crate::render::allocation::GpuAllocation> {
    crate::render::allocation::GpuAllocation::new(
        FIT_BYTES,
        crate::render::allocation::uploaded_bytes::<f32>(curve)?.checked_add(
            SAMPLE_BYTES + HISTOGRAM_BYTES + CANDIDATE_BYTES + REGION_BYTES + 3 * RESPONSE_BYTES,
        )?,
    )
}

/// One fitted response holds three amounts, its score and the neutral score.
const RESPONSE_BYTES: u64 = 5 * 4;
/// The scene fit: selected, shadow-reference and initial global responses.
pub(crate) const FIT_BYTES: u64 = 3 * RESPONSE_BYTES;
/// The fit samples the whole photo at this many midpoints per axis.
const ANALYSIS_LATTICE: u32 = 256;
/// Sample counts and summed structure for each of 4096 joint bins.
const HISTOGRAM_BYTES: u64 = 4096 * 2 * 4;
/// Coarse-lattice and refinement trials. Match `CANDIDATES` and `trial_count()`
/// in adaptive_tone.wgsl; one workgroup scores each trial.
const CANDIDATES: u32 = 96;
const REFINE_TRIALS: u32 = 29;
const CANDIDATE_BYTES: u64 = CANDIDATES as u64 * 16;
/// Overlapping analysis windows. Match `REGION_COUNT` in adaptive_tone_regions.wgsl.
const REGION_COUNT: u32 = 1235;
const REGION_BYTES: u64 = REGION_COUNT as u64 * 64;
/// Each analysis sample keeps light, base, peak offset and structure.
const SAMPLE_BYTES: u64 = ANALYSIS_LATTICE as u64 * ANALYSIS_LATTICE as u64 * 16;

pub(crate) struct Samples<'a> {
    pub rgb: &'a ReadGuard,
    pub mask: &'a ReadGuard,
}

impl Samples<'_> {
    fn check(&self, geometry: Params) -> Result<()> {
        let extent = geometry.extent();
        let step = if geometry.guide.is_mapped() {
            geometry.guide.cell_step()
        } else {
            geometry.sampling[0]
        };
        if self.rgb.size() != u64::from(extent[0]) * u64::from(extent[1]) * 12
            || Some(self.mask.size())
                != tone_equalizer::guide_storage_bytes(geometry.guide_extent(), step)
        {
            return Err("adaptive RGB or compact brightness guide has an unexpected size".into());
        }
        Ok(())
    }
}

/// Fit the scene response from whole-photo samples. The result does not
/// depend on where the response is later applied.
pub(crate) fn fit_scene(
    gpu: &Context,
    analysis: Samples<'_>,
    curve: &crate::recipe::Shared<f32>,
    params: Params,
    profile: &mut Profile,
) -> Result<ReadGuard> {
    analysis.check(params)?;
    let curve = gpu.upload_shared("adaptive tone parameters", curve)?;
    let mut buffers = FitBuffers {
        curve,
        histogram: gpu.storage("adaptive joint histogram", HISTOGRAM_BYTES)?,
        candidates: gpu.storage("adaptive candidate scores", CANDIDATE_BYTES)?,
        chosen: gpu.storage("adaptive selected response", RESPONSE_BYTES)?,
        reference: gpu.storage("adaptive reference response", RESPONSE_BYTES)?,
        global_reference: gpu.storage("adaptive initial response", RESPONSE_BYTES)?,
        regions: gpu.storage("adaptive region summaries", REGION_BYTES)?,
    };
    let mut samples = gpu.storage("adaptive regional samples", SAMPLE_BYTES)?;
    let context = gpu.uniform(&params)?;
    let groups = [ANALYSIS_LATTICE.div_ceil(8); 2];
    let mut trace = gpu.trace(profile.mode.gpu(), 32);
    gpu.dispatch(
        adaptive_tone::HISTOGRAM,
        &mut [
            (0, Read(analysis.rgb)),
            (1, Read(analysis.mask)),
            (3, Read(&context)),
            (4, Write(buffers.histogram.write())),
        ],
        groups,
        &mut trace,
    );
    gpu.dispatch(
        adaptive_tone::SAMPLE_REGIONS,
        &mut [
            (0, Read(analysis.rgb)),
            (1, Read(analysis.mask)),
            (3, Read(&context)),
            (8, Write(samples.write())),
        ],
        groups,
        &mut trace,
    );
    gpu.dispatch(
        adaptive_tone::SUMMARIZE_REGIONS,
        &mut [
            (2, Read(&buffers.curve)),
            (3, Read(&context)),
            (8, Read(&samples)),
            (9, Write(buffers.regions.write())),
        ],
        // One workgroup summarizes each region.
        [REGION_COUNT, 1],
        &mut trace,
    );
    let natural = Params {
        values: [params.values[0], params.values[1], 0., params.values[3]],
        limits: params.natural_limits,
        ..params
    };
    search(gpu, &mut buffers, natural, false, &mut trace)?;
    gpu.copy(
        &buffers.chosen,
        buffers.global_reference.write(),
        RESPONSE_BYTES,
    );
    checkpoint(gpu, &mut buffers);
    search(gpu, &mut buffers, natural, true, &mut trace)?;
    if params.values[2] > 0. {
        checkpoint(gpu, &mut buffers);
        search(gpu, &mut buffers, params, true, &mut trace)?;
    }
    gpu.finish_trace(&trace, profile)?;
    let mut fitted = gpu.storage("adaptive scene fit", FIT_BYTES)?;
    // This order matches FITTED_SELECTED, FITTED_REFERENCE and FITTED_INITIAL in the shader.
    for (index, response) in [
        &buffers.chosen,
        &buffers.reference,
        &buffers.global_reference,
    ]
    .into_iter()
    .enumerate()
    {
        gpu.copy_ranges(
            response,
            fitted.write(),
            [[0, index as u64 * RESPONSE_BYTES, RESPONSE_BYTES]],
        );
    }
    Ok(fitted)
}

/// Apply a fitted scene response as one spatial RGB gain.
pub(crate) fn apply_response(
    gpu: &Context,
    input: Samples<'_>,
    fitted: &ReadGuard,
    curve: &crate::recipe::Shared<f32>,
    params: Params,
    profile: &mut Profile,
) -> Result<ReadGuard> {
    input.check(params)?;
    if fitted.size() != FIT_BYTES {
        return Err("adaptive scene fit has an unexpected size".into());
    }
    let Samples { rgb: input, mask } = input;
    let [width, height, _, _] = params.shape;
    let curve = gpu.upload_shared("adaptive tone parameters", curve)?;
    let step = params.sampling[1];
    let gain_extent = [width.div_ceil(step), height.div_ceil(step)];
    let mut gain = gpu.output_storage(
        "adaptive HDR gains",
        u64::from(gain_extent[0]) * u64::from(gain_extent[1]) * 4,
    )?;
    let mut output = gpu.output_storage(
        "adaptive visible RGB",
        u64::from(width) * u64::from(height) * 12,
    )?;
    let context = gpu.uniform(&params)?;
    let mut trace = gpu.trace(profile.mode.gpu(), 2);
    gpu.dispatch(
        if params.sampling[3] != 0 {
            adaptive_gain_same_grid::MAIN
        } else {
            adaptive_gain::MAIN
        },
        &mut [
            (0, Read(input)),
            (1, Read(mask)),
            (2, Read(&curve)),
            (3, Read(&context)),
            (11, Read(fitted)),
            (7, Write(gain.write())),
        ],
        [gain_extent[0].div_ceil(8), gain_extent[1].div_ceil(8)],
        &mut trace,
    );
    #[repr(C)]
    #[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
    struct Adjustment {
        shape: [u32; 4],
        amounts: [f32; 4],
        luma: [f32; 4],
        pivot: [f32; 4],
    }
    let adjustment = gpu.uniform(&Adjustment {
        shape: [width, height, gain_extent[0], gain_extent[1]],
        amounts: [0.; 4],
        luma: [0.; 4],
        pivot: [params.values[1], step as f32, 0., 0.],
    })?;
    gpu.dispatch(
        equalizer::APPLY_RANGES,
        &mut [
            (0, Read(input)),
            (6, Read(&adjustment)),
            (7, Write(output.write())),
            (11, Read(&gain)),
        ],
        [width.div_ceil(8), height.div_ceil(8)],
        &mut trace,
    );
    gpu.finish_trace(&trace, profile)?;
    Ok(output)
}

struct FitBuffers {
    curve: ReadGuard,
    histogram: ReadGuard,
    candidates: ReadGuard,
    chosen: ReadGuard,
    reference: ReadGuard,
    global_reference: ReadGuard,
    regions: ReadGuard,
}
fn checkpoint(gpu: &Context, buffers: &mut FitBuffers) {
    gpu.copy(&buffers.chosen, buffers.reference.write(), RESPONSE_BYTES);
}

/// One coarse lattice pass and two refinements, each followed by selection.
fn search(
    gpu: &Context,
    buffers: &mut FitBuffers,
    mut params: Params,
    regional: bool,
    trace: &mut crate::gpu::GpuTrace,
) -> Result<()> {
    params.analysis[3] = f32::from(regional);
    for step in [0., 0.16, 0.06] {
        params.analysis[2] = step;
        let context = gpu.uniform(&params)?;
        let mut bindings = vec![
            (2, Read(&buffers.curve)),
            (3, Read(&context)),
            (4, Read(&buffers.histogram)),
            (5, Write(buffers.candidates.write())),
            (6, Read(&buffers.chosen)),
            (10, Read(&buffers.reference)),
        ];
        if regional || step > 0. {
            bindings.push((9, Read(&buffers.regions)));
        }
        gpu.dispatch(
            if step > 0. {
                adaptive_tone::REFINE
            } else if regional {
                adaptive_tone::FIT_REGIONS
            } else {
                adaptive_tone::FIT
            },
            &mut bindings,
            [if step > 0. { REFINE_TRIALS } else { CANDIDATES }, 1],
            trace,
        );
        gpu.dispatch(
            adaptive_tone::SELECT_FIT,
            &mut [
                (3, Read(&context)),
                (5, Read(&buffers.candidates)),
                (6, Write(buffers.chosen.write())),
            ],
            [1, 1],
            trace,
        );
    }
    Ok(())
}

#[cfg(test)]
#[path = "adaptive_tone_test.rs"]
mod tests;
