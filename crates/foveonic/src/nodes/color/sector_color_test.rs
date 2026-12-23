//! Checks sector validation, integral neutral samples and quadrant-selected matrices.

use super::*;

/// The second and third rows give u = red - green and v = green - blue.
const CHROMA: [f32; 9] = [0., 0., 0., 1., -1., 0., 0., 1., -1.];
/// Five ratio bins covering the whole 0–2048 range.
const BOUNDARIES: [f32; 6] = [2049., 1600., 1200., 800., 400., -1.];
const IDENTITY: [f32; 9] = [1., 0., 0., 0., 1., 0., 0., 0., 1.];

/// One sector for every quadrant and bin, scaling by ten times the quadrant plus the bin.
fn sectors() -> [Sector; 20] {
    std::array::from_fn(|i| {
        let (quadrant, bin) = (i as u32 / 5 + 1, i as u32 % 5 + 1);
        Sector {
            matrix: IDENTITY.map(|v| v * (10 * quadrant + bin) as f32),
            quadrant,
            bin,
        }
    })
}

#[test]
fn rejects_invalid_quadrants_bins_and_boundaries() {
    assert!(Prepared::new(CHROMA, BOUNDARIES, sectors()).is_ok());
    let mut invalid = sectors();
    invalid[3].quadrant = 5;
    assert!(Prepared::new(CHROMA, BOUNDARIES, invalid).is_err());
    let mut invalid = sectors();
    invalid[3].bin = 0;
    assert!(Prepared::new(CHROMA, BOUNDARIES, invalid).is_err());
    let mut rising = BOUNDARIES;
    rising.swap(1, 2);
    assert!(Prepared::new(CHROMA, rising, sectors()).is_err());
}

#[test]
#[ignore = "gpu"]
fn each_pixel_uses_the_matrix_of_its_chroma_quadrant_and_ratio_bin() {
    let gpu = crate::gpu::Context::test();
    // Odd quadrants bin by |u| and even ones by |v|, each as a share of
    // |u| + |v| scaled to 2048.
    let cases: [([f32; 3], f32); 7] = [
        ([300., 200., 100.], 13.), // u = v > 0: first quadrant, share 1024.
        ([1000., 10., 5.], 11.),   // First quadrant with almost all of it in u.
        ([300., 100., 200.], 44.), // u > 0, v < 0: fourth quadrant, share 683.
        ([100., 300., 200.], 24.), // u < 0, v > 0: second quadrant, share 683.
        ([100., 200., 300.], 33.), // u = v < 0: third quadrant, share 1024.
        ([400., 300., 300.], 45.), // v = 0 falls in the fourth quadrant, share 0.
        ([250.75, 250.75, 250.75], 0.),
    ];
    let input: Vec<f32> = cases.iter().flat_map(|(rgb, _)| *rgb).collect();
    let prepared = Prepared::new(CHROMA, BOUNDARIES, sectors()).unwrap();
    let source = gpu.upload("Sector input", &input).unwrap();
    let extent = [cases.len() as u32, 1];
    let output = crate::graph::contract::check_allocation(
        gpu.executor(),
        "SectorColor",
        &prepared,
        extent,
        &[(&source, extent)],
        &[true],
    );
    let output = bytemuck::cast_slice::<u8, f32>(&gpu.readback(output.buffer()).unwrap()).to_vec();
    let expected: Vec<f32> = cases
        .iter()
        .flat_map(|(rgb, scale)| match scale {
            // Neutral samples bypass the sectors and keep integral codes.
            0. => rgb.map(f32::trunc),
            scale => rgb.map(|v| v * scale),
        })
        .collect();
    assert_eq!(output, expected);
}
