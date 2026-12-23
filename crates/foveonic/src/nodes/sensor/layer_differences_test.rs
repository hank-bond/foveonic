use super::*;

const CORNER: [usize; 2] = [16, 14];
const WIDTH: usize = BLOCK + 2 * CORNER[0];
const HEIGHT: usize = BLOCK + 2 * CORNER[1];

/// Repeatable noise with a uniform distribution between minus one and one.
struct Noise(u64);
impl Noise {
    fn next(&mut self) -> f64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (self.0 >> 33) as f64 / (1_u64 << 30) as f64 - 1.
    }
}

/// Waves as a sensor layer records them after a displacement and a blur, whose
/// effects on a wave are exact.
fn plane(
    contrast: f64,
    displacement: [f64; 2],
    blur: f64,
    noise: f64,
    random: &mut Noise,
) -> Vec<u16> {
    let turn = std::f64::consts::TAU;
    let mut plane = Vec::with_capacity(WIDTH * HEIGHT);
    for y in 0..HEIGHT {
        for x in 0..WIDTH {
            let detail: f64 = (0..14)
                .map(|wave| {
                    let wave = f64::from(wave);
                    let frequency = turn * (0.06 + 0.016 * wave);
                    let angle = 2.4 * wave;
                    let along = (x as f64 - displacement[0]) * angle.cos()
                        + (y as f64 - displacement[1]) * angle.sin();
                    (-0.5 * blur * frequency * frequency).exp()
                        * (frequency * along + 1.7 * wave).sin()
                })
                .sum();
            let code = 1200. + contrast * detail + noise * random.next();
            plane.push(code.round() as u16);
        }
    }
    plane
}

#[test]
fn block_readings_recover_the_remaining_displacement_and_blur_through_noise() {
    let mut random = Noise(3);
    // Interpolation moves the finest waves a little by itself, except at whole pixels.
    let aligned = [[1., -1.], [-1., 0.]];
    let remaining = [[0.06, -0.04], [-0.03, 0.05]];
    for blur in [[0.2, 0.05], [0., 0.15]] {
        // Only the difference from the top layer's own blur can be seen.
        let top_blur = 0.1;
        let planes = [
            plane(
                60.,
                std::array::from_fn(|axis| aligned[0][axis] + remaining[0][axis]),
                blur[0],
                12.,
                &mut random,
            ),
            plane(
                75.,
                std::array::from_fn(|axis| aligned[1][axis] + remaining[1][axis]),
                blur[1],
                12.,
                &mut random,
            ),
            plane(80., [0.; 2], top_blur, 12., &mut random),
        ];
        let block = measure_block(&planes, WIDTH, CORNER, aligned);
        for layer in 0..MOVED_LAYERS {
            let readings = block[layer].expect("shared detail");
            let truth = [
                remaining[layer][0],
                remaining[layer][1],
                blur[layer] - top_blur,
            ];
            for (value, (reading, truth)) in readings.iter().zip(truth).enumerate() {
                let tolerance = [0.01, 0.01, 0.03][value];
                assert!(
                    (reading.value - truth).abs() < tolerance,
                    "layer {layer} value {value}: {} for {truth}",
                    reading.value
                );
                assert!(reading.is_usable());
            }
        }
    }
}

#[test]
fn blocks_without_shared_detail_or_with_clipping_have_no_readings() {
    let mut random = Noise(5);
    let mut layer = |contrast| plane(contrast, [0.; 2], 0., 12., &mut random);
    let unrelated = [layer(0.), layer(0.), layer(60.)];
    let block = measure_block(&unrelated, WIDTH, CORNER, [[0.; 2]; 2]);
    assert!(block.iter().all(Option::is_none));
    let mut clipped = [layer(60.), layer(60.), layer(60.)];
    let read = |planes: &_| measure_block(planes, WIDTH, CORNER, [[0.; 2]; 2]);
    assert!(read(&clipped).iter().all(Option::is_some));
    clipped[MIDDLE][(CORNER[1] + 3) * WIDTH + CORNER[0] + 3] = 4095;
    assert!(read(&clipped).iter().all(Option::is_none));
}

