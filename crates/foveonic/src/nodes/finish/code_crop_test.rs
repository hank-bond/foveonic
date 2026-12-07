//! Checks crop and rotation validation, whole-cell copies and fixed-point region positions.
use super::*;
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
