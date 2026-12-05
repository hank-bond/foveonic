//! Checks bounded numerical inputs and complete guarded native callback fixtures.

use super::*;

#[test]
fn inputs_require_finite_models_and_complete_conditioning_tables() {
    let model = [1., 1., 1., 0., 0., 0., 0., 0., 0.];
    assert!(Prepared::new([3, 5], model, vec![1.; 14385], 40.).is_ok());
    assert!(Prepared::new([0, 5], model, vec![1.; 14385], 40.).is_err());
    assert!(Prepared::new([3, 5], model, vec![1.; 14384], 40.).is_err());
    assert!(Prepared::new([3, 5], model, vec![f32::NAN; 14385], 40.).is_err());
    let mut negative = model;
    negative[0] = -1.;
    assert!(Prepared::new([3, 5], negative, vec![1.; 14385], 40.).is_err());
    let a = Prepared::new([3, 5], model, vec![1.; 14385], 40.).unwrap();
    let b = Prepared::new([3, 5], model, vec![1.; 14385], 41.).unwrap();
    assert!(a.key() != b.key());
}

#[test]
#[ignore = "requires a GPU and UV_REPAIR_REFERENCE guarded native callback fixtures"]
fn complete_reference_conversion_and_classification_fixtures() {
    let directory = std::path::PathBuf::from(std::env::var_os("UV_REPAIR_REFERENCE").unwrap());
    let manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(directory.join("manifest.json")).unwrap()).unwrap();
    let gpu = crate::gpu::Gpu::new().unwrap().into_test_context();
    for fixture in manifest["cases"].as_array().unwrap() {
        let extent = [
            fixture["extent"][0].as_u64().unwrap() as u32,
            fixture["extent"][1].as_u64().unwrap() as u32,
        ];
        let read =
            |name: &str| std::fs::read(directory.join(fixture[name].as_str().unwrap())).unwrap();
        let rgb = read("rgb");
        let yuv = read("yuv");
        let rgb = gpu
            .upload("UV original RGB", bytemuck::cast_slice::<u8, f32>(&rgb))
            .unwrap();
        let yuv = gpu
            .upload("UV reference YUV", bytemuck::cast_slice::<u8, f32>(&yuv))
            .unwrap();
        for (input, matrix, expected) in [(&rgb, RGB_TO_YUV, "yuv"), (&yuv, YUV_TO_RGB, "restored")]
        {
            let output = convert(&gpu, input, extent, matrix, &mut Default::default()).unwrap();
            let actual = gpu.readback(&output).unwrap();
            compare(
                fixture["name"].as_str().unwrap(),
                expected,
                &actual,
                &read(expected),
            );
        }
        let model: [f64; 9] = fixture["model"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_f64().unwrap())
            .collect::<Vec<_>>()
            .try_into()
            .unwrap();
        let intensity = read("intensity");
        let params = Prepared::new(
            extent,
            model,
            bytemuck::cast_slice::<u8, f32>(&intensity).to_vec(),
            fixture["threshold"].as_f64().unwrap() as f32,
        )
        .unwrap();
        let output = apply(&gpu, &rgb, &yuv, &params, &mut Default::default()).unwrap();
        compare(
            fixture["name"].as_str().unwrap(),
            "classified",
            &gpu.readback(&output.yuv).unwrap(),
            &read("classified"),
        );
        assert_eq!(
            gpu.readback(&output.guide).unwrap(),
            read("guide"),
            "guide {fixture}"
        );
        assert_eq!(
            gpu.readback(&output.mask).unwrap(),
            read("mask"),
            "mask {fixture}"
        );
    }
}

fn compare(case: &str, plane: &str, actual: &[u8], expected: &[u8]) {
    assert_eq!(actual.len(), expected.len());
    let mut changed = 0;
    let mut maximum = 0_f32;
    for (&actual, &expected) in bytemuck::cast_slice::<u8, f32>(actual)
        .iter()
        .zip(bytemuck::cast_slice::<u8, f32>(expected))
    {
        assert!(actual.is_finite());
        changed += usize::from(actual.to_bits() != expected.to_bits());
        maximum = maximum.max((actual - expected).abs());
    }
    eprintln!(
        "{case} {plane}: {changed}/{} differing words, max {maximum}",
        actual.len() / 4
    );
    assert!(maximum <= 0.001, "{case} {plane} error {maximum}");
}

