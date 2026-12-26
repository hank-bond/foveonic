// Removes the color fringes that alignment leaves at edges. Three passes move
// the lower layers by their local displacement, find the detail that a softer
// layer lost, and add back the part that is missing around each pixel.
struct Params {
    // Working extent, then the map's columns and rows.
    source: vec4<u32>,
    // Half-open image frame in working cells. Everything outside is copied.
    area: vec4<u32>,
    // Native pixels per cell, then the native position of the first cell.
    sampling: vec4<f32>,
    // Native position of the first block's center, one over a block's side, and
    // the largest displacement in cells along each axis.
    blocks: vec4<f32>,
}
@group(0) @binding(0) var<uniform> p: Params;
// Displacement in native pixels and extra blur, for two layers in each block.
@group(0) @binding(1) var<storage, read> differences: array<vec4<f32>>;
@group(0) @binding(2) var<storage, read> input_layers: array<f32>;
// Written by the second pass.
@group(0) @binding(3) var<storage, read> compared: array<f32>;
@group(0) @binding(4) var<storage, read_write> output_layers: array<f32>;

const BOUNDARY: u32 = BOUNDARY_CLAMP;
const LAYERS: u32 = 3u;
const MOVED_LAYERS: u32 = 2u;
// Values that the second pass writes for each cell. The last is its guide.
const COMPARED: u32 = 5u;
const GUIDE: u32 = 4u;
const PI: f32 = 3.14159265;
const BLUR_RADIUS: i32 = 2;
// Frequencies sampled to turn a blur into kernel weights.
const FREQUENCIES: u32 = 8u;
const WINDOW_RADIUS: i32 = 3;
// Below this share of independent change, the fit cannot tell a layer's gain
// from its missing detail.
const MINIMUM_INDEPENDENCE: f32 = 1e-3;
// Correlation of lost detail with the softer layers. Noise stays below the
// first value. From the second on it counts as detail of the photograph.
const UNCONFIRMED: f32 = 0.1;
const CONFIRMED: f32 = 0.4;

fn difference(layer: u32, cell: vec2<u32>) -> vec4<f32> {
    let native = vec2<f32>(cell) * p.sampling.x + p.sampling.yz;
    let last = vec2<f32>(p.source.zw - 1u);
    let place = clamp((native - p.blocks.xy) * p.blocks.z, vec2(0.), last);
    let low = vec2<u32>(place);
    let high = min(low + 1u, p.source.zw - 1u);
    let t = place - vec2<f32>(low);
    let above = mix(block(layer, low), block(layer, vec2(high.x, low.y)), t.x);
    let below = mix(block(layer, vec2(low.x, high.y)), block(layer, high), t.x);
    return mix(above, below, t.y);
}
fn block(layer: u32, place: vec2<u32>) -> vec4<f32> {
    return differences[(place.y * p.source.z + place.x) * MOVED_LAYERS + layer];
}

fn framed(cell: vec2<u32>) -> bool {
    return all(cell >= p.area.xy) && all(cell < p.area.zw);
}
fn index(point: vec2<i32>) -> u32 {
    let inside = boundary(point - vec2<i32>(p.area.xy), p.area.zw - p.area.xy, BOUNDARY);
    let cell = p.area.xy + inside;
    return (cell.y * p.source.x + cell.x) * LAYERS;
}

fn sample(layer: u32, point: vec2<i32>) -> f32 {
    return input_layers[index(point) + layer];
}

@compute @workgroup_size(8, 8)
fn defringe_move(@builtin(global_invocation_id) id: vec3<u32>) {
    if any(id.xy >= p.source.xy) { return; }
    let pixel = (id.y * p.source.x + id.x) * LAYERS;
    for (var layer = 0u; layer < LAYERS; layer++) {
        var value = input_layers[pixel + layer];
        if framed(id.xy) && layer < MOVED_LAYERS {
            let native = difference(layer, id.xy).xy;
            let limit = vec2(p.blocks.w);
            value = resample(layer, id.xy, clamp(native / p.sampling.x, -limit, limit));
        }
        output_layers[pixel + layer] = value;
    }
}

// Blur of each layer beyond the sharpest one, as a variance in square cells.
fn extra_blur(cell: vec2<u32>) -> vec3<f32> {
    let native = vec3(difference(0u, cell).z, difference(1u, cell).z, 0.);
    let sharpest = min(native.x, min(native.y, native.z));
    return (native - sharpest) / (p.sampling.x * p.sampling.x);
}
fn sharpest_layer(blur: vec3<f32>) -> u32 {
    if blur.z == 0. { return 2u; }
    return select(1u, 0u, blur.x == 0.);
}
// The two layers beside the sharpest one.
fn softer_layers(guide: u32) -> vec2<u32> {
    return vec2(select(0u, 1u, guide == 0u), select(2u, 1u, guide == 2u));
}

// Weights for the sample itself and those one and two steps away, from the
// frequency response of a normal curve. Sampling the curve itself would be far
// off for a blur this small.
fn blur_kernel(variance: f32) -> vec3<f32> {
    var kernel = vec3(0.);
    for (var i = 0u; i < FREQUENCIES; i++) {
        let angle = PI * (f32(i) + 0.5) / f32(FREQUENCIES);
        let response = exp(-0.5 * variance * angle * angle);
        kernel += response * vec3(1., cos(angle), cos(2. * angle));
    }
    return kernel / (kernel.x + 2. * (kernel.y + kernel.z));
}

