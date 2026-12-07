//! Checks byte-mask doubling geometry validation.
use super::*;
#[test]
fn rejects_empty_geometry() {
    assert!(Params::new([0, 1]).is_err());
}
