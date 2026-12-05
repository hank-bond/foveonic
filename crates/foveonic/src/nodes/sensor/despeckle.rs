//! Prepares camera-based thresholds and bounded dependency rounds for GPU speckle repair.

//!
//! Tables and detector rules adapted from the reference implementation's
//! `despeckle.rs` and `repair.rs`, audited source snapshot based on e47af35.

use crate::gpu::Binding::{Read, Write};
use crate::{
    gpu::{Context, Kernel},
    profile::Profile,
    source::{MatrixEncoding, Metadata, Result},
};

/// Extrema repair checks each sample's eight sensor-code neighbours.
pub(crate) const SENSOR_CODE_REACH: u32 = 1;
const BANKS: u32 = 8;
const BLOCK: u32 = 256;
const CAPACITY: u32 = 624_999;
const PARALLEL_ROUNDS: u32 = 8;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct Params {
    pub source: [u32; 4],   // width, height, block count, records per bank
    pub area: [u32; 4],     // inclusive detector bounds in full-sensor coordinates
    pub detector: [u32; 4], // method, maximum radius, bright-only, reserved
}

pub(crate) struct Prepared {
    pub params: Params,
    pub tables: Vec<f32>,
}

impl Prepared {
    pub(crate) fn needs_sensor_codes(&self) -> bool {
        self.params.detector[0] == 1
    }

    /// The largest ring radius the detector reads.
    pub(crate) fn max_radius(&self) -> u32 {
        self.params.detector[1]
    }

    /// Keep detector support and noise thresholds in the supplied image's units.
    pub(crate) fn on_grid(mut self, grid: Option<crate::render::WorkingGrid>) -> Self {
        if let Some(grid) = grid {
            let divisor = grid.scale.divisor();
            let [width, height] = grid.extent;
            let blocks = (width * height).div_ceil(BLOCK);
            self.params.source = [
                width,
                height,
                blocks,
                CAPACITY.min(blocks.div_ceil(BANKS) * BLOCK),
            ];
            let radius = self.params.detector[1].div_ceil(divisor).max(1);
            self.params.detector[1] = radius;
            // A pooled pixel spans scene structure that native dark-extremum
            // repair can mistake for a defective layer. Keep native behavior
            // unchanged and target bright speckles on reduced grids.
            self.params.detector[2] = u32::from(grid.scale.is_reduced());
            let [left, top, right, bottom] = self.params.area;
            let area = grid.filter_bounds([left, top, right + 1, bottom + 1]);
            self.params.area = [
                area[0].max(radius),
                area[1].max(radius),
                area[2].saturating_sub(1).min(width - radius - 1),
                area[3].saturating_sub(1).min(height - radius - 1),
            ];
            let noise = crate::nodes::sensor::pool::independent_noise_std(grid.scale);
            for threshold in &mut self.tables {
                *threshold *= noise;
            }
        }
        self
    }

    pub(crate) fn with_controls(
        mut self,
        controls: crate::render::MerrillSpeckleControls,
    ) -> Result<Self> {
        controls.validate()?;
        self.params.detector = [
            u32::from(controls.method == crate::render::MerrillSpeckleMethod::Compact),
            if controls.method == crate::render::MerrillSpeckleMethod::Compact {
                (controls.size - 1) / 2
            } else {
                1
            },
            0,
            0,
        ];
        if controls.threshold != 1. {
            for value in &mut self.tables {
                *value *= controls.threshold;
            }
        }
        Ok(self)
    }
    pub(crate) fn key(&self) -> crate::recipe::Key {
        crate::recipe::Key::pod(&self.params).slice(&self.tables)
    }
}

fn parameters(width: u32, height: u32, active: [u32; 4]) -> Result<Params> {
    let count = width
        .checked_mul(height)
        .ok_or("despeckle dimensions overflow")?;
    if width < 16
        || height < 16
        || !height.is_multiple_of(BANKS)
        || !count.is_multiple_of(BLOCK)
        || active[0] < 5
        || active[1] < 6
        || active[0] >= width / 2
        || active[1] >= height / 2
    {
        return Err("unsupported despeckle geometry".into());
    }
    Ok(Params {
        source: [
            width,
            height,
            count / BLOCK,
            CAPACITY.min((count / BLOCK).div_ceil(BANKS) * BLOCK),
        ],
        detector: [0, 1, 0, 0],
        area: [
            active[0] - 4,
            active[1] - 4,
            width - active[0] + 2,
            height - (active[1] - 4),
        ],
    })
}

