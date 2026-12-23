//! Measures from a photograph how far its middle and bottom sensor layers sit from the top layer, from the center to the corners.

use crate::{
    decode_pool,
    recipe::Key,
    source::{Metadata, Result, SensorSamples, Source, SENSOR_HEIGHT, SENSOR_WIDTH},
};

const LAYERS: usize = 3;
const BOTTOM: usize = 0;
const MIDDLE: usize = 1;
const TOP: usize = 2;

/// Side of the square blocks that are each measured on their own, in pixels.
const BLOCK: usize = 128;
/// Smoothing before the derivatives keeps the detail that the layers share
/// and drops most of the noise near the sampling limit.
const SMOOTHING: [f64; 5] = [1. / 16., 4. / 16., 6. / 16., 4. / 16., 1. / 16.];
/// Weights of the samples one and two steps away in a slope. Two samples alone
/// read fine detail as too flat, which makes offsets come out too large.
const SLOPE: [f64; 2] = [8. / 12., -1. / 12.];
/// The smoothing and the slopes read this far outside a block.
const MARGIN: usize = SMOOTHING.len() / 2 + SLOPE.len();
/// Blocks with a sample at or above this code may be clipped.
const CLIPPED_CODE: u16 = 3930;
/// A block counts for a lower layer that shows the same detail as the top
/// layer. Noise, blur and strongly colored detail fall below this.
const MINIMUM_CORRELATION: f64 = 0.9;
/// Lens color offsets stay well under this many pixels. Larger readings come
/// from detail that differs between layers.
const MAXIMUM_BLOCK_OFFSET: f64 = 1.5;
/// Offsets vary by about this many pixels between blocks for reasons other
/// than noise, so a very sharp block does not outweigh all others.
const BLOCK_SPREAD: f64 = 0.05;
/// Fewer matching blocks than this leave the photograph as it is.
const MINIMUM_BLOCKS: usize = 60;
/// Each round drops blocks this many times further from the curve than the median block.
const OUTLIER_FACTOR: f64 = 3.;
const FIT_ROUNDS: usize = 8;
/// A curve reaches as far out as this many sharp blocks, so that a single one
/// far from the others does not extend it.
const OUTER_BLOCKS: usize = 5;
/// Changes whenever the measurement changes, so cached results do not mix.
const VERSION: u32 = 1;

/// The displacement of one layer from the top layer in native pixels.
///
/// Positions are measured from the photograph's center, where one is half the
/// photograph's diagonal.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct Curve {
    /// Linear and cubic terms of the outward displacement.
    pub radial: [f64; 2],
    /// Displacement along x and y at the center.
    pub center: [f64; 2],
    /// Radius that the photograph's sharp detail covers. The cubic term is not
    /// measured beyond it, so the outward displacement fades to zero there.
    pub reach: f64,
}
/// Width of that fade. Holding or extending the curve instead left larger
/// offsets than no correction in many photographs.
pub(crate) const FADE: f64 = 0.25;
impl Curve {
    pub(crate) fn at(&self, position: [f64; 2]) -> [f64; 2] {
        let radius = position[0].hypot(position[1]);
        let measured = radius.min(self.reach);
        let outward = (self.radial[0] + self.radial[1] * measured * measured) * measured;
        let fade = (1. - (radius - self.reach) / FADE).clamp(0., 1.);
        let scale = outward * fade / radius.max(f64::MIN_POSITIVE);
        std::array::from_fn(|axis| position[axis] * scale + self.center[axis])
    }
}

/// Curves in stored layer order: the bottom layer, then the middle layer.
#[repr(transparent)]
#[derive(Clone, Copy, Debug, Default, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct Offsets(pub [Curve; 2]);

/// The curves as plain numbers for the store of source statistics.
pub(crate) type Values = [f64; size_of::<Offsets>() / size_of::<f64>()];

impl Offsets {
    /// The photograph did not show enough shared detail to measure.
    pub(crate) fn is_unmeasured(&self) -> bool {
        *self == Self::default()
    }
}