// Weight of the sample itself and minus the weights of its surroundings, which
// leave what a blur removes.
fn removed_weight(kernel: vec3<f32>, x: i32, y: i32) -> f32 {
    return f32(x == 0 && y == 0) - kernel[abs(x)] * kernel[abs(y)];
}

@compute @workgroup_size(8, 8)
fn defringe_compare(@builtin(global_invocation_id) id: vec3<u32>) {
    if any(id.xy >= p.source.xy) { return; }
    let blur = extra_blur(id.xy);
    let guide = sharpest_layer(blur);
    let softer = softer_layers(guide);
    // What the guide loses by the blur of each softer layer, then what the sum
    // of both softer layers loses by the same blurs.
    var lost = vec4(0.);
    for (var i = 0u; i < 2u; i++) {
        let extra = blur[softer[i]];
        if !framed(id.xy) || extra <= 0. { continue; }
        let kernel = blur_kernel(extra);
        for (var y = -BLUR_RADIUS; y <= BLUR_RADIUS; y++) {
            for (var x = -BLUR_RADIUS; x <= BLUR_RADIUS; x++) {
                let at = index(vec2<i32>(id.xy) + vec2(x, y));
                let weight = removed_weight(kernel, x, y);
                lost[i] += weight * input_layers[at + guide];
                lost[i + 2u] += weight * (input_layers[at + softer.x] + input_layers[at + softer.y]);
            }
        }
    }
    let first = (id.y * p.source.x + id.x) * COMPARED;
    for (var i = 0u; i < GUIDE; i++) {
        output_layers[first + i] = lost[i];
    }
    output_layers[first + GUIDE] = f32(guide);
}

// Around the pixel a layer is a gain times the guide, less the share of lost
// detail that it lacks. A layer that is already sharp lacks none, even where
// the map says otherwise because the subject is at another distance.
//
// The guide and the lost detail contain the same noise, which passes for
// detail that the layer lacks. The softer layers have noise of their own, so
// the lost detail counts only as far as they show it too.
fn missing(center: vec2<i32>, layer: u32, guide: u32, i: u32) -> f32 {
    let origin = index(center);
    let base = vec4(input_layers[origin + layer], input_layers[origin + guide], 0., 0.);
    // Layer, guide, lost detail and its confirmation by the softer layers.
    var sum = vec4(0.);
    var squares = vec4(0.);
    // Layer with guide, layer with lost detail, guide with lost detail, and
    // lost detail with its confirmation.
    var products = vec4(0.);
    var samples = 0.;
    for (var y = -WINDOW_RADIUS; y <= WINDOW_RADIUS; y++) {
        for (var x = -WINDOW_RADIUS; x <= WINDOW_RADIUS; x++) {
            let at = index(center + vec2(x, y));
            let first = at / LAYERS * COMPARED;
            // With another guide the values belong to other layers.
            if compared[first + GUIDE] != f32(guide) { continue; }
            samples += 1.;
            let lost = first + i;
            let value = vec4(input_layers[at + layer], input_layers[at + guide], compared[lost], compared[lost + 2u]) - base;
            sum += value;
            squares += value * value;
            products += value.xxyz * value.yzzw;
        }
    }
    let mean = sum / samples;
    let variance = squares / samples - mean * mean;
    let covariance = products / samples - mean.xxyz * mean.yzzw;
    let independent = variance.y * variance.z - covariance.z * covariance.z;
    if independent <= MINIMUM_INDEPENDENCE * variance.y * variance.z || variance.w <= 0. { return 0.; }
    let gain = (covariance.x * variance.z - covariance.y * covariance.z) / independent;
    let lacking = (covariance.x * covariance.z - covariance.y * variance.y) / independent;
    let unexplained = max(variance.x - gain * covariance.x + lacking * covariance.y, 0.);
    let deviation = sqrt(unexplained * variance.y / independent / samples);
    let shared_part = covariance.w / sqrt(variance.z * variance.w);
    let confirmed = clamp((shared_part - UNCONFIRMED) / (CONFIRMED - UNCONFIRMED), 0., 1.);
    return confirmed * clamp(lacking - deviation, 0., max(gain, 0.));
}

@compute @workgroup_size(8, 8)
fn defringe_restore(@builtin(global_invocation_id) id: vec3<u32>) {
    if any(id.xy >= p.source.xy) { return; }
    let cell = id.y * p.source.x + id.x;
    let pixel = cell * LAYERS;
    for (var layer = 0u; layer < LAYERS; layer++) {
        output_layers[pixel + layer] = input_layers[pixel + layer];
    }
    if !framed(id.xy) { return; }
    let blur = extra_blur(id.xy);
    let guide = sharpest_layer(blur);
    let softer = softer_layers(guide);
    for (var i = 0u; i < 2u; i++) {
        let layer = softer[i];
        if blur[layer] > 0. {
            let share = missing(vec2<i32>(id.xy), layer, guide, i);
            output_layers[pixel + layer] += share * compared[cell * COMPARED + i];
        }
    }
}
