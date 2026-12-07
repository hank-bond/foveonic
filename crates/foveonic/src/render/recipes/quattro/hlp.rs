//! Prepares the selected ordinary DP sparse blue LUT and ordered ordinary/HP shading gains.

use crate::{
    nodes::sensor::hlp_calibration::{Gain, Prepared},
    source::{MatrixEncoding, Metadata, Result},
};

use super::color_shading::{color, mix, unpack, Grid};

// Packed CAMF major*1,000,000 + minor*1,000 + revision.
const MODERN_COLOR_RATIO_VERSION: f64 = 3002.;
// The native HP loops visit this fixed sparse footprint. Wider grids need a
// separately recovered route rather than extending the final gain knot.
const HP_FOOTPRINT: [usize; 2] = [184, 472];
const HP_GRID_COLUMNS: usize = 13;
const HP_HORIZONTAL_KNOT_PERIOD: usize = 16;
const HP_VERTICAL_KNOT_PERIOD: f32 = 32.;

/// Select the ordinary model-22 route without preparing tables or resources.
pub(super) fn supported(metadata: &Metadata) -> bool {
    super::calibration::is_ordinary_dp(metadata)
        && super::calibration::normalization(metadata).is_ok_and(|v| v <= 8.)
        && metadata
            .fixed::<3>("CamsysVersion")
            .is_ok_and(|v| v[0] * 1_000_000. + v[1] * 1000. + v[2] >= MODERN_COLOR_RATIO_VERSION)
        && optional(metadata, "ChiefRayAngle", 0.).is_ok_and(|v| v == 0.)
        && recorded_balance(metadata).is_ok()
}
pub(super) fn recorded_balance(metadata: &Metadata) -> Result<&'static str> {
    match optional(metadata, "WhiteBalance", 1.)? {
        1. => Ok("Auto"),
        2. => Ok("Sunlight"),
        3. => Ok("Shade"),
        4. => Ok("Overcast"),
        5. => Ok("Incandescent"),
        6. => Ok("Fluorescent"),
        7. => Ok("Flash"),
        8. => Ok("Custom"),
        9. => Ok("Auto"),
        10. => Ok("AutoLSP"),
        11. => Ok("ColorTemp"),
        _ => Ok("Auto"),
    }
}

pub(super) fn prepare(metadata: &Metadata) -> Result<Prepared> {
    if !supported(metadata) {
        return Err("sparse HLP calibration requires the supported DP Quattro route".into());
    }
    let extent = super::calibration::color_extent(metadata)?;
    let special = metadata.fixed::<4>("HighlightPixelsInfo")?;
    if special
        .iter()
        .any(|v| !v.is_finite() || *v < 0. || v.fract() != 0. || *v > u32::MAX as f64)
    {
        return Err("invalid highlight-pixel geometry".into());
    }
    let special = special.map(|v| v as u32);
    let aperture = metadata
        .record
        .properties
        .get("APERTURE")
        .ok_or("missing capture aperture")?
        .parse()?;
    // Preprocessing reads the recorded CAMF choice, independently of the edit WB.
    let white_balance = recorded_balance(metadata)?;
    prepare_for(metadata, extent, special, aperture, white_balance)
}

