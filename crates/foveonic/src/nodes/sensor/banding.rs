//! Prepares coordinate-only row-correction weights while keeping photo measurements on the GPU.

//!
//! Adapted with owner permission from Foveonic banding/mod.rs and patches.rs at
//! e47af35. Host fitting matrices depend only on fixed geometric polynomial bases.
mod shader {
    use super::{Batch, Params, Patch};
    crate::gpu::bindings!(sensor::banding);
}
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Batch {
    value: [u32; 4],
}
use crate::graph::{
    contract::{
        Builder, CalibratedLayers, Image, In, InitialContents::Unspecified, Out, PreparedNode,
        ReadBinding, RowOffsets, Run, Slot, TableSlot, Uniform, UniformSlot,
    },
    StoredRegion, SupportRule, Window,
};
use crate::source::{MatrixEncoding, Metadata, Result};
use foveonic_engine::Geometry::Fixed;

// Largest selected polynomial basis. Match the coefficient slots in banding.wgsl.
const MAX_FIT_COEFFICIENTS: u32 = 6;
const ROW_BANKS: u32 = 8;
const MAX_PATCH_SIDE: u32 = 151;
const PATCH_SIZES: [(u32, u32); 3] = [(31, 3), (73, 6), (MAX_PATCH_SIDE, MAX_FIT_COEFFICIENTS)];

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    source: [u32; 4],
    area: [u32; 4],
    values: [f32; 4],
    gains: [f32; 4],
    output_bounds: [u32; 4],
}
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Patch {
    geometry: [u32; 4],
    storage: [u32; 4],
}
struct PatchRows<P> {
    slot: UniformSlot<P, Batch>,
    batch: Batch,
    columns: u32,
    origins: Vec<u32>,
}

struct Layout<P> {
    params: Params,
    batches: Vec<PatchRows<P>>,
    residual_samples: u32,
    weights: usize,
}

struct Tables {
    patches: Vec<Patch>,
    tables: Vec<f32>,
    links: Vec<u32>,
    rows: Vec<[u32; 2]>,
}

/// Cheap graph identity. Fitting tables are materialized only for executed work.
#[derive(Clone)]
pub(crate) struct Description {
    params: Params,
    native_height: u32,
    scale: crate::render::Scale,
    origin: [u32; 2],
}
impl Description {
    pub(crate) fn image_slot(&self) -> usize {
        self.handles().image.slot()
    }

    pub(crate) fn key(&self) -> crate::recipe::Key {
        crate::recipe::Key::pod(&self.params).join(crate::recipe::Key::pod(&[
            self.native_height,
            self.scale.divisor(),
            self.origin[0],
            self.origin[1],
        ]))
    }
    /// Preserve physical patch-bank phase while restricting corrected output storage.
    fn for_region(mut self, bounds: [u32; 4]) -> Result<Self> {
        if (0..2).any(|a| bounds[a] >= bounds[a + 2] || bounds[a + 2] > self.params.source[a]) {
            return Err("invalid row-correction output bounds".into());
        }
        self.params.output_bounds = bounds;
        Ok(self)
    }
    /// Patch evidence spans the active width. Rows within the largest
    /// complete patch side contribute to any requested row.
    pub(crate) fn patch_side(&self) -> u32 {
        self.working_side(MAX_PATCH_SIDE)
    }
    fn working_side(&self, native: u32) -> u32 {
        (native.div_ceil(self.scale.divisor()) | 1).max(3)
    }
    pub(crate) fn compact_bounds(&self) -> Option<[u32; 4]> {
        (self.params.output_bounds != [0, 0, self.params.source[0], self.params.source[1]])
            .then_some(self.params.output_bounds)
    }
    fn output_extent(&self) -> [u32; 2] {
        let [l, t, r, b] = self.params.output_bounds;
        [r - l, b - t]
    }

