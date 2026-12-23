//! Projects original camera clipping evidence and recovers highlights on the working grid.

//!
//! Adapted with owner permission from Foveonic source.rs, gains.rs, highlight.rs,
//! and preprocess.rs at e47af35, including the owner's existing highlight changes.
use super::clipping_layout::{CLIPPED_CHANNELS, CLIPPING_BITS, CLIPPING_PIXELS_PER_WORD};
use crate::{
    graph::{
        contract::{
            Builder, CalibratedLayers, Image, In, InitialContents::Unspecified, NodeIdentity, Out,
            PreparedNode, Run, ScalarField, Scratch, Slot, TableSlot, Uniform, UniformSlot,
        },
        SupportRule::Global,
        Window::Whole,
    },
    source::{MatrixEncoding, Metadata, Result},
};
use foveonic_engine::Geometry::{Fixed, Inherited};
use std::sync::Arc;
mod shader {
    use super::Params;
    crate::gpu::bindings!(sensor::highlight);
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
#[cfg_attr(test, derive(Default))]
pub(crate) struct Params {
    pub extent: [u32; 2],
    /// Set from the working extent and donor limit when processing.
    pub donor_step: u32,
    pub donor_columns: u32,
    pub area: [u32; 4],
    pub value: [f32; 4],
}
#[derive(Clone)]
#[cfg_attr(test, derive(Default))]
pub(crate) struct Prepared {
    pub params: Params,
    /// Original camera evidence is materialized on this grid only when needed.
    pub flags: Option<crate::recipe::Shared<u32>>,
    pub grid: Option<crate::render::WorkingGrid>,
    /// At most this many donor sites, sampled on a power-of-two grid; None uses every site.
    pub donor_limit: Option<u32>,
}

/// The smallest power-of-two sampling step that keeps the donor sites within `limit`.
fn donor_step([width, height]: [u32; 2], limit: Option<u32>) -> u32 {
    let mut step = 1;
    if let Some(limit) = limit {
        while width.div_ceil(step) * height.div_ceil(step) > limit {
            step *= 2;
        }
    }
    step
}

impl Prepared {
    pub(crate) fn on_grid(mut self, grid: Option<crate::render::WorkingGrid>) -> Self {
        self.grid = grid;
        if grid.is_some() {
            // Materialized flags belong to the previous grid. Rebuild lazily
            // from immutable camera metadata at execution.
            self.flags = None;
        }
        self
    }
    pub(crate) fn with_donor_limit(mut self, limit: Option<u32>) -> Self {
        self.donor_limit = limit;
        self
    }
    /// The limit itself is not keyed: grids small enough to use every donor share a key.
    pub(crate) fn sampling_key(&self) -> crate::recipe::Key {
        let mut key = crate::recipe::Key::pod(&self.params)
            .with(&donor_step(self.extent(), self.donor_limit));
        if let Some(grid) = self.grid {
            key = key
                .with(&grid.scale.divisor())
                .with(&grid.extent)
                .with(&grid.origin);
        }
        key
    }
    fn extent(&self) -> [u32; 2] {
        self.grid.map_or(self.params.extent, |grid| grid.extent)
    }
    fn processing_params(&self) -> Params {
        let mut params = self.params;
        let [width, height] = self.extent();
        params.extent = [width, height];
        if let Some(grid) = self.grid {
            let [l, t, r, b] = self.params.area;
            let bounds = grid.bounds([l, t, r + 1, b + 1]);
            let radius = (2. * grid.scale.factor()).round().max(1.) as u32;
            params.area = [
                bounds[0].max(radius),
                bounds[1].max(radius),
                bounds[2]
                    .saturating_sub(1)
                    .min(width.saturating_sub(radius + 1)),
                bounds[3]
                    .saturating_sub(1)
                    .min(height.saturating_sub(radius + 1)),
            ];
            params.value[1] = 1. / ((2 * radius + 1) * (2 * radius + 1)) as f32;
            params.value[2] = radius as f32;
            params.value[3] = 1.;
        }
        params.donor_step = donor_step([width, height], self.donor_limit);
        params.donor_columns = width.div_ceil(params.donor_step);
        params
    }
    pub(crate) fn key(&self) -> crate::recipe::Key {
        let key = self.sampling_key().with(&u32::from(self.flags.is_some()));
        if let Some(flags) = &self.flags {
            key.join(flags.key())
        } else {
            key
        }
    }
}

fn unsigned(v: f64) -> Result<u32> {
    if !v.is_finite() || v.fract() != 0. || !(0. ..=u32::MAX as f64).contains(&v) {
        Err("invalid original saturation/geometry value".into())
    } else {
        Ok(v as u32)
    }
}
/// One word per pixel, for tests that compare maps directly.
#[cfg(test)]
fn saturation(metadata: &Metadata) -> Result<Vec<u32>> {
    let packed = clipping(metadata, None)?;
    Ok((0..metadata.width() * metadata.height())
        .map(|pixel| clipping_at(&packed, pixel))
        .collect())
}

const CLIPPING_FIELD: u32 = 15;

/// The words of a packed clipping map over this many pixels.
pub(crate) fn clipping_words(pixels: usize) -> usize {
    pixels.div_ceil(CLIPPING_PIXELS_PER_WORD)
}

fn clipping_length([width, height]: [u32; 2]) -> usize {
    clipping_words(width as usize * height as usize)
}

/// The bytes of a packed clipping map over this many pixels.
#[cfg(test)]
pub(crate) fn clipping_bytes(pixels: u64) -> u64 {
    clipping_words(pixels as usize) as u64 * 4
}
/// The clipped channels of one pixel in a packed clipping map.
pub(crate) fn clipping_at(flags: &[u32], pixel: usize) -> u32 {
    let shift = pixel % CLIPPING_PIXELS_PER_WORD * CLIPPING_BITS;
    (flags[pixel / CLIPPING_PIXELS_PER_WORD] >> shift) & CLIPPED_CHANNELS
}
/// Replaces one pixel's clipped channels in a packed clipping map.
fn set_clipping(flags: &mut [u32], pixel: usize, channels: u32) {
    let shift = pixel % CLIPPING_PIXELS_PER_WORD * CLIPPING_BITS;
    let word = &mut flags[pixel / CLIPPING_PIXELS_PER_WORD];
    *word = *word & !(CLIPPING_FIELD << shift) | (channels & CLIPPED_CHANNELS) << shift;
}

fn mark_clipping(flags: &mut [u32], pixel: usize, channel: u32) {
    set_clipping(flags, pixel, clipping_at(flags, pixel) | channel);
}
/// Packs one word per pixel, for tests that write clipping by hand.
#[cfg(test)]
pub(crate) fn pack_clipping(dense: &[u32]) -> Vec<u32> {
    let mut flags = vec![0; clipping_words(dense.len())];
    for (pixel, &channels) in dense.iter().enumerate() {
        set_clipping(&mut flags, pixel, channels);
    }
    flags
}

/// Clipping is immutable camera metadata. Decode runs directly onto their
/// requested cells, without allocating or uploading a native-size flag image.
pub(crate) fn clipping(
    metadata: &Metadata,
    grid: Option<crate::render::WorkingGrid>,
) -> Result<Vec<u32>> {
    let count = metadata
        .width()
        .checked_mul(metadata.height())
        .ok_or("saturation geometry overflow")?;
    let extent = grid.map_or(metadata.record.extent.stored, |g| g.extent);
    let mut flags = vec![0_u32; clipping_length(extent)];
    let mut mark = |mut begin: usize, end: usize, bit: u32| {
        if let Some(grid) = grid {
            let d = grid.scale.divisor() as usize;
            let width = metadata.width();
            while begin < end {
                let row = begin / width;
                let stop = end.min((row + 1) * width);
                let y = row / d + grid.origin[1] as usize;
                let first = begin % width / d + grid.origin[0] as usize;
                let last = (stop - 1) % width / d + grid.origin[0] as usize + 1;
                let offset = y * extent[0] as usize;
                for cell in offset + first..offset + last {
                    mark_clipping(&mut flags, cell, bit);
                }
                begin = stop;
            }
        } else {
            for pixel in begin..end {
                mark_clipping(&mut flags, pixel, bit);
            }
        }
    };
    for (c, suffix) in ["R", "G", "B"].into_iter().enumerate() {
        let runs = format!("SatMap{suffix}");
        let full = format!("SatMapFull{suffix}");
        let bit = 4 >> c;
        if let Some(m) = metadata.matrix(&runs) {
            let values = m
                .values
                .iter()
                .copied()
                .map(unsigned)
                .collect::<Result<Vec<_>>>()?;
            if values.len() % 2 != 1 {
                return Err(format!("invalid {runs} run count").into());
            }
            let mut position = 0_usize;
            for pair in values[..values.len() - 1].as_chunks::<2>().0 {
                let begin = position
                    .checked_add(pair[0] as usize)
                    .ok_or("saturation gap overflow")?;
                let end = begin
                    .checked_add(pair[1] as usize)
                    .ok_or("saturation run overflow")?;
                if end > count {
                    return Err(format!("{runs} exceeds sensor").into());
                }
                mark(begin, end, bit);
                position = end;
            }
            if position.checked_add(*values.last().unwrap() as usize) != Some(count) {
                return Err(format!("{runs} does not describe full sensor").into());
            }
        } else if let Some(m) = metadata.matrix(&full) {
            for &v in &m.values {
                let p = unsigned(v)? as usize;
                if p >= count {
                    return Err(format!("{full} exceeds sensor").into());
                }
                mark(p, p + 1, bit);
            }
        } else {
            return Err(format!("missing original {suffix} saturation map").into());
        }
    }
    if let Some(grid) = grid {
        // Match numerical pooling's edge replication, including its halo.
        for y in 0..extent[1] {
            for x in 0..extent[0] {
                let sx = x.saturating_sub(grid.origin[0]).min(grid.logical[0] - 1) + grid.origin[0];
                let sy = y.saturating_sub(grid.origin[1]).min(grid.logical[1] - 1) + grid.origin[1];
                let channels = clipping_at(&flags, (sy * extent[0] + sx) as usize);
                set_clipping(&mut flags, (y * extent[0] + x) as usize, channels);
            }
        }
    }
    Ok(flags)
}

pub(super) fn clipping_flags<P>(
    ctx: &Run<P>,
    grid: Option<crate::render::WorkingGrid>,
) -> Result<crate::recipe::Shared<u32>> {
    let flags = (ctx.clipping)(grid)?;
    if flags.len() != clipping_length(ctx.extent) {
        return Err("original saturation map has the wrong sensor extent".into());
    }
    Ok(flags)
}

pub(crate) fn clipping_key(grid: Option<crate::render::WorkingGrid>) -> crate::recipe::Key {
    match grid {
        Some(g) => crate::recipe::Key::pod(&g.native)
            .with(&g.scale.divisor())
            .with(&g.extent)
            .with(&g.origin),
        None => crate::recipe::Key::default(),
    }
}

pub(crate) fn validate_threshold(ev: Option<f32>) -> Result<()> {
    if ev.is_some_and(|v| !(-2. ..=2.).contains(&v)) {
        return Err("highlight threshold must be in -2..2 EV".into());
    }
    Ok(())
}

#[cfg(test)]
pub(crate) fn prepare(metadata: &Metadata, threshold_ev: Option<f32>) -> Result<Prepared> {
    prepare_with_flags(metadata, threshold_ev, None)
}

#[cfg(test)]
pub(crate) fn prepare_with_flags(
    metadata: &Metadata,
    threshold_ev: Option<f32>,
    flags: Option<crate::recipe::Shared<u32>>,
) -> Result<Prepared> {
    prepare_description(metadata, threshold_ev, flags, false)
}

/// Authors the exact numerical recipe without expanding native clipping evidence.
pub(crate) fn deferred(metadata: &Metadata, threshold_ev: Option<f32>) -> Result<Prepared> {
    prepare_description(metadata, threshold_ev, None, true)
}

fn prepare_description(
    metadata: &Metadata,
    threshold_ev: Option<f32>,
    flags: Option<crate::recipe::Shared<u32>>,
    deferred: bool,
) -> Result<Prepared> {
    validate_threshold(threshold_ev)?;
    let count = metadata
        .width()
        .checked_mul(metadata.height())
        .ok_or("highlight geometry overflow")?;
    if metadata.width() < 5 || metadata.height() < 5 || count > u32::MAX as usize / 3 {
        return Err("unsupported highlight geometry".into());
    }
    if flags
        .as_ref()
        .is_some_and(|flags| flags.len() != clipping_words(count))
    {
        return Err("original saturation map has the wrong sensor extent".into());
    }
    let mut area = super::merrill_areas::frame(metadata)?;
    // Reduced captures leave less padding. Keep the work region inside the
    // sensor while reserving the kernel’s two-pixel halo.
    area[1] = area[1].max(2);
    area[3] = area[3].min(metadata.height() as u32 - 3);
    if area[0] < 2
        || area[1] < 2
        || area[0] > area[2]
        || area[1] > area[3]
        || area[2] as usize + 2 >= metadata.width()
        || area[3] as usize + 2 >= metadata.height()
    {
        return Err("invalid highlight work rectangle".into());
    }
    let camera = |name: &str| -> Result<f64> {
        match metadata
            .matrix(name)
            .filter(|m| m.encoding == MatrixEncoding::Float32 && m.dimensions == [1])
        {
            None => Ok(0.),
            Some(m) if m.values.len() == 1 && (m.values[0] as f32).is_finite() => {
                Ok(m.values[0] as f32 as f64)
            }
            Some(_) => Err("invalid highlight exposure key".into()),
        }
    };
    let ramp = (1. - (camera("ExpEstimate")? + camera("ExpNet")? - 1.5).max(0.)).max(0.);
    // Adjust only neutralization onset. Scaling the stage's input would also
    // change donor selection and the transition width.
    let threshold = ramp.mul_add(3000., 4000.) as f32 * threshold_ev.unwrap_or(0.).exp2();
    Ok(Prepared {
        params: Params {
            extent: metadata.record.extent.stored,
            donor_step: 0,
            donor_columns: 0,
            area,
            value: [threshold, 0., 0., 0.],
        },
        grid: None,
        donor_limit: None,
        flags: if deferred {
            None
        } else {
            Some(match flags {
                Some(flags) => flags,
                None => clipping(metadata, None)?.into(),
            })
        },
    })
}

impl NodeIdentity for Arc<Prepared> {
    fn node_key(&self, _: &str) -> crate::recipe::Key {
        self.key()
    }

