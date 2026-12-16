//! Checks fused chroma limiting and packed highlight recovery through the resulting RGB.

use super::*;

#[test]
#[ignore = "gpu"]
fn chroma_limit_matches_a_separate_clamp_and_conversion() {
    let gpu = crate::gpu::Gpu::new().unwrap().into_test_context();
    for [width, height] in [[19_u32, 13_u32], [1, 1], [4, 3], [51, 27]] {
        let samples: Vec<_> = (0..width * height)
            .map(|i| {
                [
                    128. + i as f32,
                    (i * 29 % 67) as f32 - 35.,
                    (i * 7 % 23) as f32 - 12.,
                ]
            })
            .collect();
        let mut limited = samples.clone();
        for y in 0..height as i32 {
            for x in 0..width as i32 {
                let center = (y as u32 * width + x as u32) as usize;
                for channel in 1..3 {
                    let mut neighbors = Vec::with_capacity(48);
                    for dy in -3..=3 {
                        for dx in -3..=3 {
                            if (dx, dy) == (0, 0) {
                                continue;
                            }
                            let row = (y + dy).clamp(0, height as i32 - 1) as u32;
                            let column = (x + dx).clamp(0, width as i32 - 1) as u32;
                            neighbors.push(samples[(row * width + column) as usize][channel]);
                        }
                    }
                    neighbors.sort_by(f32::total_cmp);
                    limited[center][channel] =
                        samples[center][channel].clamp(neighbors[1], neighbors[46]);
                }
            }
        }
        if width >= 7 && height >= 7 {
            assert_ne!(limited, samples);
        }
        let extent = [width, height];
        let upload = |samples: &[[f32; 3]]| gpu.upload("Chroma limit test input", samples).unwrap();
        let fused = limit_chroma(&gpu, &upload(&samples), extent, &mut Profile::default()).unwrap();
        let separate = uv_repair::convert(
            &gpu,
            &upload(&limited),
            extent,
            uv_repair::YUV_TO_RGB,
            &mut Profile::default(),
        )
        .unwrap();
        assert_eq!(
            gpu.readback(&fused).unwrap(),
            gpu.readback(&separate).unwrap(),
            "extent {extent:?} mismatch"
        );
    }

    // Verify >= 1 MiB recycled output_storage reuse matches a fresh run bit-for-bit.
    let extent = [320_u32, 280_u32];
    let bytes = u64::from(extent[0]) * u64::from(extent[1]) * 12;
    let samples: Vec<[f32; 3]> = (0..(extent[0] * extent[1]))
        .map(|i| {
            [
                200. + (i % 113) as f32,
                (i * 19 % 53) as f32 - 25.,
                (i * 11 % 41) as f32 - 20.,
            ]
        })
        .collect();
    let input = gpu.upload("Chroma recycle input", &samples).unwrap();
    gpu.executor().drop_spare();
    let fresh = limit_chroma(&gpu, &input, extent, &mut Profile::default()).unwrap();
    let fresh_bytes = gpu.readback(&fresh).unwrap();

    let poison = gpu
        .upload(
            "poison chroma spare",
            &vec![8888.0_f32; (bytes / 4) as usize],
        )
        .unwrap();
    let mut seed = gpu.output_storage("seed chroma spare", bytes).unwrap();
    gpu.copy(&poison, seed.write(), bytes);
    drop(seed);

    let recycled = limit_chroma(&gpu, &input, extent, &mut Profile::default()).unwrap();
    assert_eq!(gpu.readback(&recycled).unwrap(), fresh_bytes);
}

#[test]
#[ignore = "gpu"]
fn packed_mask_neutralizes_only_recovered_pixels() {
    use crate::nodes::sensor::byte_mask;
    let gpu = crate::gpu::Gpu::new().unwrap().into_test_context();
    // A width that is not a whole number of words.
    let extent = [13, 6];
    let cells = (extent[0] * extent[1]) as usize;
    let prepared = Prepared::new(
        Controls {
            extent,
            white_balance: [1.; 3],
            normalization: 1.,
            neutral_low: 0.5,
            neutral_high: 0.8,
            matrix: [1., 0., 0., 0., 1., 0., 0., 0., 1.],
            input_divisor: 1.,
            output_gain: 1.,
            brightness_factor: 1.,
            brightness_offset: 1.,
            brightness_gain: 1.,
            second_exponent: 1.,
            residual_scale: 1.,
            hue_strength: [0.; 7],
        },
        vec![0.; 901],
        vec![0.; 3072],
        vec![1.; 4096],
    )
    .unwrap()
    // At zero strength a recovered pixel's score rises to full neutralization.
    .with_masked_highlights([14000.; 3], 0.)
    .unwrap()
    .without_color_response();
    let samples = [1000_f32, 2000., 3000.].repeat(cells);
    let input = gpu.upload("Raw color source", &samples).unwrap();
    let render = |flags: &[u32]| {
        let mask = gpu
            .upload("Recovery flags", &byte_mask::pack(flags, extent))
            .unwrap();
        let output = apply(
            &gpu,
            &input,
            Some(&mask),
            &prepared,
            &mut Profile::default(),
        )
        .unwrap();
        bytemuck::cast_slice::<u8, [f32; 3]>(&gpu.readback(&output).unwrap()).to_vec()
    };
    let plain = render(&vec![0; cells]);
    let neutral = render(&vec![1; cells]);
    // The RGB to YUV round trip introduces a fraction of a code value of error.
    for (pixels, expected) in [(&plain, [1000., 2000., 3000.]), (&neutral, [2000.; 3])] {
        for pixel in pixels {
            for (actual, target) in pixel.iter().zip(expected) {
                assert!((actual - target).abs() < 1., "{pixel:?} vs {expected:?}");
            }
        }
    }

    // Both colours occur at least twice in every clamped 7x7 neighbourhood,
    // so the chroma limiter preserves both even at the edges.
    let flags: Vec<u32> = (0..cells as u32)
        .map(|i| u32::from(i % 5 == 2) << (i % 3))
        .collect();
    let recovered = render(&flags);
    for (i, flag) in flags.into_iter().enumerate() {
        let expected = if flag == 0 { plain[i] } else { neutral[i] };
        assert_eq!(recovered[i], expected, "pixel {i}");
    }
}