    pub(crate) fn prepare_region(&self, bounds: [u32; 4]) -> Result<Option<(Self, StoredRegion)>> {
        if bounds == self.params.output_bounds {
            return Ok(None);
        }
        let node = self.clone().for_region(bounds)?;
        Ok(Some((
            node,
            StoredRegion {
                bounds,
                restart_from_inputs: true,
            },
        )))
    }
    pub(crate) fn on_grid(mut self, grid: Option<crate::render::WorkingGrid>) -> Self {
        if let Some(grid) = grid {
            self.params.source[..2].copy_from_slice(&grid.extent);
            self.params.area = grid.bounds(self.params.area);
            self.params.output_bounds = [0, 0, grid.extent[0], grid.extent[1]];
            self.scale = grid.scale;
            self.origin = grid.origin;
        }
        self
    }
}

fn matrices(side: u32, coefficients: u32) -> Result<(u32, Vec<f32>, Vec<f32>)> {
    if !(3..=MAX_PATCH_SIDE).contains(&side)
        || side.is_multiple_of(2)
        || ![3, 6].contains(&coefficients)
    {
        return Err("unsupported row-banding patch side".into());
    }
    let n = coefficients as usize;
    let count = (side * side) as usize;
    let center = (side as f32 + 1.) * 0.5;
    let mut basis = Vec::with_capacity(count * n);
    for y in 0..side {
        let y = (y + 1) as f32 - center;
        for x in 0..side {
            let x = (x + 1) as f32 - center;
            if n == 3 {
                basis.extend([y, x, 1.]);
            } else {
                basis.extend([y * y, x * x, y * x, y, x, 1.]);
            }
        }
    }
    // These three fixed geometric fits have no singular value near the native
    // 1e-4 cutoff, so a small double-precision solve is sufficient here.
    // The weights depend only on coordinates, not on photo samples.
    let mut gram = [[0_f64; 12]; 6];
    for row in basis.chunks(n) {
        for i in 0..n {
            for j in 0..n {
                gram[i][j] = f64::from(row[i]).mul_add(f64::from(row[j]), gram[i][j]);
            }
        }
    }
    for (i, row) in gram.iter_mut().enumerate().take(n) {
        row[n + i] = 1.;
    }
    for k in 0..n {
        let pivot = (k..n)
            .max_by(|&i, &j| gram[i][k].abs().total_cmp(&gram[j][k].abs()))
            .unwrap();
        gram.swap(k, pivot);
        let divisor = gram[k][k];
        if !divisor.is_finite() || divisor.abs() < 1e-12 {
            return Err("singular geometric banding basis".into());
        }
        for value in &mut gram[k][..2 * n] {
            *value /= divisor;
        }
        let pivot = gram[k];
        for (i, row) in gram.iter_mut().enumerate().take(n) {
            if i == k {
                continue;
            }
            let factor = row[k];
            for (value, pivot) in row[..2 * n].iter_mut().zip(&pivot[..2 * n]) {
                *value = (-factor).mul_add(*pivot, *value);
            }
        }
    }
    let mut inverse = vec![0_f32; count * n];
    for k in 0..n {
        for sample in 0..count {
            let mut value = 0_f64;
            for j in 0..n {
                value = gram[k][n + j].mul_add(f64::from(basis[sample * n + j]), value);
            }
            inverse[k * count + sample] = value as f32;
        }
    }
    Ok((n as u32, basis, inverse))
}

pub(crate) fn describe(metadata: &Metadata, calibration_gains: [f32; 3]) -> Result<Description> {
    let area = metadata.record.extent.window;
    let stored = metadata.record.extent.stored;
    if super::areas::rectangle(metadata, stored, "KeepImageArea")? != [0, 0, stored[0], stored[1]] {
        return Err("row correction requires full-sensor keep geometry".into());
    }
    let iso = match metadata
        .matrix("CaptureISO")
        .filter(|m| m.encoding == MatrixEncoding::Float32 && m.dimensions == [1])
    {
        None => 0.,
        Some(m) if m.values.len() == 1 && (m.values[0] as f32).is_finite() => m.values[0] as f32,
        Some(_) => return Err("invalid row-correction capture ISO".into()),
    };
    if calibration_gains.iter().any(|v| !v.is_finite() || *v <= 0.) {
        return Err("invalid row-correction gains".into());
    }
    let params = Params {
        source: [metadata.width() as u32, metadata.height() as u32, 0, 0],
        area,
        values: [
            0.,
            if iso < 800. {
                0.75
            } else {
                f32::from_bits(0x3f99999a)
            },
            0.,
            0.,
        ],
        output_bounds: [0, 0, metadata.width() as u32, metadata.height() as u32],
        gains: [
            calibration_gains[0],
            calibration_gains[1],
            calibration_gains[2],
            0.,
        ],
    };
    Ok(Description {
        params,
        native_height: metadata.height() as u32,
        scale: crate::render::Scale::NATIVE,
        origin: [0; 2],
    })
}