    fn account_node(&self, b: &mut crate::recipe::RetainedBytes) -> Option<()> {
        b.account_owner(self, |p, b| {
            if let Some(flags) = &p.flags {
                flags.account(b)
            }
        });
        Some(())
    }
}

struct Neighborhood<P> {
    clipping: Clipping<P>,
    map: Slot<P, f32>,
}

struct Clipping<P> {
    params: Params,
    uniform: UniformSlot<P, Params>,
    original: TableSlot<P, u32>,
    flags: Slot<P, u32>,
}

struct Connected {
    params: Uniform<Params>,
    flags: Scratch<u32>,
}

impl Prepared {
    fn neighborhood<P>(&self, b: &mut Builder<P>) -> Neighborhood<P> {
        let params = self.processing_params();
        b.require_extent(params.extent);
        Neighborhood {
            clipping: Clipping {
                params,
                uniform: b.uniform(),
                original: b.table_slot(
                    "Original camera clipping flags",
                    clipping_length(params.extent),
                ),
                flags: b.plane(
                    "Connected saturation processing copy",
                    Unspecified,
                    Inherited,
                ),
            },
            map: b.plane(
                "Multi-layer clipped neighborhood map",
                Unspecified,
                Inherited,
            ),
        }
    }

    fn connected<P>(&self, ctx: &mut Run<P>, p: Clipping<P>) -> Result<Connected> {
        let params = ctx.upload_uniform(p.uniform, &p.params)?;
        let flags = match &self.flags {
            Some(flags) => flags.clone(),
            None => clipping_flags(ctx, self.grid)?,
        };
        let original = ctx.upload_declared(p.original, &flags)?;
        let mut flags = ctx.acquire(p.flags)?;
        shader::ConnectedFlags {
            original: original.binding(),
            flags: flags.write(),
            params: &params,
        }
        .dispatch(ctx);
        Ok(Connected { params, flags })
    }
}

impl Connected {
    fn map<P>(&self, ctx: &mut Run<P>, slot: Slot<P, f32>) -> Result<Scratch<f32>> {
        let mut map = ctx.acquire(slot)?;
        shader::NeighborhoodMap {
            flags: self.flags.read(),
            params: &self.params,
            map: map.write(),
        }
        .dispatch(ctx);
        Ok(map)
    }
}

pub(crate) struct Density(pub Arc<Prepared>);
impl NodeIdentity for Density {
    fn node_key(&self, name: &str) -> crate::recipe::Key {
        self.0.node_key(name)
    }

