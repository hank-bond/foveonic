//! Sizes byte masks: one value from 0 to 255 per pixel, four pixels to a 32-bit word, each row starting on a new word.

/// Pixels in each 32-bit word (`byte_mask.wgsl`).
pub(crate) const PIXELS_PER_WORD: u32 = 4;

/// Bytes in one row of a byte mask `width` pixels wide.
pub(crate) fn row_bytes(width: u32) -> u64 {
    u64::from(width.div_ceil(PIXELS_PER_WORD)) * size_of::<u32>() as u64
}

/// Bytes in a byte mask for `extent`.
pub(crate) fn bytes([width, height]: [u32; 2]) -> u64 {
    row_bytes(width) * u64::from(height)
}

/// Packs one value per pixel, each at most 255, as the GPU stores them.
#[cfg(test)]
pub(crate) fn pack(values: &[u32], [width, height]: [u32; 2]) -> Vec<u32> {
    assert_eq!(values.len(), width as usize * height as usize);
    let per_word = PIXELS_PER_WORD as usize;
    let words_per_row = width.div_ceil(PIXELS_PER_WORD) as usize;
    let mut words = vec![0; words_per_row * height as usize];
    for (i, &value) in values.iter().enumerate() {
        assert!(value <= u32::from(u8::MAX));
        let (x, y) = (i % width as usize, i / width as usize);
        words[y * words_per_row + x / per_word] |= value << ((x % per_word) * 8);
    }
    words
}

/// One value per pixel from a byte mask read back from the GPU.
#[cfg(test)]
pub(crate) fn unpack(bytes: &[u8], [width, height]: [u32; 2]) -> Vec<u32> {
    assert_eq!(bytes.len() as u64, self::bytes([width, height]));
    let row = row_bytes(width) as usize;
    (0..height as usize)
        .flat_map(|y| (0..width as usize).map(move |x| u32::from(bytes[y * row + x])))
        .collect()
}
