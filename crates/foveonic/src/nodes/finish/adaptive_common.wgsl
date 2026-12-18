// Regional visibility fit using the shared coordinated HDR response.
struct Context {
    shape: vec4<u32>, // RGB extent, analysis lattice
    sampling: vec4<u32>, // guide cell step, gain-anchor step, reserved, same-grid selection for the host
    bounds: vec4<u32>,
    luma: vec4<f32>,
    values: vec4<f32>, // nominal white, HDR pivot, profile strength, Exposure gain
    analysis: vec4<f32>, // reserved, reserved, refinement radius, regional phase
    limits: vec4<f32>, // applied caps, independent of scene fitting
    natural_limits: vec4<f32>, // Natural caps for feasible shadow protection
    toe: vec4<f32>, // near-black input EV including Exposure, toe slope, fine/broad working-pixel probes
    guide: BrightnessGuideSampling,
};
@group(0) @binding(0) var<storage, read> source_rgb: array<f32>;
@group(0) @binding(1) var<storage, read> base_mask: array<f32>;
@group(0) @binding(2) var<storage, read> tone_curve: array<f32>;
@group(0) @binding(3) var<uniform> context: Context;
@group(0) @binding(4) var<storage, read_write> counts: array<atomic<u32>>;
@group(0) @binding(5) var<storage, read_write> candidates: array<vec4<f32>>;
@group(0) @binding(6) var<storage, read_write> chosen: array<f32>;
@group(0) @binding(7) var<storage, read_write> gains_out: array<f32>;
@group(0) @binding(10) var<storage, read> reference: array<f32>;
// Three five-float responses from the scene fit. Application reads only this result.
@group(0) @binding(11) var<storage, read> fitted: array<f32>;

const BIN_COUNT: u32 = 4096u;
const CANDIDATES: u32 = 96u;
const REFINE_TRIALS: u32 = 29u;
const FITTED_SELECTED: u32 = 0u;
const FITTED_REFERENCE: u32 = 5u;
const FITTED_INITIAL: u32 = 10u;
fn pixel(p: vec2<u32>) -> vec3<f32> {
    let i = (p.y * context.shape.x + p.x) * 3u;
    return vec3<f32>(source_rgb[i], source_rgb[i+1u], source_rgb[i+2u]);
}
fn ev_at(p: vec2<i32>) -> f32 {
    let q = vec2<u32>(clamp(p, vec2<i32>(context.bounds.xy), vec2<i32>(context.bounds.zw)-1));
    return log2(max(dot(pixel(q), context.luma.xyz) / context.values.x, exp2(-16.0)));
}
fn encoded_guide(point: vec2<u32>) -> f32 {
    return base_mask[brightness_cell_index(point, context.shape.xy, context.sampling.x)];
}
fn light_gradient(p: vec2<i32>, radius: i32) -> vec2<f32> {
    let x = vec2<i32>(radius, 0);
    let y = vec2<i32>(0, radius);
    return vec2<f32>(ev_at(p+x)-ev_at(p-x), ev_at(p+y)-ev_at(p-y));
}
fn tone(ev: f32) -> f32 {
    let position = clamp(exp2(ev) * context.values.x * context.values.w, 0.0, f32(arrayLength(&tone_curve)-1u));
    let lo = u32(position);
    let value = mix(tone_curve[lo], tone_curve[min(lo+1u, arrayLength(&tone_curve)-1u)], fract(position));
    return select(12.92 * value, 1.055 * pow(max(value,0.0), 1.0/2.4)-0.055, value > 0.0031308);
}
fn capped(amounts:vec4<f32>,caps:vec4<f32>)->vec4<f32> {
    return vec4<f32>(0.0,min(amounts.y,caps.x),max(amounts.z,-caps.y),max(amounts.w,-caps.z));
}