    fn account_node(&self, b: &mut crate::recipe::RetainedBytes) -> Option<()> {
        self.0.account_node(b)
    }
}

pub(crate) struct DensityPorts {
    pub output: Out<Self, ScalarField>,
    neighborhood: Neighborhood<Self>,
}

impl PreparedNode for Density {
    const DECLARES_SCRATCH: bool = true;
    type Ports = DensityPorts;
    type Output = Image<ScalarField>;
    fn node_label(&self) -> &'static str {
        "submit original saturation density"
    }

    fn describe_ports(&self, b: &mut Builder<Self::Ports>) -> Self::Ports {
        DensityPorts {
            neighborhood: self.0.neighborhood(b),
            output: b.output("highlight.density", ScalarField, Inherited),
        }
    }

    fn execute(&self, ctx: &mut Run<Self::Ports>, p: Self::Ports) -> Result<Self::Output> {
        let connected = self.0.connected(ctx, p.neighborhood.clipping)?;
        let map = connected.map(ctx, p.neighborhood.map)?;
        drop(connected.flags);
        let mut output = ctx.output(p.output)?;
        shader::DensityField {
            params: &connected.params,
            map: map.read(),
            output: output.binding(),
        }
        .dispatch(ctx);
        Ok(output)
    }
}

pub(crate) struct Ports {
    pub input: In<Self, CalibratedLayers>,
    pub output: Out<Self, CalibratedLayers>,
    neighborhood: Neighborhood<Self>,
    candidates: [u32; 2],
    marks: Slot<Self, u32>,
    counts: Slot<Self, u32>,
    donors: Slot<Self, u32>,
    histogram: Slot<Self, u32>,
    starts: Slot<Self, u32>,
    sorted: Slot<Self, u32>,
    lookup: Slot<Self, f32>,
}

