//! Declares, per operation, how far each output reads each input and which inputs may be rectangles.

use super::Operation;
use crate::graph::contract::PreparedNode as _;
use crate::nodes::sensor::calibration::EncodeParams;
pub(crate) use foveonic_engine::Window;

/// How a render region on an output determines the support region on an input.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum SupportRule {
    /// Each output sample reads only the same input sample.
    Pointwise,
    /// Each output sample reads input samples up to `radius` away on the same
    /// grid, including any samples an image edge within that distance changes.
    /// The read rectangle widens outward to multiples of `alignment`, the
    /// grid phase the computation depends on.
    Halo { radius: u32, alignment: u32 },
    /// Whole rows within `radius` rows of each output row.
    Rows { radius: u32 },
    /// This rectangle of the input, whatever part of the output is read.
    Fixed([u32; 4]),
    /// The 4x4 photographic resample these parameters describe.
    Resample(EncodeParams),
    /// An output sample can depend on any input sample: whole-image
    /// statistics, ordered or recursive scans, fits and tables, and grid
    /// changes whose mapping is not declared yet.
    Global,
}

pub(crate) type Input = foveonic_engine::Input<SupportRule>;
pub(crate) type RegionRequirements = foveonic_engine::RegionRequirements<SupportRule>;

impl Operation {
    pub(crate) fn region_requirements(&self) -> RegionRequirements {
        crate::graph::on_nodes!(self, |p, _k| p.regions())
    }
}