/// Reduced originals merge samples unevenly and are left alone.
pub(crate) fn supported(metadata: &Metadata) -> bool {
    metadata.record.extent.stored == [SENSOR_WIDTH as u32, SENSOR_HEIGHT as u32]
}

/// Names the measurement beside the photograph's own identity.
pub(crate) fn key(metadata: &Metadata) -> Key {
    Key::pod(&VERSION).with(&metadata.record.extent.window)
}

/// The center of the photograph on the stored sensor and half its diagonal.
pub(crate) fn frame(window: [u32; 4]) -> ([f64; 2], f64) {
    let [left, top, right, bottom] = window.map(f64::from);
    (
        [(left + right) / 2., (top + bottom) / 2.],
        (right - left).hypot(bottom - top) / 2.,
    )
}

/// The displacement of one lower layer in one block.
#[derive(Clone, Copy)]
struct Sample {
    position: [f64; 2],
    offset: [f64; 2],
    /// Uncertainty of the offset as the sum of both axes' variances. Blurred or
    /// noisy blocks have large ones.
    variance: f64,
}
impl Sample {
    fn weight(&self) -> f64 {
        1. / (self.variance + BLOCK_SPREAD * BLOCK_SPREAD)
    }
    fn radius(&self) -> f64 {
        self.position[0].hypot(self.position[1])
    }
}

/// One block's bottom and middle samples, where they could be measured.
type Block = [Option<Sample>; 2];

pub(crate) fn measure(source: &Source) -> Result<Offsets> {
    let SensorSamples::UnsignedPlanes(planes) = &source.pixels else {
        return Err("layer offsets need the original sensor planes".into());
    };
    let window = source.metadata.record.extent.window;
    Ok(fit(&blocks(planes, source.storage_extent(), window)?))
}

fn blocks(
    planes: &[Vec<u16>; LAYERS],
    [width, height]: [usize; 2],
    window: [u32; 4],
) -> Result<Vec<Block>> {
    let (center, radius) = frame(window);
    let starts = |low: u32, high: u32, extent: usize| {
        let high = (high as usize).min(extent - MARGIN);
        ((low as usize).max(MARGIN)..high)
            .step_by(BLOCK)
            .filter(move |start| start + BLOCK <= high)
    };
    let rows: Vec<usize> = starts(window[1], window[3], height).collect();
    let rows = decode_pool::plane_parts(rows.into_iter(), |y| {
        Ok(starts(window[0], window[2], width)
            .map(|x| {
                let middle = (BLOCK - 1) as f64 / 2.;
                let position = [
                    (x as f64 + middle - center[0]) / radius,
                    (y as f64 + middle - center[1]) / radius,
                ];
                measure_block(planes, width, [x, y], position)
            })
            .collect::<Vec<_>>())
    })?;
    Ok(rows.into_iter().flatten().collect())
}

/// One layer of a block: its smoothed samples and their slopes along x and y,
/// each with its mean removed.
struct Detail([Vec<f64>; 3]);
impl Detail {
    fn new(plane: &[u16], width: usize, [left, top]: [usize; 2]) -> Self {
        // The slopes read smoothed samples on each side of the block.
        const SIDE: usize = BLOCK + 2 * SLOPE.len();
        const READ: usize = BLOCK + 2 * MARGIN;
        let read =
            |x: usize, y: usize| f64::from(plane[(top - MARGIN + y) * width + left - MARGIN + x]);
        let mut columns = vec![0.; READ * SIDE];
        for (y, row) in columns.as_chunks_mut::<READ>().0.iter_mut().enumerate() {
            for (x, value) in row.iter_mut().enumerate() {
                *value = (0..SMOOTHING.len())
                    .map(|i| SMOOTHING[i] * read(x, y + i))
                    .sum();
            }
        }
        let mut smooth = vec![0.; SIDE * SIDE];
        let rows = smooth.as_chunks_mut::<SIDE>().0.iter_mut();
        for (row, columns) in rows.zip(columns.as_chunks::<READ>().0) {
            for (x, value) in row.iter_mut().enumerate() {
                *value = (0..SMOOTHING.len())
                    .map(|i| SMOOTHING[i] * columns[x + i])
                    .sum();
            }
        }
        let gather = |term: &dyn Fn(usize) -> f64| {
            let mut values: Vec<f64> = (0..BLOCK * BLOCK)
                .map(|i| term((i / BLOCK + SLOPE.len()) * SIDE + i % BLOCK + SLOPE.len()))
                .collect();
            let mean = values.iter().sum::<f64>() / values.len() as f64;
            values.iter_mut().for_each(|value| *value -= mean);
            values
        };
        let slope = |i: usize, step: usize| {
            SLOPE[0] * (smooth[i + step] - smooth[i - step])
                + SLOPE[1] * (smooth[i + 2 * step] - smooth[i - 2 * step])
        };
        Self([
            gather(&|i| smooth[i]),
            gather(&|i| slope(i, 1)),
            gather(&|i| slope(i, SIDE)),
        ])
    }
}