fn tables(gains: [f64; 3], adjustment: [f64; 3]) -> Result<Vec<f32>> {
    if gains.iter().any(|v| !v.is_finite() || *v <= 0.)
        || adjustment.iter().any(|v| !v.is_finite() || *v < 0.)
    {
        return Err("invalid speckle table inputs".into());
    }
    let constants = [0x3d08c5117a7e165e, 0x3d00e374a4f8e0b4, 0x3cecd2b297d889bc];
    let floors = [0x3ea5798ee0000000, 0x3eab2dd8e0000000, 0x3e65798ee0000000];
    let mut result = Vec::with_capacity(3 * 4096);
    for c in 0..3 {
        let scale = (f64::from_bits(constants[c]) / gains[c]) as f32;
        for i in 0..4096 {
            let signal = ((i as f32 as f64 * f64::from_bits(0x3f36666666666666)) * scale as f64
                / f64::from_bits(0x3c048ad3caefe280)) as f32;
            let converted =
                (signal.sqrt() as f64 * f64::from_bits(0x3c079ca10c924223) / scale as f64) as f32;
            let product = converted as f64 * f64::from_bits(0x3fe83886594af4f1);
            let noise = (converted as f64)
                .mul_add(product, f64::from_bits(floors[c]))
                .sqrt() as f32;
            let scaled = (noise * adjustment[c] as f32) * 4096.;
            result.push((scaled as f64 / f64::from_bits(0x3ff6666666666666)) as f32);
        }
    }
    if result.iter().any(|v| !v.is_finite()) {
        return Err("nonfinite speckle threshold table".into());
    }
    Ok(result)
}

/// Use calibration's already-rounded WB factors. Rebuilding
/// them from raw metadata can produce slightly different thresholds than the
/// factors actually applied to the image. Include the shared noise adjustment.
pub(crate) fn prepare(
    metadata: &Metadata,
    calibration_gains: [f32; 3],
    noise_scale: f32,
) -> Result<Prepared> {
    if !noise_scale.is_finite() || noise_scale <= 0. {
        return Err("invalid despeckle noise scale".into());
    }
    let gains = calibration_gains.map(f64::from);
    let mut adjustment = [15., 15., 5.];
    if let Some(m) = metadata
        .matrix("DespAdjust")
        .filter(|m| m.encoding == MatrixEncoding::Float32 && m.dimensions == [3])
    {
        if m.values.len() != 3 {
            return Err("invalid float despeckle adjustment".into());
        }
        adjustment = std::array::from_fn(|c| m.values[c] as f32 as f64);
    }
    adjustment = adjustment.map(|v| v * f64::from(noise_scale));
    let active = metadata.record.extent.window;
    let stored = metadata.record.extent.stored;
    let keep = super::areas::rectangle(metadata, stored, "KeepImageArea")?;
    if keep != [0, 0, stored[0], stored[1]] {
        return Err("despeckle requires full-sensor keep geometry".into());
    }
    Ok(Prepared {
        params: parameters(stored[0], stored[1], active)?,
        tables: tables(gains, adjustment)?,
    })
}