impl Description {
    // Keep planning proportional to patch rows. Only execution needs the
    // matrices, individual patches and per-pixel-row contribution links.
    fn layout<P>(&self, builder: &mut Builder<P>) -> Result<Layout<P>> {
        let mut params = self.params;
        let area = params.area;
        let [width, height, ..] = params.source;
        let mut batches = Vec::new();
        let mut residual_samples = 0;
        let mut weights = 0;
        let bank_height = (area[3] - area[1]) / ROW_BANKS;
        for (native_side, coefficients) in PATCH_SIZES {
            let side = self.working_side(native_side);
            let columns = (area[2] - area[0]) / side;
            if columns == 0 {
                continue;
            }
            let mut origins = Vec::new();
            for bank in 0..ROW_BANKS {
                let base = if bank == 0 {
                    area[1]
                } else {
                    // Bank phase belongs to the physical sensor, independently of
                    // working-grid padding and filter support.
                    bank * (self.native_height / ROW_BANKS) / self.scale.divisor() + self.origin[1]
                };
                // Only the last bank omits a partial row of patches.
                let rows = if bank == ROW_BANKS - 1 {
                    bank_height / side
                } else {
                    bank_height.div_ceil(side)
                };
                let rows = rows.min(height.saturating_sub(base + 1) / side);
                if rows > 0 && area[0] + columns * side > width {
                    return Err("row patch bank exceeds full sensor".into());
                }
                for row in 0..rows {
                    let y = base + row * side;
                    // Output y consumes row y+1. Each patch contributes rows
                    // origin+1 through origin+side across the full active width.
                    if y < params.output_bounds[3] && y + side > params.output_bounds[1] {
                        origins.push(y);
                    }
                }
            }
            if origins.is_empty() {
                continue;
            }
            let count = u32::try_from(origins.len())?
                .checked_mul(columns)
                .ok_or("too many row patches")?;
            let contributions = count
                .checked_mul(side)
                .ok_or("row contribution workspace overflow")?;
            let batch_samples = contributions
                .checked_mul(side)
                .ok_or("row sample workspace overflow")?;
            residual_samples = residual_samples.max(batch_samples);
            weights += (2 * side * side * coefficients) as usize;
            let batch = Batch {
                value: [params.source[2], count, side, coefficients],
            };
            params.source[2] += count;
            params.source[3] = params.source[3]
                .checked_add(contributions)
                .ok_or("row contribution workspace overflow")?;
            batches.push(PatchRows {
                slot: builder.uniform(),
                batch,
                columns,
                origins,
            });
        }
        Ok(Layout {
            params,
            batches,
            residual_samples,
            weights,
        })
    }
}

impl<P> Layout<P> {
    fn materialize(&self) -> Result<Tables> {
        let [_, height, count, contributions] = self.params.source;
        let mut patches = Vec::with_capacity(count as usize);
        let mut tables = Vec::with_capacity(self.weights);
        let mut links = vec![Vec::new(); height as usize];
        let mut start = 0;
        for rows in &self.batches {
            let [_, _, side, coefficients] = rows.batch.value;
            let (n, basis, inverse) = matrices(side, coefficients)?;
            let table = tables.len() as u32;
            // The basis is stored column by column (x outer) like the fit weights. Residual lanes
            // walk along rows, so upload it row by row to keep their reads adjacent.
            let terms = n as usize;
            for y in 0..side {
                for x in 0..side {
                    let at = (x * side + y) as usize * terms;
                    tables.extend_from_slice(&basis[at..at + terms]);
                }
            }
            tables.extend(inverse);
            // Each patch size reuses the same residual plane from the start.
            let mut samples = 0;
            for &origin_y in &rows.origins {
                for column in 0..rows.columns {
                    let origin_x = self.params.area[0] + column * side;
                    patches.push(Patch {
                        geometry: [origin_x, origin_y, side, n],
                        storage: [table, samples, start, 0],
                    });
                    for y in 0..side {
                        links[(origin_y + y + 1) as usize].push(start + y);
                    }
                    samples += side * side;
                    start += side;
                }
            }
        }
        let mut rows = Vec::with_capacity(height as usize);
        let mut flattened_links = Vec::with_capacity(contributions as usize);
        for row in links {
            rows.push([flattened_links.len() as u32, row.len() as u32]);
            flattened_links.extend(row);
        }
        Ok(Tables {
            patches,
            tables,
            links: flattened_links,
            rows,
        })
    }
}

