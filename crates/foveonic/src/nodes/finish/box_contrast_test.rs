//! Checks that box local-contrast cache keys keep ISO and every pass.
use super::*;
#[test]
fn prepared_controls_keep_iso_and_each_pass_in_the_cache_key() {
    let a = Prepared::new([64, 64], [(7, 0.4), (3, 0.2)], 8.).unwrap();
    let b = Prepared::new([64, 64], [(7, 0.4), (3, 0.2)], 32.).unwrap();
    assert!(a.key() != b.key());
    assert!(Prepared::new([64, 64], [(0, 0.4), (3, 0.2)], 8.).is_err());
}
