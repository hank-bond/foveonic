//! Measures Fine bands and residual Coarse offsets on explicit power-of-two working grids.

use crate::gpu::shader::color::directional_banding as shader;
use crate::{
    gpu::{
        Binding::{Read, Write},
        Context, ReadGuard,
    },
    noise::Parameters,
    profile::Profile,
    recipe::Key,
    render::{BandingAxisControls, MerrillBandingControls},
    source::Result,
};

const BLOCK_SIZE: u32 = 40;
const SEAM_SUPPORT: u32 = 5;
const WORKGROUP: u32 = 8;
const DELTA_WORKGROUP: u32 = 64;
const COMPONENT_BYTES: u64 = 12;
const REFERENCE_FINE_WIDTH: u32 = 27;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Axis {
    Columns,
    Rows,
}

impl Axis {
    fn index(self) -> usize {
        match self {
            Self::Columns => 0,
            Self::Rows => 1,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Band {
    Fine,
    Coarse,
}

impl Band {
    fn index(self) -> usize {
        match self {
            Self::Fine => 0,
            Self::Coarse => 1,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Stage {
    Tiles,
    Window,
    Measure(Band, Axis),
    Correct(Band, Axis),
}

impl Stage {
    pub(crate) fn output(self) -> &'static str {
        match self {
            Self::Tiles => "banding.source-tiles",
            Self::Window => "banding.region-tiles",
            Self::Measure(Band::Fine, Axis::Columns) => "banding.fine-column-estimates",
            Self::Measure(Band::Fine, Axis::Rows) => "banding.fine-row-estimates",
            Self::Measure(Band::Coarse, Axis::Columns) => "banding.coarse-column-estimates",
            Self::Measure(Band::Coarse, Axis::Rows) => "banding.coarse-row-estimates",
            Self::Correct(Band::Fine, Axis::Columns) => "banding.fine-column-tiles",
            Self::Correct(Band::Fine, Axis::Rows) => "banding.fine-tiles",
            Self::Correct(Band::Coarse, Axis::Columns) => "banding.coarse-column-tiles",
            Self::Correct(Band::Coarse, Axis::Rows) => "column.tiles",
        }
    }
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Tiles => "prepare directional band tiles",
            Self::Window => "select band tiles",
            Self::Measure(Band::Fine, Axis::Columns) => "measure fine column bands",
            Self::Measure(Band::Fine, Axis::Rows) => "measure fine row bands",
            Self::Measure(Band::Coarse, Axis::Columns) => "measure coarse column bands",
            Self::Measure(Band::Coarse, Axis::Rows) => "measure coarse row bands",
            Self::Correct(Band::Fine, Axis::Columns) => "correct fine column bands",
            Self::Correct(Band::Fine, Axis::Rows) => "correct fine row bands",
            Self::Correct(Band::Coarse, Axis::Columns) => "correct coarse column bands",
            Self::Correct(Band::Coarse, Axis::Rows) => "correct coarse row bands",
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct BandParams {
    active_area: [u32; 4],
    width: u32,
    axis: u32,
    kind: u32,
    reflect_samples: u32,
    strength: f32,
    block_size: u32,
    pool_radius: u32,
    scale: u32,
}

#[derive(Clone, Debug)]
pub(crate) struct Prepared {
    params: Parameters,
    active: [u32; 4],
    controls: MerrillBandingControls,
    scale: crate::render::Scale,
}

impl Prepared {
    pub(crate) fn new(
        params: Parameters,
        active: [u32; 4],
        controls: MerrillBandingControls,
    ) -> Result<Self> {
        Self::on_scale(params, active, controls, crate::render::Scale::NATIVE)
    }

    pub(crate) fn on_scale(
        params: Parameters,
        active: [u32; 4],
        controls: MerrillBandingControls,
        scale: crate::render::Scale,
    ) -> Result<Self> {
        controls.validate()?;
        if params.source[..2].contains(&0)
            || params.source[2..].contains(&0)
            || params.window[2..].contains(&0)
            || !params.column[0].is_finite()
            || params.column[0] <= 0.
            || params.model.iter().flatten().any(|v| !v.is_finite())
            || (0..2).any(|axis| {
                !params.source[axis].is_multiple_of(params.source[axis + 2])
                    || params.tile[axis]
                        != params.source[axis] / params.source[axis + 2] + 2 * params.tile[2]
                    || params.tile[axis] < BLOCK_SIZE.div_ceil(scale.divisor())
                    || active[axis] + 1 >= active[axis + 2]
                    || active[axis + 2] > params.source[axis]
                    || params.column_area[axis] >= params.column_area[axis + 2]
                    || params.column_area[axis + 2] > params.source[axis]
                    || params.column_area[axis] >= params.tile[axis]
                    || params.source[axis] - params.column_area[axis + 2] >= params.tile[axis]
                    || params.window[axis] + params.window[axis + 2] > params.source[axis + 2]
            })
        {
            return Err("invalid directional banding geometry or noise model".into());
        }
        let prepared = Self {
            params,
            active,
            controls,
            scale,
        };
        for axis in [prepared.working_controls(0), prepared.working_controls(1)] {
            if axis
                .bands
                .iter()
                .any(|band| band.size / 2 + SEAM_SUPPORT > params.tile[2])
            {
                return Err("directional banding width exceeds processing tile context".into());
            }
        }
        Ok(prepared)
    }

    fn working_controls(&self, direction: usize) -> BandingAxisControls {
        let mut controls = if direction == 0 {
            self.controls.columns
        } else {
            self.controls.rows
        };
        // Stored support is in native pixels. A reduced preview covers the
        // radius with complete working pixels. Equal working widths are valid.
        for band in &mut controls.bands {
            let divisor = self.scale.divisor();
            let radius = (band.size / 2).div_ceil(divisor).max(1);
            band.size = radius * 2 + 1;
        }
        controls
    }

    fn uses_reference_fine_boundary(&self, direction: usize) -> bool {
        self.scale.is_native()
            && self.working_controls(direction).bands[0].size == REFERENCE_FINE_WIDTH
    }

    pub(crate) fn params(&self) -> Parameters {
        self.params
    }

    pub(crate) fn key(&self, stage: Stage) -> Key {
        let mut key = Key::pod(&self.params)
            .with(&self.active)
            .with(&self.scale.divisor())
            .slice(stage.output().as_bytes());
        let (kind, axis) = match stage {
            Stage::Measure(kind, axis) | Stage::Correct(kind, axis) => (kind, axis),
            _ => return key,
        };
        let band = self.working_controls(axis.index()).bands[kind.index()];
        key = key.with(&band.size).with(&u32::from(self.controls.enabled));
        if matches!(stage, Stage::Measure(..)) {
            key.with(&u32::from(self.controls.enabled && band.strength != 0.))
        } else {
            key.with(&band.strength)
        }
    }
    pub(crate) fn estimate_extent(&self, kind: Band, axis: Axis) -> [u32; 2] {
        let direction = axis.index();
        let band = self.uniform(direction, kind);
        band.estimate_extent(self.params, kind)
    }

    pub(crate) fn measurement_scratch(&self, kind: Band, axis: Axis, output: u64) -> Option<u64> {
        if self.uniform(axis.index(), kind).strength == 0. {
            return Some(0);
        }
        let smooth = crate::render::allocation::image_bytes(self.params.atlas_extent(), 3)?;
        let parameters = size_of::<Parameters>()
            + size_of::<BandParams>()
            + super::reconstruction::TABLE_ENTRIES * size_of::<f32>();
        let raw = if kind == Band::Coarse { output } else { 0 };
        smooth.checked_add(parameters as u64)?.checked_add(raw)
    }

    fn uniform(&self, axis: usize, kind: Band) -> BandParams {
        let selected = self.working_controls(axis).bands[kind.index()];
        BandParams {
            active_area: self.active,
            width: selected.size,
            axis: axis as u32,
            kind: kind.index() as u32,
            reflect_samples: u32::from(
                kind == Band::Coarse || !self.uses_reference_fine_boundary(axis),
            ),
            strength: if self.controls.enabled {
                selected.strength
            } else {
                0.
            },
            block_size: BLOCK_SIZE.div_ceil(self.scale.divisor()).max(1),
            pool_radius: 640_u32.div_ceil(self.scale.divisor()).max(1),
            scale: self.scale.divisor(),
        }
    }
}

impl BandParams {
    fn estimate_extent(self, p: Parameters, kind: Band) -> [u32; 2] {
        if self.strength == 0. {
            return [1, 1];
        }
        let direction = self.axis as usize;
        let length = p.tile[1 - direction];
        let blocks = match kind {
            Band::Fine => length / self.block_size,
            Band::Coarse => length.div_ceil(self.block_size) + 1,
        };
        [p.tile[direction], blocks * p.tile_count()]
    }
}

fn offset_bytes(extent: [u32; 2]) -> Result<u64> {
    crate::graph::DataType::BandEstimates
        .byte_len(extent)
        .ok_or_else(|| "band offset size overflow".into())
}

fn measure_axis(
    gpu: &Context,
    input: &ReadGuard,
    prepared: &Prepared,
    direction: usize,
    kind: Band,
    profile: &mut Profile,
) -> Result<ReadGuard> {
    let p = prepared.params;
    let band = prepared.uniform(direction, kind);
    let [width, height] = band.estimate_extent(p, kind);
    let bytes = offset_bytes([width, height])?;
    if band.strength == 0. {
        return gpu.storage("Inactive directional band estimates", bytes);
    }
    if kind == Band::Coarse && p.window != p.full_frame().window {
        return Err("Coarse band measurement requires full working context".into());
    }
    let mut smooth = gpu.storage(
        "Directional neighborhoods",
        p.atlas_pixels() * COMPONENT_BYTES,
    )?;
    let mut raw = gpu.storage("Measured band offsets", bytes)?;
    let noise = gpu.uniform(&p)?;
    let uniform = gpu.uniform(&band)?;
    let lookup = gpu.upload(
        "Directional range weights",
        &super::reconstruction::tables(p),
    )?;
    let mut trace = gpu.trace(profile.mode.gpu(), if kind == Band::Coarse { 3 } else { 2 });
    gpu.dispatch(
        shader::NEIGHBORHOODS,
        &mut [
            (0, Read(input)),
            (1, Read(&noise)),
            (2, Write(smooth.write())),
            (5, Read(&lookup)),
            (6, Read(&uniform)),
        ],
        p.atlas_extent().map(|v| v.div_ceil(WORKGROUP)),
        &mut trace,
    );
    let groups = [width.div_ceil(DELTA_WORKGROUP), height];
    gpu.dispatch(
        shader::BLOCK_DELTAS,
        &mut [
            (0, Read(input)),
            (1, Read(&noise)),
            (2, Read(&smooth)),
            (3, Write(raw.write())),
            (6, Read(&uniform)),
        ],
        groups,
        &mut trace,
    );
    let result = if kind == Band::Coarse {
        let mut coherent = gpu.storage("Axis-coherent Coarse offsets", raw.size())?;
        gpu.dispatch(
            shader::FIT_OFFSETS,
            &mut [
                (1, Read(&noise)),
                (3, Read(&raw)),
                (4, Write(coherent.write())),
                (6, Read(&uniform)),
            ],
            groups,
            &mut trace,
        );
        coherent
    } else {
        raw
    };
    gpu.finish_trace(&trace, profile)?;
    Ok(result)
}

fn correct_axis(
    gpu: &Context,
    input: &ReadGuard,
    estimates: &ReadGuard,
    prepared: &Prepared,
    direction: usize,
    kind: Band,
    profile: &mut Profile,
) -> Result<ReadGuard> {
    let p = prepared.params;
    let band = prepared.uniform(direction, kind);
    if band.strength == 0. {
        return Ok(input.clone());
    }
    if estimates.size() != offset_bytes(band.estimate_extent(p, kind))? {
        return Err("Band estimates do not match working tile geometry".into());
    }
    let mut output = gpu.storage("Corrected band tiles", p.atlas_pixels() * COMPONENT_BYTES)?;
    let noise = gpu.uniform(&p)?;
    let uniform = gpu.uniform(&band)?;
    gpu.dispatch_profiled(
        shader::CORRECT,
        &mut [
            (0, Read(input)),
            (1, Read(&noise)),
            (3, Read(estimates)),
            (4, Write(output.write())),
            (6, Read(&uniform)),
        ],
        p.atlas_extent().map(|v| v.div_ceil(WORKGROUP)),
        profile,
    )?;
    Ok(output)
}
// Preserve every native tile's halo and phase when packing a regional atlas.
// Re-projecting and re-tiling here would blend the overlap twice.

fn select_window(gpu: &Context, input: &ReadGuard, p: Parameters) -> Result<ReadGuard> {
    let full = p.full_frame();
    if input.size() != full.atlas_pixels() * COMPONENT_BYTES {
        return Err("Native band tiles do not match the source geometry".into());
    }
    if p.window == full.window {
        return Ok(input.clone());
    }
    let tile_bytes = u64::from(p.tile[0]) * u64::from(p.tile[1]) * COMPONENT_BYTES;
    let mut output = gpu.storage("Regional band tiles", p.atlas_pixels() * COMPONENT_BYTES)?;
    let ranges = (0..p.tile_count()).map(|tile| {
        let x = p.window[0] + tile % p.window[2];
        let y = p.window[1] + tile / p.window[2];
        [
            u64::from(y * p.source[2] + x) * tile_bytes,
            u64::from(tile) * tile_bytes,
            tile_bytes,
        ]
    });
    gpu.copy_ranges(input, output.write(), ranges);
    Ok(output)
}

pub(crate) fn apply_stage(
    gpu: &Context,
    input: &ReadGuard,
    estimates: Option<&ReadGuard>,
    prepared: &Prepared,
    stage: Stage,
    profile: &mut Profile,
) -> Result<ReadGuard> {
    let p = prepared.params;
    if matches!(stage, Stage::Tiles) {
        if p.input_extent() != [p.source[0], p.source[1]]
            || crate::graph::DataType::CalibratedLayers.byte_len(p.input_extent())
                != Some(input.size())
        {
            return Err("Banding input does not match sensor extent".into());
        }
        return super::reconstruction::raw_tiles(gpu, input, p, profile);
    }
    if stage == Stage::Window {
        return select_window(gpu, input, p);
    }
    if input.size() != p.atlas_pixels() * COMPONENT_BYTES {
        return Err("Band input does not match tile geometry".into());
    }
    match stage {
        Stage::Measure(kind, axis) => {
            measure_axis(gpu, input, prepared, axis.index(), kind, profile)
        }
        Stage::Correct(kind, axis) => correct_axis(
            gpu,
            input,
            estimates.ok_or("missing band estimates")?,
            prepared,
            axis.index(),
            kind,
            profile,
        ),
        _ => unreachable!(),
    }
}

#[cfg(test)]
#[path = "directional_banding_test.rs"]
mod tests;