struct Fit {
    layout: Layout<Ports>,
    patches: TableSlot<Ports, Patch>,
    tables: TableSlot<Ports, f32>,
    ranges: TableSlot<Ports, [u32; 2]>,
    links: TableSlot<Ports, u32>,
    coefficients: Slot<Ports, [f32; 3]>,
    residuals: Slot<Ports, [f32; 3]>,
    accepted: Slot<Ports, u32>,
    means: Slot<Ports, [f32; 4]>,
}

impl Fit {
    fn declare(b: &mut Builder<Ports>, layout: Layout<Ports>) -> Option<Self> {
        if layout.batches.is_empty() {
            return None;
        }
        let [_, height, count, contributions] = layout.params.source;
        Some(Self {
            patches: b.table_slot("Row patch traversal", count as usize),
            tables: b.table_slot("Geometric fitting basis and inverse", layout.weights),
            ranges: b.table_slot("Row contribution ranges", height as usize),
            links: b.table_slot("Stable row contribution links", contributions as usize),
            // Fit and residual_field agree on the active terms. The remaining
            // coefficient slots in a three-term fit are never read.
            coefficients: b.plane(
                "Row patch fitted coefficients",
                Unspecified,
                Fixed([count, MAX_FIT_COEFFICIENTS]),
            ),
            residuals: b.plane(
                "Reused row patch residual workspace",
                Unspecified,
                Fixed([layout.residual_samples, 1]),
            ),
            accepted: b.plane(
                "Row patch correlation acceptance",
                Unspecified,
                Fixed([count, 1]),
            ),
            means: b.plane(
                "Ordered row patch contributions",
                Unspecified,
                Fixed([contributions, 1]),
            ),
            layout,
        })
    }
}

pub(crate) struct Ports {
    pub input: In<Self, CalibratedLayers>,
    pub image: Out<Self, CalibratedLayers>,
    rows: Out<Self, RowOffsets>,
    fit: Option<Fit>,
    params: Option<UniformSlot<Self, Params>>,
}

impl crate::graph::contract::NodeIdentity for Description {
    fn node_key(&self, _: &str) -> crate::recipe::Key {
        self.key()
    }
    fn account_node(&self, _bytes: &mut crate::recipe::RetainedBytes) -> Option<()> {
        Some(())
    }
}

impl PreparedNode for Description {
    const DECLARES_SCRATCH: bool = true;

