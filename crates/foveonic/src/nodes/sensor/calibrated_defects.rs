//! Repairs serial-matched persistent sensor locations before noise filtering and restores clipped defects afterward.

use super::defect_set::DefectSet;
use crate::gpu::shader::sensor::calibrated_defects as shader;
use crate::{
    gpu::{
        Binding::{Read, Write},
        Context, ReadGuard,
    },
    noise_calibration::SensorDefects,
    recipe::Key,
    source::Result,
};
/// A repaired sample reads its 5x5 neighbourhood.
pub(crate) const SUPPORT: u32 = 2;
#[derive(Clone, Debug)]
pub struct Prepared {
    defects: DefectSet,
    clipped_only: bool,
}
impl Prepared {
    pub(crate) fn new(defects: DefectSet, clipped_only: bool) -> Self {
        Self {
            defects,
            clipped_only,
        }
    }
    pub(crate) fn extent(&self) -> [u32; 2] {
        self.defects.extent()
    }
    pub(crate) fn key(&self) -> Key {
        Key::pod(&u32::from(self.clipped_only)).join(self.defects.key())
    }
    pub(crate) fn output(&self) -> &'static str {
        if self.clipped_only {
            "sensor.clipped-defects"
        } else {
            "sensor.calibrated-defects"
        }
    }
}
/// A body's calibrated defects, each with the channels it affects as its state.
pub(crate) fn defects(map: &SensorDefects) -> Result<DefectSet> {
    DefectSet::new(map.extent, map.points.iter().map(|p| (p.pixel, p.channels)))
}
pub(crate) fn apply(gpu: &Context, input: &ReadGuard, prepared: &Prepared) -> Result<ReadGuard> {
    let [width, height] = prepared.extent();
    if input.size() != u64::from(width) * u64::from(height) * 12 {
        return Err("calibrated defect geometry mismatch".into());
    }
    repair(gpu, input, &prepared.defects, prepared.clipped_only)
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    source: [u32; 4],
    area: [u32; 4],
}

fn repair(
    gpu: &Context,
    input: &ReadGuard,
    defects: &DefectSet,
    clipped_only: bool,
) -> Result<ReadGuard> {
    let count = defects.len();
    if count == 0 {
        return Ok(input.clone());
    }
    let entries = defects.upload(gpu)?;
    let [width, height] = defects.extent();
    let params = Params {
        source: [width, height, count, u32::from(clipped_only)],
        area: [0; 4],
    };
    let uniform = gpu.uniform(&params)?;
    let mut output = gpu.storage("Calibrated sensor defects", input.size())?;
    gpu.copy(input, output.write(), input.size());
    let mut trace = gpu.trace(false, 1);
    gpu.dispatch(
        shader::CALIBRATED_DEFECT_REPAIR,
        &mut [
            (0, Read(&uniform)),
            (1, Read(input)),
            (7, Read(&entries)),
            (8, Write(output.write())),
        ],
        [count.div_ceil(64), 1],
        &mut trace,
    );
    gpu.finish_capture_trace(&trace)?;
    Ok(output)
}
