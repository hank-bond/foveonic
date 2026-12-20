//! Checks blue-pattern geometry validation.
use super::*;
#[test]
fn rejects_partial_quarter_cells() {
    assert!(Prepared::new([65, 64], 1., 100.).is_err());
    assert!(Prepared::new([64, 64], 1., 100.).is_ok());
}

#[test]
#[ignore = "gpu"]
fn directional_pattern_repair_reuses_dirty_planes_and_preserves_input() {
    let gpu = crate::gpu::Gpu::new().unwrap().into_test_context();
    let device = gpu.executor();
    let _scope = device.reuse_scope();
    // The smallest (quarter-size) plane must exceed the 1 MiB recycling threshold.
    let extent = [1056, 1024];
    let count = (extent[0] * extent[1]) as usize;
    let values: Vec<f32> = (0..count)
        .map(|i| {
            if (i / extent[0] as usize).is_multiple_of(2) {
                2050.
            } else {
                1950.
            }
        })
        .collect();
    let input = gpu.upload("Striped blue samples", &values).unwrap();
    let node = Prepared::new(extent, 1., 100.).unwrap();
    let run = || {
        crate::graph::contract::run_for_test(
            device,
            "BluePattern",
            &node,
            extent,
            &[&input],
            &mut Default::default(),
        )
        .unwrap()
    };
    let expected = gpu.readback(run().buffer()).unwrap();
    let original = bytemuck::cast_slice::<_, u8>(&values);
    assert!(expected != original);
    device.drop_spare();
    let seed = gpu.upload("Dirty samples", &vec![f32::NAN; count]).unwrap();
    let mut planes = Vec::new();
    for divisor in [1, 1, 1, 2, 4, 4, 4] {
        let bytes = input.size() / divisor;
        let mut plane = gpu.output_storage("Dirty plane", bytes).unwrap();
        device.copy(&seed, plane.write(), bytes);
        planes.push(plane);
    }
    drop(planes);
    let before = device.activity();
    let result = run();
    let activity = device.activity().since(before);
    assert_eq!(activity.dispatches, 26);
    assert!(activity.reused_bytes >= input.size() * 4);
    assert_eq!(result.buffer().size(), input.size());
    assert!(gpu.readback(result.buffer()).unwrap() == expected);
    assert!(gpu.readback(&input).unwrap() == original);
}