const BINS: u32 = 256;

impl PreparedNode for Arc<Prepared> {
    const DECLARES_SCRATCH: bool = true;
    type Ports = Ports;
    type Output = Image<CalibratedLayers>;
    fn node_label(&self) -> &'static str {
        "submit highlight restoration"
    }

    fn describe_ports(&self, b: &mut Builder<Ports>) -> Ports {
        let neighborhood = self.neighborhood(b);
        let params = neighborhood.clipping.params;
        let rows = params.extent[1].div_ceil(params.donor_step);
        let candidates = [params.donor_columns * rows, 1];
        let blocks = shader::DonorMarks::groups(candidates)[0];
        Ports {
            input: b.input(CalibratedLayers, Global, Whole),
            output: b.output("highlight.layers", CalibratedLayers, Inherited),
            neighborhood,
            candidates,
            marks: b.plane("Highlight donor ranks", Unspecified, Fixed(candidates)),
            counts: b.plane(
                "Highlight donor prefix counts",
                Unspecified,
                Fixed([blocks + 1, 1]),
            ),
            // Both scatter passes fill a dense prefix. No reader visits its unused tail.
            donors: b.plane(
                "Ordered highlight donor indices",
                Unspecified,
                Fixed(candidates),
            ),
            histogram: b.plane(
                "Highlight block-bin counts/prefixes",
                Unspecified,
                Fixed([blocks, BINS]),
            ),
            starts: b.plane(
                "Highlight bin start offsets",
                Unspecified,
                Fixed([BINS + 1, 1]),
            ),
            sorted: b.plane(
                "Stable per-bin highlight donor indices",
                Unspecified,
                Fixed(candidates),
            ),
            lookup: b.plane(
                "Highlight blue correction table and counts",
                Unspecified,
                Fixed([BINS, 2]),
            ),
        }
    }

    fn execute(&self, ctx: &mut Run<Ports>, p: Ports) -> Result<Self::Output> {
        let connected = self.connected(ctx, p.neighborhood.clipping)?;
        let params = &connected.params;
        let pixels = ctx.read(p.input).binding();
        let mut marks = ctx.acquire(p.marks)?;
        let mut counts = ctx.acquire(p.counts)?;
        shader::DonorMarks {
            flags: connected.flags.read(),
            params,
            pixels,
            marks: marks.write(),
            counts: counts.write(),
        }
        .dispatch_over(ctx.gpu, p.candidates);
        shader::DonorPrefix {
            counts: counts.write(),
        }
        .dispatch_over(ctx.gpu, [1, 1]);
        let mut donors = ctx.acquire(p.donors)?;
        shader::DonorScatter {
            params,
            marks: marks.read(),
            counts: counts.read(),
            donors: donors.write(),
        }
        .dispatch_over(ctx.gpu, p.candidates);
        let mut histogram = ctx.acquire(p.histogram)?;
        shader::BinHistogram {
            pixels,
            marks: marks.write(),
            counts: counts.read(),
            donors: donors.read(),
            bin_counts: histogram.write(),
        }
        .dispatch_over(ctx.gpu, p.candidates);
        let mut starts = ctx.acquire(p.starts)?;
        shader::BinPrefix {
            counts: counts.read(),
            bin_counts: histogram.write(),
            bin_starts: starts.write(),
        }
        .dispatch_over(ctx.gpu, [BINS, 1]);
        let mut sorted = ctx.acquire(p.sorted)?;
        shader::BinScatter {
            marks: marks.read(),
            counts: counts.read(),
            donors: donors.read(),
            sorted_donors: sorted.write(),
            bin_counts: histogram.read(),
            bin_starts: starts.read(),
        }
        .dispatch_over(ctx.gpu, p.candidates);
        drop((marks, counts, donors, histogram));
        let mut lookup = ctx.acquire(p.lookup)?;
        // One workgroup reduces each bin.
        shader::CorrectionTable {
            pixels,
            lookup: lookup.write(),
            sorted_donors: sorted.read(),
            bin_starts: starts.read(),
        }
        .dispatch_groups(ctx.gpu, [BINS, 1]);
        drop((sorted, starts));
        shader::TableInterpolation {
            lookup: lookup.write(),
        }
        .dispatch_over(ctx.gpu, [1, 1]);
        // Donor selection needs only flags, so the map can reuse donor storage.
        let map = connected.map(ctx, p.neighborhood.map)?;
        let mut output = ctx.output(p.output)?;
        // Keep donor reads independent of the order in which pixels are restored.
        shader::Restore {
            flags: connected.flags.read(),
            params,
            map: map.read(),
            output: output.binding(),
            pixels,
            lookup: lookup.read(),
        }
        .dispatch(ctx);
        Ok(output)
    }
}

#[cfg(test)]
#[path = "highlight_test.rs"]
mod tests;
