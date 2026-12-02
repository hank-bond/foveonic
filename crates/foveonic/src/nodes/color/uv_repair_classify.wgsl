struct Params { shape: vec4<u32>, controls: vec4<f32>, dark: vec4<f32> }
@group(0) @binding(0) var<storage, read> rgb: array<f32>;
@group(0) @binding(1) var<storage, read> yuv: array<f32>;
@group(0) @binding(2) var<uniform> params: Params;
@group(0) @binding(3) var<storage, read> model: array<vec2<f32>>;
@group(0) @binding(4) var<storage, read> intensity: array<f32>;
@group(0) @binding(5) var<storage, read_write> destination: array<f32>;
@group(0) @binding(6) var<storage, read_write> guide: array<i32>;
@group(0) @binding(7) var<storage, read_write> mask: array<u32>;

fn product(a: f32, b: f32) -> vec2<f32> {
    let high = fma(a, b, 0.0);
    return vec2<f32>(high, fma(a, b, -high));
}
fn add(a: vec2<f32>, b: vec2<f32>) -> vec2<f32> {
    let sum = fma(1.0, a.x, b.x);
    let virtual_b = fma(-1.0, a.x, sum);
    let remainder_a = fma(-1.0, fma(-1.0, virtual_b, sum), a.x);
    let remainder_b = fma(-1.0, virtual_b, b.x);
    let error = fma(1.0, fma(1.0, remainder_a, remainder_b), fma(1.0, a.y, b.y));
    let high = fma(1.0, sum, error);
    return vec2<f32>(high, fma(-1.0, fma(-1.0, sum, high), error));
}
fn multiply(value: vec2<f32>, factor: f32) -> vec2<f32> {
    return add(product(value.x, factor), product(value.y, factor));
}
fn nonnegative(value: vec2<f32>) -> bool {
    return value.x > 0.0 || (value.x == 0.0 && value.y >= 0.0);
}
fn neutral_ratio(value: f32, blue: f32) -> bool {
    // Double 0.95 and 1.05 represented by high/low Float32 words.
    let low = add(vec2<f32>(value, 0.0), -multiply(vec2<f32>(0.95, 1.1920929132713809e-8), blue));
    let high = add(multiply(vec2<f32>(1.05, 4.7683716530855236e-8), blue), vec2<f32>(-value, 0.0));
    return nonnegative(low) && nonnegative(high);
}
const UV_WG_W: u32 = 16u;
const UV_WG_H: u32 = 8u;
const UV_WG_THREADS: u32 = UV_WG_W * UV_WG_H;
const UV_TILE_W: u32 = UV_WG_W + 2u;
const UV_TILE_H: u32 = UV_WG_H + 2u;
const UV_TILE_PIXELS: u32 = UV_TILE_W * UV_TILE_H;
var<workgroup> tile_rgb_r: array<f32, UV_TILE_PIXELS>;
var<workgroup> tile_rgb_g: array<f32, UV_TILE_PIXELS>;
var<workgroup> tile_rgb_b: array<f32, UV_TILE_PIXELS>;
var<workgroup> tile_yuv_y: array<f32, UV_TILE_PIXELS>;
var<workgroup> tile_yuv_u: array<f32, UV_TILE_PIXELS>;
var<workgroup> tile_yuv_v: array<f32, UV_TILE_PIXELS>;

