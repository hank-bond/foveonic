//! Prepares ordered camera pixel repairs and dependency-safe batches of cluster searches.

//!
//! Adapted with owner permission from Foveonic repair_setup.rs, bad_reds.rs,
//! and clusters.rs at e47af35. Original sensor data and metadata remain immutable.
use crate::gpu::Binding::{Read, Write};
use crate::{
    gpu::{Context, Kernel},
    graph::{
        contract::{
            Builder, CalibratedLayers, Image, In, PreparedNode, Rewrite, Run, SensorLayers,
        },
        SupportRule, Window,
    },
    nodes::sensor::repair::Threshold,
    source::{MatrixEncoding, Metadata, Result},
};

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
#[cfg_attr(test, derive(Default))]
struct Params {
    source: [u32; 4],    // width, height, main count, JPEG count
    selection: [u32; 4], // cutoff, detected capacity, dynamic base, reserved
    model: [[f32; 4]; 3],
}
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Cluster {
    rect: [u32; 4],
    indices: [u32; 4],
}

#[cfg_attr(test, derive(Default))]
pub(crate) struct Prepared {
    params: Params,
    records: Vec<[u32; 2]>,
    repair_order: Vec<u32>,
    phases: Vec<[u32; 2]>,
    clusters: Vec<Cluster>,
    cluster_batches: Vec<[u32; 2]>,
    members: Vec<[u32; 4]>,
    masks: Vec<u32>,
}

impl Prepared {
    /// Adds the vector capacities, the tables this preparation holds.
    pub(crate) fn account(&self, retained: &mut crate::recipe::RetainedBytes) {
        fn table<T>(values: &Vec<T>) -> usize {
            values.capacity() * std::mem::size_of::<T>()
        }
        retained.add_bytes(
            table(&self.records)
                + table(&self.repair_order)
                + table(&self.phases)
                + table(&self.clusters)
                + table(&self.cluster_batches)
                + table(&self.members)
                + table(&self.masks),
        );
    }
    pub(crate) fn key(&self) -> crate::recipe::Key {
        crate::recipe::Key::pod(&self.params)
            .slice(&self.records)
            .slice(&self.repair_order)
            .slice(&self.phases)
            .slice(&self.clusters)
            .slice(&self.cluster_batches)
            .slice(&self.members)
            .slice(&self.masks)
    }
}

/// Names the one input of `prepare` besides the photograph.
pub(crate) fn key(threshold: Threshold) -> crate::recipe::Key {
    match threshold {
        Threshold::Camera => crate::recipe::Key::pod(&[0_u32, 0]),
        Threshold::Manual(value) => crate::recipe::Key::pod(&[1, value]),
    }
}

pub(crate) fn prepare(metadata: &Metadata, threshold: Threshold) -> Result<Prepared> {
    let cutoff = threshold.resolve(metadata)?;
    let main = super::repair::prepare(metadata, 0)?;
    let jpeg = if metadata.matrix("Jpeg_BadClusters").is_some() {
        super::repair::prepare_list(metadata, "Jpeg_BadClusters", 0)?.records
    } else {
        Vec::new()
    };
    let model = metadata
        .matrix("ColorNoiseModel")
        .ok_or("missing bad-red noise model")?;
    if model.encoding != MatrixEncoding::Float32
        || model.dimensions != [3, 3]
        || model.values.len() != 9
        || model.values.iter().any(|v| !v.is_finite())
    {
        return Err("invalid bad-red noise model".into());
    }
    if metadata.width() > u16::MAX as usize
        || metadata.height() > u16::MAX as usize
        || model.values.iter().any(|v| !(*v as f32).is_finite())
    {
        return Err("unsupported bad-red geometry or noise model".into());
    }
    let dynamic_base = u32::try_from(main.records.len() + jpeg.len())
        .map_err(|_| "too many camera repair records")?;
    let mut prepared = Prepared {
        params: Params {
            source: [
                main.params[0],
                main.params[1],
                main.params[2],
                jpeg.len() as u32,
            ],
            selection: [cutoff, 999, dynamic_base, 0],
            model: std::array::from_fn(|r| {
                std::array::from_fn(|c| {
                    if c < 3 {
                        model.values[r * 3 + c] as f32
                    } else {
                        0.
                    }
                })
            }),
        },
        records: main.records.into_iter().chain(jpeg).collect(),
        repair_order: Vec::new(),
        phases: Vec::new(),
        clusters: Vec::new(),
        cluster_batches: Vec::new(),
        members: Vec::new(),
        masks: Vec::new(),
    };
    prepared
        .records
        .resize(dynamic_base as usize + 1000, [0; 2]);
    let cluster_class = match threshold {
        Threshold::Manual(value) => value,
        Threshold::Camera => {
            let class = super::repair::camera_class(metadata)?;
            if class == 0 {
                0
            } else {
                class
                    .checked_sub(super::repair::camera_integer(
                        metadata,
                        "BCBadnessOffset",
                        1,
                    )?)
                    .ok_or("invalid cluster repair cutoff")?
            }
        }
    };
    let margin = super::repair::camera_integer(metadata, "BadClusterMargin", 25)?;
    if let Some(matrix) = metadata.matrix("BadClustersF20") {
        if matrix
            .values
            .iter()
            .any(|v| !v.is_finite() || v.fract() != 0. || !(0. ..=65535.).contains(v))
        {
            return Err("invalid packed camera clusters".into());
        }
        let words: Vec<_> = matrix.values.iter().map(|v| *v as u16).collect();
        prepare_clusters(&mut prepared, &words, cluster_class, margin)?;
    }
    prepare_phases(&mut prepared);
    prepare_cluster_batches(&mut prepared);
    Ok(prepared)
}

