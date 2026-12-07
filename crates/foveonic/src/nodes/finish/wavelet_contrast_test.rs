//! Checks wavelet local-contrast padding validation.
use super::*;
#[test]
fn rejects_nondivisible_padding() {
    assert!(Prepared::new(
        [64, 64],
        [65, 64],
        [0, 0, 64, 64],
        [BandControl {
            gain: 1.,
            limit: 100.,
            slope: 0.5
        }; 6],
        [0.; 9],
        0.35
    )
    .is_err());
}