fn prepare_for(
    m: &Metadata,
    extent: [u32; 2],
    special: [u32; 4],
    aperture: f64,
    white_balance: &str,
) -> Result<Prepared> {
    if !aperture.is_finite() || aperture <= 0. || optional(m, "ChiefRayAngle", 0.)? != 0. {
        return Err("unsupported sparse shading aperture or chief-ray route".into());
    }
    let version = m.fixed::<3>("CamsysVersion")?;
    if version[0] * 1_000_000. + version[1] * 1000. + version[2] < MODERN_COLOR_RATIO_VERSION {
        return Err("legacy color shading ratios are unsupported".into());
    }
    let [w, h] = extent;
    let [x0, y0, dx, dy] = special;
    if w < 17 || h < 5 || dx == 0 || dy == 0 || x0 >= w || y0 >= h {
        return Err("invalid sparse shading geometry".into());
    }
    let nx = (w - x0).div_ceil(dx) as usize;
    let ny = (h - y0).div_ceil(dy) as usize;
    if nx > HP_FOOTPRINT[0] || ny > HP_FOOTPRINT[1] {
        return Err("sparse shading exceeds demonstrated HP grid coverage".into());
    }
    let spatial = spatial(m, aperture as f32)?;
    let color = color(m, white_balance, "B")?;
    let low = m.is_quattro_low();
    let phases = if low {
        &["R", "G", "BAVE"][..]
    } else {
        &["R", "G", "BAVE", "B0", "B1", "B2", "B3"][..]
    };
    let hp: Vec<_> = phases
        .iter()
        .map(|p| hp_grid(m, aperture as f32, p))
        .collect::<Result<_>>()?;
    if hp.iter().any(|g| g.width != HP_GRID_COLUMNS) {
        return Err("legacy HP grid width is unsupported".into());
    }
    let identity = Gain {
        ordinary: [1., 0., 1., 0.],
        mono: [1., 1., 0., 0.],
        red_green: [1., 0., 1., 0.],
        blue: [1., 0., 0., 0.],
        phases: [1.; 4],
    };
    let mut gains = vec![identity; nx * ny];
    for (grid, slot) in [(&spatial, 0), (&color, 1)] {
        for iy in 1..ny {
            let y = y0 + iy as u32 * dy;
            if y >= h - dy {
                break;
            }
            let row = ordinary_row(grid, y, h)?;
            let mut rgb = f64::from(row[0]);
            let mut mono = row[0];
            let mut knot = 0;
            let spacing = f64::from(w) / (grid.width - 1) as f64;
            let mono_spacing = w as f32 / (grid.width - 1) as f32;
            let mut slope = f64::from(row[1] - row[0]) / spacing;
            let mut mono_slope = (row[1] - row[0]) / mono_spacing;
            let mut boundary = spacing;
            let mut mono_boundary = mono_spacing;
            let mut mono_knot = 0;
            for ix in 1..nx {
                let x = x0 + ix as u32 * dx;
                if x >= w - dx {
                    break;
                }
                if f64::from(x) >= boundary {
                    knot += 1;
                    if knot + 1 >= row.len() {
                        return Err("ordinary shading knot outside table".into());
                    }
                    rgb = f64::from(row[knot]);
                    slope = f64::from(row[knot + 1] - row[knot]) / spacing;
                    boundary += spacing;
                }
                if x as f32 >= mono_boundary {
                    mono_knot += 1;
                    if mono_knot + 1 >= row.len() {
                        return Err("ordinary mono shading knot outside table".into());
                    }
                    mono = row[mono_knot];
                    mono_slope = (row[mono_knot + 1] - row[mono_knot]) / mono_spacing;
                    mono_boundary += mono_spacing;
                }
                let gain = &mut gains[iy * nx + ix];
                let p = pair(rgb);
                gain.ordinary[slot * 2..slot * 2 + 2].copy_from_slice(&p);
                if !low {
                    gain.mono[slot] = mono;
                }
                rgb += slope;
                mono += mono_slope;
            }
        }
    }
    for iy in 0..ny {
        let rows: Vec<_> = hp.iter().map(|g| hp_row(g, iy)).collect::<Result<_>>()?;
        let mut current: [f64; 3] = std::array::from_fn(|c| f64::from(rows[c][0]));
        let mut slope: [f32; 3] = std::array::from_fn(|c| (rows[c][1] - rows[c][0]) * 0.0625);
        for ix in 0..nx {
            if ix > 0 && ix % HP_HORIZONTAL_KNOT_PERIOD == 0 {
                let knot = ix / HP_HORIZONTAL_KNOT_PERIOD;
                for c in 0..3 {
                    current[c] = f64::from(rows[c][knot]);
                    slope[c] = (rows[c][knot + 1] - rows[c][knot]) * 0.0625;
                }
            }
            let g = &mut gains[iy * nx + ix];
            g.red_green[..2].copy_from_slice(&pair(current[0]));
            g.red_green[2..].copy_from_slice(&pair(current[1]));
            g.blue[..2].copy_from_slice(&pair(current[2]));
            if !low {
                for c in 0..4 {
                    g.phases[c] = rows[c + 3][ix / HP_HORIZONTAL_KNOT_PERIOD];
                }
            }
            for c in 0..3 {
                current[c] += f64::from(slope[c]);
            }
        }
    }
    let adjustment = m.fixed::<3>("SensorAdjustmentGainFact")?[2];
    if !adjustment.is_finite() || adjustment <= 0. {
        return Err("invalid blue sensor adjustment".into());
    }
    let normalization = super::calibration::normalization(m)?;
    let prepared = Prepared::new(
        extent,
        special,
        correction_lut(m)?,
        gains,
        (f64::from(normalization) / adjustment) as f32,
    )?;
    if low {
        Ok(prepared.with_same_size_blue())
    } else {
        prepared.with_blue_ceiling(14300. / normalization)
    }
}
fn optional(m: &Metadata, name: &str, default: f64) -> Result<f64> {
    if m.matrix(name).is_some() {
        m.scalar(name)
    } else {
        Ok(default)
    }
}
fn pair(value: f64) -> [f32; 2] {
    let high = value as f32;
    [high, (value - f64::from(high)) as f32]
}