// Each search can read its complete rectangle and earlier repaired members.
// Preserve camera order for intersecting rectangles and run disjoint searches
// together. Members and masks retain their existing offsets when descriptors move.
fn prepare_cluster_batches(p: &mut Prepared) {
    let overlaps = |a: [u32; 4], b: [u32; 4]| {
        a[0] < b[0] + b[2] && b[0] < a[0] + a[2] && a[1] < b[1] + b[3] && b[1] < a[1] + a[3]
    };
    let mut levels = vec![0usize; p.clusters.len()];
    for i in 0..p.clusters.len() {
        for j in 0..i {
            if overlaps(p.clusters[i].rect, p.clusters[j].rect) {
                levels[i] = levels[i].max(levels[j] + 1);
            }
        }
    }
    let mut clusters = Vec::with_capacity(p.clusters.len());
    for level in 0..levels.iter().copied().max().map_or(0, |v| v + 1) {
        let first = clusters.len() as u32;
        clusters.extend(
            p.clusters
                .iter()
                .zip(&levels)
                .filter(|(_, l)| **l == level)
                .map(|(c, _)| *c),
        );
        p.cluster_batches
            .push([first, clusters.len() as u32 - first]);
    }
    p.clusters = clusters;
}

// The 64-bit golden-ratio multiplier.
const PIXEL_HASH_MULTIPLIER: u64 = 0x9E37_79B9_7F4A_7C15;
// Brings the well-mixed high bits of the product down to where the map
// reads its bucket index.
const PIXEL_HASH_ROTATION: u32 = 26;

/// Hashes a pixel index with one multiplication. Nine lookups per record
/// through the default hasher took most of a fresh render's preparation. A
/// table over every pixel was faster on macOS and slower on Windows.
#[derive(Default)]
struct PixelHasher(u64);
impl std::hash::Hasher for PixelHasher {
    fn write(&mut self, _: &[u8]) {
        unreachable!("pixel indexes hash as u32")
    }
    fn write_u32(&mut self, pixel: u32) {
        self.0 = u64::from(pixel).wrapping_mul(PIXEL_HASH_MULTIPLIER);
    }
    fn finish(&self) -> u64 {
        self.0.rotate_left(PIXEL_HASH_ROTATION)
    }
}

// Nearby pixel repairs can read each other's writes, including repeated centers.
// Distant centers can run together when their radius-one neighborhoods are disjoint.
fn prepare_phases(p: &mut Prepared) {
    let w = p.params.source[0];
    let h = p.params.source[1];
    let count = p.params.selection[2] as usize;
    let mut levels = std::collections::HashMap::<u32, usize, _>::with_capacity_and_hasher(
        count,
        std::hash::BuildHasherDefault::<PixelHasher>::default(),
    );
    let mut phases = Vec::<Vec<u32>>::new();
    for (index, r) in p.records[..count].iter().enumerate() {
        let x = r[0] % w;
        let y = r[0] / w;
        if ((r[1] >> 8) & 15) < p.params.selection[0]
            || r[1] & 255 == 0
            || x < 2
            || y < 2
            || x >= w - 1
            || y >= h - 1
        {
            continue;
        }
        let mut level = 0;
        for dy in -1_i32..=1 {
            for dx in -1_i32..=1 {
                let q = (y as i32 + dy) as u32 * w + (x as i32 + dx) as u32;
                if let Some(previous) = levels.get(&q) {
                    level = level.max(previous + 1);
                }
            }
        }
        levels.insert(r[0], level);
        phases.resize_with(phases.len().max(level + 1), Vec::new);
        phases[level].push(index as u32);
    }
    for phase in phases {
        let start = p.repair_order.len() as u32;
        let count = phase.len() as u32;
        p.repair_order.extend(phase);
        p.phases.push([start, count]);
    }
}

