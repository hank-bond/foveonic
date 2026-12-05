// What a node reads when a neighbor lies outside its image. The answer is
// computed on each read, so no image stores invented pixels. A node names its
// condition as `const BOUNDARY` and passes it here.
const BOUNDARY_CLAMP: u32 = 0u;  // repeat the edge sample
const BOUNDARY_MIRROR: u32 = 1u; // reflect about the edge sample, without repeating it

fn boundary_axis(coordinate: i32, extent: u32, condition: u32) -> u32 {
    let last = i32(extent) - 1;
    if condition == BOUNDARY_MIRROR {
        let period = max(2 * last, 1);
        // Mirroring is symmetric, so fold the sign away first. Signed % of a
        // negative value is undefined on Vulkan and gave wrong edge reads there.
        let folded = i32(u32(abs(coordinate)) % u32(period));
        return u32(min(folded, period - folded));
    }
    return u32(clamp(coordinate, 0, last));
}
fn boundary(point: vec2<i32>, extent: vec2<u32>, condition: u32) -> vec2<u32> {
    return vec2<u32>(
        boundary_axis(point.x, extent.x, condition),
        boundary_axis(point.y, extent.y, condition),
    );
}