pub(crate) fn apply(
    gpu: &Context,
    input: &crate::gpu::ReadGuard,
    original: Option<&crate::gpu::ReadGuard>,
    prepared: &Prepared,
    profile: &mut Profile,
) -> Result<crate::gpu::ReadGuard> {
    let p = prepared.params;
    let count = u64::from(p.source[0]) * u64::from(p.source[1]);
    if input.size() != count * 12 {
        return Err("despeckle input does not match its working extent".into());
    }
    let mut output = gpu.storage("Despeckled sensor layers", count * 12)?;
    if prepared.needs_sensor_codes() {
        let original = original.ok_or("compact despeckle requires sensor codes")?;
        if original.size() != input.size() {
            return Err("compact despeckle inputs must share a working extent".into());
        }
        let uniform = gpu.uniform(&p)?;
        let lookup = gpu.upload("Speckle threshold tables", &prepared.tables)?;
        let mut trace = gpu.trace(profile.mode.gpu(), 1);
        gpu.dispatch(
            Kernel::SpeckleCompact,
            &mut [
                (0, Read(input)),
                (1, Read(&lookup)),
                (2, Read(&uniform)),
                (3, Write(output.write())),
                (7, Read(original)),
            ],
            [p.source[0].div_ceil(8), p.source[1].div_ceil(8)],
            &mut trace,
        );
        gpu.finish_trace(&trace, profile)?;
        return Ok(output);
    }

    let mut marks = gpu.storage(
        "Speckle block ranks",
        u64::from(p.source[2]) * u64::from(BLOCK) * 4,
    )?;
    let mut counts = gpu.storage(
        "Speckle block prefixes and bank counts",
        u64::from(p.source[2] + BANKS) * 4,
    )?;
    let mut records = gpu.storage(
        "Ordered speckle records",
        u64::from(p.source[3]) * u64::from(BANKS) * 8,
    )?;
    let uniform = gpu.uniform(&p)?;
    let lookup = gpu.upload("Speckle threshold tables", &prepared.tables)?;
    let mut trace = gpu.trace(profile.mode.gpu(), 7 + 2 * PARALLEL_ROUNDS);
    gpu.dispatch(
        Kernel::SpeckleDetect,
        &mut [
            (0, Read(input)),
            (1, Read(&lookup)),
            (2, Read(&uniform)),
            (3, Write(output.write())),
            (4, Write(marks.write())),
            (5, Write(counts.write())),
        ],
        [p.source[2], 1],
        &mut trace,
    );
    gpu.dispatch(
        Kernel::SpecklePrefix,
        &mut [(2, Read(&uniform)), (5, Write(counts.write()))],
        [BANKS, 1],
        &mut trace,
    );
    gpu.dispatch(
        Kernel::SpeckleScatter,
        &mut [
            (2, Read(&uniform)),
            (4, Write(marks.write())),
            (5, Read(&counts)),
            (6, Write(records.write())),
        ],
        [p.source[2], 1],
        &mut trace,
    );
    // Scatter replaces block ranks with pending layer flags. Readiness uses a
    // spare record bit, and each dependency round gets a dispatch boundary.
    for _ in 0..PARALLEL_ROUNDS {
        gpu.dispatch(
            Kernel::SpeckleClassifyReady,
            &mut [
                (2, Read(&uniform)),
                (4, Read(&marks)),
                (5, Read(&counts)),
                (6, Write(records.write())),
            ],
            [p.source[3].div_ceil(BLOCK), BANKS],
            &mut trace,
        );
        gpu.dispatch(
            Kernel::SpeckleRepairReady,
            &mut [
                (2, Read(&uniform)),
                (3, Write(output.write())),
                (4, Write(marks.write())),
                (5, Read(&counts)),
                (6, Read(&records)),
            ],
            [p.source[3].div_ceil(BLOCK), BANKS],
            &mut trace,
        );
    }
    // Compact unfinished records so the ordered pass visits only the remainder.
    gpu.dispatch(
        Kernel::SpeckleRemaining,
        &mut [(4, Write(marks.write())), (5, Write(counts.write()))],
        [p.source[2], 1],
        &mut trace,
    );
    gpu.dispatch(
        Kernel::SpecklePrefix,
        &mut [(2, Read(&uniform)), (5, Write(counts.write()))],
        [BANKS, 1],
        &mut trace,
    );
    gpu.dispatch(
        Kernel::SpeckleScatter,
        &mut [
            (2, Read(&uniform)),
            (4, Write(marks.write())),
            (5, Read(&counts)),
            (6, Write(records.write())),
        ],
        [p.source[2], 1],
        &mut trace,
    );
    gpu.dispatch(
        Kernel::SpeckleRepair,
        &mut [
            (2, Read(&uniform)),
            (3, Write(output.write())),
            (5, Read(&counts)),
            (6, Read(&records)),
        ],
        [1, 1],
        &mut trace,
    );
    gpu.finish_trace(&trace, profile)?;
    Ok(output)
}

#[cfg(test)]
#[path = "despeckle_test.rs"]
mod tests;
