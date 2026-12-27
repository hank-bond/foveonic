//! Compares ordered GPU camera repair to recorded mask/order fixtures and regresses the leaf defect block.

use crate::gpu::shader::sensor::repair as shader;
use crate::gpu::Binding::{Read, Write};
use crate::{
    gpu::Context,
    source::{Matrix, MatrixEncoding, Metadata},
};

fn metadata(width: usize, height: usize, records: &[Vec<f64>]) -> Metadata {
    Metadata::synthetic(
        crate::source::ProcessingFamily::Merrill,
        [width as u32, height as u32],
        Default::default(),
    )
    .calibrated(crate::source::Calibration {
        matrices: [(
            "BadPixelsF20".into(),
            Matrix {
                encoding: MatrixEncoding::Uint16,
                representation: "u16",
                dimensions: vec![3, records.len()],
                values: records.iter().flatten().copied().collect(),
            },
        )]
        .into(),
        ..Default::default()
    })
}

#[test]
fn preparation_preserves_duplicate_order_masks_and_validates_records() {
    let mut m = metadata(
        8,
        8,
        &[
            vec![3., 3., 0x43ff as f64],
            vec![3., 4., 0x4397 as f64],
            vec![3., 3., 0x13a0 as f64],
            vec![4., 4., 0x41ff as f64],
        ],
    );
    let p = super::selected_records(&m, 2).unwrap();
    assert_eq!(p.records, [[27, 0x43ff], [28, 0x4397], [27, 0x13a0]]);
    assert_eq!(p.params, [8, 8, 3, 0]);
    m.calibration
        .matrices
        .get_mut("BadPixelsF20")
        .unwrap()
        .values[1] = 8.;
    assert!(super::selected_records(&m, 2).is_err());
    m.calibration
        .matrices
        .get_mut("BadPixelsF20")
        .unwrap()
        .values[1] = 3.5;
    assert!(super::selected_records(&m, 2).is_err());
    assert!(super::selected_records(&metadata(2, 8, &[]), 0).is_err());
    assert!(super::selected_records(&metadata(8, 8, &[]), 0)
        .unwrap()
        .records
        .is_empty());
}

#[test]
#[ignore = "gpu"]
fn gpu_camera_repair_keeps_masks_order_borders_and_sentinels() {
    let f = crate::test_fixtures::fixture!("ordered-repair.json");
    let w = f["width"].as_u64().unwrap() as usize;
    let h = f["height"].as_u64().unwrap() as usize;
    let records: Vec<Vec<f64>> = f["records"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| {
            r.as_array()
                .unwrap()
                .iter()
                .map(|v| v.as_f64().unwrap())
                .collect()
        })
        .collect();
    let input: Vec<f32> = f["input"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_f64().unwrap() as f32)
        .collect();
    let gpu = Context::test();
    let mut recorded = Vec::new();
    for (reverse, key) in [(false, "output"), (true, "reverse_output")] {
        let mut selected = records.clone();
        if reverse {
            selected.reverse();
        }
        let p = super::selected_records(&metadata(w, h, &selected), 2).unwrap();
        // The gain 1 output is recorded; other gains must scale it.
        for gain in [1., 0., 1.3] {
            let values: Vec<_> = input.iter().map(|v| v * gain).collect();
            let source = gpu.upload("Immutable repair fixture", &values).unwrap();
            let mut output = gpu
                .storage("Ordered repair output", (values.len() * 4) as u64)
                .unwrap();
            gpu.copy(&source, output.write(), source.size());
            let rec = gpu.upload("Ordered camera records", &p.records).unwrap();
            let uniform = gpu.uniform(&p.params).unwrap();
            gpu.dispatch(
                shader::MAIN,
                &mut [
                    (1, Read(&rec)),
                    (2, Read(&uniform)),
                    (3, Write(output.write())),
                ],
                [1, 1],
            );
            let result = bytemuck::cast_slice::<u8, f32>(&gpu.readback(&output).unwrap()).to_vec();
            if !crate::test_fixtures::updating() {
                let expected: Vec<_> = f[key]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|v| v.as_f64().unwrap() * f64::from(gain))
                    .collect();
                crate::test_fixtures::assert_near(
                    &format!("{key} gain {gain} sample"),
                    &result,
                    &serde_json::json!(expected),
                    0.003,
                );
            } else if gain == 1. {
                recorded.push((key, result));
            }
            assert_eq!(
                gpu.readback(&source).unwrap(),
                bytemuck::cast_slice::<f32, u8>(&values)
            );
        }
    }
    if crate::test_fixtures::updating() {
        crate::test_fixtures::update("ordered-repair.json", |f| {
            for (key, result) in &recorded {
                f[*key] = serde_json::json!(result);
            }
        });
    }
}

#[test]
#[ignore = "gpu originals"]
fn leaf_camera_record_block_is_repaired_before_despeckle_with_independent_artifacts() {
    use crate::{
        inspection::Content,
        profile::Profile,
        render::{Engine, RenderRequest},
        source::Source,
    };
    let path = crate::test_originals().join("glossy-leaves-and-buds.x3f");
    let source = Source::open(path).unwrap();
    let gpu = Context::test();
    let engine = Engine::from_device(
        gpu.executor().device.clone(),
        gpu.executor().queue.clone(),
        gpu.executor().adapter_name.clone(),
    )
    .unwrap();
    let settings = RenderRequest::new("Sunlight", "Standard");
    assert_eq!(
        settings
            .recipe
            .repair
            .unwrap()
            .resolve(&source.metadata)
            .unwrap(),
        2
    );
    let artifacts = engine
        .render_artifacts(
            &source,
            &settings,
            &["calibration.layers", "repair.layers", "despeckle.layers"],
            &mut Profile::default(),
        )
        .unwrap();
    let samples: Vec<_> = artifacts
        .iter()
        .map(|a| {
            let Content::Image(i) = &a.content else {
                panic!()
            };
            let bytes = gpu.readback(i.buffer()).unwrap();
            bytemuck::cast_slice::<u8, f32>(&bytes).to_vec()
        })
        .collect();
    for (x, y) in [(2800, 1589), (2801, 1589), (2800, 1590), (2801, 1590)] {
        let p = (y * source.metadata.width() + x) * 3;
        assert!(
            samples[1][p] < samples[0][p] * 0.7,
            "({x},{y}): {} -> {}",
            samples[0][p],
            samples[1][p]
        );
        assert!(
            (samples[1][p] - 320.).abs() < 35.,
            "({x},{y}): {}",
            samples[1][p]
        );
        assert_eq!(&samples[0][p + 1..p + 3], &samples[1][p + 1..p + 3]);
        assert_eq!(&samples[1][p..p + 3], &samples[2][p..p + 3]);
    }
    let mut off = settings.clone();
    off.recipe.repair = None;
    off.recipe.despeckle = false;
    let again = engine
        .render_artifacts(
            &source,
            &off,
            &["calibration.layers"],
            &mut Profile::default(),
        )
        .unwrap();
    let Content::Image(i) = &again[0].content else {
        panic!()
    };
    assert_eq!(
        gpu.readback(i.buffer()).unwrap(),
        bytemuck::cast_slice::<f32, u8>(&samples[0])
    );
    let Content::Image(retained) = &artifacts[1].content else {
        panic!()
    };
    assert_eq!(
        gpu.readback(retained.buffer()).unwrap(),
        bytemuck::cast_slice::<f32, u8>(&samples[1])
    );
}
