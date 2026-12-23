//! Checks direct root conversion and signed detail at crop and high-pass boundaries.
use super::*;
use crate::graph::contract::{check_allocation, run_for_test};
use crate::test_fixtures::{self, fixture};
use crate::{gpu::Context, profile::Profile};

#[test]
fn rejects_invalid_detail_geometry() {
    assert!(Prepared::new([8, 8], [0, 0, 9, 8], 0.001, 200, 1.).is_err());
    assert!(Prepared::new([8, 8], [0, 0, 8, 8], 0.001, 200, 0.).is_err());
}

#[test]
#[ignore = "gpu"]
fn gpu_root_and_detail_keep_direct_crop_output() {
    let f = fixture!("root-detail.json");
    let input: Vec<f32> = f["input"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_i64().unwrap() as f32)
        .collect();
    let crop = std::array::from_fn(|i| f["crop"][i].as_u64().unwrap() as u32);
    let extent = [
        f["width"].as_u64().unwrap() as u32,
        f["height"].as_u64().unwrap() as u32,
    ];
    let p = Prepared::new(extent, crop, 0.001, 200, f["scale"].as_f64().unwrap()).unwrap();
    let gpu = Context::test();
    let source = gpu.upload("Direct crop fixture", &input).unwrap();
    let (rgb, detail) = run_for_test(
        gpu.executor(),
        "RootDetail",
        &p,
        extent,
        &[&source],
        &mut Profile::default(),
    )
    .unwrap();
    let outputs = [
        ("rgb", rgb.as_ref().unwrap().buffer(), 3),
        ("detail", detail.as_ref().unwrap().buffer(), 1),
    ]
    .map(|(name, buffer, channels)| {
        let bytes = gpu.readback(buffer).unwrap();
        let actual = bytemuck::cast_slice::<u8, f32>(&bytes);
        let mut cropped = Vec::new();
        for y in crop[1]..crop[3] {
            for x in crop[0]..crop[2] {
                let at = ((y * extent[0] + x) * channels) as usize;
                cropped.extend_from_slice(&actual[at..at + channels as usize]);
            }
        }
        (name, cropped)
    });
    assert_eq!(
        gpu.readback(&source).unwrap(),
        bytemuck::cast_slice::<f32, u8>(&input)
    );
    if test_fixtures::updating() {
        return test_fixtures::update("root-detail.json", |f| {
            for (name, cropped) in &outputs {
                f[*name] = serde_json::json!(cropped);
            }
        });
    }
    for (name, cropped) in &outputs {
        test_fixtures::assert_near(name, cropped, &f[*name], 0.);
    }
}

#[test]
#[ignore = "gpu"]
fn gpu_detail_axis_order_keeps_quarter_turn_output() {
    let fixture = fixture!("root-detail-rotated.json");
    let gpu = Context::test();
    let mut outputs = Vec::new();
    for f in fixture["cases"].as_array().unwrap() {
        let input: Vec<f32> = f["input"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_i64().unwrap() as f32)
            .collect();
        let crop = std::array::from_fn(|i| f["crop"][i].as_u64().unwrap() as u32);
        let extent = [
            f["width"].as_u64().unwrap() as u32,
            f["height"].as_u64().unwrap() as u32,
        ];
        let angle = f["angle"].as_u64().unwrap();
        let p = Prepared::new(extent, crop, 0.001, 200, f["scale"].as_f64().unwrap()).unwrap();
        let p = if matches!(angle, 90 | 270) {
            p.with_horizontal_first()
        } else {
            p
        };
        let source = gpu.upload("Rotated detail fixture", &input).unwrap();
        let (rgb, detail) = run_for_test(
            gpu.executor(),
            "RootDetail",
            &p,
            extent,
            &[&source],
            &mut Profile::default(),
        )
        .unwrap();
        let [width, height] = if matches!(angle, 90 | 270) {
            [crop[3] - crop[1], crop[2] - crop[0]]
        } else {
            [crop[2] - crop[0], crop[3] - crop[1]]
        };
        for (name, buffer, channels) in [
            ("rgb", rgb.as_ref().unwrap().buffer(), 3),
            ("detail", detail.as_ref().unwrap().buffer(), 1),
        ] {
            let bytes = gpu.readback(buffer).unwrap();
            let actual = bytemuck::cast_slice::<u8, f32>(&bytes);
            let mut rotated = Vec::new();
            for y in 0..height {
                for x in 0..width {
                    let [sx, sy] = match angle {
                        0 => [crop[0] + x, crop[1] + y],
                        90 => [crop[0] + y, crop[3] - 1 - x],
                        180 => [crop[2] - 1 - x, crop[3] - 1 - y],
                        270 => [crop[2] - 1 - y, crop[1] + x],
                        _ => unreachable!(),
                    };
                    let at = ((sy * extent[0] + sx) * channels) as usize;
                    rotated.extend_from_slice(&actual[at..at + channels as usize]);
                }
            }
            if !test_fixtures::updating() {
                test_fixtures::assert_near(&format!("{name} {angle}deg"), &rotated, &f[name], 0.);
            }
            outputs.push((name, rotated));
        }
    }
    if test_fixtures::updating() {
        test_fixtures::update("root-detail-rotated.json", |f| {
            let cases = f["cases"].as_array_mut().unwrap();
            for (case, pair) in cases.iter_mut().zip(outputs.as_chunks::<2>().0) {
                for (name, rotated) in pair {
                    case[*name] = serde_json::json!(rotated);
                }
            }
        });
    }
}

