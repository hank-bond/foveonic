//! Corrects sparse RGB gains and paired mono defects with explicit numerical grids.

use super::defect_set::DefectSet;
use crate::gpu::shader::sensor::fppd as shader;
use crate::{
    gpu::{
        Binding::{Read, Write},
        Context, ReadGuard,
    },
    profile::Profile,
    recipe::{Key, RetainedBytes, Shared},
    source::Result,
};

/// Mono repair searches ten samples around a site, then compares a -1..+2 patch (fppd.wgsl).
pub(crate) const MONO_SUPPORT: u32 = 12;

#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    // Physical width/height, paired-mono flag, reserved.
    shape: [u32; 4],
    // First corrected x/y, then spacing between corrected x/y sites.
    grid: [u32; 4],
    // Corrected columns/rows, reserved.
    count: [u32; 4],
}

#[derive(Clone, Debug)]
pub struct Prepared {
    params: Params,
    gains: Shared<f32>,
    defects: DefectSet,
}
impl Prepared {
    /// Grid contains origin x/y and spacing x/y. Gains are channel-major.
    /// Mono pairs need eleven readable pixels on each side and twelve below.
    /// Their minimum grid spacing keeps every search neighborhood independent.
    pub(crate) fn new(
        extent: [u32; 2],
        grid: [u32; 4],
        count: [u32; 2],
        gains: Vec<f32>,
        mono: bool,
    ) -> Result<Self> {
        let channels = if mono { 2 } else { 3 };
        let valid = extent.iter().all(|v| *v > 0)
            && count.iter().all(|v| *v > 0)
            && grid[2] >= if mono { 16 } else { 1 }
            && grid[3] >= if mono { 32 } else { 1 }
            && gains.len() == channels * count[0] as usize
            && gains.iter().all(|v| v.is_finite());
        let last = [
            u64::from(grid[0]) + u64::from(count[0].saturating_sub(1)) * u64::from(grid[2]),
            u64::from(grid[1]) + u64::from(count[1].saturating_sub(1)) * u64::from(grid[3]),
        ];
        let border = if mono { 11 } else { 0 };
        if !valid
            || grid[0] < border
            || grid[1] < border
            || last[0] + u64::from(border) >= u64::from(extent[0])
            || last[1] + u64::from(border) + u64::from(mono) >= u64::from(extent[1])
        {
            return Err("invalid sparse phase-correction geometry or gains".into());
        }
        Ok(Self {
            params: Params {
                shape: [extent[0], extent[1], u32::from(mono), 0],
                grid,
                count: [count[0], count[1], 0, 0],
            },
            gains: gains.into(),
            defects: DefectSet::new(extent, [])?,
        })
    }
    /// Mono repair reads each position's state as one Boolean defect.
    pub(crate) fn with_defects(mut self, positions: Vec<u32>) -> Result<Self> {
        self.defects = DefectSet::new(self.extent(), positions.into_iter().map(|i| (i, 1)))?;
        Ok(self)
    }
    /// Correct R/G at the supplied sites while retaining the original blue channel.
    pub(crate) fn without_blue(mut self) -> Self {
        self.params.shape[3] = 1;
        self
    }
    pub(crate) fn extent(&self) -> [u32; 2] {
        [self.params.shape[0], self.params.shape[1]]
    }
    pub(crate) fn mono(&self) -> bool {
        self.params.shape[2] != 0
    }
    pub(crate) fn key(&self) -> Key {
        Key::pod(&self.params)
            .join(self.gains.key())
            .join(self.defects.key())
    }
    pub(crate) fn account(&self, retained: &mut RetainedBytes) {
        self.gains.account(retained);
        self.defects.account(retained);
    }
}

/// Metadata defect positions expand into an independent packed map on the GPU.
pub(crate) fn apply(
    gpu: &Context,
    input: &ReadGuard,
    p: &Prepared,
    profile: &mut Profile,
) -> Result<ReadGuard> {
    let pixels = u64::from(p.params.shape[0]) * u64::from(p.params.shape[1]);
    let components = if p.mono() { 1 } else { 3 };
    if input.size() != pixels * components * 4 {
        return Err("phase-correction input does not match its extent".into());
    }
    let mut output = gpu.storage("Sparse phase correction", input.size())?;
    gpu.copy(input, output.write(), input.size());
    let uniform = gpu.uniform(&p.params)?;
    let gains = gpu.upload("Sparse phase gains", &p.gains)?;
    let mut trace = gpu.trace(profile.mode.gpu(), 2);
    let map = if p.mono() {
        p.defects.expand(gpu, &mut trace)?
    } else {
        gpu.storage("Unused phase-correction defect map", 4)?
    };
    gpu.dispatch(
        shader::FPPD,
        &mut [
            (0, Read(input)),
            (1, Read(&map)),
            (2, Read(&uniform)),
            (3, Read(&gains)),
            (4, Write(output.write())),
        ],
        [p.params.count[0].div_ceil(8), p.params.count[1].div_ceil(8)],
        &mut trace,
    );
    gpu.finish_trace(&trace, profile)?;
    Ok(output)
}

#[cfg(test)]
#[path = "fppd_test.rs"]
mod tests;
