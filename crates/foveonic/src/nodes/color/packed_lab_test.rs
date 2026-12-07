//! Checks control validation, neutral Lab coordinates and the forward/inverse round trip.

use super::*;

/// Linear sRGB to XYZ under D65; rows sum to the D65 white point.
const SRGB_TO_XYZ: [f64; 9] = [
    0.4124564, 0.3575761, 0.1804375, 0.2126729, 0.7151522, 0.0721750, 0.0193339, 0.1191920,
    0.9503041,
];

fn inverse(m: [f64; 9]) -> [f64; 9] {
    let [a, b, c, d, e, f, g, h, i] = m;
    let det = a * (e * i - f * h) - b * (d * i - f * g) + c * (d * h - e * g);
    [
        (e * i - f * h) / det,
        (c * h - b * i) / det,
        (b * f - c * e) / det,
        (f * g - d * i) / det,
        (a * i - c * g) / det,
        (c * d - a * f) / det,
        (d * h - e * g) / det,
        (b * g - a * h) / det,
        (a * e - b * d) / det,
    ]
}

fn convert(gpu: &Context, input: &[f32], direction: Direction, matrix: [f64; 9]) -> Vec<f32> {
    let prepared = Prepared::new([input.len() as u32 / 3, 1], direction, matrix).unwrap();
    assert_eq!(prepared.direction(), direction);
    let source = gpu.upload("Packed Lab input", input).unwrap();
    let output = apply(gpu, source, &prepared, &mut Profile::default()).unwrap();
    bytemuck::cast_slice::<u8, f32>(&gpu.readback(&output).unwrap()).to_vec()
}

#[test]
fn rejects_empty_extent_and_non_finite_matrix() {
    assert!(Prepared::new([0, 1], Direction::Forward, SRGB_TO_XYZ).is_err());
    let mut matrix = SRGB_TO_XYZ;
    matrix[4] = f64::NAN;
    assert!(Prepared::new([1, 1], Direction::Inverse, matrix).is_err());
}

#[test]
#[ignore = "requires a GPU"]
fn neutral_codes_have_centered_chroma_and_increasing_lightness() {
    let gpu = Context::test();
    let grays: Vec<f32> = [512_f32, 2048., 8192., 16383.]
        .iter()
        .flat_map(|v| [*v; 3])
        .collect();
    let lab = convert(&gpu, &grays, Direction::Forward, SRGB_TO_XYZ);
    let mut lightness = 0.;
    for pixel in lab.as_chunks::<3>().0 {
        assert!(pixel[0] > lightness, "lightness must increase: {lab:?}");
        lightness = pixel[0];
        for chroma in &pixel[1..] {
            assert!((chroma - 32767.).abs() <= 1., "neutral chroma {chroma}");
        }
    }
    // Code 16383 is diffuse white, L* 100 at 81.915 codes per unit.
    assert!((lightness - 8192.).abs() <= 1.);
}

#[test]
#[ignore = "requires a GPU"]
fn inverse_restores_rgb_codes_converted_forward() {
    let gpu = Context::test();
    let rgb: Vec<f32> = (0..64)
        .flat_map(|i| {
            let v = (i * 251 % 16000) as f32 + 100.;
            [v, (v * 0.7 + 900.) % 16000., (v * 1.3 + 300.) % 16000.]
        })
        .map(f32::floor)
        .collect();
    let lab = convert(&gpu, &rgb, Direction::Forward, SRGB_TO_XYZ);
    let restored = convert(&gpu, &lab, Direction::Inverse, inverse(SRGB_TO_XYZ));
    let error = restored
        .iter()
        .zip(&rgb)
        .map(|(a, b)| (a - b).abs())
        .fold(0., f32::max);
    // Packed codes hold a* in steps of 1/27.3 and b* in steps of 1/54.6.
    assert!(error <= 8., "largest round-trip difference {error}");
}
