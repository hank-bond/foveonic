// Materialize a floating image view as a texture without clipping, transfer encoding, or readback.
@group(0) @binding(2) var output_image: texture_storage_2d<rgba32float, write>;
// The whole view's crop on the whole storage, its size and this image's
// offset in it, and this storage's origin on the whole storage. A whole image
// is its own whole, with no offset or origin.
struct Sampling { crop: vec4<u32>, extent_offset: vec4<u32>, origin: vec4<u32> };
@group(0) @binding(3) var<uniform> sampling: Sampling;

// Each sample is read where the whole view reads it, in the whole view's
// coordinates, from this storage: through the whole view's affine map when it
// shows a finely rotated composition, otherwise through its crop. A whole
// image is its own whole.
@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x >= params.output_size.x || id.y >= params.output_size.y { return; }
    let at = id.xy + sampling.extent_offset.zw;
    var point: vec2<f32>;
    if params.mapping[0].w != 0. {
        let q = vec3<f32>((vec2<f32>(at) + 0.5) / vec2<f32>(sampling.extent_offset.xy), 1.);
        point = vec2(dot(params.mapping[0].xyz, q), dot(params.mapping[1].xyz, q));
    } else {
        point = view_point(at, sampling.crop, sampling.extent_offset.xy);
    }
    let rgb = sample_within(point, sampling.crop, sampling.origin.xy);
    textureStore(output_image, vec2<i32>(id.xy), vec4<f32>(rgb, 1.0));
}
