//! Checks ordered blue averaging, immutable inputs and logical image bounds.

use super::*;

#[test]
fn rejects_empty_and_overflowing_geometry() {
    for extent in [[0, 1], [1, 0], [u32::MAX, 1], [65536, 65536]] {
        assert!(Params::new(extent).is_err());
    }
    assert!(Params::new([3, 5]).is_ok());
}
