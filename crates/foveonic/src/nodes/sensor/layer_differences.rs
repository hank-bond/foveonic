//! Maps what still separates the lower sensor layers from the top layer after alignment: small local displacements and differences in blur.

use super::{
    layer_alignment::MAXIMUM_OFFSET,
    layer_offsets::{
        self, clipped, filter, share_detail, witness_fit, Offsets, Smooth, BLOCK, BOTTOM, LAYERS,
        MIDDLE, SLOPE, SMOOTHING, TOP,
    },
};
use crate::{
    decode_pool,
    recipe::Key,
    source::{Metadata, Result, SensorSamples, Source, SENSOR_HEIGHT, SENSOR_WIDTH},
};

pub(crate) const COLUMNS: usize = SENSOR_WIDTH / BLOCK;
pub(crate) const ROWS: usize = SENSOR_HEIGHT / BLOCK;
/// Position of the first block's corner. The blocks are centered on the sensor.
const FIRST: [usize; 2] = [
    (SENSOR_WIDTH - COLUMNS * BLOCK) / 2,
    (SENSOR_HEIGHT - ROWS * BLOCK) / 2,
];
/// Each lower layer has a displacement along x and y in native pixels, then
/// its blur beyond the top layer's as a variance in square pixels. A sharper
/// layer has a negative blur.
pub(crate) const VALUES: usize = 3;
const MOVED_LAYERS: usize = LAYERS - 1;

/// Removing the mean of this many samples twice leaves only fine detail.
/// Broader detail also differs between layers because of the scene's colors,
/// and that would read as blur.
const BROAD: [f64; 5] = [1. / 5.; 5];
/// Weights of a second derivative for the sample itself and those one and two steps away.
const CURVATURE: [f64; 3] = [-30. / 12., 16. / 12., -1. / 12.];
/// The filters and derivatives read this far outside a block.
const MARGIN: usize = 2 * (BROAD.len() / 2) + SMOOTHING.len() / 2 + SLOPE.len();
/// Four-point interpolation at a displaced position reads this much further.
const DISPLACED_MARGIN: usize = MARGIN + MAXIMUM_OFFSET as usize + 2;

/// A block counts for a lower layer that shows the same fine detail as the top layer.
const MINIMUM_CORRELATION: f64 = 0.8;
/// Readings with a larger standard deviation or a larger value are left out.
/// They come from noise or from detail that differs between layers.
const MAXIMUM_DEVIATION: f64 = 0.3;
const MAXIMUM_VALUE: f64 = 1.2;
/// Values vary by about this much between neighboring blocks for reasons other
/// than noise, so a very sharp block does not outweigh all others.
const SPREAD: [f64; VALUES] = [0.02, 0.02, 0.04];
/// With fewer usable blocks than this a layer's displacement or blur counts as zero.
const MINIMUM_BLOCKS: usize = 60;
/// Weight of the photograph's median beside that of a very sharp block. It
/// decides where no block nearby was usable.
const MEDIAN_WEIGHT: f64 = 0.25;
/// A block this far from its surroundings counts half.
const OUTLIER_DISTANCE: f64 = 0.15;
const OUTLIER_ROUNDS: usize = 2;
/// Changes whenever the measurement changes, so cached results do not mix.
const VERSION: u32 = 1;

/// Values of the bottom layer, then of the middle layer, for each block in rows.
pub(crate) type Map = [f64; COLUMNS * ROWS * MOVED_LAYERS * VALUES];
/// Leaves every sample as it is.
pub(crate) static UNMEASURED: Map = [0.; COLUMNS * ROWS * MOVED_LAYERS * VALUES];

/// Names the measurement beside the photograph's own identity.
pub(crate) fn key(metadata: &Metadata) -> Key {
    layer_offsets::key(metadata).with(&VERSION)
}

/// Native position of the first block's center.
pub(crate) fn origin() -> [f64; 2] {
    FIRST.map(|first| first as f64 + (BLOCK - 1) as f64 / 2.)
}

#[derive(Clone, Copy)]
struct Reading {
    value: f64,
    variance: f64,
}
impl Reading {
    fn is_usable(&self) -> bool {
        self.variance < MAXIMUM_DEVIATION * MAXIMUM_DEVIATION && self.value.abs() < MAXIMUM_VALUE
    }
}

/// One block's bottom and middle readings, where they could be measured.
type Block = [Option<[Reading; VALUES]>; MOVED_LAYERS];

