struct Params { shape: vec4<u32>, controls: vec4<f32>, dark: vec4<f32> }
@group(0) @binding(0) var<storage, read> source: array<f32>;
@group(0) @binding(1) var<uniform> params: Params;
@group(0) @binding(2) var<storage, read> matrix: array<vec2<f32>>;
@group(0) @binding(3) var<storage, read_write> destination: array<f32>;

// High/low words retain Double coefficient and accumulation residuals until
// the native callback's final Float32 rounding. Explicit fma blocks contraction.
fn write_converted(i: u32, color: vec3<f32>) {
    for (var channel = 0u; channel < 3u; channel++) {
        let row = channel * 3u;
        let first = precise_pair_add(precise_pair_scale(matrix[row + 1u], color.y), precise_pair_scale(matrix[row], color.x));
        let result = precise_pair_add(first, precise_pair_scale(matrix[row + 2u], color.z));
        destination[i + channel] = fma(1.0, result.x, result.y);
    }
}
@compute @workgroup_size(16, 8)
fn uv_convert(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x >= params.shape.x || id.y >= params.shape.y { return; }
    let i = (id.y * params.shape.x + id.x) * 3u;
    write_converted(i, vec3<f32>(source[i], source[i + 1u], source[i + 2u]));
}
