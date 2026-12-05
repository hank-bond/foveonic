//! Checks bounded residual gain and signed-detail controls.
use super::*;

#[test]
#[ignore = "requires GPU"]
fn residual_rgb_reuses_owned_storage_and_matches_shared_path() {
    let gpu = crate::gpu::Gpu::new().unwrap().into_test_context();
    let extent = [17, 13];
    let samples: Vec<[f32; 3]> = (0..221)
        .map(|i| [i as f32 * 17., 65500. - i as f32, 2.])
        .collect();
    let gains: Vec<f32> = (0..221).map(|i| 0.45 + i as f32 * 0.005).collect();
    let retained = gpu.upload("Retained reconstruction", &samples).unwrap();
    let owned = gpu.upload("Owned reconstruction", &samples).unwrap();
    let identity = owned.identity().0;
    let residual = gpu.upload("Residual gain", &gains).unwrap();
    let params = Params::new(extent, 1., 16., 0, 1.6, 0.7).unwrap();
    let mut profile = Profile::default();
    let updated = rgb(&gpu, owned, &residual, &params, &mut profile).unwrap();
    let shared = rgb(&gpu, retained.clone(), &residual, &params, &mut profile).unwrap();
    assert_eq!(updated.identity().0, identity);
    assert_eq!(
        gpu.readback(&updated).unwrap(),
        gpu.readback(&shared).unwrap()
    );
    assert_eq!(
        gpu.readback(&retained).unwrap(),
        bytemuck::cast_slice::<_, u8>(&samples)
    );
}

pub(crate) fn both(
    gpu: &Context,
    input: &ReadGuard,
    residual: &ReadGuard,
    mask: &ReadGuard,
    params: &Params,
    profile: &mut Profile,
) -> Result<(ReadGuard, ReadGuard)> {
    Ok((
        rgb(gpu, input.clone(), residual, params, profile)?,
        detail(gpu, input, residual, mask, params, profile)?,
    ))
}
// Float32 word selected by the ordinary unit-scale residual LUT.
const SELECTED_ADAPTIVE: f32 = 1.600_000_1;
#[test]
fn rejects_invalid_scale() {
    assert!(Params::new([8, 8], 0., 16., 0, 1.6, 0.).is_err());
}
#[test]
#[ignore = "requires BLUE_GUIDED_REFERENCE and GPU"]
fn independent_sharp_and_gain_fixtures_match() {
    let directory = std::path::PathBuf::from(std::env::var_os("BLUE_GUIDED_REFERENCE").unwrap());
    let cases: serde_json::Value =
        serde_json::from_slice(&std::fs::read(directory.join("finish-cases.json")).unwrap())
            .unwrap();
    let gpu = crate::gpu::Gpu::new().unwrap().into_test_context();
    for case in cases.as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let mode = case["mode"].as_u64().unwrap() as u32;
        let read = |key: &str| -> Vec<f32> {
            std::fs::read(directory.join(format!("{name}-{key}.f32")))
                .unwrap()
                .as_chunks::<4>()
                .0
                .iter()
                .map(|v| f32::from_le_bytes(*v))
                .collect()
        };
        let rgb = gpu.upload("Residual RGB", &read("rgb-input")).unwrap();
        let residual = gpu
            .upload("Residual gains", &read("residual-input"))
            .unwrap();
        let mask = gpu
            .upload(
                "Saturation mask",
                &read("mask")
                    .into_iter()
                    .map(|v| v as u32)
                    .collect::<Vec<_>>(),
            )
            .unwrap();
        let (rgb_output, detail_output) = both(
            &gpu,
            &rgb,
            &residual,
            &mask,
            &Params::new([32, 24], 1., 16., mode, SELECTED_ADAPTIVE, 0.7).unwrap(),
            &mut Profile::default(),
        )
        .unwrap();
        for (key, buffer) in [("rgb-output", rgb_output), ("detail-output", detail_output)] {
            let bytes = gpu.readback(&buffer).unwrap();
            let actual = bytemuck::cast_slice::<u8, f32>(&bytes);
            let expected = read(key);
            let bad: Vec<_> = actual
                .iter()
                .zip(&expected)
                .enumerate()
                .filter(|(_, (a, b))| a != b)
                .map(|(i, (a, b))| (i, *a, *b))
                .take(12)
                .collect();
            assert!(bad.is_empty(), "{name}/{key}: {bad:?}");
        }
    }
}
#[test]
#[ignore = "requires STAGE2B_NATIVE_BOUNDARY with apply_inputs and GPU"]
fn full_actual_residual_inputs_match_rgb_and_detail() {
    let directory = std::path::PathBuf::from(std::env::var_os("STAGE2B_NATIVE_BOUNDARY").unwrap());
    let raw = |n: &str| std::fs::read(directory.join(n)).unwrap();
    let input = raw("apply-rgb.bin");
    let input = input
        .as_chunks::<2>()
        .0
        .iter()
        .map(|v| f32::from(u16::from_le_bytes(*v)))
        .collect::<Vec<_>>();
    let gain = raw("apply-residual.bin");
    let gain = bytemuck::cast_slice::<u8, f32>(&gain);
    let mask = raw("apply-mask.bin")
        .into_iter()
        .map(u32::from)
        .collect::<Vec<_>>();
    let table = raw("apply-adaptive.f32");
    let adaptive = f32::from_le_bytes(table[..4].try_into().unwrap());
    assert!(table
        .as_chunks::<4>()
        .0
        .iter()
        .all(|v| f32::from_le_bytes(*v) == adaptive));
    let data = raw("apply-data.bin");
    let field = |o| f32::from_le_bytes(data[o..o + 4].try_into().unwrap());
    let parameters = raw("parameters-entry.bin");
    let sharp_threshold = f32::from_le_bytes(parameters[0xf0..0xf4].try_into().unwrap());
    let gpu = crate::gpu::Gpu::new().unwrap().into_test_context();
    let mut profile = Profile::new(crate::profile::Mode::Gpu);
    let (rgb_output, detail_output) = both(
        &gpu,
        &gpu.upload("Native reconstructed RGB", &input).unwrap(),
        &gpu.upload("Native residual gains", gain).unwrap(),
        &gpu.upload("Native saturation mask", &mask).unwrap(),
        &Params::new(
            [5888, 3672],
            field(0x38),
            sharp_threshold,
            0,
            adaptive,
            field(0x28),
        )
        .unwrap(),
        &mut profile,
    )
    .unwrap();
    for (name, buffer, signed, channels) in [
        ("output-rgb.u16", rgb_output, false, 3usize),
        ("output-detail.i16", detail_output, true, 1),
    ] {
        let b = gpu.readback(&buffer).unwrap();
        let actual = bytemuck::cast_slice::<u8, f32>(&b);
        let expected = raw(name);
        let words = expected.as_chunks::<2>().0;
        let mut changed = 0;
        let mut max = 0_f32;
        let mut first = vec![];
        for y in 28..=3643 {
            for x in 216..=5639 {
                for c in 0..channels {
                    let i = (y * 5888 + x) * channels + c;
                    let value = if signed {
                        f32::from(i16::from_le_bytes(words[i]))
                    } else {
                        f32::from(u16::from_le_bytes(words[i]))
                    };
                    let error = (actual[i] - value).abs();
                    if error != 0. {
                        changed += 1;
                        if first.len() < 12 {
                            first.push((x, y, c, actual[i], value));
                        }
                    }
                    max = max.max(error);
                }
            }
        }
        eprintln!(
            "{name}: changed{changed} max{max} {first:?}; {:?}",
            profile.gpu
        );
        assert_eq!(changed, 0);
    }
}