#[test]
#[ignore = "requires a GPU"]
fn tiled_uv_classify_and_convert_match_oracle_and_overwrite_recycled_spare() {
    let gpu = crate::gpu::Gpu::new().unwrap().into_test_context();
    let model: [f64; 9] = [25.0, 30.0, 20.0, 0.01, 0.01, 0.01, 0.0, 0.0, 0.0];
    let intensity: Vec<f32> = (0..14385).map(|i| 1.0 + (i % 32) as f32 * 0.01).collect();
    let threshold = 180.0_f32;
    let dark_limit = 6.0 * model[0].sqrt();

    let cpu_convert = |src: &[f32], matrix: [f64; 9]| -> Vec<f32> {
        let mut out = vec![0.0_f32; src.len()];
        for chunk in 0..src.len() / 3 {
            let c = [
                f64::from(src[chunk * 3]),
                f64::from(src[chunk * 3 + 1]),
                f64::from(src[chunk * 3 + 2]),
            ];
            for ch in 0..3 {
                let row = ch * 3;
                out[chunk * 3 + ch] =
                    (matrix[row] * c[0] + matrix[row + 1] * c[1] + matrix[row + 2] * c[2]) as f32;
            }
        }
        out
    };

    for extent in [[35_u32, 19_u32], [1, 1], [2, 2], [3, 3]] {
        let [w, h] = extent;
        let pixels: Vec<f32> = (0..(w * h) as usize)
            .flat_map(|p| {
                let x = (p % w as usize) as u32;
                let y = (p / w as usize) as u32;
                // Mix dark, neutral, smooth chromatic, and sharp high-contrast regions.
                if x < 6 && y < 6 {
                    [10.0, 11.0, 9.0]
                } else if x < 14 && y < 10 {
                    [200.0 + (x % 2) as f32, 201.0, 200.0]
                } else if (x + y).is_multiple_of(2) && x > 22 {
                    [1200.0, 80.0, 950.0]
                } else {
                    [
                        120.0 + (x * 7 % 50) as f32,
                        240.0 + (y * 11 % 40) as f32,
                        90.0 + ((x + y) * 5 % 30) as f32,
                    ]
                }
            })
            .collect();
        let expected_yuv = cpu_convert(&pixels, RGB_TO_YUV);
        let rgb_buf = gpu.upload("UV synthetic RGB", &pixels).unwrap();
        let yuv_buf = convert(&gpu, &rgb_buf, extent, RGB_TO_YUV, &mut Profile::default()).unwrap();
        let actual_yuv_bytes = gpu.readback(&yuv_buf).unwrap();
        let actual_yuv = bytemuck::cast_slice::<u8, f32>(&actual_yuv_bytes);
        let max_conv = actual_yuv
            .iter()
            .zip(&expected_yuv)
            .map(|(a, b)| (a - b).abs())
            .fold(0.0_f32, f32::max);
        assert!(
            max_conv < 0.001,
            "extent {extent:?}: convert err {max_conv}"
        );

        let prepared = Prepared::new(extent, model, intensity.clone(), threshold).unwrap();
        let result = apply(&gpu, &rgb_buf, &yuv_buf, &prepared, &mut Profile::default()).unwrap();
        let out_yuv_bytes = gpu.readback(&result.yuv).unwrap();
        let out_guide_bytes = gpu.readback(&result.guide).unwrap();
        let out_mask_bytes = gpu.readback(&result.mask).unwrap();
        let out_yuv = bytemuck::cast_slice::<u8, f32>(&out_yuv_bytes);
        let out_guide = bytemuck::cast_slice::<u8, i32>(&out_guide_bytes);
        let out_mask = bytemuck::cast_slice::<u8, u32>(&out_mask_bytes);

        let mut saw_mask = [false; 3];
        for y in 0..h {
            for x in 0..w {
                let p = (y * w + x) as usize;
                let i = p * 3;
                if x == 0 || y == 0 || x + 1 == w || y + 1 == h {
                    assert_eq!(&out_yuv[i..i + 3], &actual_yuv[i..i + 3]);
                    assert_eq!(out_guide[p], 0);
                    assert_eq!(out_mask[p], 0);
                    continue;
                }
                let mut variance = [0.0_f64; 3];
                for ch in 0..3 {
                    let z = f64::from(pixels[i + ch].max(0.0));
                    let poly = (model[ch + 6] * z + model[ch + 3]) * z + model[ch];
                    let ii = 14382 - pixels[i + ch].clamp(1.0, 14382.0).floor() as usize;
                    variance[ch] = poly * f64::from(intensity[ii]);
                }
                let mut rgb_mean = [0.0_f64; 3];
                let mut yuv_mean = [0.0_f64; 3];
                let mut counts = [0_u32; 3];
                for dy in -1_i32..=1 {
                    for dx in -1_i32..=1 {
                        let n =
                            (((y as i32 + dy) as u32 * w + (x as i32 + dx) as u32) * 3) as usize;
                        for ch in 0..3 {
                            rgb_mean[ch] += f64::from(pixels[n + ch]) / 9.0;
                            yuv_mean[ch] += f64::from(actual_yuv[n + ch]) / 9.0;
                            let diff = f64::from(pixels[n + ch]) - f64::from(pixels[i + ch]);
                            if diff * diff > variance[ch] {
                                counts[ch] += 1;
                            }
                        }
                    }
                }
                let excessive =
                    u32::from(counts[0] > 2) + u32::from(counts[1] > 2) + u32::from(counts[2] > 2);
                let rejected = excessive >= 2 || counts.iter().any(|&c| c > 6);
                let neutral = rgb_mean.iter().all(|&v| v >= 1.0)
                    && rgb_mean[0] >= 0.95 * rgb_mean[2]
                    && rgb_mean[0] <= 1.05 * rgb_mean[2]
                    && rgb_mean[1] >= 0.95 * rgb_mean[2]
                    && rgb_mean[1] <= 1.05 * rgb_mean[2];
                let dark = yuv_mean[0] <= dark_limit;
                let mut exp_yuv = [actual_yuv[i], actual_yuv[i + 1], actual_yuv[i + 2]];
                let mut exp_level = actual_yuv[i];
                let mut exp_mask = 0_u32;
                if dark || neutral || !rejected {
                    exp_yuv[1] = yuv_mean[1] as f32;
                    exp_yuv[2] = yuv_mean[2] as f32;
                    exp_level = yuv_mean[0] as f32;
                    exp_mask = if neutral && !dark {
                        2
                    } else {
                        u32::from(exp_level <= threshold)
                    };
                }
                let exp_guide = i32::from(exp_level as i32 as i16);
                for ch in 0..3 {
                    assert!(
                        (out_yuv[i + ch] - exp_yuv[ch]).abs() < 0.01,
                        "extent {extent:?} ({x},{y}) ch {ch}: {} vs {}",
                        out_yuv[i + ch],
                        exp_yuv[ch]
                    );
                }
                assert_eq!(out_guide[p], exp_guide, "extent {extent:?} ({x},{y}) guide");
                assert_eq!(out_mask[p], exp_mask, "extent {extent:?} ({x},{y}) mask");
                saw_mask[exp_mask as usize] = true;
            }
        }
        if extent == [35, 19] {
            assert!(
                saw_mask.iter().all(|&s| s),
                "expected to cover all three mask classes (0, 1, 2): {saw_mask:?}"
            );
        }
    }

    // Exercise >= 1 MiB recycled output_storage for yuv (3.02 MiB), guide (1.01 MiB), and mask (1.01 MiB).
    let extent = [515_u32, 513_u32];
    let pixels_count = u64::from(extent[0]) * u64::from(extent[1]);
    let pixels: Vec<f32> = (0..pixels_count as usize)
        .flat_map(|p| {
            [
                100. + (p % 251) as f32,
                150. + (p % 197) as f32,
                120. + (p % 163) as f32,
            ]
        })
        .collect();
    let rgb_buf = gpu.upload("UV recycle RGB", &pixels).unwrap();
    let prepared = Prepared::new(extent, model, intensity, threshold).unwrap();

    gpu.executor().drop_spare();
    let fresh_yuv = convert(&gpu, &rgb_buf, extent, RGB_TO_YUV, &mut Profile::default()).unwrap();
    let fresh = apply(
        &gpu,
        &rgb_buf,
        &fresh_yuv,
        &prepared,
        &mut Profile::default(),
    )
    .unwrap();
    let fresh_out = (
        gpu.readback(&fresh.yuv).unwrap(),
        gpu.readback(&fresh.guide).unwrap(),
        gpu.readback(&fresh.mask).unwrap(),
    );

    let poison_rgb = gpu
        .upload("poison rgb", &vec![9999.0_f32; (pixels_count * 3) as usize])
        .unwrap();
    let poison_scalar = gpu
        .upload(
            "poison scalar",
            &vec![0x5a5a_5a5a_u32; pixels_count as usize],
        )
        .unwrap();
    let mut s_rgb1 = gpu.output_storage("seed rgb1", pixels_count * 12).unwrap();
    let mut s_rgb2 = gpu.output_storage("seed rgb2", pixels_count * 12).unwrap();
    let mut s_sc1 = gpu.output_storage("seed sc1", pixels_count * 4).unwrap();
    let mut s_sc2 = gpu.output_storage("seed sc2", pixels_count * 4).unwrap();
    gpu.copy(&poison_rgb, s_rgb1.write(), pixels_count * 12);
    gpu.copy(&poison_rgb, s_rgb2.write(), pixels_count * 12);
    gpu.copy(&poison_scalar, s_sc1.write(), pixels_count * 4);
    gpu.copy(&poison_scalar, s_sc2.write(), pixels_count * 4);
    drop((s_rgb1, s_rgb2, s_sc1, s_sc2));

    let recycled_yuv =
        convert(&gpu, &rgb_buf, extent, RGB_TO_YUV, &mut Profile::default()).unwrap();
    let recycled = apply(
        &gpu,
        &rgb_buf,
        &recycled_yuv,
        &prepared,
        &mut Profile::default(),
    )
    .unwrap();
    assert_eq!(gpu.readback(&recycled.yuv).unwrap(), fresh_out.0);
    assert_eq!(gpu.readback(&recycled.guide).unwrap(), fresh_out.1);
    assert_eq!(gpu.readback(&recycled.mask).unwrap(), fresh_out.2);
}
