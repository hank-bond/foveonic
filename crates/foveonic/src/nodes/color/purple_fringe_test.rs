//! Checks purple-fringe active bounds and control validation.

use super::*;

const IDENTITY: [f64; 9] = [1., 0., 0., 0., 1., 0., 0., 0., 1.];

#[test]
fn excludes_uninitialized_odd_axis_tails_and_invalid_controls() {
    assert!(Prepared::new([19, 17], [1, 1, 18, 15], [1.; 3], IDENTITY).is_ok());
    assert!(Prepared::new([19, 17], [1, 1, 19, 15], [1.; 3], IDENTITY).is_err());
    assert!(Prepared::new([19, 17], [1, 1, 18, 16], [1.; 3], IDENTITY).is_err());
    assert!(Prepared::new([18, 16], [1, 1, 17, 14], [0.; 3], IDENTITY).is_err());
    let p = Prepared::new([18, 16], [1, 1, 17, 14], [1.; 3], IDENTITY).unwrap();
    assert_eq!(p.extent(), [18, 16]);
    let _ = p.key();
    assert_eq!(spatial(19).len(), 18);
}
