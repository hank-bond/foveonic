//! Owns the native high-pass signal's edge margin, shared by its shader and its footprint.

/// The high-pass is zero within this many samples of the image edge and
/// otherwise reads its 3x3 neighbourhood, so a sample this far inside every
/// edge of a rectangle matches the whole image.
pub(crate) fn signal_margin(scale: f32) -> u32 {
    (2. * scale).ceil().max(1.) as u32
}