fn dot(a: &[f64], b: &[f64]) -> f64 {
    a.iter().zip(b).map(|(a, b)| a * b).sum()
}

fn measure_block(
    planes: &[Vec<u16>; LAYERS],
    width: usize,
    corner: [usize; 2],
    position: [f64; 2],
) -> Block {
    let clipped = planes.iter().any(|plane| {
        (corner[1]..corner[1] + BLOCK).any(|y| {
            plane[y * width + corner[0]..][..BLOCK]
                .iter()
                .any(|&code| code >= CLIPPED_CODE)
        })
    });
    if clipped {
        return [None; 2];
    }
    let layers: [Detail; LAYERS] =
        std::array::from_fn(|layer| Detail::new(&planes[layer], width, corner));
    // Each layer's noise is its own. Weighing the fit of one lower layer with
    // the other keeps the top layer's noise from shrinking the result.
    [(BOTTOM, MIDDLE), (MIDDLE, BOTTOM)].map(|(target, witness)| {
        displacement(&layers[TOP], &layers[target], &layers[witness], position)
    })
}

/// Where `target` sits relative to `reference`. A small move changes a layer
/// by its slope, so the target is a gain times the reference less the
/// displacement times the reference's slopes.
fn displacement(
    reference: &Detail,
    target: &Detail,
    witness: &Detail,
    position: [f64; 2],
) -> Option<Sample> {
    let (reference, target, witness) = (&reference.0, &target.0[0], &witness.0);
    let shared = dot(&reference[0], target);
    let energy = dot(&reference[0], &reference[0]) * dot(target, target);
    if shared <= MINIMUM_CORRELATION * energy.sqrt() {
        return None;
    }
    let cross = |rows: &[Vec<f64>; 3], columns: &[Vec<f64>; 3]| -> [[f64; 3]; 3] {
        std::array::from_fn(|row| std::array::from_fn(|column| dot(&rows[row], &columns[column])))
    };
    let terms = solve(
        cross(witness, reference),
        std::array::from_fn(|row| dot(&witness[row], target)),
    )?;
    let [gain, x, y] = terms;
    let offset = [-x / gain, -y / gain];
    if gain <= 0. || offset[0].hypot(offset[1]) >= MAXIMUM_BLOCK_OFFSET {
        return None;
    }
    // The usual variance of a witness-weighted fit: what the fit leaves over,
    // carried through the solution for each slope term.
    let unexplained = (0..target.len())
        .map(|i| {
            let fitted: f64 = (0..3).map(|term| terms[term] * reference[term][i]).sum();
            (target[i] - fitted).powi(2)
        })
        .sum::<f64>()
        / target.len() as f64;
    let transposed = cross(reference, witness);
    let witness_energy = cross(witness, witness);
    let mut variance = 0.;
    for slope in [1, 2] {
        let solution = solve(
            transposed,
            std::array::from_fn(|term| f64::from(u8::from(term == slope))),
        )?;
        for row in 0..3 {
            for column in 0..3 {
                variance += solution[row] * witness_energy[row][column] * solution[column];
            }
        }
    }
    Some(Sample {
        position,
        offset,
        variance: variance * unexplained / gain.powi(2),
    })
}