fn prepare_clusters(
    p: &mut Prepared,
    words: &[u16],
    badness: u32,
    maximum_margin: u32,
) -> Result<()> {
    let w = p.params.source[0];
    let h = p.params.source[1];
    let mut offset = 0;
    while offset < words.len() {
        let header = words
            .get(offset..offset + 4)
            .ok_or("truncated camera cluster header")?;
        let count = u32::from(header[3] & 255);
        let members = words
            .get(offset + 4..offset + 4 + count as usize)
            .ok_or("truncated camera cluster members")?;
        offset += 4 + count as usize;
        if u32::from(header[0] >> 14) != badness {
            continue;
        }
        let columns = u32::from(header[0] & 127);
        let rows = u32::from((header[0] >> 7) & 127);
        let y = u32::from(header[1]);
        let x = u32::from(header[2]);
        if columns > 25 || rows > 25 {
            return Err("unsupported camera cluster extent".into());
        }
        if y >= h || x >= w {
            break;
        }
        if count == 0 {
            continue;
        }
        let margin = u32::from(header[3] >> 8).min(maximum_margin).max(5);
        let left = x.saturating_sub(margin);
        let top = y.saturating_sub(margin);
        let pw = (x + columns + margin).min(w - 1) - left + 1;
        let ph = (y + rows + margin).min(h - 1) - top + 1;
        if pw * ph > 10000 {
            return Err("camera cluster scratch exceeds native limit".into());
        }
        let mut mask = vec![7_u32; (pw * ph) as usize];
        let mut occupied = std::collections::BTreeSet::new();
        for &member in members {
            let dx = u32::from((member >> 4) & 63);
            let dy = u32::from(member >> 10);
            let layers = u32::from(member & 15);
            if dx > columns
                || dy > rows
                || layers == 0
                || layers > 7
                || x + dx < 2
                || y + dy < 2
                || x + dx >= w - 2
                || y + dy >= h - 2
                || !occupied.insert((dx, dy))
            {
                return Err("invalid camera cluster member or context".into());
            }
            mask[((y + dy - top) * pw + x + dx - left) as usize] &= !layers;
        }
        let mut ordered = Vec::new();
        for yy in 0..ph {
            for xx in 0..pw {
                let q = yy * pw + xx;
                if mask[q as usize] == 7 {
                    continue;
                }
                let mut quality = 0;
                if xx >= 2 && yy >= 2 && xx + 2 < pw && yy + 2 < ph {
                    for cy in yy - 2..=yy + 2 {
                        for cx in xx - 2..=xx + 2 {
                            quality += mask[(cy * pw + cx) as usize].count_ones();
                        }
                    }
                }
                ordered.push([(top + yy) * w + left + xx, q, quality, 0]);
            }
        }
        ordered.sort_by_key(|m| std::cmp::Reverse(m[2]));
        p.clusters.push(Cluster {
            rect: [left, top, pw, ph],
            indices: [
                p.members.len() as u32,
                ordered.len() as u32,
                p.masks.len() as u32,
                0,
            ],
        });
        p.members.extend(ordered);
        p.masks
            .extend(mask.into_iter().map(|m| m | if m == 7 { 256 } else { 0 }));
    }
    Ok(())
}

fn select_bad_reds(
    gpu: &Context,
    original: &crate::gpu::ReadGuard,
    records: &mut crate::gpu::ReadGuard,
    uniform: &crate::gpu::ReadGuard,
    p: Params,
    trace: &mut crate::gpu::GpuTrace,
) -> Result<()> {
    if p.selection[2] == 0 {
        return Ok(());
    }
    let bytes = u64::from(p.selection[2]) * 4;
    let mut detections = gpu.storage("Original-signal bad-red record masks", bytes)?;
    let mut prefixes = gpu.storage("Stable local bad-red record prefixes", bytes)?;
    let mut blocks = gpu.storage(
        "Stable capped bad-red block prefixes",
        u64::from(p.selection[2].div_ceil(256)) * 4,
    )?;
    let groups = [p.selection[2].div_ceil(64), 1];
    gpu.dispatch(
        Kernel::CameraDetect,
        &mut [
            (0, Read(original)),
            (1, Read(records)),
            (2, Read(uniform)),
            (4, Write(detections.write())),
        ],
        groups,
        trace,
    );
    gpu.dispatch(
        Kernel::CameraPrefix,
        &mut [
            (2, Read(uniform)),
            (4, Read(&detections)),
            (5, Write(prefixes.write())),
            (8, Write(blocks.write())),
        ],
        [p.selection[2].div_ceil(256), 1],
        trace,
    );
    gpu.dispatch(
        Kernel::CameraBlocks,
        &mut [
            (1, Write(records.write())),
            (2, Read(uniform)),
            (8, Write(blocks.write())),
        ],
        [1, 1],
        trace,
    );
    gpu.dispatch(
        Kernel::CameraScatter,
        &mut [
            (1, Write(records.write())),
            (2, Read(uniform)),
            (4, Read(&detections)),
            (5, Read(&prefixes)),
            (8, Read(&blocks)),
        ],
        groups,
        trace,
    );
    Ok(())
}