fn spatial(m: &Metadata, aperture: f32) -> Result<Grid> {
    let stops = m.vector("SpatialGain_Fstop")?;
    validate_stops(stops)?;
    let at = |family: &str| -> Result<Grid> {
        if f64::from(aperture) <= stops[0] {
            return unpack(m, &format!("SpatialGainsProps_0_{family}"), "B");
        }
        let hi = stops
            .iter()
            .position(|&v| v >= f64::from(aperture))
            .unwrap_or(stops.len() - 1);
        let lo = hi - 1;
        let alpha = (1. / f64::from(aperture) - 1. / stops[hi]) / (1. / stops[lo] - 1. / stops[hi]);
        let other = (1. - alpha) as f32;
        mix(
            unpack(m, &format!("SpatialGainsProps_{lo}_{family}"), "B")?,
            unpack(m, &format!("SpatialGainsProps_{hi}_{family}"), "B")?,
            |a, b| {
                f64::from(b).mul_add(f64::from(other), (f64::from(a) * alpha) as f32 as f64) as f32
            },
        )
    };
    let focus = optional(m, "ScaleENC", 0.)?;
    let alpha = (31. - focus) / 31.;
    let other = 1. - alpha;
    mix(at("INF")?, at("MOD")?, |a, b| {
        (f64::from(a) * alpha) as f32 + (f64::from(b) * other) as f32
    })
}
fn hp_grid(m: &Metadata, aperture: f32, phase: &str) -> Result<Grid> {
    let stops = m.vector("SpatialGainHP_Fstop")?;
    validate_stops(stops)?;
    let at = |i| unpack(m, &format!("SpatialGainHPProps_{i}"), phase);
    if f64::from(aperture) <= stops[0] {
        return at(0);
    }
    if f64::from(aperture) >= stops[stops.len() - 1] {
        return at(stops.len() - 1);
    }
    let hi = stops
        .iter()
        .position(|&v| v >= f64::from(aperture))
        .ok_or("HP aperture outside grid")?;
    let lo = hi - 1;
    let alpha = (stops[hi] as f32 - aperture) / (stops[hi] as f32 - stops[lo] as f32);
    let other = 1. - alpha;
    mix(at(lo)?, at(hi)?, |a, b| {
        f64::from(a).mul_add(f64::from(alpha), f64::from(b * other)) as f32
    })
}
fn validate_stops(stops: &[f64]) -> Result<()> {
    if stops.len() < 2
        || stops.iter().any(|v| !v.is_finite() || *v <= 0.)
        || stops.windows(2).any(|v| v[0] >= v[1])
    {
        Err("invalid shading aperture stops".into())
    } else {
        Ok(())
    }
}
fn row(g: &Grid, q: f32) -> Result<Vec<f32>> {
    let lo = q.floor() as usize;
    let hi = q.ceil() as usize;
    if hi >= g.height {
        return Err("shading row outside grid".into());
    }
    let f = q - lo as f32;
    Ok((0..g.width)
        .map(|i| {
            f.mul_add(
                g.values[hi * g.width + i] - g.values[lo * g.width + i],
                g.values[lo * g.width + i],
            )
        })
        .collect())
}
fn ordinary_row(g: &Grid, y: u32, height: u32) -> Result<Vec<f32>> {
    row(g, (y as f32 / (height - 1) as f32) * (g.height - 1) as f32)
}
fn hp_row(g: &Grid, iy: usize) -> Result<Vec<f32>> {
    row(g, iy as f32 * (1. / HP_VERTICAL_KNOT_PERIOD))
}
fn correction_lut(m: &Metadata) -> Result<Vec<u32>> {
    let name = if m.is_quattro_low() {
        "LUT_LOW_RR_x1"
    } else {
        "LUT_HI_RR_x1"
    };
    let matrix = m
        .matrix(name)
        .ok_or_else(|| format!("missing blue correction LUT {name}"))?;
    if matrix.encoding != MatrixEncoding::Uint16
        || matrix.dimensions.len() != 2
        || matrix.dimensions[0] != 3
    {
        return Err("invalid HI correction LUT".into());
    }
    let length = matrix.dimensions[1];
    let offset = m.scalar("RawOffset")?;
    if length == 0
        || length > 32768
        || matrix.values.len() != length * 3
        || offset < 0.
        || offset >= 16384.
        || offset.fract() != 0.
    {
        return Err("invalid correction LUT dimensions or offset".into());
    }
    let offset = offset as usize;
    let raw = &matrix.values[length * 2..];
    let normalization = super::calibration::normalization(m)?;
    if normalization > 8. {
        return Err("unsupported sparse-LUT normalization".into());
    }
    let mut expanded: Vec<u32> = (0..32768).map(|i| raw[i.min(length - 1)] as u32).collect();
    // makeLUT consumes integer normalization and repeats one expansion for each
    // two units. Preserve its pairwise 14-bit saturation and early tail fill.
    for _ in 0..normalization as u32 / 2 {
        let previous = expanded;
        expanded = vec![0; 32768];
        for i in (0..32768).step_by(2) {
            expanded[i] = (previous[i] * 2).min(16384);
            let sum = previous[i] + previous[i + 1];
            expanded[i + 1] = sum.min(16384);
            if sum > 16384 {
                if i >= 2 {
                    expanded[i - 2..].fill(16384);
                }
                break;
            }
        }
    }
    let extended = |i: usize| expanded[i];
    let shifted = |i: usize| {
        if i < offset {
            i as u32
        } else {
            (extended(i - offset) + offset as u32) & 65535
        }
    };
    let mut inverse = vec![0usize; 32768];
    for index in 1..16384 {
        let lower = shifted(index - 1);
        let upper = shifted(index);
        if upper <= lower {
            continue;
        }
        if upper > 32768 {
            return Err("correction LUT inverse outside supported range".into());
        }
        let reciprocal = 1. / (upper - lower) as f32;
        for j in 0..upper - lower {
            inverse[(lower + j) as usize] =
                ((index - 1) as f64 + f64::from(reciprocal * j as f32) + 0.5) as usize & 65535;
        }
    }
    let mut output: Vec<_> = inverse[..16384]
        .iter()
        .map(|&i| raw[i.min(length - 1)] as u32)
        .collect();
    output.resize(32768, *output.last().unwrap());
    Ok(output)
}

#[cfg(test)]
#[path = "hlp_test.rs"]
mod tests;
