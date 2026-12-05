//! Checks the fixed-radius iteration against complete ordinary native helper calls.

use super::*;

#[test]
fn parameter_contract_rejects_invalid_radii_and_range_tables() {
    let create = |radius, weights| {
        Prepared::new(
            [3, 5],
            [1.; 3],
            [1., 1., 1., 0., 0., 0., 0., 0., 0.],
            [1., 0., 0., 0., 1., 0., 0., 0., 1.],
            vec![1.; 14385],
            weights,
            1.,
            radius,
        )
    };
    assert!(create(5, vec![1.; 2048]).is_ok());
    assert!(create(0, vec![1.; 2048]).is_err());
    assert!(create(32, vec![1.; 2048]).is_err());
    assert!(create(5, vec![1.; 2047]).is_err());
    assert!(create(5, vec![f32::NAN; 2048]).is_err());
    let a = create(5, vec![1.; 2048]).unwrap();
    let b = create(6, vec![1.; 2048]).unwrap();
    assert!(a.key() != b.key());
}

#[test]
#[ignore = "requires a GPU and RGB_PREFILTER_REFERENCE complete native helper fixtures"]
fn complete_fixed_radius_iterations_match_reference() {
    let directory = std::path::PathBuf::from(std::env::var_os("RGB_PREFILTER_REFERENCE").unwrap());
    let manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(directory.join("manifest.json")).unwrap()).unwrap();
    let gpu = crate::gpu::Gpu::new().unwrap().into_test_context();
    for fixture in manifest["cases"].as_array().unwrap() {
        let read =
            |name: &str| std::fs::read(directory.join(fixture[name].as_str().unwrap())).unwrap();
        let floats = |name: &str| {
            let data = read(name);
            bytemuck::cast_slice::<u8, f32>(&data).to_vec()
        };
        let doubles = |name: &str| {
            fixture[name]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_f64().unwrap())
                .collect::<Vec<_>>()
        };
        let extent = [
            fixture["extent"][0].as_u64().unwrap() as u32,
            fixture["extent"][1].as_u64().unwrap() as u32,
        ];
        let params = Prepared::new(
            extent,
            doubles("gains").try_into().unwrap(),
            doubles("model").try_into().unwrap(),
            doubles("variance_mix").try_into().unwrap(),
            floats("intensity"),
            floats("range"),
            fixture["strength"].as_f64().unwrap() as f32,
            fixture["radius"].as_u64().unwrap() as u32,
        )
        .unwrap();
        let input = gpu
            .upload("Original native iteration input", &floats("input"))
            .unwrap();
        let result = apply(&gpu, &input, &params, &mut Default::default()).unwrap();
        for (name, output) in [
            ("output", result.rgb),
            ("source_after", result.source_after),
        ] {
            let actual = gpu.readback(&output).unwrap();
            let expected = floats(name);
            let actual = bytemuck::cast_slice::<u8, f32>(&actual);
            assert_eq!(actual.len(), expected.len());
            let mut changed = 0;
            let mut sum = 0_f64;
            let mut maximum = 0_f32;
            for (&actual, &expected) in actual.iter().zip(&expected) {
                assert!(actual.is_finite());
                changed += usize::from(actual.to_bits() != expected.to_bits());
                let difference = (actual - expected).abs();
                sum += f64::from(difference);
                maximum = maximum.max(difference);
            }
            eprintln!(
                "{} {name}: {changed}/{} differing words, mean {}, max {maximum}",
                fixture["name"],
                actual.len(),
                sum / actual.len() as f64
            );
            if name == "source_after" {
                assert_eq!(changed, 0, "WB round trip differs");
            }
            assert!(
                maximum <= 0.002,
                "{} {name}: maximum {maximum}",
                fixture["name"]
            );
        }
    }
}

