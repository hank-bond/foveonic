// Shared sampling of a logical crop/orientation/size from floating RGB or a scalar field.
struct Params { mapping: array<vec4<f32>,2>, source: vec4<u32>, crop: vec4<u32>, output_size: vec4<u32> };
@group(0) @binding(0) var<storage, read> input_pixels: array<f32>;
@group(0) @binding(1) var<uniform> params: Params;

fn pixel(point: vec2<u32>, channel: u32) -> f32 {
    let index = point.y * params.source.x + point.x;
    if params.source.w == 1u { return input_pixels[index]; }
    return input_pixels[index * 3u + channel];
}

fn sample_rgb(id: vec2<u32>) -> vec3<f32> {
    if params.mapping[0].w != 0. {
        let q = vec3<f32>((vec2<f32>(id)+0.5)/vec2<f32>(params.output_size.xy),1.);
        return sample_storage(vec2(dot(params.mapping[0].xyz,q),dot(params.mapping[1].xyz,q)));
    }
    return sample_storage(view_point(id, params.crop, params.output_size.xy));
}

// The storage position that output sample `id` of a view of `crop` shown at `output` reads.
fn view_point(id: vec2<u32>, crop: vec4<u32>, output: vec2<u32>) -> vec2<f32> {
    let size = crop.zw - crop.xy;
    var oriented_size = size;
    if params.source.z == 90u || params.source.z == 270u { oriented_size = size.yx; }
    var oriented = vec2<f32>(id);
    if any(oriented_size != output) {
        oriented = clamp((vec2<f32>(id) + vec2<f32>(0.5)) * vec2<f32>(oriented_size) / vec2<f32>(output) - vec2<f32>(0.5), vec2<f32>(0.0), vec2<f32>(oriented_size) - vec2<f32>(1.0));
    }
    return oriented_point(oriented, crop);
}

fn sample_oriented(oriented: vec2<f32>) -> vec3<f32> {
    return sample_storage(oriented_point(oriented, params.crop));
}

fn oriented_point(oriented: vec2<f32>, crop: vec4<u32>) -> vec2<f32> {
    let size = crop.zw - crop.xy;
    var point = oriented;
    switch params.source.z {
        case 90u: { point = vec2<f32>(oriented.y, f32(size.y - 1u) - oriented.x); }
        case 180u: { point = vec2<f32>(size - vec2<u32>(1u)) - oriented; }
        case 270u: { point = vec2<f32>(f32(size.x - 1u) - oriented.y, oriented.x); }
        default: {}
    }
    return point + vec2<f32>(crop.xy);
}

fn sample_storage(input_point: vec2<f32>) -> vec3<f32> {
    return sample_within(input_point, params.crop, vec2<u32>(0u));
}

// Bilinear sampling clamped to `crop`. Positions stay in the coordinates of
// `crop`; `origin` moves only the integer sample indices onto this storage, so
// a rectangle of the storage reads exactly what the whole storage reads.
fn sample_within(input_point: vec2<f32>, crop: vec4<u32>, origin: vec2<u32>) -> vec3<f32> {
    let point = clamp(input_point,vec2<f32>(crop.xy),vec2<f32>(crop.zw)-1.);
    let lower = vec2<u32>(floor(point));
    let upper = min(lower + vec2<u32>(1u), crop.zw - vec2<u32>(1u));
    let fraction = fract(point);
    let near = lower - origin;
    let far = upper - origin;
    var rgb: vec3<f32>;
    for (var c = 0u; c < 3u; c++) {
        let top = mix(pixel(near, c), pixel(vec2<u32>(far.x, near.y), c), fraction.x);
        let bottom = mix(pixel(vec2<u32>(near.x, far.y), c), pixel(far, c), fraction.x);
        rgb[c] = mix(top, bottom, fraction.y);
    }
    return rgb;
}