fn fit(blocks: &[Block]) -> Offsets {
    Offsets(std::array::from_fn(|layer| {
        let samples: Vec<_> = blocks.iter().filter_map(|block| block[layer]).collect();
        fit_curve(&samples).unwrap_or_default()
    }))
}

fn fit_curve(samples: &[Sample]) -> Option<Curve> {
    let mut kept = samples.to_vec();
    let mut curve = Curve::default();
    for _ in 0..FIT_ROUNDS {
        if kept.len() < MINIMUM_BLOCKS {
            return None;
        }
        curve = weighted_curve(&kept)?;
        let distance = |sample: &Sample| {
            let expected = curve.at(sample.position);
            let [x, y] = std::array::from_fn(|axis| sample.offset[axis] - expected[axis]);
            x.hypot(y) * sample.weight().sqrt()
        };
        let mut distances: Vec<_> = kept.iter().map(distance).collect();
        let middle = distances.len() / 2;
        let median = *distances.select_nth_unstable_by(middle, f64::total_cmp).1;
        kept = samples
            .iter()
            .filter(|sample| distance(sample) <= OUTLIER_FACTOR * median)
            .copied()
            .collect();
    }
    let mut sharp: Vec<_> = kept
        .iter()
        .filter(|sample| sample.variance < BLOCK_SPREAD * BLOCK_SPREAD)
        .map(Sample::radius)
        .collect();
    sharp.sort_unstable_by(|a, b| b.total_cmp(a));
    curve.reach = *sharp.get(OUTER_BLOCKS - 1)?;
    Some(curve)
}

/// The least-squares curve through the samples, without a radius limit.
fn weighted_curve(samples: &[Sample]) -> Option<Curve> {
    let mut matrix = [[0.; 4]; 4];
    let mut vector = [0.; 4];
    for sample in samples {
        let weight = sample.weight();
        for axis in 0..2 {
            let position = sample.position[axis];
            let mut terms = [position, position * sample.radius().powi(2), 0., 0.];
            terms[2 + axis] = 1.;
            for row in 0..4 {
                vector[row] += weight * terms[row] * sample.offset[axis];
                for column in 0..4 {
                    matrix[row][column] += weight * terms[row] * terms[column];
                }
            }
        }
    }
    let [linear, cubic, x, y] = solve(matrix, vector)?;
    Some(Curve {
        radial: [linear, cubic],
        center: [x, y],
        reach: f64::INFINITY,
    })
}

/// Gaussian elimination with row exchange. None when the equations do not
/// determine every unknown.
fn solve<const N: usize>(mut matrix: [[f64; N]; N], mut vector: [f64; N]) -> Option<[f64; N]> {
    let scale = matrix.iter().flatten().fold(0_f64, |a, b| a.max(b.abs()));
    for pivot in 0..N {
        let best = (pivot..N)
            .max_by(|&a, &b| matrix[a][pivot].abs().total_cmp(&matrix[b][pivot].abs()))?;
        matrix.swap(pivot, best);
        vector.swap(pivot, best);
        if matrix[pivot][pivot].abs() <= scale * f64::EPSILON {
            return None;
        }
        for row in pivot + 1..N {
            let factor = matrix[row][pivot] / matrix[pivot][pivot];
            let pivot_row = matrix[pivot];
            for (value, above) in matrix[row].iter_mut().zip(pivot_row).skip(pivot) {
                *value -= factor * above;
            }
            vector[row] -= factor * vector[pivot];
        }
    }
    let mut result = [0.; N];
    for row in (0..N).rev() {
        let known: f64 = (row + 1..N).map(|c| matrix[row][c] * result[c]).sum();
        result[row] = (vector[row] - known) / matrix[row][row];
    }
    Some(result)
}

#[cfg(test)]
#[path = "layer_offsets_test.rs"]
mod tests;
