//! Reads the sensor rectangles a camera records, as whole coordinates on its stored samples.

use crate::source::{Calibration, Result};

/// A recorded inclusive rectangle as a half-open one inside the stored samples.
pub(crate) fn rectangle(
    calibration: &Calibration,
    stored: [u32; 2],
    name: &str,
) -> Result<[u32; 4]> {
    let [left, top, right, bottom] = recorded(calibration, name)?;
    if left > right || top > bottom || right >= stored[0] || bottom >= stored[1] {
        return Err(format!("invalid {name} bounds").into());
    }
    Ok([left, top, right + 1, bottom + 1])
}

/// A rectangle's four corners as the camera recorded them.
pub(crate) fn recorded(calibration: &Calibration, name: &str) -> Result<[u32; 4]> {
    let [Ok(left), Ok(top), Ok(right), Ok(bottom)] = calibration.fixed::<4>(name)?.map(coordinate)
    else {
        return Err(format!("invalid {name} rectangle").into());
    };
    Ok([left, top, right, bottom])
}

/// A recorded value as a whole, non-negative sensor coordinate.
pub(crate) fn coordinate(value: f64) -> Result<u32> {
    if value < 0. || value.fract() != 0. || value >= f64::from(u32::MAX) {
        return Err("invalid sensor coordinate".into());
    }
    Ok(value as u32)
}

#[cfg(test)]
#[path = "areas_test.rs"]
pub(crate) mod tests;
