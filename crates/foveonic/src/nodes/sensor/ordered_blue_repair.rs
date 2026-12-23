//! Groups ordered mono defect records into independent GPU batches without changing their dependencies.

use super::defect_set::{map_bytes, DefectSet, Expansion};
use crate::{
    graph::{
        contract::{
            Builder, CorrectedSensorBlue, DefectMap, Image, NodeIdentity, Out, PreparedNode,
            Rewrite, Run, Scratch, ScratchInput, TableSlot, UniformSlot, WriteBinding,
        },
        SupportRule, Window,
    },
    recipe::{Key, RetainedBytes, Shared},
    source::Result,
};
use foveonic_engine::Geometry::Fixed;
use std::sync::Arc;

mod shader {
    use super::Params;
    crate::gpu::bindings!(sensor::ordered_blue_repair);
}

pub(crate) const DIRECTIONAL: u32 = 0;
pub(crate) const DARK_OFFSETS: u32 = 1;
pub(crate) const GENERAL: u32 = 2;

pub type Directional = Prepared<DIRECTIONAL>;
pub type DarkOffsets = Prepared<DARK_OFFSETS>;
pub type General = Prepared<GENERAL>;

#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    shape: [u32; 4],
    counts: [u32; 4],
    controls: [u32; 4],
    gains: [f32; 4],
}

#[derive(Clone, Debug)]
pub struct Prepared<const STAGE: u32> {
    params: Params,
    jobs: Shared<[u32; 4]>,
    marks: DefectSet,
    batches: Shared<[u32; 2]>,
}

impl<const STAGE: u32> Prepared<STAGE> {
    /// Records contain row, column and original packed flags. Overrides and crop
    /// translation belong to preparation. General repair requires the directional
    /// map and a nonempty eligible neighborhood for each selected record.
    pub(crate) fn new(
        extent: [u32; 2],
        records: Vec<[u32; 3]>,
        threshold: u32,
        blue_gain: f32,
    ) -> Result<Self> {
        let [width, height] = extent;
        if extent.iter().any(|&v| v < 24)
            || u64::from(width) * u64::from(height) > u64::from(u32::MAX - 63)
            || records.iter().any(|r| r[2] > 65535)
            || !blue_gain.is_finite()
        {
            return Err("invalid ordered blue repair parameters".into());
        }
        let mut marks = Vec::new();
        let mut selected = Vec::new();
        for [y, x, flags] in records {
            let valid = y > 1 && y < height - 2 && x > 1 && x < width - 1;
            match STAGE {
                DIRECTIONAL if valid => {
                    marks.push((y * width + x, ((flags >> 13) ^ 255) & 2));
                }
                DARK_OFFSETS if valid && flags & 0x4000 == 0 => {
                    marks.push((y * width + x, 1));
                }
                _ => {}
            }
            let severity = flags & 255;
            let eligible = match STAGE {
                DIRECTIONAL => {
                    y > 10
                        && y < height - 10
                        && x > 10
                        && x < width - 10
                        && severity == 255
                        && flags & 0x6000 == 0
                        && threshold <= ((flags >> 8) & 7)
                }
                DARK_OFFSETS => valid && severity != 0 && flags & 0x6000 == 0x4000,
                GENERAL => {
                    y > 10
                        && y < height - 11
                        && x > 10
                        && x < width - 11
                        && severity != 0
                        && severity != 255
                        && ((flags >> 13) & 3) < 2
                        && threshold <= ((flags >> 8) & 7)
                }
                _ => return Err("unknown ordered blue repair stage".into()),
            };
            if eligible {
                selected.push([y, x, flags, 0]);
            }
        }
        // A job writes one center. Its complete search reads at most eleven
        // pixels away. Earlier conflicting jobs therefore receive lower levels.
        let radius = if STAGE == DARK_OFFSETS { 1 } else { 11 };
        let cell_size = radius + 1;
        // A dense head table avoids nine hash lookups per record. Linked points
        // retain every earlier job, including duplicate sensor coordinates.
        let columns = width.div_ceil(cell_size);
        let rows = height.div_ceil(cell_size);
        let mut heads = if selected.is_empty() {
            Vec::new()
        } else {
            vec![u32::MAX; (columns * rows) as usize]
        };
        let mut prior_points: Vec<(u32, u32, u32, usize)> = Vec::with_capacity(selected.len());
        let mut levels: Vec<Vec<[u32; 4]>> = Vec::new();
        for job in selected {
            let [y, x, _, _] = job;
            let cy = y / cell_size;
            let cx = x / cell_size;
            let mut level = 0;
            for gy in cy.saturating_sub(1)..=(cy + 1).min(rows - 1) {
                for gx in cx.saturating_sub(1)..=(cx + 1).min(columns - 1) {
                    let mut prior = heads[(gy * columns + gx) as usize];
                    while prior != u32::MAX {
                        let (py, px, next, pl) = prior_points[prior as usize];
                        if py.abs_diff(y) <= radius && px.abs_diff(x) <= radius {
                            level = level.max(pl + 1);
                        }
                        prior = next;
                    }
                }
            }
            let head = &mut heads[(cy * columns + cx) as usize];
            let index = u32::try_from(prior_points.len())?;
            prior_points.push((y, x, *head, level));
            *head = index;
            if levels.len() <= level {
                levels.resize_with(level + 1, Vec::new);
            }
            levels[level].push(job);
        }
        let mut jobs = Vec::new();
        let mut batches = Vec::new();
        for level in levels {
            batches.push([u32::try_from(jobs.len())?, u32::try_from(level.len())?]);
            jobs.extend(level);
        }
        let count = u32::try_from(jobs.len())?;
        let marks = DefectSet::new(extent, marks)?;
        Ok(Self {
            params: Params {
                shape: [width, height, STAGE, threshold],
                counts: [count, marks.len(), 0, 0],
                controls: [0; 4],
                gains: [blue_gain, 0., 0., 0.],
            },
            jobs: jobs.into(),
            marks,
            batches: batches.into(),
        })
    }

