struct Params {
    shape: vec4<u32>, spacing: vec4<u32>
}

struct Axis { knot: vec4<u32> }

@group(0) @binding(0) var<storage, read> source: array<f32>;
@group(0) @binding(1) var<uniform> params: Params;
@group(0) @binding(2) var<storage, read> tables: array<f32>;
@group(0) @binding(3) var<storage, read> axes: array<Axis>;
@group(0) @binding(4) var<storage, read_write> destination: array<f32>;

@compute @workgroup_size(8, 8)
fn spatial_color_gain(@builtin(global_invocation_id) id: vec3<u32>) {
    let shape = params.shape;
    if id.x >= shape.x || id.y >= shape.y {
        return;
    }
    let i = (id.y * shape.x + id.x) * 3u;
    destination[i + 1u] = source[i + 1u];
    let x = axes[id.x].knot;
    let y = axes[shape.x + id.y].knot;
    let fraction = bitcast<f32>(y.z);
    for (var channel = 0u;channel<2u;channel++) {
        let base = channel * shape.z * shape.w;
        let a = tables[base + y.x * shape.z + x.x];
        let b = tables[base + y.y * shape.z + x.x];
        let c = tables[base + y.x * shape.z + x.x + 1u];
        let d = tables[base + y.y * shape.z + x.x + 1u];
        let first = fma(fraction, fma(-1.0, a, b), a);
        let second = fma(fraction, fma(-1.0, c, d), c);
        let delta = fma(-1.0, first, second);
        let step = precise_pair_scale(vec2<f32>(bitcast<f32>(params.spacing.x), bitcast<f32>(params.spacing.y)), delta);
        let gain = precise_pair_add(vec2<f32>(first, 0.0), precise_pair_scale(step, f32(x.y)));
        let result = precise_pair_scale(gain, source[i + channel * 2u]);
        destination[i + channel * 2u] = fma(1.0, result.x, result.y);
    }
}
