//! Checks blue-pattern geometry validation.
use super::*;
#[test]
fn rejects_partial_quarter_cells() {
    assert!(Prepared::new([65, 64], 1., 100.).is_err());
    assert!(Prepared::new([64, 64], 1., 100.).is_ok());
}
