//! Repairs ordered RGB clusters by matching nearby valid three-by-three templates.

use crate::{
    graph::{
        contract::{Builder, Image, PreparedNode, Rewrite, Run, Sensor, TableSlot, UniformSlot},
        SupportRule, Window,
    },
    recipe::{NodeParameters, Shared},
    source::Result,
};

mod shader {
    use super::{Params, Region};
    crate::gpu::bindings!(sensor::chroma_clusters);
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    extent: [u32; 2],
    count: u32,
    first: u32,
}

// Bounds and minimum search margin used by the reference template matcher.
const MAX_CLUSTER_DIMENSION: u32 = 25;
const MAX_SEARCH_PIXELS: u32 = 10000;
const MIN_SEARCH_MARGIN: u32 = 5;
const ALL_CHANNELS: u32 = 7;
/// Packed catalogue fields decoded by the recipe without reading image pixels.
#[derive(Clone, Debug)]
pub(crate) struct Cluster {
    pub severity: u32,
    pub extent: [u32; 2],
    pub origin: [u32; 2],
    pub margin: u32,
    pub points: Vec<[u32; 3]>,
}
#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
struct Region {
    rect: [u32; 4],
    ranges: [u32; 4],
    weights: [u32; 4],
}
#[derive(Clone, Debug, NodeParameters)]
pub struct Prepared {
    extent: [u32; 2],
    regions: Shared<Region>,
    batches: Shared<[u32; 2]>,
    points: Shared<[u32; 2]>,
    candidates: Shared<[u32; 2]>,
    weights: Shared<u32>,
}
impl Prepared {
    pub(crate) fn new(
        extent: [u32; 2],
        clusters: Vec<Cluster>,
        severity: u32,
        margin: u32,
    ) -> Result<Self> {
        let [width, height] = extent;
        if width < 5 || height < 5 || u64::from(width) * u64::from(height) > u64::from(u32::MAX) / 3
        {
            return Err("invalid chroma cluster geometry".into());
        }
        let mut regions = Vec::<Region>::new();
        let mut batches = vec![];
        let mut points = vec![];
        let mut candidates = vec![];
        let mut weight_table = vec![];
        for c in clusters.into_iter().filter(|c| c.severity == severity) {
            let [cw, ch] = c.extent;
            let [x, y] = c.origin;
            if x < 2
                || y < 2
                || x > width
                || y > height
                || cw > MAX_CLUSTER_DIMENSION
                || ch > MAX_CLUSTER_DIMENSION
                || cw == 0
                || ch == 0
            {
                return Err("unsupported chroma cluster header".into());
            }
            // Both catalogue origin and sorted repair targets have a native minus-one
            // coordinate adjustment. They are distinct and intentionally retained.
            let ax = x - 1;
            let ay = y - 1;
            let radius = margin.min(c.margin).max(MIN_SEARCH_MARGIN);
            let left = ax.saturating_sub(radius);
            let top = ay.saturating_sub(radius);
            let right = (ax + cw + radius).min(width - 1);
            let bottom = (ay + ch + radius).min(height - 1);
            let w = right - left + 1;
            let h = bottom - top + 1;
            if w * h > MAX_SEARCH_PIXELS {
                return Err("unsupported chroma cluster search region".into());
            }
            if c.points.is_empty() {
                continue;
            }
            let mut weights = vec![ALL_CHANNELS; (w * h) as usize];
            for [dy, dx, bits] in &c.points {
                let px = ax - left + dx;
                let py = ay - top + dy;
                if px < 2 || py < 2 || px >= w - 2 || py >= h - 2 {
                    return Err("clipped chroma cluster support".into());
                }
                let channels = match bits {
                    1..=6 => *bits,
                    _ => ALL_CHANNELS,
                };
                weights[(py * w + px) as usize] &= !channels;
            }
            let mut targets = vec![];
            for py in (ay - top).saturating_sub(1)..(ay - top + ch + 1).min(h) {
                for px in (ax - left).saturating_sub(1)..(ax - left + cw + 1).min(w) {
                    if weights[(py * w + px) as usize] != ALL_CHANNELS {
                        if px < 2 || py < 2 || px >= w - 2 || py >= h - 2 {
                            return Err("invalid chroma cluster target support".into());
                        }
                        let mut support = 0;
                        for yy in py - 2..=py + 2 {
                            for xx in px - 2..=px + 2 {
                                support += weights[(yy * w + xx) as usize].count_ones();
                            }
                        }
                        targets.push((support, [px - 1, py - 1]));
                    }
                }
            }
            if targets.len() != c.points.len() {
                return Err("chroma cluster point-count mismatch".into());
            }
            targets.sort_by_key(|(support, _)| std::cmp::Reverse(*support));
            let point_start = points.len() as u32;
            points.extend(targets.into_iter().map(|(_, p)| p));
            let candidate_start = candidates.len() as u32;
            for py in 1..h - 2 {
                for px in 1..w - 2 {
                    let mut good = true;
                    for yy in py - 1..=py + 1 {
                        for xx in px - 1..=px + 1 {
                            good &= weights[(yy * w + xx) as usize] == ALL_CHANNELS;
                        }
                    }
                    if good {
                        candidates.push([px, py]);
                    }
                }
            }
            regions.push(Region {
                rect: [left, top, w, h],
                ranges: [
                    point_start,
                    points.len() as u32 - point_start,
                    candidate_start,
                    candidates.len() as u32 - candidate_start,
                ],
                weights: [weight_table.len() as u32, 0, 0, 0],
            });
            weight_table.extend(weights);
        }
        // GPU bindings need storage even when all candidate counts are zero.
        // Keep the ranges empty so the kernel uses its no-match fallback.
        if !regions.is_empty() && candidates.is_empty() {
            candidates.push([0, 0]);
        }
        // Search regions read only their own rectangles. Disjoint rectangles
        // can run together, while intersections retain catalogue order.
        let mut levels: Vec<Vec<Region>> = Vec::new();
        let mut prior = Vec::new();
        for region in regions.drain(..) {
            let mut level = 0;
            for &(rect, previous_level) in &prior {
                if intersects(region.rect, rect) {
                    level = level.max(previous_level + 1);
                }
            }
            prior.push((region.rect, level));
            if levels.len() <= level {
                levels.resize_with(level + 1, Vec::new);
            }
            levels[level].push(region);
        }
        // One uniform per dispatch. Split levels at WebGPU’s portable limit.
        let limit = wgpu::Limits::default().max_compute_workgroups_per_dimension as usize;
        for level in levels {
            for batch in level.chunks(limit) {
                batches.push([u32::try_from(regions.len())?, u32::try_from(batch.len())?]);
                regions.extend_from_slice(batch);
            }
        }
        Ok(Self {
            extent,
            regions: regions.into(),
            batches: batches.into(),
            points: points.into(),
            candidates: candidates.into(),
            weights: weight_table.into(),
        })
    }
    pub(crate) fn is_identity(&self) -> bool {
        self.regions.is_empty()
    }
}

