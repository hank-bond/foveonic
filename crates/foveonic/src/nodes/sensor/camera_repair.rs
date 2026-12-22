//! Prepares ordered camera pixel repairs and dependency-safe batches of cluster searches.

//!
//! Adapted with owner permission from Foveonic repair_setup.rs, bad_reds.rs,
//! and clusters.rs at e47af35. Original sensor data and metadata remain immutable.
mod camera {
    use super::Params;
    crate::gpu::bindings!(sensor::camera_repair);
}
mod cluster {
    use super::Cluster;
    #[repr(C)]
    #[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
    pub(super) struct Params {
        pub source: [u32; 4],
    }
    crate::gpu::bindings!(sensor::cluster_repair);
}
use crate::{
    graph::{
        contract::{
            Builder, CalibratedLayers, Image, In, InitialContents::Zeroed, PreparedNode,
            ReadBinding, Rewrite, Run, Scratch, SensorLayers, Slot, TableSlot, Uniform,
            UniformSlot,
        },
        SupportRule, Window,
    },
    recipe::{NodeParameters, Shared},
    source::Result,
};
use foveonic_engine::Geometry::Fixed;

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
#[cfg_attr(test, derive(Default))]
struct Params {
    source: [u32; 4],    // width, height, main count, JPEG count
    selection: [u32; 4], // cutoff, detected capacity, dynamic base, reserved
    model: [[f32; 4]; 3],
}

impl NodeParameters for Params {
    fn visit(&self, visitor: &mut impl crate::recipe::ParameterVisitor) {
        visitor.scalar(self);
    }
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Cluster {
    rect: [u32; 4],
    indices: [u32; 4],
}

#[derive(NodeParameters)]
#[cfg_attr(test, derive(Default))]
pub(crate) struct Prepared {
    params: Params,
    records: Shared<[u32; 2]>,
    repair_order: Shared<u32>,
    phases: Shared<[u32; 2]>,
    clusters: Shared<Cluster>,
    cluster_batches: Shared<[u32; 2]>,
    members: Shared<[u32; 4]>,
    masks: Shared<u32>,
}

impl Prepared {
    /// Original locations in sensor coordinates, excluding the GPU detection slots.
    pub(crate) fn recorded_pixels(&self) -> impl Iterator<Item = u32> + '_ {
        self.records[..self.params.selection[2] as usize]
            .iter()
            .map(|record| record[0])
    }
}

pub(crate) struct Input {
    pub extent: [u32; 2],
    /// Linear sensor indices and flags in original order, main list followed by JPEG.
    pub records: Vec<[u32; 2]>,
    pub main_count: u32,
    pub cutoff: u32,
    pub model: [f32; 9],
    pub clusters: PackedClusters,
}

pub(crate) fn prepare(input: Input) -> Result<Prepared> {
    let Input {
        extent: [w, h],
        mut records,
        main_count,
        cutoff,
        model,
        clusters: packed,
    } = input;
    const DETECTION_CAPACITY: u32 = 999;
    let dynamic_base =
        u32::try_from(records.len()).map_err(|_| "too many camera repair records")?;
    let params = Params {
        source: [w, h, main_count, dynamic_base - main_count],
        selection: [cutoff, DETECTION_CAPACITY, dynamic_base, 0],
        model: std::array::from_fn(|r| [model[r * 3], model[r * 3 + 1], model[r * 3 + 2], 0.]),
    };
    let (clusters, cluster_batches) = prepare_cluster_batches(&packed.clusters);
    let (repair_order, phases) = prepare_phases(&params, &records);
    // Reserve slots for detections and their count in the writable GPU copy.
    records.resize(records.len() + DETECTION_CAPACITY as usize + 1, [0; 2]);
    Ok(Prepared {
        params,
        records: records.into(),
        repair_order: repair_order.into(),
        phases: phases.into(),
        clusters: clusters.into(),
        cluster_batches: cluster_batches.into(),
        members: packed.members.into(),
        masks: packed.masks.into(),
    })
}

