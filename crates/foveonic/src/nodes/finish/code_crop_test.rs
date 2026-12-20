//! Checks crop and rotation validation, whole-cell copies and fixed-point region positions.
use super::*;
use crate::{gpu::Context, graph::contract::run_for_test};

#[test]
fn rejects_invalid_crop_and_rotation() {
    assert!(Prepared::new([13, 11], [0, 0, 14, 11], [13, 11], 0, false).is_err());
    assert!(Prepared::new([13, 11], [0, 0, 13, 11], [13, 11], 45, false).is_err());
}

#[test]
fn a_crop_of_whole_cells_copies_them_in_every_orientation() {
    // A reduced photograph is a rectangle of whole cells on its working grid.
    for angle in [0, 90, 180, 270] {
        let cells = [40, 30];
        let output = if angle == 90 || angle == 270 {
            [cells[1], cells[0]]
        } else {
            cells
        };
        let crop = Prepared::new([64, 48], [8, 8, 48, 38], output, angle, true).unwrap();
        assert_eq!(crop.params.row[2], 1, "nothing is interpolated");
        // Every step between output samples is exactly one cell.
        let steps = [
            crop.params.column[2] as i32,
            crop.params.column[3] as i32,
            crop.params.row[0] as i32,
            crop.params.row[1] as i32,
        ];
        assert!(steps.iter().all(|step| [0, 65536, -65536].contains(step)));
        assert_eq!(steps.iter().filter(|step| **step != 0).count(), 2);
    }
}

#[test]
fn regions_preserve_fixed_point_positions_and_kernel_for_every_orientation() {
    for angle in [0, 90, 180, 270] {
        let output = if angle == 90 || angle == 270 {
            [790, 992]
        } else {
            [992, 790]
        };
        let full = Prepared::new([1000, 800], [4, 6, 995, 795], output, angle, true).unwrap();
        let requested = [100, 100, 300, 250];
        let (region, bounds) = full.clone().region(requested, 64, 64).unwrap();
        assert_eq!(bounds[0] % 64, 0);
        assert_eq!(bounds[1] % 64, 0);
        assert_eq!(region.extent(), [200, 150]);
        assert_eq!(region.kernel, full.kernel);
        for [x, y] in [[0, 0], [100, 75], [199, 149]] {
            for (c, origin) in bounds[..2].iter().enumerate() {
                let coordinate = |p: &Prepared, x, y| {
                    i64::from(p.params.column[c] as i32)
                        + i64::from(x) * i64::from(p.params.column[c + 2] as i32)
                        + i64::from(y) * i64::from(p.params.row[c] as i32)
                };
                assert_eq!(
                    coordinate(&region, x, y) + i64::from(*origin) * FIXED_ONE as i64,
                    coordinate(&full, x + 100, y + 100)
                );
            }
        }
    }
}

fn render(crop: Prepared, pixels: &[[f32; 3]]) -> Vec<[f32; 3]> {
    let gpu = Context::test();
    let input = gpu.upload("crop input", pixels.as_flattened()).unwrap();
    let extent = crop.input_extent();
    let image = run_for_test(
        gpu.executor(),
        "CodeCrop",
        &Arc::new(crop),
        extent,
        &[&input],
        &mut Default::default(),
    )
    .unwrap();
    let data = gpu.readback(image.buffer()).unwrap();
    bytemuck::cast_slice(&data).to_vec()
}

#[test]
#[ignore = "gpu"]
fn quarter_turns_write_the_entire_destination() {
    let pixels: Vec<_> = (1..=29 * 12).map(|v| [v as f32, 3., 5.]).collect();
    for angle in [90, 270] {
        let crop = Prepared::new([29, 12], [2, 1, 27, 10], [9, 25], angle, true).unwrap();
        let output = render(crop, &pixels);
        assert_eq!(output.len(), 9 * 25);
        for y in 0..25 {
            for x in 0..9 {
                let (sx, sy) = if angle == 90 {
                    (2 + y, 9 - x)
                } else {
                    (26 - y, 1 + x)
                };
                assert_eq!(
                    output[y * 9 + x],
                    pixels[sy * 29 + sx],
                    "{angle} at {x},{y}"
                );
            }
        }
    }
}

#[test]
#[ignore = "gpu"]
fn interpolated_region_matches_the_rotated_whole_image() {
    let pixels: Vec<_> = (0..71 * 43)
        .map(|v| [v as f32, (v % 19) as f32, 123.])
        .collect();
    let full = Prepared::new([71, 43], [3, 4, 67, 39], [39, 73], 90, true).unwrap();
    let rect = [10, 13, 25, 48];
    let (region, bounds) = full.clone().region(rect, 4, 2).unwrap();
    let extract = |source: &[[f32; 3]], stride, rect: [u32; 4]| {
        let [left, top, right, bottom] = rect.map(|v| v as usize);
        source
            .chunks_exact(stride)
            .skip(top)
            .take(bottom - top)
            .flat_map(|row| &row[left..right])
            .copied()
            .collect::<Vec<_>>()
    };
    let subset = extract(&pixels, 71, bounds);
    let whole = render(full, &pixels);
    let actual = render(region, &subset);
    let expected = extract(&whole, 39, rect);
    assert_eq!(actual.len(), expected.len());
    for (i, (a, b)) in actual.iter().zip(&expected).enumerate() {
        assert_eq!(a[2], 123., "constant channel at region pixel {i}");
        assert_eq!(a, b, "region pixel {i}");
    }
}

#[test]
#[ignore = "gpu"]
fn rejects_transposed_and_short_sources() {
    use crate::graph::contract::run_for_test_with_grids;
    let gpu = Context::test();
    let source = [16, 8];
    let crop = Arc::new(Prepared::new(source, [0, 0, 16, 8], [8, 16], 90, true).unwrap());
    for (planned, actual, len) in [
        ([8, 16], source, 128),
        (source, [8, 16], 128),
        (source, source, 127),
    ] {
        let input = gpu.upload("crop input", &vec![1f32; len * 3]).unwrap();
        let result = run_for_test_with_grids(
            gpu.executor(),
            "CodeCrop",
            &crop,
            planned,
            &[(&input, actual)],
            &mut Default::default(),
        );
        let error = result
            .err()
            .expect("accepted invalid crop input")
            .to_string();
        let reason = if planned == source {
            "input 0"
        } else {
            "prepared for"
        };
        assert!(error.contains(reason), "{error}");
    }
}

#[test]
fn mapping_and_shared_kernel_keep_their_cache_identity() {
    use crate::graph::contract::NodeIdentity;
    use crate::recipe::{Key, RetainedBytes};
    let crop = Arc::new(Prepared::new([32, 24], [4, 4, 29, 21], [18, 26], 90, true).unwrap());
    let key = Key::pod(&crop.params).join(crop.kernel.key());
    let mut retained = RetainedBytes::default();
    key.account(&mut retained);
    let before = retained.bytes();
    assert_eq!(
        retained.payload_bytes(),
        std::mem::size_of::<Params>() + std::mem::size_of_val(&*crop.kernel)
    );
    let op = crate::graph::Operation::CodeCrop(crop.clone());
    assert_eq!(op.key("crop.rgb"), key);
    assert_eq!(crop.account_node(&mut retained), Some(()));
    assert_eq!(crop.account_node(&mut retained), Some(()));
    assert_eq!(retained.bytes(), before + std::mem::size_of::<Prepared>());
}