    fn extent(&self) -> [u32; 2] {
        [self.params.shape[0], self.params.shape[1]]
    }

    pub(crate) fn is_identity(&self) -> bool {
        self.jobs.is_empty()
    }

    pub(crate) fn key(&self) -> Key {
        Key::pod(&self.params)
            .join(self.jobs.key())
            .join(self.marks.key())
            .join(self.batches.key())
    }
    pub(crate) fn account(&self, retained: &mut RetainedBytes) {
        self.jobs.account(retained);
        self.marks.account(retained);
        self.batches.account(retained);
    }
}

impl<const STAGE: u32> NodeIdentity for Arc<Prepared<STAGE>> {
    fn node_key(&self, _: &str) -> Key {
        self.key()
    }
    fn account_node(&self, bytes: &mut RetainedBytes) -> Option<()> {
        bytes.account_owner(self, Prepared::account);
        Some(())
    }
}

struct Repair<P> {
    jobs: TableSlot<P, [u32; 4]>,
    batches: Vec<([u32; 2], UniformSlot<P, Params>)>,
}

impl<const STAGE: u32> Prepared<STAGE> {
    fn blue<P>(
        &self,
        builder: &mut Builder<P>,
        name: &'static str,
    ) -> Rewrite<P, CorrectedSensorBlue> {
        builder.require_extent(self.extent());
        builder.rewrite(
            name,
            CorrectedSensorBlue,
            Fixed(self.extent()),
            SupportRule::Global,
            Window::Whole,
        )
    }

    fn declare_repair<P>(&self, b: &mut Builder<P>) -> Option<Repair<P>> {
        if self.is_identity() {
            return None;
        }
        b.over_grid(|b, _| {
            Ok(Repair {
                jobs: b.table_slot("Ordered blue repair jobs", self.jobs.len()),
                batches: self
                    .batches
                    .iter()
                    .map(|&batch| (batch, b.uniform()))
                    .collect(),
            })
        })
    }

    // Directional repair publishes the map. General repair continues it as scratch.
    fn repair<P, M>(
        &self,
        ctx: &mut Run<P>,
        repair: Repair<P>,
        blue: &mut Image<CorrectedSensorBlue>,
        map: &mut M,
        write: impl Fn(&mut M) -> WriteBinding<'_, u32>,
    ) -> Result<()> {
        let jobs = ctx.upload_declared(repair.jobs, &self.jobs)?;
        let maximum = ctx.gpu.limits().max_compute_workgroups_per_dimension;
        for ([start, count], slot) in repair.batches {
            let width = count.min(maximum);
            let mut params = self.params;
            params.controls = [start, count, 0, 0];
            params.counts[2] = width;
            shader::OrderedBlueRepair {
                params: &ctx.upload_uniform(slot, &params)?,
                jobs: jobs.binding(),
                blue: blue.binding(),
                defects: write(map),
            }
            .dispatch_groups(ctx.gpu, [width, count.div_ceil(width)]);
        }
        Ok(())
    }
}

pub(crate) struct DirectionalPorts {
    pub blue: Rewrite<Self, CorrectedSensorBlue>,
    pub map: Out<Self, DefectMap>,
    work: Option<DirectionalWork>,
}

struct DirectionalWork {
    expansion: Option<Expansion<DirectionalPorts>>,
    repair: Option<Repair<DirectionalPorts>>,
}