// Each search can read its complete rectangle and earlier repaired members.
// Preserve camera order for intersecting rectangles and run disjoint searches
// together. Members and masks retain their existing offsets when descriptors move.
fn prepare_cluster_batches(original: &[Cluster]) -> (Vec<Cluster>, Vec<[u32; 2]>) {
    let overlaps = |a: [u32; 4], b: [u32; 4]| {
        a[0] < b[0] + b[2] && b[0] < a[0] + a[2] && a[1] < b[1] + b[3] && b[1] < a[1] + a[3]
    };
    let mut levels = vec![0usize; original.len()];
    for i in 0..original.len() {
        for j in 0..i {
            if overlaps(original[i].rect, original[j].rect) {
                levels[i] = levels[i].max(levels[j] + 1);
            }
        }
    }
    let mut batches = Vec::new();
    let mut clusters = Vec::with_capacity(original.len());
    for level in 0..levels.iter().copied().max().map_or(0, |v| v + 1) {
        let first = clusters.len() as u32;
        clusters.extend(
            original
                .iter()
                .zip(&levels)
                .filter(|(_, l)| **l == level)
                .map(|(c, _)| *c),
        );
        batches.push([first, clusters.len() as u32 - first]);
    }
    (clusters, batches)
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
fn prepare_phases(params: &Params, records: &[[u32; 2]]) -> (Vec<u32>, Vec<[u32; 2]>) {
    let w = params.source[0];
    let h = params.source[1];
    let mut levels = std::collections::HashMap::<u32, usize, _>::with_capacity_and_hasher(
        records.len(),
        std::hash::BuildHasherDefault::<PixelHasher>::default(),
    );
    let mut phases = Vec::<Vec<u32>>::new();
    for (index, r) in records.iter().enumerate() {
        let x = r[0] % w;
        let y = r[0] / w;
        if ((r[1] >> 8) & 15) < params.selection[0]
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
    let mut order = Vec::new();
    let mut ranges = Vec::with_capacity(phases.len());
    for phase in phases {
        let start = order.len() as u32;
        let count = phase.len() as u32;
        order.extend(phase);
        ranges.push([start, count]);
    }
    (order, ranges)
}

#[derive(Default)]
pub(crate) struct PackedClusters {
    clusters: Vec<Cluster>,
    members: Vec<[u32; 4]>,
    masks: Vec<u32>,
}

impl PackedClusters {
    pub(crate) fn append(
        &mut self,
        [w, h]: [u32; 2],
        [x, y, columns, rows]: [u32; 4],
        margin: u32,
        members: impl Iterator<Item = [u32; 3]>,
    ) -> Result<()> {
        let margin = margin.max(5);
        let left = x.saturating_sub(margin);
        let top = y.saturating_sub(margin);
        let pw = (x + columns + margin).min(w - 1) - left + 1;
        let ph = (y + rows + margin).min(h - 1) - top + 1;
        if pw * ph > 10000 {
            return Err("camera cluster scratch exceeds native limit".into());
        }
        let mut mask = vec![7_u32; (pw * ph) as usize];
        let mut occupied = std::collections::BTreeSet::new();
        for [dx, dy, layers] in members {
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
        self.clusters.push(Cluster {
            rect: [left, top, pw, ph],
            indices: [
                self.members.len() as u32,
                ordered.len() as u32,
                self.masks.len() as u32,
                0,
            ],
        });
        self.members.extend(ordered);
        self.masks
            .extend(mask.into_iter().map(|m| m | if m == 7 { 256 } else { 0 }));
        Ok(())
    }
}

struct Detection<P> {
    records: TableSlot<P, [u32; 2]>,
    params: UniformSlot<P, Params>,
    detections: Slot<P, u32>,
    prefixes: Slot<P, u32>,
    blocks: Slot<P, u32>,
}

impl<P> Detection<P> {
    fn declare(b: &mut Builder<P>, p: &Prepared) -> Option<Self> {
        let extent = [p.params.selection[2], 1];
        (extent[0] != 0).then(|| Self {
            records: b.table_slot("Main JPEG and detected repair records", p.records.len()),
            params: b.uniform(),
            detections: b.plane(
                "Original-signal bad-red record masks",
                Zeroed,
                Fixed(extent),
            ),
            prefixes: b.plane(
                "Stable local bad-red record prefixes",
                Zeroed,
                Fixed(extent),
            ),
            blocks: b.plane(
                "Stable capped bad-red block prefixes",
                Zeroed,
                Fixed(camera::DetectionPrefix::groups(extent)),
            ),
        })
    }

    fn select_bad_reds(
        self,
        ctx: &Run<P>,
        original: ReadBinding<'_, f32>,
        p: &Prepared,
    ) -> Result<(Scratch<[u32; 2]>, Uniform<Params>)> {
        let gpu = ctx.gpu;
        let extent = [p.params.selection[2], 1];
        let groups = camera::DetectionPrefix::groups(extent);
        let mut records = ctx.upload_scratch(self.records, &p.records)?;
        let uniform = ctx.upload_uniform(self.params, &p.params)?;
        let params = &uniform;
        let mut detections = ctx.acquire(self.detections)?;
        let mut prefixes = ctx.acquire(self.prefixes)?;
        let mut blocks = ctx.acquire(self.blocks)?;
        camera::DetectRecords {
            original,
            records: records.read(),
            params,
            detections: detections.write(),
        }
        .dispatch_over(gpu, extent);
        camera::DetectionPrefix {
            params,
            detections: detections.read(),
            prefixes: prefixes.write(),
            block_counts: blocks.write(),
        }
        .dispatch_groups(gpu, groups);
        camera::DetectionBlockPrefix {
            records: records.write(),
            params,
            block_counts: blocks.write(),
        }
        .dispatch_groups(gpu, [1, 1]);
        camera::ScatterDetections {
            records: records.write(),
            params,
            detections: detections.read(),
            prefixes: prefixes.read(),
            block_counts: blocks.read(),
        }
        .dispatch_over(gpu, extent);
        Ok((records, uniform))
    }
}

struct Clusters {
    descriptors: TableSlot<Ports, Cluster>,
    members: TableSlot<Ports, [u32; 4]>,
    masks: TableSlot<Ports, u32>,
    batches: Vec<UniformSlot<Ports, cluster::Params>>,
}

pub(crate) struct Ports {
    pub layers: Rewrite<Self, CalibratedLayers>,
    pub original: In<Self, SensorLayers>,
    detection: Option<Detection<Self>>,
    order: Option<TableSlot<Self, u32>>,
    phases: Vec<UniformSlot<Self, [u32; 4]>>,
    clusters: Option<Clusters>,
}

impl PreparedNode for std::sync::Arc<Prepared> {
    const DECLARES_SCRATCH: bool = true;
    fn node_label(&self) -> &'static str {
        "submit repair"
    }
    type Ports = Ports;
    type Output = Image<CalibratedLayers>;

    fn describe_ports(&self, builder: &mut Builder<Ports>) -> Ports {
        builder.require_extent([self.params.source[0], self.params.source[1]]);
        Ports {
            layers: builder.rewrite(
                "repair.layers",
                CalibratedLayers,
                foveonic_engine::Geometry::Inherited,
                SupportRule::Global,
                Window::Whole,
            ),
            original: builder.input(SensorLayers, SupportRule::Global, Window::Whole),
            detection: Detection::declare(builder, self),
            order: (!self.repair_order.is_empty()).then(|| {
                builder.table_slot(
                    "Dependency-safe camera repair phases",
                    self.repair_order.len(),
                )
            }),
            phases: builder.uniforms(self.phases.len()),
            clusters: (!self.clusters.is_empty()).then(|| Clusters {
                descriptors: builder.table_slot("Camera cluster descriptors", self.clusters.len()),
                members: builder
                    .table_slot("Stable quality ordered cluster members", self.members.len()),
                masks: builder.table_slot("Cluster known and channel masks", self.masks.len()),
                batches: builder.uniforms(self.cluster_batches.len()),
            }),
        }
    }

    fn execute(&self, ctx: &mut Run<'_, Ports>, ports: Ports) -> Result<Self::Output> {
        let mut output = ctx.rewrite(ports.layers)?;
        if let Some(detection) = ports.detection {
            let original = ctx.read(ports.original);
            let (records, params) = detection.select_bad_reds(ctx, original.binding(), self)?;
            if let Some(order) = ports.order {
                let order = ctx.upload_declared(order, &self.repair_order)?;
                for (&[first, count], slot) in self.phases.iter().zip(ports.phases) {
                    camera::Main {
                        records: records.read(),
                        params: &params,
                        pixels: output.binding(),
                        repair_order: order.binding(),
                        phase: &ctx.upload_uniform(slot, &[first, count, 0, 0])?,
                    }
                    .dispatch_over(ctx.gpu, [count, 1]);
                }
            }
            // Runtime-detected records follow every main/JPEG repair in native order.
            camera::DetectedCorrect {
                records: records.read(),
                params: &params,
                pixels: output.binding(),
            }
            .dispatch_groups(ctx.gpu, [1, 1]);
        }
        if let Some(work) = ports.clusters {
            let clusters = ctx.upload_declared(work.descriptors, &self.clusters)?;
            let members = ctx.upload_declared(work.members, &self.members)?;
            let mut masks = ctx.upload_scratch(work.masks, &self.masks)?;
            for (&[first, count], slot) in self.cluster_batches.iter().zip(work.batches) {
                let params = ctx.upload_uniform(
                    slot,
                    &cluster::Params {
                        source: [self.params.source[0], self.params.source[1], first, 0],
                    },
                )?;
                cluster::Main {
                    pixels: output.binding(),
                    clusters: clusters.binding(),
                    members: members.binding(),
                    masks: masks.write(),
                    params: &params,
                }
                .dispatch_groups(ctx.gpu, [count, 1]);
            }
        }
        Ok(output)
    }
}

#[cfg(test)]
#[path = "camera_repair_test.rs"]
mod tests;
