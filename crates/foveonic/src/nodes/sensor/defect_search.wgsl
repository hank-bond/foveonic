// The state of `pixel` in a defect set's sorted entries (defect_set.rs), or 0
// when it is not there. The including shader binds the entries as
// `defect_entries` and passes their count.
fn defect_state(pixel: u32, count: u32) -> u32 {
    var low = 0u;
    var high = count;
    while low < high {
        let middle = low + (high - low) / 2u;
        if defect_entries[middle].x < pixel {
            low = middle + 1u;
        } else {
            high = middle;
        }
    }
    if low < count && defect_entries[low].x == pixel {
        return defect_entries[low].y;
    }
    return 0u;
}
