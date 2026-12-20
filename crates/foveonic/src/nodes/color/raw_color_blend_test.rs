//! Checks fused chroma limiting and packed highlight recovery through the resulting RGB.

use super::*;
use crate::{
    gpu::{Context, ReadGuard},
    graph::contract::run_for_test,
    profile::Profile,
};

// Keep the neutralization threshold above the unmasked samples and use unit gain.
fn plain_response(extent: [u32; 2]) -> Prepared {
    Prepared::new(
        Controls {
            extent,
            white_balance: [1.; 3],
            normalization: 1.,
            neutral_low: 4095.,
            neutral_high: 4096.,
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
    .without_color_response()
}

fn run_unmasked(gpu: &Context, input: &ReadGuard, extent: [u32; 2]) -> Image<Sensor> {
    run_for_test(
        gpu.executor(),
        "RawColorBlend",
        &Arc::new(plain_response(extent)),
        extent,
        &[input],
        &mut Profile::default(),
    )
    .unwrap()
}

#[test]
fn keys_preserve_the_response_and_share_the_prepared_tables() {
    let prepared = Arc::new(plain_response([3, 2]));
    let key = prepared.node_key("raw-color.rgb");
    assert_eq!(
        key,
        Key::pod(&prepared.params)
            .slice(&prepared.matrix)
            .slice(&prepared.tables)
    );
    let mut bytes = RetainedBytes::default();
    prepared.account_node(&mut bytes).unwrap();
    assert_eq!(bytes.payload_bytes(), prepared.tables.retained_bytes());
    key.account(&mut bytes);
    assert_eq!(
        bytes.payload_bytes(),
        prepared.tables.retained_bytes() + size_of::<Params>() + size_of_val(&prepared.matrix)
    );
}

#[test]
#[ignore = "gpu"]
fn chroma_limit_matches_a_separate_clamp_and_conversion() {
    let gpu = crate::gpu::Gpu::new().unwrap().into_test_context();
    for [width, height] in [[19_u32, 13_u32], [1, 1], [4, 3], [51, 27]] {
        let mut samples: Vec<_> = (0..width * height)
            .map(|i| {
                [
                    128. + i as f32,
                    (i * 29 % 67) as f32 - 35.,
                    (i * 7 % 23) as f32 - 12.,
                ]
            })
            .collect();
        // Guarantee a chroma outlier after RGB to YUV conversion.
        if width >= 7 && height >= 7 {
            samples[(width * (height / 2) + width / 2) as usize] = [0., 0., 3000.];
        }
        let extent = [width, height];
        let input = gpu.upload("Chroma limit test input", &samples).unwrap();
        use crate::graph::contract::{ReadBinding, Run};
        let mut copies = Vec::new();
        let ctx = &mut Run::kernel_test(&gpu, extent, &mut copies);
        let yuv = uv_repair::convert(ctx, ReadBinding::new(&input), extent, uv_repair::RGB_TO_YUV)
            .unwrap();
        let samples =
            bytemuck::cast_slice::<u8, [f32; 3]>(&gpu.readback(yuv.buffer()).unwrap()).to_vec();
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
        let fused = run_unmasked(&gpu, &input, extent);
        let separate = uv_repair::convert(
            ctx,
            ReadBinding::new(&gpu.upload("Clamped YUV", &limited).unwrap()),
            extent,
            uv_repair::YUV_TO_RGB,
        )
        .unwrap();
        assert_eq!(
            gpu.readback(fused.buffer()).unwrap(),
            gpu.readback(separate.buffer()).unwrap(),
            "extent {extent:?} mismatch"
        );
    }

    // Make both planes large enough for the recycler.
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
    let fresh = run_unmasked(&gpu, &input, extent);
    let fresh_bytes = gpu.readback(fresh.buffer()).unwrap();

    let _scope = gpu.executor().reuse_scope();
    let poison = gpu
        .upload(
            "poison chroma spare",
            &vec![8888.0_f32; (bytes / 4) as usize],
        )
        .unwrap();
    let seeds = ["scratch", "output"].map(|label| {
        let mut seed = gpu.output_storage(label, bytes).unwrap();
        gpu.copy(&poison, seed.write(), bytes);
        seed
    });
    drop(seeds);

    let before = gpu.executor().activity();
    let recycled = run_unmasked(&gpu, &input, extent);
    assert_eq!(
        gpu.executor().activity().since(before).reused_bytes,
        2 * bytes
    );
    assert_eq!(gpu.readback(recycled.buffer()).unwrap(), fresh_bytes);
}

#[test]
#[ignore = "gpu"]
fn packed_mask_neutralizes_only_recovered_pixels() {
    use crate::nodes::sensor::byte_mask;
    let gpu = crate::gpu::Gpu::new().unwrap().into_test_context();
    // A width that is not a whole number of words.
    let extent = [13, 6];
    let cells = (extent[0] * extent[1]) as usize;
    let prepared = plain_response(extent)
        // At zero strength a recovered pixel's score rises to full neutralization.
        .with_masked_highlights([14000.; 3], 0.)
        .unwrap();
    let samples = [1000_f32, 2000., 3000.].repeat(cells);
    let input = gpu.upload("Raw color source", &samples).unwrap();
    let prepared = Arc::new(prepared);
    let render = |flags: &[u32]| {
        let mask = gpu
            .upload("Recovery flags", &byte_mask::pack(flags, extent))
            .unwrap();
        let output = run_for_test(
            gpu.executor(),
            "RawColorBlend",
            &prepared,
            extent,
            &[&input, &mask],
            &mut Profile::default(),
        )
        .unwrap();
        bytemuck::cast_slice::<u8, [f32; 3]>(&gpu.readback(output.buffer()).unwrap()).to_vec()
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

#[test]
#[ignore = "gpu"]
fn masked_color_rejects_a_transposed_mask_with_the_same_storage_size() {
    let gpu = crate::gpu::Gpu::new().unwrap().into_test_context();
    let extent = [12, 8];
    let transposed = [8, 12];
    let prepared = Arc::new(
        plain_response(extent)
            .with_masked_highlights([14000.; 3], 0.)
            .unwrap(),
    );
    let input = gpu.upload("Raw RGB", &[[1_f32; 3]; 96]).unwrap();
    let mask = gpu.upload("Recovery mask", &[0_u32; 24]).unwrap();
    let result = crate::graph::contract::run_for_test_with_grids(
        gpu.executor(),
        "RawColorBlend",
        &prepared,
        extent,
        &[(&input, extent), (&mask, transposed)],
        &mut Profile::default(),
    );
    assert!(result.is_err());
}
