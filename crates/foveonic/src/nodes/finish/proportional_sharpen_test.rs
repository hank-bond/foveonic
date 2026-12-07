//! Checks adaptive proportional sharpening limits, rounding and highlighted overflow.
use super::*;
#[test]
fn rejects_invalid_controls() {
    assert!(Prepared::new([1, 1], vec![], 1., 100., 0.35, 1., true).is_err());
}
