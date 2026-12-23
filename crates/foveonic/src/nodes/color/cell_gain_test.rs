//! Checks spatial gain layout identities and cache keys.

use super::*;

#[test]
fn pixel_gains_are_distinct_and_cell_gains_keep_the_established_key() {
    let grid = || Grid {
        extent: [2, 2],
        values: vec![1., 2., 3., 4.],
    };
    let cells = Arc::new(Prepared::new([8, 8], grid()).unwrap());
    let pixels = Prepared::pixels([4, 4], grid()).unwrap();
    let established = Key::pod(&cells.shape)
        .with(&cells.spacing)
        .slice(&cells.grid)
        .slice(&cells.rows)
        .slice(&cells.segments);
    assert!(cells.key() == established);
    assert!(cells.key() != pixels.key());

    let mut bytes = RetainedBytes::default();
    cells.account_node(&mut bytes).unwrap();
    let tables = 4 * size_of::<f32>() + 5 * size_of::<[u32; 4]>();
    assert_eq!(bytes.payload_bytes(), tables);
    cells.key().account(&mut bytes);
    assert_eq!(
        bytes.payload_bytes(),
        tables + size_of_val(&cells.shape) + size_of_val(&cells.spacing)
    );
}

#[test]
fn identity_gains_need_no_scratch_on_either_grid() {
    let extent = [34, 26];
    for prepare in [Prepared::new, Prepared::pixels] {
        let grid = Grid {
            extent: [4, 2],
            values: vec![1.; 8],
        };
        let node = Arc::new(prepare(extent, grid).unwrap());
        let outputs = crate::graph::contract::test_outputs(&node, extent);
        assert_eq!(
            node.declared_scratch_bytes(extent, &[true], &outputs),
            Some(0)
        );
    }
}

#[test]
#[ignore = "gpu"]
fn uneven_knot_intervals_write_every_cell_and_pixel() {
    let gpu = crate::gpu::Context::test();
    let grid = || Grid {
        extent: [4, 2],
        values: vec![2.; 8],
    };
    for prepared in [
        Prepared::new([34, 26], grid()).unwrap(),
        Prepared::pixels([17, 13], grid()).unwrap(),
    ] {
        let [w, h] = prepared.extent;
        let samples: Vec<_> = (1..=w * h).map(|v| v as f32).collect();
        let input = gpu.upload("Blue samples", &samples).unwrap();
        let output = crate::graph::contract::check_allocation(
            gpu.executor(),
            "CellGain",
            &Arc::new(prepared),
            [w, h],
            &[(&input, [w, h])],
            &[true],
        );
        let expected: Vec<_> = samples.iter().map(|v| v * 2.).collect();
        assert_eq!(
            gpu.readback(output.buffer()).unwrap(),
            bytemuck::cast_slice::<f32, u8>(&expected)
        );
    }
}
