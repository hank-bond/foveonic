// Materialize a floating image view as a texture without clipping, transfer encoding, or readback.
@group(0) @binding(2) var output_image: texture_storage_2d<rgba32float, write>;
// The whole view's crop on the whole storage, its size and this image's
// offset in it, and this storage's origin on the whole storage. A whole image
// is its own whole, with no offset or origin.
struct Sampling { crop: vec4<u32>, extent_offset: vec4<u32>, origin: vec4<u32> };
@group(0) @binding(3) var<uniform> sampling: Sampling;

// Sample in the whole image's coordinates, so each sample is read exactly
// where the whole image reads it, from this storage.
fn sample_part(id: vec2<u32>) -> vec3<f32> {
    let whole = view_point(id + sampling.extent_offset.zw, sampling.crop, sampling.extent_offset.xy);
    return sample_within(whole, sampling.crop, sampling.origin.xy);
}

@compute @workgroup_size(8, 8)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x >= params.output_size.x || id.y >= params.output_size.y { return; }
    var rgb: vec3<f32>;
    // An affine view of a finely rotated composition keeps its own mapping.
    if params.mapping[0].w != 0. { rgb = sample_rgb(id.xy); } else { rgb = sample_part(id.xy); }
    textureStore(output_image, vec2<i32>(id.xy), vec4<f32>(rgb, 1.0));
}
