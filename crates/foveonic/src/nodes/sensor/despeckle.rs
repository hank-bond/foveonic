//! Prepares camera-based thresholds and bounded dependency rounds for GPU speckle repair.

//!
//! Tables and detector rules adapted from the reference implementation's
//! `despeckle.rs` and `repair.rs`, audited source snapshot based on e47af35.

use crate::{
    graph::{
        contract::{
            Builder, CalibratedLayers, Image, In, InitialContents::Zeroed, NodeIdentity, Out,
            PreparedNode, Run, SensorLayers,
        },
        SupportRule::{Global, Halo},
        Window::Whole,
    },
    recipe::{Key, Shared},
    source::{MatrixEncoding, Metadata, Result},
};
use foveonic_engine::Geometry::Inherited;
mod shader {
    use super::Params;
    crate::gpu::bindings!(sensor::despeckle);
}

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
    pub tables: Shared<f32>,
}

impl Prepared {
    pub(crate) fn needs_sensor_codes(&self) -> bool {
        self.params.detector[0] == 1
    }

    /// The largest ring radius the detector reads.
    pub(crate) fn max_radius(&self) -> u32 {
        self.params.detector[1]
    }
}

pub(crate) struct Thresholds {
    params: Params,
    tables: Vec<f32>,
}

impl Thresholds {
    /// Keep detector support and noise thresholds in the supplied image's units.
    pub(crate) fn on_grid(mut self, grid: Option<crate::render::WorkingGrid>) -> Prepared {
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
        Prepared {
            params: self.params,
            tables: self.tables.into(),
        }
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
            for threshold in &mut self.tables {
                *threshold *= controls.threshold;
            }
        }
        Ok(self)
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
) -> Result<Thresholds> {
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
    Ok(Thresholds {
        params: parameters(stored[0], stored[1], active)?,
        tables: tables(gains, adjustment)?,
    })
}

impl NodeIdentity for Prepared {
    fn node_key(&self, _: &str) -> Key {
        Key::pod(&self.params).with_shared(&self.tables)
    }

    fn account_node(&self, retained: &mut crate::recipe::RetainedBytes) -> Option<()> {
        self.tables.account(retained);
        Some(())
    }
}

pub(crate) struct Ports {
    pub layers: In<Self, CalibratedLayers>,
    pub original: Option<In<Self, SensorLayers>>,
    pub output: Out<Self, CalibratedLayers>,
}

impl PreparedNode for Prepared {
    type Ports = Ports;
    type Output = Image<CalibratedLayers>;
    fn node_label(&self) -> &'static str {
        "submit despeckle"
    }

    fn describe_ports(&self, b: &mut Builder<Ports>) -> Ports {
        b.require_extent([self.params.source[0], self.params.source[1]]);
        let compact = self.needs_sensor_codes();
        let halo = |radius| Halo {
            radius,
            alignment: 1,
        };
        Ports {
            layers: b.input(
                CalibratedLayers,
                if compact {
                    halo(self.max_radius())
                } else {
                    Global
                },
                Whole,
            ),
            original: compact.then(|| b.input(SensorLayers, halo(SENSOR_CODE_REACH), Whole)),
            output: b.output("despeckle.layers", CalibratedLayers, Inherited),
        }
    }

    fn execute(&self, ctx: &mut Run<Ports>, ports: Ports) -> Result<Self::Output> {
        let [_, _, blocks, capacity] = self.params.source;
        let input_pixels = ctx.read(ports.layers).binding();
        let mut output = ctx.zeroed(ports.output, "Despeckled sensor layers")?;
        let params = &ctx.uniform(&self.params)?;
        let lookup = ctx.upload_table("Speckle threshold tables", &self.tables)?;
        let thresholds = lookup.binding();
        if let Some(original) = ports.original {
            shader::Compact {
                input_pixels,
                thresholds,
                params,
                pixels: output.binding(),
                original_pixels: ctx.read(original).binding(),
            }
            .dispatch(ctx);
            return Ok(output);
        }
        let mut marks = ctx.scratch_plane_over("Speckle block ranks", Zeroed, [blocks, BLOCK])?;
        let mut counts = ctx.scratch_plane_over(
            "Speckle block prefixes and bank counts",
            Zeroed,
            [blocks + BANKS, 1],
        )?;
        let mut records =
            ctx.scratch_plane_over("Ordered speckle records", Zeroed, [capacity, BANKS])?;
        let cells = [blocks * BLOCK, 1];
        shader::Detect {
            input_pixels,
            thresholds,
            params,
            pixels: output.binding(),
            marks: marks.write(),
            counts: counts.write(),
        }
        .dispatch_over(ctx.gpu, cells);
        shader::Prefix {
            params,
            counts: counts.write(),
        }
        .dispatch_over(ctx.gpu, [BANKS, 1]);
        shader::Scatter {
            params,
            marks: marks.write(),
            counts: counts.read(),
            records: records.write(),
        }
        .dispatch_over(ctx.gpu, cells);
        // Scatter replaces block ranks with pending layer flags. Readiness uses a
        // spare record bit, and each dependency round gets a dispatch boundary.
        for _ in 0..PARALLEL_ROUNDS {
            shader::ClassifyReady {
                params,
                marks: marks.read(),
                counts: counts.read(),
                records: records.write(),
            }
            .dispatch_over(ctx.gpu, [capacity, BANKS]);
            shader::RepairReady {
                params,
                pixels: output.binding(),
                marks: marks.write(),
                counts: counts.read(),
                records: records.read(),
            }
            .dispatch_over(ctx.gpu, [capacity, BANKS]);
        }
        // Compact unfinished records so the ordered pass visits only the remainder.
        shader::Remaining {
            marks: marks.write(),
            counts: counts.write(),
        }
        .dispatch_over(ctx.gpu, cells);
        shader::Prefix {
            params,
            counts: counts.write(),
        }
        .dispatch_over(ctx.gpu, [BANKS, 1]);
        shader::Scatter {
            params,
            marks: marks.write(),
            counts: counts.read(),
            records: records.write(),
        }
        .dispatch_over(ctx.gpu, cells);
        shader::Repair {
            params,
            pixels: output.binding(),
            counts: counts.read(),
            records: records.read(),
        }
        .dispatch_over(ctx.gpu, [1, 1]);
        Ok(output)
    }
}

#[cfg(test)]
#[path = "despeckle_test.rs"]
mod tests;