    fn node_label(&self) -> &'static str {
        "submit row banding correction"
    }
    type Ports = Ports;
    type Output = (Option<Image<CalibratedLayers>>, Image<RowOffsets>);

    fn describe_ports(&self, builder: &mut Builder<Ports>) -> Ports {
        builder.require_extent([self.params.source[0], self.params.source[1]]);
        let input = builder.input(
            CalibratedLayers,
            SupportRule::Rows {
                radius: self.patch_side(),
            },
            Window::Whole,
        );
        let image = builder.output(
            "banding.layers",
            CalibratedLayers,
            Fixed(self.output_extent()),
        );
        // A crop indexes the full-height table but fits only the rows it needs.
        // Requesting the table itself requires all the fits.
        let rows = builder.output_with_support_rule(
            "banding.rows",
            RowOffsets,
            Fixed([1, self.params.source[1]]),
            SupportRule::Global,
        );
        builder.always_written(&rows);
        let fit = builder
            .over_grid(|b, _| {
                let layout = self.layout(b)?;
                Ok(Fit::declare(b, layout))
            })
            .flatten();
        let params = (fit.is_some() || (builder.needed(&image) && self.compact_bounds().is_some()))
            .then(|| builder.uniform());
        Ports {
            input,
            image,
            rows,
            fit,
            params,
        }
    }

    fn execute(&self, ctx: &mut Run<'_, Ports>, ports: Ports) -> Result<Self::Output> {
        let input = ctx.read(ports.input);
        let mut offsets = if ports.fit.is_some() {
            ctx.output(ports.rows)?
        } else {
            ctx.zeroed(ports.rows, "Applied row biases and sample counts")?
        };
        let params = if let Some(slot) = ports.params {
            let value = ports
                .fit
                .as_ref()
                .map_or(&self.params, |fit| &fit.layout.params);
            let params = ctx.upload_uniform(slot, value)?;
            if let Some(fit) = ports.fit {
                fit_rows(ctx, input.binding(), fit, &params, &mut offsets)?;
            }
            Some(params)
        } else {
            None
        };
        let image = if ctx.needed(&ports.image) {
            let mut output = ctx.output(ports.image)?;
            if let Some(params) = &params {
                shader::Apply {
                    pixels: input.binding(),
                    params,
                    offsets: offsets.read(),
                    output: output.binding(),
                }
                .dispatch_over(ctx.gpu, self.output_extent());
            } else {
                ctx.gpu
                    .copy(input.buffer(), output.write(), input.buffer().size());
            }
            Some(output)
        } else {
            None
        };
        Ok((image, offsets))
    }
}

fn fit_rows(
    ctx: &mut Run<Ports>,
    pixels: ReadBinding<'_, f32>,
    fit: Fit,
    params: &Uniform<Params>,
    offsets: &mut Image<RowOffsets>,
) -> Result<()> {
    let p = fit.layout.materialize()?;
    let patches = ctx.upload_declared(fit.patches, &p.patches)?;
    let tables = ctx.upload_declared(fit.tables, &p.tables)?;
    let count = fit.layout.params.source[2];
    let mut coefficients = ctx.acquire(fit.coefficients)?.flatten();
    let mut residuals = ctx.acquire(fit.residuals)?.flatten();
    let mut accepted = ctx.acquire(fit.accepted)?;
    let mut means = ctx.acquire(fit.means)?;
    shader::Fit {
        pixels,
        patches: patches.binding(),
        params,
        tables: tables.binding(),
        coefficients: coefficients.write(),
    }
    .dispatch_over(ctx.gpu, [count * MAX_FIT_COEFFICIENTS, 1]);
    for rows in fit.layout.batches {
        let [_, count, side, _] = rows.batch.value;
        let batch = &ctx.upload_uniform(rows.slot, &rows.batch)?;
        shader::ResidualField {
            pixels,
            patches: patches.binding(),
            params,
            tables: tables.binding(),
            coefficients: coefficients.read(),
            residuals: residuals.write(),
            batch,
        }
        .dispatch_over(ctx.gpu, [side * side, count]);
        shader::Quality {
            pixels,
            patches: patches.binding(),
            params,
            residuals: residuals.read(),
            accepted: accepted.write(),
            batch,
        }
        .dispatch_groups(ctx.gpu, [count, 1]);
        shader::RowMeans {
            patches: patches.binding(),
            residuals: residuals.read(),
            accepted: accepted.read(),
            means: means.write(),
            batch,
        }
        .dispatch_over(ctx.gpu, [side, count]);
    }
    drop((residuals, coefficients, accepted, patches, tables));
    let ranges = ctx.upload_declared(fit.ranges, &p.rows)?;
    let links = ctx.upload_declared(fit.links, &p.links)?;
    shader::ReduceRows {
        params,
        means: means.read(),
        row_ranges: ranges.binding(),
        links: links.binding(),
        offsets: offsets.binding(),
    }
    .dispatch_over(ctx.gpu, [fit.layout.params.source[1], 1]);
    Ok(())
}

#[cfg(test)]
#[path = "banding_test.rs"]
mod tests;
