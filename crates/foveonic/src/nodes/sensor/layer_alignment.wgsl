// Resamples the bottom and middle layers where the top layer saw the same detail.
struct Params {
    // Working extent, then two unused words.
    source: vec4<u32>,
    // Half-open image frame in working cells.
    area: vec4<u32>,
    // Native pixels per cell, then the native position of the first cell.
    sampling: vec4<f32>,
    // Photograph center in native pixels, then one over half its diagonal.
    frame: vec4<f32>,
    // Linear and cubic radial terms and the center displacement, per layer.
    curves: array<vec4<f32>, 2>,
    // Radius each curve was measured to, the width of the fade beyond it, and
    // the largest displacement in cells.
    limits: vec4<f32>,
}
@group(0) @binding(0) var<uniform> p: Params;
@group(0) @binding(1) var<storage, read> input_layers: array<f32>;
@group(0) @binding(2) var<storage, read_write> output_layers: array<f32>;

const BOUNDARY: u32 = BOUNDARY_CLAMP;
const LAYERS: u32 = 3u;
const MOVED_LAYERS: u32 = 2u;

// Displacement in cells. Past its measured radius a curve fades to its center
// displacement.
fn displacement(layer: u32, cell: vec2<u32>) -> vec2<f32> {
    let native = vec2<f32>(cell) * p.sampling.x + p.sampling.yz;
    let position = (native - p.frame.xy) * p.frame.z;
    let curve = p.curves[layer];
    let reach = p.limits[layer];
    let radius = length(position);
    let measured = min(radius, reach);
    let outward = (curve.x + curve.y * measured * measured) * measured;
    let fade = saturate(1. - (radius - reach) / p.limits.z);
    let native_offset = position * (outward * fade / max(radius, 1e-6)) + curve.zw;
    return clamp(native_offset / p.sampling.x, vec2(-p.limits.w), vec2(p.limits.w));
}

fn sample(layer: u32, point: vec2<i32>) -> f32 {
    let inside = boundary(point - vec2<i32>(p.area.xy), p.area.zw - p.area.xy, BOUNDARY);
    let cell = p.area.xy + inside;
    return input_layers[(cell.y * p.source.x + cell.x) * LAYERS + layer];
}

// Cubic interpolation keeps more fine detail than a linear blend and returns
// the sample itself at a whole position.
fn cubic(t: f32) -> vec4<f32> {
    let t2 = t * t;
    let t3 = t2 * t;
    return 0.5 * vec4(2. * t2 - t3 - t, 3. * t3 - 5. * t2 + 2., 4. * t2 - 3. * t3 + t, t3 - t2);
}

@compute @workgroup_size(8, 8)
fn layer_alignment(@builtin(global_invocation_id) id: vec3<u32>) {
    if any(id.xy >= p.source.xy) { return; }
    let pixel = (id.y * p.source.x + id.x) * LAYERS;
    let framed = all(id.xy >= p.area.xy) && all(id.xy < p.area.zw);
    for (var layer = 0u; layer < LAYERS; layer++) {
        var value = input_layers[pixel + layer];
        if framed && layer < MOVED_LAYERS {
            let offset = displacement(layer, id.xy);
            let whole = floor(offset);
            let horizontal = cubic(offset.x - whole.x);
            let vertical = cubic(offset.y - whole.y);
            let first = vec2<i32>(id.xy) + vec2<i32>(whole) - 1;
            value = 0.;
            for (var y = 0; y < 4; y++) {
                var row = 0.;
                for (var x = 0; x < 4; x++) {
                    row += horizontal[x] * sample(layer, first + vec2(x, y));
                }
                value += vertical[y] * row;
            }
        }
        output_layers[pixel + layer] = value;
    }
}