fn correct_lists(
    gpu: &Context,
    records: &crate::gpu::ReadGuard,
    output: &mut Image<CalibratedLayers>,
    uniform: &crate::gpu::ReadGuard,
    p: &Prepared,
    trace: &mut crate::gpu::GpuTrace,
) -> Result<()> {
    if !p.repair_order.is_empty() {
        let order = gpu.upload("Dependency-safe camera repair phases", &p.repair_order)?;
        for phase in &p.phases {
            let batch = gpu.uniform(&[phase[0], phase[1], 0, 0])?;
            gpu.dispatch(
                Kernel::CameraRepair,
                &mut [
                    (1, Read(records)),
                    (2, Read(uniform)),
                    (3, output.binding().into()),
                    (6, Read(&order)),
                    (7, Read(&batch)),
                ],
                [phase[1].div_ceil(64), 1],
                trace,
            );
        }
    }
    // Runtime-detected records follow every main/JPEG repair in native order.
    gpu.dispatch(
        Kernel::CameraDetected,
        &mut [
            (1, Read(records)),
            (2, Read(uniform)),
            (3, output.binding().into()),
        ],
        [1, 1],
        trace,
    );
    Ok(())
}

pub(crate) struct Ports {
    pub layers: Rewrite<Self, CalibratedLayers>,
    pub original: In<Self, SensorLayers>,
}

impl PreparedNode for std::sync::Arc<Prepared> {
    type Ports = Ports;
    type Output = Image<CalibratedLayers>;

    fn describe_ports(&self, builder: &mut Builder<Ports>) -> Ports {
        Ports {
            layers: builder.rewrite(
                "repair.layers",
                CalibratedLayers,
                foveonic_engine::Geometry::Inherited,
                SupportRule::Global,
                Window::Whole,
            ),
            original: builder.input(SensorLayers, SupportRule::Global, Window::Whole),
        }
    }

    fn execute(&self, ctx: &mut Run<'_, '_, Ports>, ports: Ports) -> Result<Self::Output> {
        let original = ctx.read(ports.original);
        let mut output = ctx.rewrite(ports.layers)?;
        let gpu = ctx.gpu;
        let mut records = gpu.upload("Main JPEG and detected repair records", &self.records)?;
        let uniform = gpu.uniform(&self.params)?;
        let mut trace = gpu.trace(
            ctx.profile.mode.gpu(),
            (self.phases.len() + self.cluster_batches.len()) as u32 + 6,
        );
        select_bad_reds(
            gpu,
            original.buffer(),
            &mut records,
            &uniform,
            self.params,
            &mut trace,
        )?;
        correct_lists(gpu, &records, &mut output, &uniform, self, &mut trace)?;
        if !self.clusters.is_empty() {
            let clusters = gpu.upload("Camera cluster descriptors", &self.clusters)?;
            let members = gpu.upload("Stable quality ordered cluster members", &self.members)?;
            let mut masks = gpu.upload("Cluster known and channel masks", &self.masks)?;
            for &[first, count] in &self.cluster_batches {
                let uniform =
                    gpu.uniform(&[self.params.source[0], self.params.source[1], first, 0])?;
                gpu.dispatch(
                    Kernel::ClusterRepair,
                    &mut [
                        (0, output.binding().into()),
                        (1, Read(&clusters)),
                        (2, Read(&members)),
                        (3, Write(masks.write())),
                        (4, Read(&uniform)),
                    ],
                    [count, 1],
                    &mut trace,
                );
            }
        }
        gpu.finish_trace(&trace, ctx.profile)?;
        Ok(output)
    }
}

#[cfg(test)]
#[path = "camera_repair_test.rs"]
mod tests;
