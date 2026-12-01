const CHROMA_WG_W: u32 = 16u;
const CHROMA_WG_H: u32 = 8u;
const CHROMA_WG_THREADS: u32 = CHROMA_WG_W * CHROMA_WG_H;
const CHROMA_RADIUS: i32 = 3;
const CHROMA_TILE_W: u32 = CHROMA_WG_W + 2u * u32(CHROMA_RADIUS);
const CHROMA_TILE_H: u32 = CHROMA_WG_H + 2u * u32(CHROMA_RADIUS);
const CHROMA_TILE_PIXELS: u32 = CHROMA_TILE_W * CHROMA_TILE_H;
var<workgroup> chroma_tile: array<vec2<f32>, CHROMA_TILE_PIXELS>;

@compute @workgroup_size(CHROMA_WG_W, CHROMA_WG_H)
fn raw_color_chroma(
    @builtin(global_invocation_id) id: vec3<u32>,
    @builtin(local_invocation_id) lid: vec3<u32>,
    @builtin(workgroup_id) wg_id: vec3<u32>,
) {
    let width = params.shape.x;
    let height = params.shape.y;
    let origin_x = i32(wg_id.x * CHROMA_WG_W) - CHROMA_RADIUS;
    let origin_y = i32(wg_id.y * CHROMA_WG_H) - CHROMA_RADIUS;
    let max_x = i32(width) - 1;
    let max_y = i32(height) - 1;
    let linear = lid.y * CHROMA_WG_W + lid.x;
    for (var t = linear; t < CHROMA_TILE_PIXELS; t += CHROMA_WG_THREADS) {
        let ty = i32(t / CHROMA_TILE_W);
        let tx = i32(t - u32(ty) * CHROMA_TILE_W);
        let sx = u32(clamp(origin_x + tx, 0, max_x));
        let sy = u32(clamp(origin_y + ty, 0, max_y));
        let offset = (sy * width + sx) * 3u;
        chroma_tile[t] = vec2<f32>(source[offset + 1u], source[offset + 2u]);
    }
    workgroupBarrier();
    if id.x >= width || id.y >= height { return; }
    let i = (id.y * width + id.x) * 3u;
    var lowest = vec2<f32>(3.4028234663852886e38);
    var second_low = lowest;
    var highest = -lowest;
    var second_high = highest;
    let base_y = i32(lid.y) + CHROMA_RADIUS;
    let base_x = i32(lid.x) + CHROMA_RADIUS;
    for (var dy = -CHROMA_RADIUS; dy <= CHROMA_RADIUS; dy++) {
        let row_offset = u32(base_y + dy) * CHROMA_TILE_W;
        for (var dx = -CHROMA_RADIUS; dx <= CHROMA_RADIUS; dx++) {
            if dx == 0 && dy == 0 { continue; }
            let chroma = chroma_tile[row_offset + u32(base_x + dx)];
            // The larger of the old minimum and this sample can be the second minimum.
            second_low = min(second_low, max(lowest, chroma));
            lowest = min(lowest, chroma);
            second_high = max(second_high, min(highest, chroma));
            highest = max(highest, chroma);
        }
    }
    let center = chroma_tile[u32(base_y) * CHROMA_TILE_W + u32(base_x)];
    let chroma = clamp(center, second_low, second_high);
    write_converted(i, vec3<f32>(source[i], chroma));
}
