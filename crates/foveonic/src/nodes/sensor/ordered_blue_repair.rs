//! Groups ordered mono defect records into independent GPU batches without changing their dependencies.

use crate::{
    gpu::{
        Binding::{Read, Write},
        Context, Kernel, ReadGuard,
    },
    profile::Profile,
    recipe::{Key, RetainedBytes, Shared},
    source::Result,
};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum Stage {
    Directional,
    DarkOffsets,
    General,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    shape: [u32; 4],
    counts: [u32; 4],
    controls: [u32; 4],
    gains: [f32; 4],
}

#[derive(Clone, Debug)]
pub struct Prepared {
    params: Params,
    jobs: Shared<[u32; 4]>,
    marks: Shared<[u32; 2]>,
    batches: Shared<[u32; 2]>,
}

impl Prepared {
    /// Records contain row, column and original packed flags. Overrides and crop
    /// translation belong to preparation. General repair requires the directional
    /// mask and a nonempty eligible neighborhood for each selected record.
    pub(crate) fn new(
        extent: [u32; 2],
        records: Vec<[u32; 3]>,
        threshold: u32,
        blue_gain: f32,
        stage: Stage,
    ) -> Result<Self> {
        let [width, height] = extent;
        if extent.iter().any(|&v| v < 24)
            || u64::from(width) * u64::from(height) > u64::from(u32::MAX - 63)
            || records.iter().any(|r| r[2] > 65535)
            || !blue_gain.is_finite()
        {
            return Err("invalid ordered blue repair parameters".into());
        }
        let mut marks = BTreeMap::new();
        let mut selected = Vec::new();
        for [y, x, flags] in records {
            let valid = y > 1 && y < height - 2 && x > 1 && x < width - 1;
            match stage {
                Stage::Directional if valid => {
                    marks.insert(y * width + x, ((flags >> 13) ^ 255) & 2);
                }
                Stage::DarkOffsets if valid && flags & 0x4000 == 0 => {
                    marks.insert(y * width + x, 1);
                }
                _ => {}
            }
            let severity = flags & 255;
            let eligible = match stage {
                Stage::Directional => {
                    y > 10
                        && y < height - 10
                        && x > 10
                        && x < width - 10
                        && severity == 255
                        && flags & 0x6000 == 0
                        && threshold <= ((flags >> 8) & 7)
                }
                Stage::DarkOffsets => valid && severity != 0 && flags & 0x6000 == 0x4000,
                Stage::General => {
                    y > 10
                        && y < height - 11
                        && x > 10
                        && x < width - 11
                        && severity != 0
                        && severity != 255
                        && ((flags >> 13) & 3) < 2
                        && threshold <= ((flags >> 8) & 7)
                }
            };
            if eligible {
                selected.push([y, x, flags, 0]);
            }
        }
        // A job writes one center. Its complete search reads at most eleven
        // pixels away. Earlier conflicting jobs therefore receive lower levels.
        let radius = if matches!(stage, Stage::DarkOffsets) {
            1
        } else {
            11
        };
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
        if jobs.is_empty() {
            jobs.push([0; 4]);
        }
        // Sorted by position, since dark offsets search them in the shader.
        let mut marks: Vec<_> = marks.into_iter().map(|(i, v)| [i, v]).collect();
        let mark_count = u32::try_from(marks.len())?;
        if marks.is_empty() {
            marks.push([0; 2]);
        }
        Ok(Self {
            params: Params {
                shape: [width, height, stage as u32, threshold],
                counts: [count, mark_count, 0, 0],
                controls: [0; 4],
                gains: [blue_gain, 0., 0., 0.],
            },
            jobs: jobs.into(),
            marks: marks.into(),
            batches: batches.into(),
        })
    }
    pub(crate) fn extent(&self) -> [u32; 2] {
        [self.params.shape[0], self.params.shape[1]]
    }
    pub(crate) fn stage(&self) -> Stage {
        match self.params.shape[2] {
            0 => Stage::Directional,
            1 => Stage::DarkOffsets,
            2 => Stage::General,
            _ => unreachable!("validated numerical stage"),
        }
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

pub(crate) struct Directional {
    pub(crate) blue: ReadGuard,
    pub(crate) mask: ReadGuard,
}

/// Repairs the directional records and returns the blue plane with the mask
/// that general repair continues from.
pub(crate) fn directional(
    gpu: &Context,
    input: &ReadGuard,
    prepared: &Prepared,
    profile: &mut Profile,
) -> Result<Directional> {
    let [width, height] = prepared.extent();
    let mut mask = gpu.storage("Blue repair mask", u64::from(width) * u64::from(height) * 4)?;
    let blue = repair(gpu, input, &mut mask, prepared, profile)?;
    Ok(Directional { blue, mask })
}

/// Offsets dark records. Their neighborhood test reads the sorted marks, so
/// this stage needs no full-size mask.
pub(crate) fn dark_offsets(
    gpu: &Context,
    input: &ReadGuard,
    prepared: &Prepared,
    profile: &mut Profile,
) -> Result<ReadGuard> {
    let mut unused = gpu.storage("Unused blue repair mask", 4)?;
    repair(gpu, input, &mut unused, prepared, profile)
}

/// Repairs the general records, continuing the directional mask in place
/// when nothing else holds it.
pub(crate) fn general(
    gpu: &Context,
    input: &ReadGuard,
    directional_mask: ReadGuard,
    prepared: &Prepared,
    profile: &mut Profile,
) -> Result<ReadGuard> {
    if directional_mask.size() != input.size() {
        return Err("general blue repair mask does not match its input".into());
    }
    let mut mask = gpu.own_or_copy(directional_mask, "Blue repair mask")?;
    repair(gpu, input, &mut mask, prepared, profile)
}

fn repair(
    gpu: &Context,
    input: &ReadGuard,
    mask: &mut ReadGuard,
    prepared: &Prepared,
    profile: &mut Profile,
) -> Result<ReadGuard> {
    let [width, height] = prepared.extent();
    let cells = u64::from(width) * u64::from(height);
    if input.size() != cells * 4 {
        return Err("ordered blue repair input does not match its extent".into());
    }
    let jobs = gpu.upload("Ordered blue repair jobs", &prepared.jobs)?;
    let marks = gpu.upload("Blue defect marks", &prepared.marks)?;
    let mut blue = gpu.output_storage("Repaired blue codes", input.size())?;
    gpu.copy(input, blue.write(), input.size());
    let stage = prepared.stage();
    let mut trace = gpu.trace(profile.mode.gpu(), prepared.batches.len() as u32 + 1);
    // Only directional repair writes its marks into the mask. Dark offsets
    // search the marks themselves.
    let marking = (stage == Stage::Directional).then_some((0, 0, prepared.params.counts[1]));
    for (phase, start, count) in marking
        .into_iter()
        .chain(prepared.batches.iter().map(|b| (1, b[0], b[1])))
    {
        if count == 0 {
            continue;
        }
        let mut params = prepared.params;
        params.controls = [phase, start, count, 0];
        // Repair candidates cooperate within one workgroup per ordered job.
        // Mask marking and dark offsets assign one item to each lane.
        let groups = if phase == 1 && stage != Stage::DarkOffsets {
            count
        } else {
            count.div_ceil(64)
        };
        let groups_x = groups.min(gpu.limits().max_compute_workgroups_per_dimension);
        params.counts[2] = groups_x * 64;
        let uniform = gpu.uniform(&params)?;
        gpu.dispatch(
            Kernel::OrderedBlueRepair,
            &mut [
                (0, Read(&uniform)),
                (1, Read(&jobs)),
                (2, Read(&marks)),
                (3, Write(blue.write())),
                (4, Write(mask.write())),
            ],
            [groups_x, groups.div_ceil(groups_x)],
            &mut trace,
        );
    }
    gpu.finish_trace(&trace, profile)?;
    Ok(blue)
}

#[cfg(test)]
#[path = "ordered_blue_repair_test.rs"]
mod tests;
