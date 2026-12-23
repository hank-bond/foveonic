// Present the selected image using its display mapping.
// The native surface tag must match this extended, gamma-encoded output.
override EXTENDED_DISPLAY: bool = false;
// Small native textures retain linear light for egui texture interpolation.
override LINEAR_OUTPUT: bool = false;
struct Params { rotation: array<vec4<f32>,2>, rect: vec4<f32>, circle: vec4<f32>, sampling: vec4<f32>, options: vec4<f32>, primaries: array<vec4<f32>, 3>, color_transform: ColorTransform }
@group(0) @binding(0) var image: texture_2d<f32>;
@group(0) @binding(1) var<uniform> params: Params;
@group(0) @binding(2) var input_image: texture_2d<f32>;
struct Vertex { @builtin(position) position: vec4<f32>, @location(0) uv: vec2<f32> }
@vertex fn vs(@builtin(vertex_index) i: u32) -> Vertex {
    let xy = array<vec2<f32>, 6>(vec2(0.,0.), vec2(1.,0.), vec2(0.,1.), vec2(0.,1.), vec2(1.,0.), vec2(1.,1.));
    var out: Vertex; out.uv = xy[i]; out.position = vec4(xy[i].x * 2. - 1., 1. - xy[i].y * 2., 0., 1.); return out;
}
fn fetch(p: vec2<i32>) -> vec3<f32> {
    let q = clamp(p, vec2(0), vec2<i32>(textureDimensions(image)) - 1);
    let output = textureLoad(image, q, 0).rgb;
    // Subtract in the signal's own units before display mapping. Subtracting
    // mapped colors would show display changes rather than correction detail.
    if params.options.z == -3. { return output - textureLoad(input_image, q, 0).rgb; }
    return output;
}
fn sample_at(uv: vec2<f32>) -> vec3<f32> {
    let p = uv * vec2<f32>(textureDimensions(image)) - 0.5;
    let base = vec2<i32>(floor(p)); let f = fract(p);
    return mix(mix(fetch(base), fetch(base + vec2(1,0)), f.x), mix(fetch(base + vec2(0,1)), fetch(base + vec2(1,1)), f.x), f.y);
}

// Catmull-Rom keeps detail when enlarging a reduced preview. As the texture
// gets denser, use the fraction of each texel covered by the display pixel.
fn photo_weights(f: f32, span: f32) -> vec4<f32> {
    let f2 = f*f;
    let f3 = f2*f;
    let cubic = 0.5 * vec4(-f+2.*f2-f3, 2.-5.*f2+3.*f3, f+4.*f2-3.*f3, -f2+f3);
    let distance = abs(vec4(-1., 0., 1., 2.) - f);
    let coverage = clamp(0.5 * (span + 1.) - distance, vec4(0.), vec4(1.));
    return mix(cubic, coverage / span, smoothstep(1., 2., span));
}

fn photo_row(p: vec2<i32>, w: vec4<f32>) -> vec3<f32> {
    return w.x * fetch(p - vec2(1,0)) + w.y * fetch(p)
         + w.z * fetch(p + vec2(1,0)) + w.w * fetch(p + vec2(2,0));
}

fn photo_at(uv: vec2<f32>, span: vec2<f32>) -> vec3<f32> {
    let extent = vec2<f32>(textureDimensions(image));
    if max(span.x, span.y) > 3. {
        // At 3:1 these nine bilinear samples equal the area average. Spread
        // them out for smaller tiles to bound the work on each redraw.
        let step = span / (3. * extent);
        var sum = vec3(0.);
        for (var y = -1; y <= 1; y++) {
            for (var x = -1; x <= 1; x++) {
                sum += sample_at(uv + vec2(f32(x), f32(y)) * step);
            }
        }
        return sum / 9.;
    }
    let p = uv * extent - 0.5;
    let base = vec2<i32>(floor(p));
    let x = photo_weights(fract(p.x), span.x);
    let y = photo_weights(fract(p.y), span.y);
    return y.x * photo_row(base - vec2(0,1), x) + y.y * photo_row(base, x)
         + y.z * photo_row(base + vec2(0,1), x) + y.w * photo_row(base + vec2(0,2), x);
}

fn display_sample(uv: vec2<f32>) -> vec3<f32> {
    let strength = params.sampling.z;
    if strength == 0. { return sample_at(uv); }
    let photo = photo_at(uv, params.sampling.xy);
    if strength == 1. { return photo; }
    return mix(sample_at(uv), photo, strength);
}
fn encode(v: vec3<f32>) -> vec3<f32> { return select(1.055 * pow(v, vec3(1./2.4)) - 0.055, v * 12.92, v <= vec3(0.0031308)); }
fn encode_extended(v: vec3<f32>) -> vec3<f32> { return sign(v) * encode(abs(v)); }
@fragment fn fs(v: Vertex) -> @location(0) vec4<f32> {
    if params.circle.z > 0. && params.circle.w > 0. {
        let ellipse = (v.uv - params.circle.xy) / params.circle.zw;
        if dot(ellipse, ellipse) > 1. { discard; }
    }
    let shown = vec3((v.uv - params.rect.xy) / params.rect.zw,1.);
    let uv = vec2(dot(params.rotation[0].xyz,shown),dot(params.rotation[1].xyz,shown));
    // The workspace owns the photograph's surround, including its chosen background.
    if any(uv < vec2(0.)) || any(uv > vec2(1.)) { discard; }
    var rgb = display_sample(uv);
    // Cached browser samples have already been mapped into normalized linear sRGB.
    if LINEAR_OUTPUT && params.options.z == -4. { return vec4(rgb, 1.); }
    // Bound SDR in the image's own primaries before converting it. The converted
    // components can be negative or above one without representing HDR white.
    if EXTENDED_DISPLAY && params.options.z >= 0. { rgb = clamp(rgb * params.options.y, vec3(0.), vec3(1.)); }
    let channel = i32(params.options.x);
    if channel >= 0 { rgb = vec3(rgb[channel]); }
    else if params.options.z >= 0. { rgb = apply_color_matrix(rgb, params.primaries); }
    if !EXTENDED_DISPLAY || params.options.z < 0. { rgb *= params.options.y; }
    if params.options.z < -1.5 { rgb += 0.5; }
    if params.options.z >= 0. { rgb = map_display_color(rgb, params.color_transform); }
    if !EXTENDED_DISPLAY || params.options.z < 0. { rgb = clamp(rgb, vec3(0.), vec3(1.)); }
    if params.options.z < 0. {
        // Coverage is a mask, not a color value. A color transfer would distort
        // how much of the neighborhood is marked.
        if params.options.w > 0. { rgb = select(pow((rgb + 0.055) / 1.055, vec3(2.4)), rgb / 12.92, rgb <= vec3(0.04045)); }
    } else if EXTENDED_DISPLAY && !LINEAR_OUTPUT { rgb = encode_extended(rgb); }
    else if !EXTENDED_DISPLAY && params.options.w == 0. { rgb = encode(rgb); }
    return vec4(rgb, 1.);
}
