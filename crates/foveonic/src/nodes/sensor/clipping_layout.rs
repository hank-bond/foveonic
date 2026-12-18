//! Defines the packed clipping layout shared by sensor preparation and WGSL.

/// Clipping flags hold four bits per pixel, eight pixels per word with the
/// first pixel in the low bits. Red, green and blue clipping are the values
/// 4, 2 and 1. A word per pixel made a Merrill map 64 MB, and uploading it
/// cost 10–18 ms per full-size render.
pub(super) const CLIPPING_PIXELS_PER_WORD: usize = 8;
pub(super) const CLIPPING_BITS: usize = 4;
pub(super) const CLIPPED_CHANNELS: u32 = 7;