/// Measures the photograph as it is after moving the lower layers by `offsets`.
pub(crate) fn measure(source: &Source, offsets: &Offsets) -> Result<Map> {
    let SensorSamples::UnsignedPlanes(planes) = &source.pixels else {
        return Err("layer differences need the original sensor planes".into());
    };
    let window = source.metadata.record.extent.window;
    let (center, radius) = layer_offsets::frame(window);
    let rows = decode_pool::plane_parts(0..ROWS, |row| {
        Ok((0..COLUMNS)
            .map(|column| {
                let Some(corner) = block_corner([column, row], window) else {
                    return [None; MOVED_LAYERS];
                };
                let position = std::array::from_fn(|axis| {
                    (corner[axis] as f64 + (BLOCK - 1) as f64 / 2. - center[axis]) / radius
                });
                // The alignment step has the same limit.
                let limit = f64::from(MAXIMUM_OFFSET);
                let displacements = offsets
                    .0
                    .map(|curve| curve.at(position).map(|offset| offset.clamp(-limit, limit)));
                measure_block(planes, SENSOR_WIDTH, corner, displacements)
            })
            .collect::<Vec<Block>>())
    })?;
    Ok(map(&rows.concat()))
}

/// Where a block of the map starts, if its surroundings lie inside the image window.
fn block_corner(place: [usize; 2], window: [u32; 4]) -> Option<[usize; 2]> {
    let corner = [0, 1].map(|axis| FIRST[axis] + place[axis] * BLOCK);
    let inside = (0..2).all(|axis| {
        corner[axis] >= window[axis] as usize + DISPLACED_MARGIN
            && corner[axis] + BLOCK + DISPLACED_MARGIN <= window[axis + 2] as usize
    });
    inside.then_some(corner)
}

/// Four-point cubic weights. Interpolation itself moves and blurs the finest
/// detail a little, so these must match the alignment step.
fn cubic(t: f64) -> [f64; 4] {
    let (t2, t3) = (t * t, t * t * t);
    [
        0.5 * (2. * t2 - t3 - t),
        0.5 * (3. * t3 - 5. * t2 + 2.),
        0.5 * (4. * t2 - 3. * t3 + t),
        0.5 * (t3 - t2),
    ]
}

/// One layer of a block after moving it: its fine detail, the slopes along x
/// and y and the curvature.
fn detail(
    plane: &[u16],
    width: usize,
    corner: [usize; 2],
    displacement: [f64; 2],
) -> [Vec<f64>; 4] {
    // Filtering drops the three samples per axis that interpolation adds.
    const READ: usize = BLOCK + 2 * MARGIN + 3;
    let first: [usize; 2] = std::array::from_fn(|axis| {
        (corner[axis] - MARGIN - 1).saturating_add_signed(displacement[axis].floor() as isize)
    });
    let samples: Vec<f64> = (first[1]..first[1] + READ)
        .flat_map(|y| &plane[y * width + first[0]..][..READ])
        .map(|&code| f64::from(code))
        .collect();
    let [horizontal, vertical] = displacement.map(|offset| cubic(offset - offset.floor()));
    let moved = interpolate(&samples, READ, horizontal, vertical);
    let side = BLOCK + 2 * MARGIN;
    let reach = 2 * (BROAD.len() / 2);
    let broad = filter(&filter(&moved, side, &BROAD), side - reach, &BROAD);
    let side = side - 2 * reach;
    let fine: Vec<f64> = broad
        .iter()
        .enumerate()
        .map(|(i, broad)| {
            let (x, y) = (i % side + reach, i / side + reach);
            moved[y * (side + 2 * reach) + x] - broad
        })
        .collect();
    let smooth = Smooth(filter(&fine, side, &SMOOTHING));
    let curvature = |i: usize, step: usize| {
        let at = |distance: usize| smooth.0[i + distance * step] + smooth.0[i - distance * step];
        CURVATURE[0] * smooth.0[i] + CURVATURE[1] * at(1) + CURVATURE[2] * at(2)
    };
    [
        smooth.term(|i| smooth.0[i]),
        smooth.term(|i| smooth.slope(i, 1)),
        smooth.term(|i| smooth.slope(i, Smooth::SIDE)),
        smooth.term(|i| curvature(i, 1) + curvature(i, Smooth::SIDE)),
    ]
}

