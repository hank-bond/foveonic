struct Params { shape: vec4<u32>, controls: vec4<f32>, dark: vec4<f32> }
@group(0) @binding(0) var<storage, read> source: array<f32>;
@group(0) @binding(1) var<uniform> params: Params;
@group(0) @binding(2) var<storage, read> matrix: array<vec2<f32>>;
@group(0) @binding(3) var<storage, read_write> destination: array<f32>;

// High/low words retain Double coefficient and accumulation residuals until
// the native callback's final Float32 rounding.
fn write_converted(i: u32, color: vec3<f32>) {
    for (var channel = 0u; channel < 3u; channel++) {
        let row = channel * 3u;
        let result = precise_pair_dot(matrix[row], matrix[row + 1u], matrix[row + 2u], color);
        destination[i + channel] = fma(1.0, result.x, result.y);
    }
}
