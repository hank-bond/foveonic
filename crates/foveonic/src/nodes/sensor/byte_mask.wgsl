// A byte mask holds one value from 0 to 255 for each pixel, four pixels to a
// word, and starts each row on a new word (byte_mask.rs). Writers that share a
// word set their bytes with atomicOr into zeroed storage.
fn byte_word(x: u32, y: u32, width: u32) -> u32 {
    return y * ((width + 3u) / 4u) + x / 4u;
}

fn byte_shift(x: u32) -> u32 {
    return (x % 4u) * 8u;
}

fn byte_value(word: u32, x: u32) -> u32 {
    return (word >> byte_shift(x)) & 255u;
}
