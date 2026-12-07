//! Checks ordered-neighborhood parameter tables are complete and finite.
use super::*;

#[test]
fn parameters_require_complete_finite_tables() {
    let model = [1., 1., 1., 0., 0., 0., 0., 0., 0.];
    assert!(Prepared::new([8, 6], model, vec![1.; 14385], vec![1.; 2048], 1.).is_ok());
    assert!(Prepared::new([0, 6], model, vec![1.; 14385], vec![1.; 2048], 1.).is_err());
    assert!(Prepared::new([8, 6], model, vec![1.; 14384], vec![1.; 2048], 1.).is_err());
    assert!(Prepared::new([8, 6], model, vec![1.; 14385], vec![1.; 2047], 1.).is_err());
    assert!(Prepared::new([8, 6], model, vec![1.; 14385], vec![1.; 2048], 0.).is_err());
}