#[test]
#[ignore = "requires a GPU and RGB_RANGE_REFERENCE standalone native bilateral fixtures"]
fn standalone_range_matches_native() {
    use super::{apply_range, RangePrepared};
    let root = std::path::PathBuf::from(std::env::var_os("RGB_RANGE_REFERENCE").unwrap());
    let manifest: serde_json::Value =
        serde_json::from_slice(&std::fs::read(root.join("manifest.json")).unwrap()).unwrap();
    let floats = |name: &str| {
        let bytes = std::fs::read(root.join(name)).unwrap();
        bytemuck::cast_slice::<u8, f32>(&bytes).to_vec()
    };
    let gpu = crate::gpu::Gpu::new().unwrap().into_test_context();
    for case in manifest["cases"].as_array().unwrap() {
        let extent = std::array::from_fn(|i| case["extent"][i].as_u64().unwrap() as u32);
        let model = std::array::from_fn(|i| case["model"][i].as_f64().unwrap());
        let adaptive = case["adaptive"].as_str().map(floats);
        let prepared = RangePrepared::new(
            extent,
            model,
            floats("intensity.f32"),
            floats("range.f32"),
            case["strength"].as_f64().unwrap() as f32,
            case["radius"].as_u64().unwrap() as u32,
            adaptive,
        )
        .unwrap();
        let input = gpu
            .upload(
                "Native standalone bilateral input",
                &floats(case["input"].as_str().unwrap()),
            )
            .unwrap();
        let output = apply_range(&gpu, &input, &prepared, &mut Default::default()).unwrap();
        let bytes = gpu.readback(&output).unwrap();
        let actual: &[f32] = bytemuck::cast_slice(&bytes);
        let expected = floats(case["output"].as_str().unwrap());
        let maximum = actual
            .iter()
            .zip(&expected)
            .map(|(a, b)| (a - b).abs())
            .fold(0_f32, f32::max);
        eprintln!(
            "Standalone RGB range {extent:?}, adaptive {}: max {maximum}",
            case["adaptive"].is_string()
        );
        assert!(maximum < 0.0001);
    }
}

