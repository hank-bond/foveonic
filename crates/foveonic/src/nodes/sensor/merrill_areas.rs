//! States where a Merrill photograph and its image frame lie on the stored sensor.

use super::areas::{coordinate, rectangle};
use crate::source::{Calibration, Metadata, Result};

/// Rows the Reference working rectangle keeps above and below the photograph.
const MARGIN_ROWS: u32 = 32;
/// Columns the Reference working rectangle leaves beside the left shield.
const LEFT_INSET: u32 = 6;
/// Columns it leaves beside the right shield.
const RIGHT_INSET: u32 = 8;

/// The photograph, half-open. Recorded coordinates are read as stored ones.
/// A record states this as its window.
pub(crate) fn window(calibration: &Calibration, stored: [u32; 2]) -> Result<[u32; 4]> {
    rectangle(calibration, stored, "ActiveImageArea")
}

/// The pixels treated as image, half-open: the Reference working rectangle,
/// between the column shields and a fixed row margin around the photograph.
pub(crate) fn frame(metadata: &Metadata) -> Result<[u32; 4]> {
    let [left, top, right, bottom] = frame_with_whole_margin(metadata)?;
    Ok([
        left as u32,
        top.max(0) as u32,
        right as u32,
        bottom.min(metadata.height() as i64) as u32,
    ])
}

/// The frame before its row margin is limited to the stored rows.
pub(crate) fn frame_with_whole_margin(metadata: &Metadata) -> Result<[i64; 4]> {
    let window = metadata.record.extent.window;
    let columns = metadata.fixed::<4>("DarkShieldColRange")?;
    let (Ok(left), Ok(right)) = (coordinate(columns[1]), coordinate(columns[2])) else {
        return Err("invalid dark-shield columns".into());
    };
    let left = i64::from(left) + i64::from(LEFT_INSET);
    let right = i64::from(right) - i64::from(RIGHT_INSET);
    if left >= right || right > metadata.width() as i64 {
        return Err("dark shields leave no sensor frame".into());
    }
    Ok([
        left,
        i64::from(window[1]) - i64::from(MARGIN_ROWS),
        right,
        i64::from(window[3]) + i64::from(MARGIN_ROWS),
    ])
}

#[cfg(test)]
#[path = "merrill_areas_test.rs"]
mod tests;
