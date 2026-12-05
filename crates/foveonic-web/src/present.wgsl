// Spike presenter: converts the working-space view texture to bounded sRGB for the canvas.

@group(0) @binding(0) var view: texture_2d<f32>;
@group(0) @binding(1) var<uniform> to_display: mat3x4<f32>;

@vertex
fn vertex(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    let corner = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    return vec4<f32>(corner * 2.0 - 1.0, 0.0, 1.0);
}

fn encode(linear: vec3<f32>) -> vec3<f32> {
    let low = linear * 12.92;
    let high = 1.055 * pow(linear, vec3<f32>(1.0 / 2.4)) - 0.055;
    return select(high, low, linear <= vec3<f32>(0.0031308));
}

@fragment
fn fragment(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let working = vec4<f32>(textureLoad(view, vec2<i32>(position.xy), 0).rgb, 1.0);
    let display = vec3<f32>(
        dot(to_display[0], working),
        dot(to_display[1], working),
        dot(to_display[2], working),
    );
    return vec4<f32>(encode(clamp(display, vec3<f32>(0.0), vec3<f32>(1.0))), 1.0);
}