@compute @workgroup_size(UV_WG_W, UV_WG_H)
fn uv_classify(
    @builtin(global_invocation_id) id: vec3<u32>,
    @builtin(local_invocation_id) lid: vec3<u32>,
    @builtin(workgroup_id) wg_id: vec3<u32>,
) {
    let width = params.shape.x;
    let height = params.shape.y;
    let origin_x = i32(wg_id.x * UV_WG_W) - 1;
    let origin_y = i32(wg_id.y * UV_WG_H) - 1;
    let max_x = i32(width) - 1;
    let max_y = i32(height) - 1;
    let linear = lid.y * UV_WG_W + lid.x;
    for (var t = linear; t < UV_TILE_PIXELS; t += UV_WG_THREADS) {
        let ty = i32(t / UV_TILE_W);
        let tx = i32(t - u32(ty) * UV_TILE_W);
        let sx = u32(clamp(origin_x + tx, 0, max_x));
        let sy = u32(clamp(origin_y + ty, 0, max_y));
        let src_idx = (sy * width + sx) * 3u;
        tile_rgb_r[t] = rgb[src_idx];
        tile_rgb_g[t] = rgb[src_idx + 1u];
        tile_rgb_b[t] = rgb[src_idx + 2u];
        tile_yuv_y[t] = yuv[src_idx];
        tile_yuv_u[t] = yuv[src_idx + 1u];
        tile_yuv_v[t] = yuv[src_idx + 2u];
    }
    workgroupBarrier();
    if id.x >= width || id.y >= height { return; }
    let pixel = id.y * width + id.x;
    let i = pixel * 3u;
    let center_idx = (lid.y + 1u) * UV_TILE_W + (lid.x + 1u);
    let center_yuv = vec3<f32>(
        tile_yuv_y[center_idx],
        tile_yuv_u[center_idx],
        tile_yuv_v[center_idx],
    );
    destination[i] = center_yuv.x;
    destination[i + 1u] = center_yuv.y;
    destination[i + 2u] = center_yuv.z;
    guide[pixel] = 0;
    mask[pixel] = 0u;
    if id.x == 0u || id.y == 0u || id.x + 1u == width || id.y + 1u == height { return; }
    let center_rgb = vec3<f32>(
        tile_rgb_r[center_idx],
        tile_rgb_g[center_idx],
        tile_rgb_b[center_idx],
    );
    var variance = vec3<f32>(0.0);
    for (var ch = 0u; ch < 3u; ch++) {
        let z = max(center_rgb[ch], 0.0);
        let polynomial = add(multiply(add(multiply(model[ch + 6u], z), model[ch + 3u]), z), model[ch]);
        let index = 14382u - u32(floor(clamp(z, 1.0, 14382.0)));
        variance[ch] = fma(fma(1.0, polynomial.x, polynomial.y), intensity[index], 0.0);
    }
    var rgb_mean = vec3<f32>(0.0);
    var yuv_mean = vec3<f32>(0.0);
    var counts = vec3<u32>(0u);
    let base_y = i32(lid.y) + 1;
    let base_x = i32(lid.x) + 1;
    for (var dy = -1; dy <= 1; dy++) {
        let row_offset = u32(base_y + dy) * UV_TILE_W;
        for (var dx = -1; dx <= 1; dx++) {
            let n_idx = row_offset + u32(base_x + dx);
            let n_rgb = vec3<f32>(tile_rgb_r[n_idx], tile_rgb_g[n_idx], tile_rgb_b[n_idx]);
            let n_yuv = vec3<f32>(tile_yuv_y[n_idx], tile_yuv_u[n_idx], tile_yuv_v[n_idx]);
            for (var ch = 0u; ch < 3u; ch++) {
                rgb_mean[ch] = fma(1.0, fma(n_rgb[ch], 0.1111111111111111, 0.0), rgb_mean[ch]);
                yuv_mean[ch] = fma(1.0, fma(n_yuv[ch], 0.1111111111111111, 0.0), yuv_mean[ch]);
                let difference = fma(-1.0, center_rgb[ch], n_rgb[ch]);
                if fma(difference, difference, 0.0) > variance[ch] { counts[ch]++; }
            }
        }
    }
    let excessive = u32(counts.x > 2u) + u32(counts.y > 2u) + u32(counts.z > 2u);
    let rejected = excessive >= 2u || any(counts > vec3<u32>(6u));
    let neutral = all(rgb_mean >= vec3<f32>(1.0)) && neutral_ratio(rgb_mean.x, rgb_mean.z) && neutral_ratio(rgb_mean.y, rgb_mean.z);
    let dark = nonnegative(add(params.dark.xy, vec2<f32>(-yuv_mean.x, 0.0)));
    var level = center_yuv.x;
    if dark || neutral || !rejected {
        destination[i + 1u] = yuv_mean.y;
        destination[i + 2u] = yuv_mean.z;
        level = yuv_mean.x;
        mask[pixel] = select(u32(level <= params.controls.x), 2u, neutral && !dark);
    }
    guide[pixel] = i32(u32(i32(level)) << 16u) >> 16;
}
