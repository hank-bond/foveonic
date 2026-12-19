//! Plans aligned regional reconstruction after full-frame Quattro calibration and color preparation.

use super::stage2::Signals;
use crate::{
    graph::{contract::Sensor, Graph, Operation},
    nodes::finish::{code_crop, image_region},
    source::{Metadata, Result},
};

// Six 5/3 lifting levels reach 126 pixels in each transform direction, with
// another 64 for lowest-band filtering. 512 also covers reconstruction,
// bilateral filtering, signed-detail support, sharpening and final resampling.
pub(super) const CAMERA_SUPPORT: u32 = 512;
// Reconstruction needs six pixels and the final crop needs two. The two
// boxes need up to 7 + 3 pixels and can wrap to the next row at the grid
// edge. Keep artificial edges outside the visible crop. BoxContrast declares
// full rows on the supplied grid to cover that wrap.
pub(super) const BOX_CAMERA_SUPPORT: u32 = 32;
// Preserve six-level lifting phase and the ordinary 128-pixel padding origin.
const GRID_ALIGNMENT: u32 = 128;

pub(super) struct Prepared {
    pub physical: [u32; 4],
    pub crop: code_crop::Prepared,
}
impl Prepared {
    pub fn new(
        metadata: &Metadata,
        native_extent: [u32; 2],
        output: [u32; 4],
        camera_support: u32,
    ) -> Result<Self> {
        let crop = super::calibration::recorded_window(metadata)?;
        let crop = code_crop::Prepared::new(
            metadata.record.extent.stored,
            crop,
            native_extent,
            metadata.record.extent.orientation,
            true,
        )?;
        let (crop, physical) = crop.region(output, camera_support, GRID_ALIGNMENT)?;
        Ok(Self { physical, crop })
    }
    pub fn extent(&self) -> [u32; 2] {
        [
            self.physical[2] - self.physical[0],
            self.physical[3] - self.physical[1],
        ]
    }
    pub fn build(
        &self,
        graph: &mut Graph,
        metadata: &Metadata,
        signals: &Signals,
        mask: usize,
    ) -> Result<(Signals, usize)> {
        let high = metadata.record.extent.stored;
        let low = high.map(|v| v / 2);
        let rect = self.physical.map(|v| v / 2);
        let mut extract = |input: usize, prepared, output: &'static str| {
            // The immediate whole-frame continuation can restart here instead
            // of repeating calibration, repair and global color preparation.
            graph.retain_for_session(input);
            graph.add(
                Operation::ImageRegion {
                    prepared,
                    data: graph.outputs[input].data,
                    output,
                },
                &[input],
            )
        };
        let rgb = || image_region::Prepared::new(low, rect, 3);
        let filtered = extract(signals.filtered.index(), rgb()?, "region.filtered")?;
        let calibrated = extract(signals.calibrated.index(), rgb()?, "region.calibrated")?;
        let processed = extract(signals.processed.index(), rgb()?, "region.processed")?;
        let blue = extract(
            signals.blue,
            image_region::Prepared::new(high, self.physical, 1)?,
            "region.blue",
        )?;
        let mask = extract(
            mask,
            image_region::Prepared::byte_mask(low, rect)?,
            "region.mask",
        )?;
        Ok((
            Signals {
                filtered: graph.output_id(filtered, Sensor)?,
                calibrated: graph.output_id(calibrated, Sensor)?,
                processed: graph.output_id(processed, Sensor)?,
                blue,
            },
            mask,
        ))
    }
}

/// Show `rect` of the whole view, `whole` in size, from a patch built on
/// `storage`. The patch keeps the whole view's sampling and its place in it,
/// so it reads each sample where the whole view does. Its image is already
/// cropped and turned to the camera's orientation.
pub(super) fn show(
    recipe: &mut super::BuiltRecipe,
    rect: [u32; 4],
    storage: [u32; 4],
    whole: [u32; 2],
) {
    let [x0, y0, x1, y1] = rect;
    let [left, top, right, bottom] = storage;
    recipe.params.source[..3].copy_from_slice(&[right - left, bottom - top, 0]);
    recipe.params.crop = [x0 - left, y0 - top, x1 - left, y1 - top];
    recipe.params.output[..2].copy_from_slice(&[x1 - x0, y1 - y0]);
    recipe.sampling = Some(crate::image::Sampling {
        crop: [0, 0, whole[0], whole[1]],
        extent: whole,
        offset: [x0, y0],
        origin: [left, top],
    });
}
