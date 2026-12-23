//! Holds sparse defects as sorted pixel indices with a state of up to three bits each, searched in place or expanded on the GPU into a packed map.

use crate::{
    graph::contract::{Builder, Run, TableSlot, UniformSlot, WriteBinding},
    recipe::{Key, RetainedBytes, Shared},
    source::Result,
};

mod shader {
    use super::Params;
    crate::gpu::bindings!(sensor::defect_set);
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    shape: [u32; 4],
}

/// A packed map gives each pixel two bits, sixteen pixels to a 32-bit word,
/// and starts each row on a new word (`defect_map.wgsl`).
const PIXELS_PER_WORD: u32 = 16;
const MAXIMUM_MAP_STATE: u32 = 3;
/// States hold three bits, enough for a channel mask of the three layers.
const MAXIMUM_STATE: u32 = 7;

#[derive(Clone, Debug)]
pub struct DefectSet {
    extent: [u32; 2],
    /// Pixel index and nonzero state, sorted and unique by index.
    entries: Shared<[u32; 2]>,
    /// The largest state, so expansion checks it fits the map without a scan.
    widest: u32,
}

pub(super) struct Expansion<P> {
    params: UniformSlot<P, Params>,
    entries: TableSlot<P, [u32; 2]>,
}

impl DefectSet {
    /// Marks are pixel indices and states in source order, such as a
    /// catalogue's. A later mark for the same pixel replaces an earlier one, as
    /// in the reference implementation. Clear marks then add nothing, so they
    /// are dropped.
    pub(crate) fn new(
        extent: [u32; 2],
        marks: impl IntoIterator<Item = (u32, u32)>,
    ) -> Result<Self> {
        let pixels = u64::from(extent[0]) * u64::from(extent[1]);
        if pixels == 0 || pixels > u64::from(u32::MAX) {
            return Err("invalid defect set extent".into());
        }
        let mut marks: Vec<_> = marks.into_iter().collect();
        if marks
            .iter()
            .any(|&(index, state)| u64::from(index) >= pixels || state > MAXIMUM_STATE)
        {
            return Err("defect mark outside its image or state range".into());
        }
        // Marks arrive nearly sorted, which a stable sort handles cheaply.
        marks.sort_by_key(|&(index, _)| index);
        let entries: Vec<_> = marks
            .chunk_by(|a, b| a.0 == b.0)
            .filter_map(|same| {
                let &(index, state) = same.last()?;
                (state != 0).then_some([index, state])
            })
            .collect();
        Ok(Self {
            extent,
            widest: entries.iter().map(|&[_, state]| state).max().unwrap_or(0),
            entries: entries.into(),
        })
    }

    pub(crate) fn extent(&self) -> [u32; 2] {
        self.extent
    }

    pub(crate) fn len(&self) -> u32 {
        self.entries.len() as u32
    }

    pub(crate) fn key(&self) -> Key {
        Key::pod(&self.extent).join(self.entries.key())
    }

    pub(crate) fn account(&self, retained: &mut RetainedBytes) {
        self.entries.account(retained);
    }

    /// The sorted entries, for shaders that binary-search them. An empty set
    /// uploads one placeholder that a search with a zero count never reads.
    pub(super) fn upload_entries(&self) -> &[[u32; 2]] {
        if self.entries.is_empty() {
            &[[0; 2]]
        } else {
            &self.entries
        }
    }

    pub(super) fn expansion<P>(&self, b: &mut Builder<P>) -> Option<Expansion<P>> {
        (!self.entries.is_empty()).then(|| Expansion {
            params: b.uniform(),
            entries: b.table_slot("Defect set", self.entries.len()),
        })
    }

    pub(super) fn expand_into<P>(
        &self,
        ctx: &mut Run<P>,
        expansion: Option<Expansion<P>>,
        map: WriteBinding<'_, u32>,
    ) -> Result<()> {
        if self.widest > MAXIMUM_MAP_STATE {
            return Err("defect state too wide for a packed map".into());
        }
        let Some(expansion) = expansion else {
            return Ok(());
        };
        let count = self.len();
        let group = shader::ExpandDefects::WORKGROUP[0];
        let width = count
            .div_ceil(group)
            .min(ctx.gpu.limits().max_compute_workgroups_per_dimension)
            * group;
        shader::ExpandDefects {
            p: &ctx.upload_uniform(
                expansion.params,
                &Params {
                    shape: [self.extent[0], count, width, 0],
                },
            )?,
            entries: ctx
                .upload_declared(expansion.entries, &self.entries)?
                .binding(),
            defects: map,
        }
        .dispatch_over(ctx.gpu, [width, count.div_ceil(width)]);
        Ok(())
    }
}
pub(super) fn map_extent([width, height]: [u32; 2]) -> [u32; 2] {
    [width.div_ceil(PIXELS_PER_WORD), height]
}

/// Bytes in a packed map for `extent`.
pub(crate) fn map_bytes(extent: [u32; 2]) -> u64 {
    let [words, height] = map_extent(extent);
    u64::from(words) * u64::from(height) * 4
}

#[cfg(test)]
#[path = "defect_set_test.rs"]
mod tests;
