use super::*;

const WIDTH: usize = 1500;
const HEIGHT: usize = 1100;
const WINDOW: [u32; 4] = [40, 30, 1460, 1070];

/// A small repeatable generator, so the synthetic noise never changes.
struct Noise(u64);
impl Noise {
    fn uniform(&mut self) -> f64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (self.0 >> 33) as f64 / (1_u64 << 31) as f64
    }
    fn normal(&mut self) -> f64 {
        (0..12).map(|_| self.uniform()).sum::<f64>() - 6.
    }
}

/// Smooth detail with a known value at any position, between four and forty pixels wide.
fn scene(waves: &[[f64; 3]], x: f64, y: f64) -> f64 {
    waves
        .iter()
        .map(|[u, v, phase]| (u * x + v * y + phase).sin())
        .sum()
}

fn planes(curves: [Curve; 2], contrast: [f64; 3], noise: f64) -> [Vec<u16>; LAYERS] {
    let mut random = Noise(7);
    let waves: Vec<[f64; 3]> = (0..12)
        .map(|_| {
            let turn = std::f64::consts::TAU;
            let frequency = turn * (0.025 + 0.2 * random.uniform());
            let angle = turn * random.uniform();
            [
                frequency * angle.cos(),
                frequency * angle.sin(),
                turn * random.uniform(),
            ]
        })
        .collect();
    let (center, radius) = frame(WINDOW);
    std::array::from_fn(|layer| {
        let mut plane = Vec::with_capacity(WIDTH * HEIGHT);
        for y in 0..HEIGHT {
            for x in 0..WIDTH {
                let [dx, dy] = curves.get(layer).map_or([0.; 2], |curve| {
                    curve.at([
                        (x as f64 - center[0]) / radius,
                        (y as f64 - center[1]) / radius,
                    ])
                });
                let detail = scene(&waves, x as f64 - dx, y as f64 - dy);
                let code = 900. + contrast[layer] * detail + noise * random.normal();
                plane.push(code.round().clamp(0., 4095.) as u16);
            }
        }
        plane
    })
}

fn curve(linear: f64, cubic: f64, center: [f64; 2]) -> Curve {
    Curve {
        radial: [linear, cubic],
        center,
        reach: 1.,
    }
}

#[test]
fn recovers_each_layers_center_to_corner_curve_through_noise() {
    let truth = [
        curve(0.42, -0.5, [-0.04, 0.03]),
        curve(0.25, -0.3, [-0.02, 0.]),
    ];
    let planes = planes(truth, [20., 28., 30.], 12.);
    let found = fit(&blocks(&planes, [WIDTH, HEIGHT], WINDOW).unwrap());
    for (found, truth) in found.0.iter().zip(truth) {
        assert!(found.reach > 0.7, "{found:?}");
        for step in 0..=9 {
            let along = found.reach * f64::from(step) / 9.;
            for direction in [[0.8, 0.6], [-0.8, 0.6], [0.8, -0.6]] {
                let position = direction.map(|v| v * along);
                let (a, b) = (found.at(position), truth.at(position));
                let error = (a[0] - b[0]).hypot(a[1] - b[1]);
                assert!(error < 0.02, "{position:?}: {a:?} for {b:?}");
            }
        }
    }
}

#[test]
fn layers_without_shared_detail_are_unmeasured() {
    let flat = planes(Default::default(), [0.; 3], 12.);
    let found = fit(&blocks(&flat, [WIDTH, HEIGHT], WINDOW).unwrap());
    assert!(found.is_unmeasured());
    assert_eq!(found, Offsets::default());
}

#[test]
fn clipped_blocks_are_left_out() {
    let mut planes = planes(Default::default(), [20.; 3], 2.);
    let measured = |planes: &[Vec<u16>; LAYERS]| {
        let blocks = blocks(planes, [WIDTH, HEIGHT], WINDOW).unwrap();
        blocks.into_iter().flatten().flatten().count()
    };
    let all = measured(&planes);
    let first = [WINDOW[0] as usize, WINDOW[1] as usize];
    planes[TOP][(first[1] + 5) * WIDTH + first[0] + 5] = 4095;
    assert_eq!(measured(&planes), all - 2);
}

/// Blurred surroundings read other offsets with much larger uncertainty. They
/// must neither bend the curve nor count as measured.
#[test]
fn uncertain_outer_blocks_do_not_bend_or_extend_the_curve() {
    let truth = curve(0.4, 0.3, [-0.03, 0.02]);
    let mut samples = Vec::new();
    for row in -12..=12 {
        for column in -18..=18 {
            let position = [f64::from(column) / 22., f64::from(row) / 22.];
            let sharp = position[0].hypot(position[1]) < 0.5;
            let offset = truth
                .at(position)
                .map(|v| if sharp { v } else { 0.7 * v + 0.05 });
            samples.push(Sample {
                position,
                offset,
                variance: if sharp { 1e-5 } else { 0.5 },
            });
        }
    }
    let found = fit_curve(&samples).unwrap();
    assert!((0.4..0.5).contains(&found.reach), "{found:?}");
    for along in [0., 0.25, 0.45] {
        let (a, b) = (found.at([along, 0.]), truth.at([along, 0.]));
        assert!((a[0] - b[0]).hypot(a[1] - b[1]) < 0.01, "{a:?} for {b:?}");
    }
}

#[test]
fn curve_fades_to_its_center_past_the_measured_radius() {
    let measured = Curve {
        reach: 0.5,
        ..curve(0.4, -0.8, [0.1, 0.])
    };
    let outward = |radius: f64| measured.at([0., radius])[1];
    let edge = (0.4 - 0.8 * 0.25) * 0.5;
    assert!((outward(0.5) - edge).abs() < 1e-12);
    assert!((outward(0.5 + FADE / 2.) - edge / 2.).abs() < 1e-12);
    assert_eq!(measured.at([0., 0.5 + FADE]), [0.1, 0.]);
    assert_eq!(measured.at([0.; 2]), [0.1, 0.]);
}