#[test]
#[ignore = "gpu"]
fn root_and_detail_allocate_only_the_requested_work() {
    let gpu = Context::test();
    let device = gpu.executor();
    // An odd grid with a scalar plane large enough for the recycler.
    let extent = [529, 501];
    let [width, height] = extent;
    let pixels: Vec<_> = (0..width * height * 3)
        .map(|i| ((i * 13) % 1500) as f32 - 40.)
        .collect();
    let source = gpu.upload("Root detail input", &pixels).unwrap();
    let crop = [2, 1, width - 2, height - 2];
    let node = Prepared::new(extent, crop, 0.001, 200, 1.).unwrap();
    let run = |requested: [bool; 2], dispatches| {
        let before = device.activity();
        let (rgb, detail) = check_allocation(
            device,
            "RootDetail",
            &node,
            extent,
            &[(&source, extent)],
            &requested,
        );
        let work = device.activity().since(before);
        assert_eq!(work.dispatches, dispatches);
        assert_eq!([rgb.is_some(), detail.is_some()], requested);
        (
            rgb.map(|image| gpu.readback(image.buffer()).unwrap()),
            detail.map(|image| gpu.readback(image.buffer()).unwrap()),
            work.reused_bytes,
        )
    };
    let (rgb, detail, _) = run([true, true], 3);
    assert!(run([true, false], 1).0 == rgb);

    device.drop_spare();
    let _reuse = device.reuse_scope();
    let plane_bytes = source.size() / 3;
    let mut dirty = gpu
        .output_storage("Dirty detail plane", plane_bytes)
        .unwrap();
    gpu.copy(&source, dirty.write(), plane_bytes);
    drop(dirty);
    let (_, single, reused) = run([false, true], 3);
    assert!(reused >= plane_bytes);
    assert!(single == detail);
    let detail = single.unwrap();
    for (i, &value) in bytemuck::cast_slice::<u8, f32>(&detail).iter().enumerate() {
        let x = i as u32 % width;
        let y = i as u32 / width;
        if !(crop[0]..crop[2]).contains(&x) || !(crop[1]..crop[3]).contains(&y) {
            assert_eq!(value, 0., "outside crop at ({x}, {y})");
        }
    }
}

#[test]
fn preview_detail_preserves_filter_variance_in_native_pixels() {
    for divisor in [1, 4, 8] {
        let d = f64::from(divisor);
        let prepared = Prepared::new([32, 24], [0, 0, 32, 24], 0.001, 200, 1. / (d * d)).unwrap();
        let [center, near, far, _] = prepared.params.weights;
        assert_eq!(center + 2 * (near + far), 4096);
        let working_variance = f64::from(2 * (near + 4 * far)) / 4096.;
        assert!((working_variance * d * d - 1.).abs() < 0.04);
    }
}

#[test]
fn table_values_determine_identity_and_allocations_determine_retained_bytes() {
    use crate::{graph::Operation, recipe::RetainedBytes};

    let prepare = || Prepared::new([64, 64], [0, 0, 64, 64], 0.5, 1000, 1.).unwrap();
    let prepared = prepare();
    let copy = prepared.clone();
    let rebuilt = prepare();
    let bytes = prepared.tables.retained_bytes();
    let mut retained = RetainedBytes::default();
    prepared.visit(&mut retained);
    copy.visit(&mut retained);
    assert_eq!(retained.bytes(), bytes);
    rebuilt.visit(&mut retained);
    assert_eq!(retained.bytes(), 2 * bytes);

    let key = |p| Operation::RootDetail(p).key("root.rgb");
    let original = key(prepared);
    assert_eq!(original, key(rebuilt));
    let mut tables = copy.tables.to_vec();
    tables[55] += 1;
    assert_ne!(
        original,
        key(Prepared {
            tables: tables.into(),
            ..copy
        })
    );
}
