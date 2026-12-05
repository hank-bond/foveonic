//! Checks that DNG encoding preserves channel ratios, rounds predictably, and rejects invalid inputs.

use super::*;
use crate::{
    dng::appearance::Matrix,
    image::{ColorSpace, Description, View},
    render::Settings,
    source::Source,
};
#[test]
#[ignore = "requires a GPU and FOVEONIC_FIXTURE_DIR"]
fn camera_encoding_uses_one_linear_range_and_rejects_invalid_samples() {
    let engine = Engine::test_executor();
    let source = Source::open(
        std::path::PathBuf::from(std::env::var_os("FOVEONIC_FIXTURE_DIR").unwrap())
            .join("blue-parking-sign.x3f"),
    )
    .unwrap();
    let settings = Settings::new("Sunlight", "Standard");
    let mut prepared = Prepared::new(&source.metadata, &settings).unwrap();
    prepared.mapping = Matrix::diagonal([1. / 4095.; 3]);
    prepared.neutral = [0.5, 1., 0.25];
    let image = |values: &[f32]| RenderedImage {
        buffer: engine
            .gpu
            .test_context()
            .upload("DNG encoding fixture", values)
            .unwrap(),
        description: Description {
            linear_white: 4095,
            view_baked: false,
            extent: [2, 1],
            layout: Layout::Rgb32Float,
            space: Space::LinearRgb(ColorSpace::Srgb),
        },
        view: View {
            sampling: None,
            crop: [0, 0, 2, 1],
            rotation: 0,
            extent: [2, 1],
        },
        metadata: source.metadata.clone(),
        settings: settings.clone(),
        dehaze_basis: None,
        owner: engine.owner.clone(),
        regional: None,
    };
    let base = image(&[-4095., 2047.5, 8190., 4095., 4095., 4095.]);
    let (packed, scale) = engine
        .encode_dng_base(&base, &prepared, &mut Profile::default())
        .unwrap();
    assert_eq!(scale, 8_f32 * 1.001);
    let actual: Vec<u16> = packed
        .as_chunks::<8>()
        .0
        .iter()
        .flat_map(|p| [0, 2, 4].map(|i| u16::from_le_bytes([p[i], p[i + 1]])))
        .collect();
    let expected: Vec<u16> = [0., 0.5, 2., 1., 1., 1.]
        .map(|v| (v / scale * 65535. + 0.5).floor() as u16)
        .to_vec();
    assert_eq!(actual, expected);
    let mut cropped = base.clone();
    cropped.settings.crop.bounds = [0.5, 0., 1., 1.];
    let (packed, scale) = engine
        .encode_dng_base(&cropped, &prepared, &mut Profile::default())
        .unwrap();
    assert_eq!(packed.len(), 8, "one cropped pixel");
    assert_eq!(scale, 4_f32 * 1.001);
    let actual: Vec<u16> = [0, 2, 4]
        .map(|i| u16::from_le_bytes([packed[i], packed[i + 1]]))
        .into();
    let expected = [1.; 3].map(|v| (v / scale * 65535. + 0.5).floor() as u16);
    assert_eq!(actual, expected);
    let black = image(&[0.; 6]);
    let (pixels, scale) = engine
        .encode_dng_base(&black, &prepared, &mut Profile::default())
        .unwrap();
    assert_eq!(scale, 1.001);
    assert!(pixels.iter().all(|v| *v == 0));
    let invalid = image(&[f32::NAN, 0., 0., 0., 0., 0.]);
    assert!(engine
        .encode_dng_base(&invalid, &prepared, &mut Profile::default())
        .is_err());
    let other = Engine::test_executor();
    assert_eq!(
        other
            .encode_dng_base(&base, &prepared, &mut Profile::default())
            .unwrap_err()
            .to_string(),
        "image belongs to another engine"
    );
}

