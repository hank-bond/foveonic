// Widens uploaded 16-bit sensor codes to the Float32 layers every node reads.
// Two codes share each 32-bit word, low half first.
struct Params { count: u32, pixels: u32, planar: u32, row: u32 }
@group(0) @binding(0) var<storage, read> codes: array<u32>;
@group(0) @binding(1) var<uniform> params: Params;
@group(0) @binding(2) var<storage, read_write> destination: array<f32>;

@compute @workgroup_size(256)
fn sensor_widen(@builtin(global_invocation_id) id: vec3<u32>) {
    let i = id.y * params.row + id.x;
    if i >= params.count { return; }
    // Planar sources hold each channel's plane in turn; the output interleaves RGB.
    var source = i;
    if params.planar != 0u { source = (i % 3u) * params.pixels + i / 3u; }
    destination[i] = f32((codes[source / 2u] >> ((source % 2u) * 16u)) & 0xffffu);
}
