// Draws the window's composition, encoded extended sRGB, into the surface.
// With a destination profile it converts through the LUT to device values.

override convert: bool;
// scRGB surfaces and sRGB formats take linear values. Others take encoded ones.
override linear_output: bool;
// The linear output value of SDR white, above 1 for scRGB under Windows HDR.
override white: f32 = 1.0;
// Above 0, linear output decodes with this pure power, as the system decodes
// its other sRGB windows. Otherwise it decodes with the sRGB curve.
override output_gamma: f32 = 0.0;

@group(0) @binding(0) var composition: texture_2d<f32>;
@group(0) @binding(1) var lut: texture_3d<f32>;
@group(0) @binding(2) var lut_sampler: sampler;

// ITU-R BT.2087 linear Rec. 709 to Rec. 2020, columns as WGSL stores them.
const REC709_TO_REC2020 = mat3x3<f32>(
    vec3<f32>(0.6274040, 0.0690970, 0.0163916),
    vec3<f32>(0.3292820, 0.9195400, 0.0880132),
    vec3<f32>(0.0433136, 0.0113612, 0.8955950),
);

fn decode(encoded: vec3<f32>) -> vec3<f32> {
    let magnitude = abs(encoded);
    let curve = select(
        pow((magnitude + 0.055) / 1.055, vec3<f32>(2.4)),
        magnitude / 12.92,
        magnitude <= vec3<f32>(0.04045),
    );
    return sign(encoded) * curve;
}

fn decode_for_output(encoded: vec3<f32>) -> vec3<f32> {
    if output_gamma > 0.0 {
        return sign(encoded) * pow(abs(encoded), vec3<f32>(output_gamma));
    }
    return decode(encoded);
}

fn encode(light: vec3<f32>) -> vec3<f32> {
    let magnitude = abs(light);
    let curve = select(
        1.055 * pow(magnitude, vec3<f32>(1.0 / 2.4)) - 0.055,
        magnitude * 12.92,
        magnitude <= vec3<f32>(0.0031308),
    );
    return sign(light) * curve;
}

@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    let uv = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    return vec4<f32>(uv * 2.0 - 1.0, 0.0, 1.0);
}

@fragment
fn fs_main(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let color = textureLoad(composition, vec2<i32>(position.xy), 0);
    var encoded = color.rgb;
    if convert {
        // The LUT input: Rec. 2020 primaries, sRGB transfer, 0..1.
        let coordinate = clamp(encode(REC709_TO_REC2020 * decode(color.rgb)), vec3<f32>(0.0), vec3<f32>(1.0));
        // Sample grid points at texel centers.
        let size = vec3<f32>(textureDimensions(lut));
        encoded = textureSampleLevel(lut, lut_sampler, (coordinate * (size - 1.0) + 0.5) / size, 0.0).rgb;
    }
    if linear_output {
        return vec4<f32>(decode_for_output(encoded) * white, color.a);
    }
    return vec4<f32>(encoded, color.a);
}