impl PreparedNode for Arc<Directional> {
    const DECLARES_SCRATCH: bool = true;
    type Ports = DirectionalPorts;
    type Output = (Image<CorrectedSensorBlue>, Option<Image<DefectMap>>);
    fn node_label(&self) -> &'static str {
        "repair directional blue defects"
    }
    fn describe_ports(&self, b: &mut Builder<Self::Ports>) -> Self::Ports {
        let blue = self.blue(b, "luma-repair.directional");
        let map = b.output("luma-repair.defects", DefectMap, Fixed(self.extent()));
        let repair = self.declare_repair(b);
        if repair.is_some() {
            b.always_written(blue.output());
            b.always_written(&map);
        }
        let work = (repair.is_some() || b.needed(&map)).then(|| DirectionalWork {
            expansion: self.marks.expansion(b),
            repair,
        });
        DirectionalPorts { blue, map, work }
    }
    fn execute(&self, ctx: &mut Run<Self::Ports>, ports: Self::Ports) -> Result<Self::Output> {
        let Some(work) = ports.work else {
            return Ok((ctx.forward(ports.blue)?, None));
        };
        let mut map = ctx.zeroed(ports.map, "Packed defect map")?;
        self.marks.expand_into(ctx, work.expansion, map.binding())?;
        let blue = if let Some(repair) = work.repair {
            let mut blue = ctx.rewrite(ports.blue)?;
            self.repair(ctx, repair, &mut blue, &mut map, Image::binding)?;
            blue
        } else {
            ctx.forward(ports.blue)?
        };
        Ok((blue, Some(map)))
    }
}

pub(crate) struct DarkPorts {
    pub blue: Rewrite<Self, CorrectedSensorBlue>,
    work: Option<DarkWork>,
}

struct DarkWork {
    repair: Repair<DarkPorts>,
    marks: TableSlot<DarkPorts, [u32; 2]>,
}

impl PreparedNode for Arc<DarkOffsets> {
    const DECLARES_SCRATCH: bool = true;
    type Ports = DarkPorts;
    type Output = Image<CorrectedSensorBlue>;
    fn node_label(&self) -> &'static str {
        "offset dark blue defects"
    }
    fn describe_ports(&self, b: &mut Builder<Self::Ports>) -> Self::Ports {
        DarkPorts {
            blue: self.blue(b, "luma-repair.dark-offsets"),
            work: self.declare_repair(b).map(|repair| DarkWork {
                repair,
                marks: b.table_slot("Defect set", self.marks.upload_entries().len()),
            }),
        }
    }
    fn execute(&self, ctx: &mut Run<Self::Ports>, ports: Self::Ports) -> Result<Self::Output> {
        let Some(DarkWork { repair, marks }) = ports.work else {
            return ctx.forward(ports.blue);
        };
        let mut blue = ctx.rewrite(ports.blue)?;
        let jobs = ctx.upload_declared(repair.jobs, &self.jobs)?;
        let marks = ctx.upload_declared(marks, self.marks.upload_entries())?;
        let maximum = ctx.gpu.limits().max_compute_workgroups_per_dimension;
        let lanes = shader::DarkOffsets::WORKGROUP[0];
        for ([start, count], slot) in repair.batches {
            let width = count.div_ceil(lanes).min(maximum) * lanes;
            let mut params = self.params;
            params.controls = [start, count, 0, 0];
            params.counts[2] = width;
            shader::DarkOffsets {
                params: &ctx.upload_uniform(slot, &params)?,
                jobs: jobs.binding(),
                blue: blue.binding(),
                defect_entries: marks.binding(),
            }
            .dispatch_over(ctx.gpu, [width, count.div_ceil(width)]);
        }
        Ok(blue)
    }
}

pub(crate) struct GeneralPorts {
    pub blue: Rewrite<Self, CorrectedSensorBlue>,
    pub map: ScratchInput<Self, DefectMap>,
    repair: Option<Repair<Self>>,
}

impl PreparedNode for Arc<General> {
    const DECLARES_SCRATCH: bool = true;
    type Ports = GeneralPorts;
    type Output = Image<CorrectedSensorBlue>;
    fn node_label(&self) -> &'static str {
        "repair general blue defects"
    }
    fn describe_ports(&self, b: &mut Builder<Self::Ports>) -> Self::Ports {
        let repair = self.declare_repair(b);
        if repair.is_some() {
            // A retained directional map needs a private copy for repair.
            b.charge(Some(map_bytes(self.extent())));
        }
        GeneralPorts {
            blue: self.blue(b, "luma-repair.blue"),
            map: b.scratch_input(DefectMap, SupportRule::Global, Window::Whole),
            repair,
        }
    }
    fn execute(&self, ctx: &mut Run<Self::Ports>, ports: Self::Ports) -> Result<Self::Output> {
        let Some(repair) = ports.repair else {
            return ctx.forward(ports.blue);
        };
        let mut blue = ctx.rewrite(ports.blue)?;
        let mut map = ctx.scratch_from(ports.map, "Packed defect map")?;
        self.repair(ctx, repair, &mut blue, &mut map, Scratch::write)?;
        Ok(blue)
    }
}

#[cfg(test)]
#[path = "ordered_blue_repair_test.rs"]
mod tests;
