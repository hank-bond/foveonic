// Apply the prepared three-channel matrix to a rectangle of its input,
// preserving signed values and headroom.
// `source` holds the output extent and the input's width. `origin` is the
// rectangle's corner in the input.
struct Params { source: vec4<u32>, origin: vec4<u32>, matrix: array<vec4<f32>, 3> };
@group(0) @binding(0) var<storage, read> input_pixels: array<f32>;
@group(0) @binding(1) var<uniform> params: Params;
@group(0) @binding(2) var<storage, read_write> output_pixels: array<f32>;

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x >= params.source.x || id.y >= params.source.y { return; }
    let q = ((id.y + params.origin.y) * params.source.z + id.x + params.origin.x) * 3u;
    let p = (id.y * params.source.x + id.x) * 3u;
    let layers = vec3<f32>(input_pixels[q], input_pixels[q + 1u], input_pixels[q + 2u]);
    for (var c = 0u; c < 3u; c++) { output_pixels[p + c] = dot(params.matrix[c].xyz, layers); }
}
