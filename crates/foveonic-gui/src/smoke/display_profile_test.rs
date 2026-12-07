use std::time::Duration;

/// Longer than the header's one-second resolution.
const ENCODING_GAP: Duration = Duration::from_millis(1100);

#[test]
fn the_test_profile_is_the_same_on_every_run() {
    let first = super::adobe_rgb();
    foveonic::platform::thread::sleep(ENCODING_GAP);
    assert_eq!(first, super::adobe_rgb());
}
