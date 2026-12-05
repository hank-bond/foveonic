//! Checks triangular RGB pyramid geometry and independent native pixels.

use super::*;

#[test]
fn rejects_empty_levels_and_keeps_explicit_ratio_geometry() {
    assert!(Prepared::new([1, 4], Ratio::Half).is_err());
    assert!(Prepared::new([0, 4], Ratio::Double).is_err());
    assert_eq!(
        Prepared::new([33, 35], Ratio::Half)
            .unwrap()
            .output_extent(),
        [16, 17]
    );
    assert_eq!(
        Prepared::new([33, 35], Ratio::Double)
            .unwrap()
            .output_extent(),
        [66, 70]
    );
}

#[test]
#[ignore = "requires a working GPU adapter"]
fn half_sampling_preserves_constants_and_filters_alternating_pixels() {
    let gpu = Context::test();
    let pixels: Vec<f32> = (0..8)
        .flat_map(|_| (0..8).flat_map(|x| [7., if x % 2 == 0 { 0. } else { 16. }, -3.]))
        .collect();
    let input = gpu.upload("Alternating RGB", &pixels).unwrap();
    let prepared = Prepared::new([8, 8], Ratio::Half).unwrap();
    let output = apply(&gpu, &input, &prepared, &mut Profile::default()).unwrap();
    let bytes = gpu.readback(&output).unwrap();
    let actual = bytemuck::cast_slice::<u8, f32>(&bytes);
    for y in 0..4 {
        for x in 1..3 {
            assert_eq!(&actual[(y * 4 + x) * 3..(y * 4 + x + 1) * 3], [7., 8., -3.]);
        }
    }
}

#[test]
#[ignore = "requires PYRAMID_REFERENCE native fixtures and a GPU"]
fn native_separable_images_match() {
    let directory = std::path::PathBuf::from(std::env::var_os("PYRAMID_REFERENCE").unwrap());
    let records: serde_json::Value =
        serde_json::from_slice(&std::fs::read(directory.join("cases.json")).unwrap()).unwrap();
    let gpu = crate::gpu::Gpu::new().unwrap().into_test_context();
    for record in records.as_array().unwrap() {
        let name = record["name"].as_str().unwrap();
        let extent = [
            record["width"].as_u64().unwrap() as u32,
            record["height"].as_u64().unwrap() as u32,
        ];
        let ratio = if record["scale"].as_f64().unwrap() < 1. {
            Ratio::Half
        } else {
            Ratio::Double
        };
        let prepared = Prepared::new(extent, ratio).unwrap();
        let input = gpu
            .upload(
                "Native RGB input",
                &std::fs::read(directory.join(format!("{name}-input.f32"))).unwrap(),
            )
            .unwrap();
        let result = apply(&gpu, &input, &prepared, &mut Profile::default()).unwrap();
        let actual = gpu.readback(&result).unwrap();
        let expected = std::fs::read(directory.join(format!("{name}-output.f32"))).unwrap();
        assert_eq!(actual, expected, "{name}");
    }
}

#[test]
fn doubling_can_restore_the_dropped_edge_of_an_odd_grid() {
    let half = Prepared::new([33, 35], Ratio::Half).unwrap();
    let restored = Prepared::double_to(half.output_extent(), [33, 35]).unwrap();
    assert_eq!(restored.extent(), [16, 17]);
    assert_eq!(restored.output_extent(), [33, 35]);
    assert!(Prepared::double_to([16, 17], [34, 35]).is_err());
    assert!(Prepared::double_to([16, 17], [31, 35]).is_err());
}