#[test]
#[ignore = "requires a GPU and FOVEONIC_FIXTURE_DIR"]
fn saved_rotation_uses_the_same_samples_for_dng_and_photographic_preview() {
    let engine = Engine::test_executor();
    let source = Source::open(
        std::path::PathBuf::from(std::env::var_os("FOVEONIC_FIXTURE_DIR").unwrap())
            .join("blue-parking-sign.x3f"),
    )
    .unwrap();
    let settings = Settings::new("Sunlight", "Standard");
    let mut prepared = Prepared::new(&source.metadata, &settings).unwrap();
    prepared.mapping = Matrix::diagonal([1.; 3]);
    prepared.neutral = [1.; 3];
    let pixels: Vec<f32> = (0..24)
        .flat_map(|y| {
            (0..32).flat_map(move |x| [0.2 + x as f32 * 0.01, 0.25 + y as f32 * 0.01, 0.3])
        })
        .collect();
    let mut image = RenderedImage {
        buffer: engine
            .gpu
            .test_context()
            .upload("DNG rotation ramp", &pixels)
            .unwrap(),
        description: Description {
            linear_white: 4095,
            view_baked: true,
            extent: [32, 24],
            layout: Layout::Rgb32Float,
            space: Space::LinearRgb(ColorSpace::Srgb),
        },
        view: View {
            sampling: None,
            crop: [0, 0, 32, 24],
            rotation: 0,
            extent: [32, 24],
        },
        metadata: source.metadata.clone(),
        settings,
        dehaze_basis: None,
        owner: engine.owner.clone(),
        regional: None,
    };
    image.settings.crop.bounds = [0.1, 0.1, 0.9, 0.9];
    for turns in 0..4 {
        for degrees in [0., 13., -17.] {
            image.settings.rotation = crate::rotation::Rotation { turns, degrees };
            for output in [None, Some([9, 7])] {
                image.settings.parameters.output_size = output;
                let extent = image.view().extent;
                let texture = engine
                    .view_texture(&image, None, &mut Profile::default())
                    .unwrap();
                let pitch = (extent[0] * 16).div_ceil(256) * 256;
                let bytes = engine
                    .gpu
                    .readback_texture(texture.texture(), extent, pitch)
                    .unwrap();
                let preview: &[f32] = bytemuck::cast_slice(&bytes);
                let (packed, scale) = engine
                    .encode_dng_base(&image, &prepared, &mut Profile::default())
                    .unwrap();
                assert_eq!(packed.len(), (extent[0] * extent[1] * 8) as usize);
                for y in 0..extent[1] {
                    for x in 0..extent[0] {
                        for c in 0..3 {
                            let p = ((y * extent[0] + x) * 8 + c * 2) as usize;
                            let actual = u16::from_le_bytes([packed[p], packed[p + 1]]) as f32
                                / 65535.
                                * scale;
                            let expected = preview[(y * pitch / 4 + x * 4 + c) as usize];
                            assert!(
                                (actual - expected).abs() < scale / 65535.,
                                "{turns} {degrees} {output:?} at {x},{y} channel {c}"
                            );
                        }
                    }
                }
            }
        }
    }
}

#[test]
#[ignore = "requires a GPU and FOVEONIC_FIXTURE_DIR"]
fn dng_dense_camera_encoding_full_frame() {
    let engine = Engine::test_executor();
    let source = Source::open(
        std::path::PathBuf::from(std::env::var_os("FOVEONIC_FIXTURE_DIR").unwrap())
            .join("blue-parking-sign.x3f"),
    )
    .unwrap();
    let settings = Settings::new("Sunlight", "Standard");
    let mut prepared = Prepared::new(&source.metadata, &settings).unwrap();
    prepared.mapping = Matrix([
        0.00024, -0.000013, 0.000021, 0.000009, 0.00023, -0.000017, -0.000012, 0.000019, 0.00025,
    ]);
    prepared.neutral = [0.63, 1., 0.47];
    let metadata = source.metadata.clone();
    drop(source);
    let extent = [4096_u32, 3072_u32];
    let samples: Vec<f32> = (0..extent[0] as usize * extent[1] as usize * 3)
        .map(|i| ((i.wrapping_mul(37) % 10001) as f32 * 0.5) - 300.)
        .collect();
    let buffer = engine
        .gpu
        .test_context()
        .upload("DNG dense fixture", &samples)
        .unwrap();
    drop(samples);
    let image = RenderedImage {
        buffer,
        description: Description {
            linear_white: 4095,
            view_baked: false,
            extent,
            layout: Layout::Rgb32Float,
            space: Space::LinearRgb(ColorSpace::Srgb),
        },
        view: View {
            sampling: None,
            crop: [0, 0, extent[0], extent[1]],
            rotation: 0,
            extent,
        },
        metadata,
        settings,
        dehaze_basis: None,
        owner: engine.owner.clone(),
        regional: None,
    };
    let (bytes, scale) = engine
        .encode_dng_base(&image, &prepared, &mut Profile::default())
        .unwrap();
    assert_eq!(bytes.len(), extent[0] as usize * extent[1] as usize * 8);
    let mut max_error = 0_u16;
    for (pixel, packed) in bytes.as_chunks::<8>().0.iter().enumerate() {
        let rgb: [f64; 3] = std::array::from_fn(|c| {
            (((pixel * 3 + c).wrapping_mul(37) % 10001) as f32 * 0.5 - 300.) as f64
        });
        for c in 0..3 {
            let camera = (0..3)
                .map(|i| f64::from(prepared.mapping.0[c * 3 + i] as f32) * rgb[i])
                .sum::<f64>()
                .max(0.);
            let expected = (camera / f64::from(scale) * 65535. + 0.5)
                .floor()
                .clamp(0., 65535.) as u16;
            let actual = u16::from_le_bytes([packed[c * 2], packed[c * 2 + 1]]);
            max_error = max_error.max(actual.abs_diff(expected));
        }
    }
    assert!(
        max_error <= 1,
        "dense DNG encoding differs by {max_error} codes"
    );
}
