// Reference photographic 4x4 phase interpolation and signed 16.16 crop mapping.
// Adapted with owner permission from the reference implementation's resizing.rs at e47af35.
// Retain floating samples until export transfer. Clamp taps to owned storage at
// sensor edges instead of emitting the reference diagnostic's red marker.
@group(0) @binding(2) var<storage, read_write> resized_pixels: array<f32>;
@group(0) @binding(3) var<storage, read> resize_coefficients: array<f32>;
struct ResizeMapping { origin: vec4<i32>, increments: vec4<i32> };
@group(0) @binding(4) var<uniform> resize_mapping: ResizeMapping;

const BOUNDARY: u32 = BOUNDARY_CLAMP;
// Cooperative source tile for axis-aligned 16x8 workgroups when the 4x4 tap
// footprint fits within 20x12 source pixels (covering upscales, shifted/affine
// 1:1 mappings, and mild downscales; direct 1:1 sets origin.z != 0).
const WORKGROUP_WIDTH: u32 = 16u;
const WORKGROUP_HEIGHT: u32 = 8u;
const WORKGROUP_THREADS: u32 = WORKGROUP_WIDTH * WORKGROUP_HEIGHT;
const TILE_MAX_WIDTH: u32 = 20u;
const TILE_MAX_HEIGHT: u32 = 12u;
const TILE_MAX_PIXELS: u32 = TILE_MAX_WIDTH * TILE_MAX_HEIGHT;
var<workgroup> tile_r: array<f32, TILE_MAX_PIXELS>;
var<workgroup> tile_g: array<f32, TILE_MAX_PIXELS>;
var<workgroup> tile_b: array<f32, TILE_MAX_PIXELS>;

@compute @workgroup_size(WORKGROUP_WIDTH, WORKGROUP_HEIGHT)
fn main(
    @builtin(global_invocation_id) id: vec3<u32>,
    @builtin(local_invocation_id) lid: vec3<u32>,
    @builtin(workgroup_id) wg_id: vec3<u32>,
) {
    let inc = resize_mapping.increments;
    let src_w = params.source.x;

    let wg_out = vec2<i32>(wg_id.xy * vec2<u32>(WORKGROUP_WIDTH, WORKGROUP_HEIGHT));
    let max_local = clamp(
        vec2<i32>(params.output_size.xy) - vec2<i32>(1) - wg_out,
        vec2<i32>(0),
        vec2<i32>(i32(WORKGROUP_WIDTH) - 1, i32(WORKGROUP_HEIGHT) - 1),
    );
    let min_fixed = resize_mapping.origin.xy + vec2<i32>(wg_out.x * inc.x, wg_out.y * inc.w);
    let max_fixed = min_fixed + vec2<i32>(max_local.x * inc.x, max_local.y * inc.w);
    let base = (min_fixed >> vec2<u32>(16u)) - vec2<i32>(1);
    let tile_w = (max_fixed.x >> 16u) - base.x + 3;
    let tile_h = (max_fixed.y >> 16u) - base.y + 3;
    // Bound increments and monotonicity so extreme affine mappings cannot wrap i32 into the tile range.
    let use_tile = resize_mapping.origin.z == 0
        && inc.y == 0
        && inc.z == 0
        && inc.x >= 0
        && inc.w >= 0
        && inc.x <= i32(TILE_MAX_WIDTH) * 65536
        && inc.w <= i32(TILE_MAX_HEIGHT) * 65536
        && max_fixed.x >= min_fixed.x
        && max_fixed.y >= min_fixed.y
        && tile_w >= 4
        && tile_h >= 4
        && tile_w <= i32(TILE_MAX_WIDTH)
        && tile_h <= i32(TILE_MAX_HEIGHT);

    if use_tile {
        let tw = u32(tile_w);
        let total = tw * u32(tile_h);
        let linear = lid.y * WORKGROUP_WIDTH + lid.x;
        for (var t = linear; t < total; t += WORKGROUP_THREADS) {
            let ty = i32(t / tw);
            let tx = i32(t - u32(ty) * tw);
            let sx = boundary_axis(base.x + tx, params.source.x, BOUNDARY);
            let sy = boundary_axis(base.y + ty, params.source.y, BOUNDARY);
            let src_idx = (sy * src_w + sx) * 3u;
            tile_r[t] = input_pixels[src_idx];
            tile_g[t] = input_pixels[src_idx + 1u];
            tile_b[t] = input_pixels[src_idx + 2u];
        }
        workgroupBarrier();
        if any(id.xy >= params.output_size.xy) { return; }
        let fixed = resize_mapping.origin.xy + vec2<i32>(i32(id.x) * inc.x, i32(id.y) * inc.w);
        let integer = fixed >> vec2<u32>(16u);
        let rel = integer - vec2<i32>(1) - base;
        let phase = vec2<u32>(fixed >> vec2<u32>(12u)) & vec2<u32>(15u);
        let offset = (phase.y * 16u + phase.x) * 16u;
        var rgb = vec3<f32>(0.0);
        var tile_row = u32(rel.y) * tw + u32(rel.x);
        for (var y = 0u; y < 4u; y++) {
            let w_row = offset + y * 4u;
            for (var x = 0u; x < 4u; x++) {
                let weight = resize_coefficients[w_row + x];
                let idx = tile_row + x;
                rgb = fma(
                    vec3<f32>(weight),
                    vec3<f32>(tile_r[idx], tile_g[idx], tile_b[idx]),
                    rgb,
                );
            }
            tile_row += tw;
        }
        let output_index = (id.y * params.output_size.x + id.x) * 3u;
        resized_pixels[output_index] = rgb.x;
        resized_pixels[output_index + 1u] = rgb.y;
        resized_pixels[output_index + 2u] = rgb.z;
        return;
    }

    if any(id.xy >= params.output_size.xy) { return; }
    let fixed = resize_mapping.origin.xy
        + i32(id.x) * inc.xy
        + i32(id.y) * inc.zw;
    let integer = fixed >> vec2<u32>(16u);
    var rgb = vec3<f32>(0.0);
    if resize_mapping.origin.z != 0 {
        let point = boundary(integer, params.source.xy, BOUNDARY);
        let idx = (point.y * src_w + point.x) * 3u;
        rgb = vec3<f32>(input_pixels[idx], input_pixels[idx + 1u], input_pixels[idx + 2u]);
    } else {
        let phase = vec2<u32>(fixed >> vec2<u32>(12u)) & vec2<u32>(15u);
        let offset = (phase.y * 16u + phase.x) * 16u;
        for (var y = 0u; y < 4u; y++) {
            let sy = boundary_axis(integer.y + i32(y) - 1, params.source.y, BOUNDARY);
            let row_base = sy * src_w;
            let w_row = offset + y * 4u;
            for (var x = 0u; x < 4u; x++) {
                let sx = boundary_axis(integer.x + i32(x) - 1, params.source.x, BOUNDARY);
                let idx = (row_base + sx) * 3u;
                let weight = resize_coefficients[w_row + x];
                rgb = fma(
                    vec3<f32>(weight),
                    vec3<f32>(input_pixels[idx], input_pixels[idx + 1u], input_pixels[idx + 2u]),
                    rgb,
                );
            }
        }
    }
    let output_index = (id.y * params.output_size.x + id.x) * 3u;
    resized_pixels[output_index] = rgb.x;
    resized_pixels[output_index + 1u] = rgb.y;
    resized_pixels[output_index + 2u] = rgb.z;
}
