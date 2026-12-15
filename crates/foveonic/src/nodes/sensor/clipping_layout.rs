//! Defines the packed clipping layout shared by sensor preparation and WGSL.

/// Clipping flags hold four bits per pixel, eight pixels per word with the
/// first pixel in the low bits. Red, green and blue clipping are the values
/// 4, 2 and 1. A word per pixel made a Merrill map 64 MB, and uploading it
/// cost 10–18 ms per full-size render.
pub(super) const CLIPPING_PIXELS_PER_WORD: usize = 8;
pub(super) const CLIPPING_BITS: usize = 4;
pub(super) const CLIPPED_CHANNELS: u32 = 7;

/// The layout as shader code: the word that holds a pixel's flags, and the
/// flags within it. Each shader that reads a clipping map is compiled with
/// this, so the layout is stated here alone.
pub(crate) fn clipping_wgsl() -> String {
    format!(
        "fn clipping_word(pixel: u32) -> u32 {{ return pixel / {CLIPPING_PIXELS_PER_WORD}u; }}\n\
         fn clipping_flags(word: u32, pixel: u32) -> u32 {{\n\
             return (word >> ((pixel % {CLIPPING_PIXELS_PER_WORD}u) * {CLIPPING_BITS}u)) & {CLIPPED_CHANNELS}u;\n\
         }}\n"
    )
}
