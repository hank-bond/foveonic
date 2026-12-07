//! Checks sector validation, integral neutral samples and quadrant-selected matrices.

use super::*;

/// The second and third rows give u = red - green and v = green - blue.
const CHROMA: [f32; 9] = [0., 0., 0., 1., -1., 0., 0., 1., -1.];
/// Five ratio bins covering the whole 0–2048 range.
const BOUNDARIES: [f32; 6] = [2049., 1600., 1200., 800., 400., -1.];
const IDENTITY: [f32; 9] = [1., 0., 0., 0., 1., 0., 0., 0., 1.];

/// One sector for every quadrant and bin, doubling only the first quadrant.
fn sectors() -> [Sector; 20] {
    std::array::from_fn(|i| Sector {
        matrix: if i / 5 == 0 {
            IDENTITY.map(|v| v * 2.)
        } else {
            IDENTITY
        },
        quadrant: i as u32 / 5 + 1,
        bin: i as u32 % 5 + 1,
    })
}

#[test]
fn rejects_invalid_quadrants_bins_and_boundaries() {
    assert!(Prepared::new([2, 2], CHROMA, BOUNDARIES, sectors()).is_ok());
    let mut invalid = sectors();
    invalid[3].quadrant = 5;
    assert!(Prepared::new([2, 2], CHROMA, BOUNDARIES, invalid).is_err());
    let mut invalid = sectors();
    invalid[3].bin = 0;
    assert!(Prepared::new([2, 2], CHROMA, BOUNDARIES, invalid).is_err());
    let mut rising = BOUNDARIES;
    rising.swap(1, 2);
    assert!(Prepared::new([2, 2], CHROMA, rising, sectors()).is_err());
    assert!(Prepared::new([0, 2], CHROMA, BOUNDARIES, sectors()).is_err());
}

#[test]
#[ignore = "requires a GPU"]
fn each_pixel_uses_the_matrix_of_its_chroma_quadrant() {
    let gpu = Context::test();
    let input: [[f32; 3]; 6] = [
        [300., 200., 100.], // u > 0, v > 0: first quadrant.
        [300., 100., 200.], // u > 0, v < 0: fourth quadrant.
        [100., 300., 200.], // u < 0, v > 0: second quadrant.
        [100., 200., 300.], // u < 0, v < 0: third quadrant.
        [400., 300., 300.], // v = 0 falls outside the first quadrant.
        [250.75, 250.75, 250.75],
    ];
    let prepared = Prepared::new([input.len() as u32, 1], CHROMA, BOUNDARIES, sectors()).unwrap();
    let source = gpu.upload("Sector input", input.as_flattened()).unwrap();
    let output = apply(&gpu, &source, &prepared, &mut Profile::default()).unwrap();
    let output = bytemuck::cast_slice::<u8, f32>(&gpu.readback(&output).unwrap()).to_vec();
    let expected = [
        [600., 400., 200.],
        [300., 100., 200.],
        [100., 300., 200.],
        [100., 200., 300.],
        [400., 300., 300.],
        // Neutral samples bypass the sectors and keep integral codes.
        [250., 250., 250.],
    ];
    assert_eq!(output, expected.as_flattened());
}