fn interpolate(samples: &[f64], side: usize, horizontal: [f64; 4], vertical: [f64; 4]) -> Vec<f64> {
    let inner = side - 3;
    (0..inner * inner)
        .map(|i| {
            let (x, y) = (i % inner, i / inner);
            (0..4)
                .map(|row| {
                    let line = &samples[(y + row) * side + x..][..4];
                    let sum: f64 = line.iter().zip(horizontal).map(|(s, w)| s * w).sum();
                    vertical[row] * sum
                })
                .sum()
        })
        .collect()
}

fn measure_block(
    planes: &[Vec<u16>; LAYERS],
    width: usize,
    corner: [usize; 2],
    displacements: [[f64; 2]; MOVED_LAYERS],
) -> Block {
    if clipped(planes, width, corner) {
        return [None; MOVED_LAYERS];
    }
    let layers: [_; LAYERS] = std::array::from_fn(|layer| {
        let displacement = displacements.get(layer).copied().unwrap_or_default();
        detail(&planes[layer], width, corner, displacement)
    });
    [(BOTTOM, MIDDLE), (MIDDLE, BOTTOM)].map(|(target, witness)| {
        let (reference, target) = (&layers[TOP], &layers[target][0]);
        if !share_detail(&reference[0], target, MINIMUM_CORRELATION) {
            return None;
        }
        let fit = witness_fit(reference, target, &layers[witness])?;
        let gain = fit.terms[0];
        // A small move changes a layer by its slope, and a small blur by half
        // of its variance times the curvature.
        let scale = [-1., -1., 2.];
        (gain > 0.).then(|| {
            std::array::from_fn(|value| Reading {
                value: scale[value] * fit.terms[value + 1] / gain,
                variance: scale[value] * scale[value] * fit.variances[value + 1] / (gain * gain),
            })
        })
    })
}

fn map(blocks: &[Block]) -> Map {
    let mut map = UNMEASURED;
    for layer in 0..MOVED_LAYERS {
        for value in 0..VALUES {
            let readings: Vec<_> = blocks
                .iter()
                .map(|block| block[layer].map(|readings| readings[value]))
                .collect();
            let smoothed = smooth(&readings, SPREAD[value]);
            let slots = map.iter_mut().skip(layer * VALUES + value);
            for (slot, smoothed) in slots.step_by(MOVED_LAYERS * VALUES).zip(smoothed) {
                *slot = smoothed;
            }
        }
    }
    map
}

/// Averages each block with its neighbors by their uncertainty. Zero
/// everywhere when too few blocks are usable.
fn smooth(readings: &[Option<Reading>], spread: f64) -> Vec<f64> {
    let usable: Vec<(usize, Reading)> = readings
        .iter()
        .enumerate()
        .filter_map(|(i, reading)| Some((i, reading.filter(Reading::is_usable)?)))
        .collect();
    if usable.len() < MINIMUM_BLOCKS {
        return vec![0.; readings.len()];
    }
    let mut values: Vec<f64> = usable.iter().map(|(_, reading)| reading.value).collect();
    let middle = values.len() / 2;
    let median = *values.select_nth_unstable_by(middle, f64::total_cmp).1;
    let median_weight = MEDIAN_WEIGHT / (spread * spread);
    // The weight falls off as a normal curve with a deviation of one block.
    let near: Vec<f64> = (0..COLUMNS.max(ROWS))
        .map(|distance| (-0.5 * (distance * distance) as f64).exp())
        .collect();
    let average = |weights: &[f64]| -> Vec<f64> {
        (0..readings.len())
            .map(|i| {
                let mut total = median_weight;
                let mut sum = median_weight * median;
                for ((other, reading), weight) in usable.iter().zip(weights) {
                    let weight = weight
                        * near[(i % COLUMNS).abs_diff(other % COLUMNS)]
                        * near[(i / COLUMNS).abs_diff(other / COLUMNS)];
                    total += weight;
                    sum += weight * reading.value;
                }
                sum / total
            })
            .collect()
    };
    let certain: Vec<f64> = usable
        .iter()
        .map(|(_, reading)| 1. / (reading.variance + spread * spread))
        .collect();
    let mut smoothed = average(&certain);
    for _ in 0..OUTLIER_ROUNDS {
        let weights: Vec<f64> = usable
            .iter()
            .zip(&certain)
            .map(|((i, reading), weight)| {
                weight / (1. + ((reading.value - smoothed[*i]) / OUTLIER_DISTANCE).powi(2))
            })
            .collect();
        smoothed = average(&weights);
    }
    smoothed
}

#[cfg(test)]
#[path = "layer_differences_test.rs"]
mod tests;