#[test]
fn blocks_are_centered_on_the_sensor_and_keep_clear_of_the_window_edges() {
    let whole = [0, 0, SENSOR_WIDTH as u32, SENSOR_HEIGHT as u32];
    let last = [COLUMNS - 1, ROWS - 1];
    let first_corner = block_corner([0, 0], whole).unwrap();
    let last_corner = block_corner(last, whole).unwrap();
    assert_eq!(first_corner, FIRST);
    assert_eq!(
        [0, 1].map(|axis| first_corner[axis] + last_corner[axis] + BLOCK),
        [SENSOR_WIDTH, SENSOR_HEIGHT]
    );
    assert_eq!(origin(), first_corner.map(|corner| corner as f64 + 63.5));
    // The second column starts one block further right.
    let second = block_corner([1, 0], whole).unwrap();
    assert_eq!(second, [FIRST[0] + BLOCK, FIRST[1]]);
    let edge = (FIRST[0] - DISPLACED_MARGIN) as u32;
    let window = |left| [left, 0, whole[2], whole[3]];
    assert!(block_corner([0, 3], window(edge)).is_some());
    assert!(block_corner([0, 3], window(edge + 1)).is_none());
}

fn reading(value: f64) -> Option<Reading> {
    Some(Reading {
        value,
        variance: 1e-6,
    })
}

#[test]
fn neighbors_fill_gaps_and_outweigh_a_single_outlier() {
    // Values rise slowly from left to right.
    let expected = |i: usize| 0.01 * (i % COLUMNS) as f64;
    let mut readings: Vec<_> = (0..COLUMNS * ROWS).map(|i| reading(expected(i))).collect();
    let [gap, outlier, uncertain] = [(10, 12), (20, 6), (28, 18)].map(|(x, y)| y * COLUMNS + x);
    readings[gap] = None;
    readings[outlier] = reading(1.1);
    readings[uncertain] = Some(Reading {
        value: 1.1,
        variance: 0.2,
    });
    let smoothed = smooth(&readings, 0.04);
    for i in [gap, outlier, uncertain] {
        let error = (smoothed[i] - expected(i)).abs();
        assert!(error < 0.02, "{}: {}", i, smoothed[i]);
    }
}

#[test]
fn places_without_usable_blocks_nearby_take_the_median() {
    let readings: Vec<_> = (0..COLUMNS * ROWS)
        .map(|i| if i % COLUMNS < 8 { reading(0.3) } else { None })
        .collect();
    let smoothed = smooth(&readings, 0.04);
    assert!((smoothed[COLUMNS - 1] - 0.3).abs() < 1e-9);
}

#[test]
fn a_layer_with_too_few_usable_blocks_is_left_alone() {
    let readings: Vec<_> = (0..COLUMNS * ROWS)
        .map(|i| {
            if i < MINIMUM_BLOCKS - 1 {
                reading(0.3)
            } else {
                None
            }
        })
        .collect();
    assert!(smooth(&readings, 0.04).iter().all(|value| *value == 0.));
}

#[test]
fn map_keeps_layers_and_values_apart() {
    let block: Block = [
        Some([1., 2., 3.].map(|v| reading(0.1 * v).unwrap())),
        Some([4., 5., 6.].map(|v| reading(0.1 * v).unwrap())),
    ];
    let map = map(&vec![block; COLUMNS * ROWS]);
    for cell in map.as_chunks::<{ MOVED_LAYERS * VALUES }>().0 {
        for (i, value) in cell.iter().enumerate() {
            assert!((value - 0.1 * (i + 1) as f64).abs() < 1e-9, "{cell:?}");
        }
    }
}
