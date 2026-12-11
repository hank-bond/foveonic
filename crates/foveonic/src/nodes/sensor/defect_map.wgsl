// A packed defect map holds two bits for each pixel, sixteen pixels to a
// word, and starts each row on a new word (defect_set.rs).
fn defect_word(x: u32, y: u32, width: u32) -> u32 {
    return y * ((width + 15u) / 16u) + x / 16u;
}

fn defect_shift(x: u32) -> u32 {
    return (x % 16u) * 2u;
}