fn intersects(a: [u32; 4], b: [u32; 4]) -> bool {
    a[0] < b[0] + b[2] && b[0] < a[0] + a[2] && a[1] < b[1] + b[3] && b[1] < a[1] + a[3]
}

pub(crate) struct Ports {
    pub rgb: Rewrite<Self, Sensor>,
    work: Option<Work>,
}

struct Work {
    regions: TableSlot<Ports, Region>,
    points: TableSlot<Ports, [u32; 2]>,
    candidates: TableSlot<Ports, [u32; 2]>,
    weights: TableSlot<Ports, u32>,
    batches: Vec<UniformSlot<Ports, Params>>,
}

impl PreparedNode for std::sync::Arc<Prepared> {
    const DECLARES_SCRATCH: bool = true;
    type Ports = Ports;
    type Output = Image<Sensor>;

    fn node_label(&self) -> &'static str {
        "repair ordered RGB defect clusters"
    }

    fn describe_ports(&self, builder: &mut Builder<Ports>) -> Ports {
        builder.require_extent(self.extent);
        Ports {
            rgb: builder.rewrite(
                "chroma-clusters.rgb",
                Sensor,
                foveonic_engine::Geometry::Fixed(self.extent),
                SupportRule::Global,
                Window::Whole,
            ),
            work: (!self.is_identity()).then(|| Work {
                regions: builder.table_slot("Cluster regions", self.regions.len()),
                points: builder.table_slot("Cluster target order", self.points.len()),
                candidates: builder.table_slot("Cluster candidates", self.candidates.len()),
                weights: builder.table_slot("Cluster mutable weights", self.weights.len()),
                batches: builder.uniforms(self.batches.len()),
            }),
        }
    }

    fn execute(&self, ctx: &mut Run<Ports>, ports: Ports) -> Result<Self::Output> {
        let Some(work) = ports.work else {
            return ctx.forward(ports.rgb);
        };
        let mut output = ctx.rewrite(ports.rgb)?;
        let regions = ctx.upload_declared(work.regions, &self.regions)?;
        let points = ctx.upload_declared(work.points, &self.points)?;
        let candidates = ctx.upload_declared(work.candidates, &self.candidates)?;
        let mut weights = ctx.upload_scratch(work.weights, &self.weights)?;
        // One workgroup searches all candidates in a region.
        for (&[first, count], slot) in self.batches.iter().zip(work.batches) {
            let params = Params {
                extent: self.extent,
                count,
                first,
            };
            shader::ChromaClusters {
                pixels: output.binding(),
                p: &ctx.upload_uniform(slot, &params)?,
                regions: regions.binding(),
                points: points.binding(),
                candidates: candidates.binding(),
                weights: weights.write(),
            }
            .dispatch_groups(ctx.gpu, [count, 1]);
        }
        Ok(output)
    }
}

#[cfg(test)]
#[path = "chroma_clusters_test.rs"]
mod tests;