#[test]
#[ignore = "requires a working GPU adapter"]
fn tiled_and_fallback_rgb_range_match_scalar_oracle_and_overwrite_recycled_spare() {
    let gpu = crate::gpu::Gpu::new().unwrap().into_test_context();
    let model = [40.0, 45.0, 50.0, 0.02, 0.015, 0.025, 0.0, 0.0, 0.0];
    let intensity: Vec<f32> = (0..14385).map(|i| 0.5 + (i % 97) as f32 * 0.01).collect();
    let adaptive: Vec<f32> = (0..16384).map(|i| 0.75 + (i % 64) as f32 * 0.005).collect();
    let range: Vec<f32> = (0..2048).map(|i| (-(i as f32) / 320.0).exp()).collect();

    // Direct CPU oracle for standalone `apply_range` covering tiled (radius <= 8)
    // and untiled fallback (radius = 9), adaptive and non-adaptive, and bottom-edge truncation.
    let oracle_range = |pixels: &[f32],
                        extent: [u32; 2],
                        radius: i32,
                        strength: f32,
                        adaptive_opt: Option<&[f32]>|
     -> Vec<f32> {
        let (w, h) = (extent[0] as i32, extent[1] as i32);
        let mut out = vec![0.0_f32; pixels.len()];
        for y in 0..h {
            for x in 0..w {
                let idx = ((y * w + x) * 3) as usize;
                let center = [pixels[idx], pixels[idx + 1], pixels[idx + 2]];
                let mut variance = [0.0_f64; 3];
                for ch in 0..3 {
                    let v = f64::from(center[ch].max(0.0));
                    let poly = (model[ch + 6] * v + model[ch + 3]) * v + model[ch];
                    let ii = 14382 - center[ch].clamp(1.0, 14382.0).floor() as usize;
                    variance[ch] = poly.abs() * f64::from(intensity[ii]);
                }
                let mut s = f64::from(strength);
                if let Some(a) = adaptive_opt {
                    let b =
                        (f64::from(center[0]) + f64::from(center[1]) + f64::from(center[2])) * 0.33;
                    let lower = b.floor();
                    let ai = (lower + if b - lower >= 0.5 { 1.0 } else { 0.0 }).clamp(0.0, 16383.0)
                        as usize;
                    s *= f64::from(a[ai]);
                }
                let gain = variance.map(|v| s / v);
                let last_row = radius.min(h - 1 - y);
                let mut sum = [0.0_f64; 3];
                let mut total = 0.0_f64;
                for dy in -radius..=last_row {
                    let sy = (y + dy).clamp(0, h - 1);
                    for dx in -radius..=radius {
                        let sx = (x + dx).clamp(0, w - 1);
                        let j = ((sy * w + sx) * 3) as usize;
                        let sample = [pixels[j], pixels[j + 1], pixels[j + 2]];
                        let mut dist = 0.0_f64;
                        for ch in 0..3 {
                            let d = f64::from(sample[ch] - center[ch]);
                            dist += d * d * gain[ch];
                        }
                        let wi = (dist + 0.5).max(0.0) as usize;
                        let weight = if wi < 2048 { f64::from(range[wi]) } else { 0.0 };
                        for ch in 0..3 {
                            sum[ch] += weight * f64::from(sample[ch]);
                        }
                        total += weight;
                    }
                }
                for ch in 0..3 {
                    out[idx + ch] = if total > 0.0 {
                        (sum[ch] / total) as f32
                    } else {
                        center[ch]
                    };
                }
            }
        }
        out
    };

    for (extent, radius, use_adaptive) in [
        ([35_u32, 19_u32], 3_u32, false),
        ([35, 19], 8, true),
        ([35, 19], 9, false),
        ([1, 1], 4, true),
    ] {
        let pixels: Vec<f32> = (0..(extent[0] * extent[1]) as usize)
            .flat_map(|i| {
                let x = (i % extent[0] as usize) as f32;
                let y = (i / extent[0] as usize) as f32;
                [
                    600. + (x * 0.31).sin() * 250. + (y * 0.23).cos() * 120.,
                    800. + ((x + y) * 0.19).cos() * 200.,
                    500. + (x * 0.17 - y * 0.29).sin() * 180.,
                ]
            })
            .collect();
        let input = gpu.upload("Synthetic RGB range input", &pixels).unwrap();
        let prepared = RangePrepared::new(
            extent,
            model,
            intensity.clone(),
            range.clone(),
            12.0,
            radius,
            use_adaptive.then(|| adaptive.clone()),
        )
        .unwrap();
        let out = apply_range(&gpu, &input, &prepared, &mut Profile::default()).unwrap();
        let bytes = gpu.readback(&out).unwrap();
        let actual = bytemuck::cast_slice::<u8, f32>(&bytes);
        let expected = oracle_range(
            &pixels,
            extent,
            radius as i32,
            12.0,
            use_adaptive.then_some(adaptive.as_slice()),
        );
        let max_diff = actual
            .iter()
            .zip(&expected)
            .map(|(a, b)| (a - b).abs())
            .fold(0.0_f32, f32::max);
        assert!(
            max_diff < 0.01,
            "extent {extent:?} radius {radius} adaptive {use_adaptive}: max_diff {max_diff}"
        );
    }

    // Exercise full `apply` with checkerboard taps on a >= 1 MiB image and verify
    // recycled non-zero output_storage buffers match a fresh zeroed run bit-for-bit.
    let extent = [320_u32, 280_u32];
    let pixels: Vec<f32> = (0..(extent[0] * extent[1]) as usize)
        .flat_map(|i| {
            let x = (i % extent[0] as usize) as f32;
            let y = (i / extent[0] as usize) as f32;
            [
                700. + (x * 0.07).sin() * 200.,
                750. + (y * 0.05).cos() * 200.,
                650. + ((x - y) * 0.04).sin() * 150.,
            ]
        })
        .collect();
    let input = gpu.upload("Checkerboard prefilter input", &pixels).unwrap();
    let prepared = Prepared::new(
        extent,
        [1.1, 1.0, 1.2],
        model,
        [1., 0., 0., 0., 1., 0., 0., 0., 1.],
        intensity,
        range,
        10.0,
        6,
    )
    .unwrap()
    .with_checkerboard_taps();
    gpu.executor().drop_spare();
    let fresh = apply(&gpu, &input, &prepared, &mut Profile::default()).unwrap();
    let fresh_rgb = gpu.readback(&fresh.rgb).unwrap();

    let bytes = u64::from(extent[0]) * u64::from(extent[1]) * 12;
    let poison = gpu
        .upload(
            "poison prefilter spare",
            &vec![7777.0_f32; (bytes / 4) as usize],
        )
        .unwrap();
    let mut seed = gpu.output_storage("seed prefilter spare", bytes).unwrap();
    gpu.copy(&poison, seed.write(), bytes);
    drop(seed);

    let recycled = apply(&gpu, &input, &prepared, &mut Profile::default()).unwrap();
    let recycled_rgb = gpu.readback(&recycled.rgb).unwrap();
    assert_eq!(
        recycled_rgb, fresh_rgb,
        "output_storage reuse must be bit-identical to a fresh run"
    );
}
