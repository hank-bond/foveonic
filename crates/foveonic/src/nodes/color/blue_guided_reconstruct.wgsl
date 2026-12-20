// The alternate range fit transitions from ordinary 5×5 support to stronger spatial selectivity.
const ADAPTIVE_RANGE_LOW = 1000.;
const ADAPTIVE_RANGE_HIGH = 10000.;
const ADAPTIVE_SPATIAL_MAX = 3.;
const ADAPTIVE_RANGE_MAX = 1000.;
struct Params {
    shape: vec4<u32>, controls: vec4<f32>, noise: vec4<f32>, noise_low: vec4<f32>
}
// Reference reconstruction bounds, shared by the doubled and same-size routes.
const BLUE_RATIO_OFFSET: f32 = 5.;
const HIGHLIGHT_FADE_START: f32 = 11000.;
const HIGHLIGHT_FADE_SPAN: f32 = 3000.;
const MIN_RESIDUAL_GAIN: f32 = .001;
const MAX_RESIDUAL_GAIN: f32 = 1000.;
const RGB_CODE_MAX: f32 = 65535.;
const CELL_MEAN_WEIGHT: f32 = .25;
@group(0) @binding(0) var<uniform> params: Params;
@group(0) @binding(1) var<storage, read> source: array<f32>;
@group(0) @binding(2) var<storage, read> color: array<f32>;
@group(0) @binding(3) var<storage, read> spatial: array<vec2<f32>>;
@group(0) @binding(4) var<storage, read> blue: array<f32>;
@group(0) @binding(5) var<storage, read_write> vertical: array<f32>;
@group(0) @binding(6) var<storage, read_write> signed_guide: array<f32>;
@group(0) @binding(7) var<storage, read_write> repaired: array<f32>;
@group(0) @binding(8) var<storage, read_write> rgb: array<f32>;
@group(0) @binding(9) var<storage, read_write> residual: array<f32>;

// The selected twofold Catmull-Rom phases are dyadic, with exact coefficients.

fn weights(coordinate: u32)->vec4<f32> {
    return select(vec4(-.0234375, .2265625, .8671875, -.0703125), vec4(-.0703125, .8671875, .2265625, -.0234375), (coordinate%2u) != 0u);
}

fn start(coordinate: u32)->i32 {
    return i32((coordinate+1u)/2u)-2;
}

fn signed16(value: f32)->f32 {
    let word = u32(i32(value))&65535u;
    return f32(select(i32(word), i32(word)-65536, word >= 32768u));
}

@compute @workgroup_size(8, 8)

fn blue_guide_vertical(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x >= params.shape.x || id.y >= params.shape.w {
        return;
    }
    let weights = weights(id.y);
    let first = start(id.y);
    for (var c = 0u;c<3u;c++) {
        var sum = vec2(0.);
        for (var k = 0u;k<4u;k++) {
            let y = u32(clamp(first+i32(k), 0, i32(params.shape.y)-1));
            sum = precise_pair_add(sum, precise_two_product(source[(y*params.shape.x+id.x)*3u+c], weights[k]));
        }
        let i = ((id.y*params.shape.x+id.x)*3u+c)*2u;
        vertical[i] = sum.x;
        vertical[i+1u] = sum.y;
    }
}

@compute @workgroup_size(8, 8)

fn blue_guide_horizontal(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x >= params.shape.z || id.y >= params.shape.w {
        return;
    }
    let weights = weights(id.x);
    let first = start(id.x);
    var channels = vec3(0.);
    for (var c = 0u;c<3u;c++) {
        var sum = vec2(0.);
        for (var k = 0u;k<4u;k++) {
            let x = u32(clamp(first+i32(k), 0, i32(params.shape.x)-1));
            let i = ((id.y*params.shape.x+x)*3u+c)*2u;
            sum = precise_pair_add(sum, precise_pair_scale(vec2(vertical[i], vertical[i+1u]), weights[k]));
        }
        // Pair comparison retains the truncation boundary when the high word rounds to an integer.
        var value = clamp(sum.x, 0., 32767.);
        if value>0. && sum.x <= 32767. {
            let integer = trunc(value);
            value = integer;
            if sum.x == integer && sum.y<0. {
                value -= 1.;
            }
        }
        channels[c] = value;
    }
    let i = id.y*params.shape.z+id.x;
    let gain = precise_divide(precise_add(max(0., blue[i]), BLUE_RATIO_OFFSET), precise_add(max(0., channels.z), BLUE_RATIO_OFFSET));
    for (var c = 0u;c<3u;c++) {
        signed_guide[i*3u+c] = signed16(precise_add(precise_multiply(gain, channels[c]), .5));
    }
}

@compute @workgroup_size(8, 8)

fn blue_outliers(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x >= params.shape.z || id.y >= params.shape.w {
        return;
    }
    let i = id.y*params.shape.z+id.x;
    let center = blue[i];
    var candidate = center;
    if id.x>0u && id.y>0u && id.x+1u<params.shape.z && id.y+1u<params.shape.w {
        var low = 3.402823e38;
        var high = -3.402823e38;
        for (var dy = -1;dy <= 1;dy++) {
            for (var dx = -1;dx <= 1;dx++) {
                if dx != 0 || dy != 0 {
                    let value = blue[u32(i32(i)+dy*i32(params.shape.z)+dx)];
                    low = min(low, value);
                    high = max(high, value);
                }
            }
        }
        let extreme = clamp(center, low, high);
        let constant = vec2(params.noise.x, params.noise_low.x);
        let linear = precise_pair_scale(vec2(params.noise.y, params.noise_low.y), abs(center));
        let quadratic = precise_pair_scale(precise_pair_scale(vec2(params.noise.z, params.noise_low.z), center), center);
        let variance = precise_pair_add(precise_pair_add(constant, linear), quadratic);
        let deviation = sqrt(precise_add(variance.x, variance.y));
        if abs(precise_add(center, -extreme))>deviation {
            candidate = extreme;
        }
    }
    repaired[i] = candidate;
}

@compute @workgroup_size(8, 8)

fn blue_guided_restore(@builtin(global_invocation_id) id: vec3<u32>) {
    let w = params.shape.z;
    let h = params.shape.w;
    if id.x >= w || id.y >= h {
        return;
    }
    let i = id.y*w+id.x;
    if id.x<5u || id.x+5u >= w || id.y<5u || id.y+5u >= h {
        for (var c = 0u;c<3u;c++) {
            rgb[i*3u+c] = max(0., signed_guide[i*3u+c]);
        }
        residual[i] = 1.;
        return;
    }
    let center = vec3(signed_guide[i*3u], signed_guide[i*3u+1u], signed_guide[i*3u+2u]);
    let maximum = max(center.x, max(center.y, center.z));
    var range_scale = 25.;
    if maximum>1000. {
        range_scale = precise_divide(precise_multiply(maximum, 25.), 1000.);
    }
    var spatial_scale = 1.;
    if params.controls.y != 0. {
        let amount = clamp(precise_divide(precise_add(maximum, -ADAPTIVE_RANGE_LOW), ADAPTIVE_RANGE_HIGH - ADAPTIVE_RANGE_LOW), 0., 1.);
        let other = precise_add(1., -amount);
        spatial_scale = fma(amount, ADAPTIVE_SPATIAL_MAX, other);
        range_scale = fma(amount, ADAPTIVE_RANGE_MAX, precise_multiply(other, 25.));
    }
    let x0 = i32(id.x/2u)-2;
    let y0 = i32(id.y/2u)-2;
    let parity = (id.y%2u)*25u+(id.x%2u)*50u;
    var total = 0.;
    var weighted_blue = 0.;
    var channels = vec3(0.);
    var j = 0u;
    for (var dy = 0;dy<5;dy++) {
        for (var dx = 0;dx<5;dx++) {
            let p = (u32(y0+dy)*params.shape.x+u32(x0+dx))*3u;
            let g = vec3(source[p], source[p+1u], source[p+2u]);
            let distance = precise_add(precise_add(abs(precise_add(g.x, -center.x)), abs(precise_add(g.y, -center.y))), abs(precise_add(g.z, -center.z)));
            var spatial_weight = spatial[parity+j].y;
            if params.controls.y != 0. { spatial_weight = exp(-precise_multiply(spatial[parity+j].x, spatial_scale)); }
            let weight = precise_multiply(precise_divide(1., precise_add(precise_divide(distance, range_scale), 1.)), spatial_weight);
            total = precise_add(total, weight);
            weighted_blue = fma(g.z, weight, weighted_blue);
            channels = vec3(precise_add(channels.x, precise_multiply(color[p], weight)), precise_add(channels.y, precise_multiply(color[p+1u], weight)), precise_add(channels.z, precise_multiply(color[p+2u], weight)));
            j++;
        }
    }
    let mean_blue = precise_divide(weighted_blue, total);
    var ratio = 1.;
    let b = blue[i];
    if mean_blue>0. {
        ratio = precise_divide(precise_add(max(0., b), BLUE_RATIO_OFFSET), precise_add(mean_blue, BLUE_RATIO_OFFSET));
        if b >= HIGHLIGHT_FADE_START && ratio<1. {
            let fade = clamp(precise_divide(precise_add(b, -HIGHLIGHT_FADE_START), HIGHLIGHT_FADE_SPAN), 0., 1.);
            ratio = fma(precise_add(ratio, -1.), precise_add(1., -fade), 1.);
        }
    }
    let nearest = ((id.y/2u)*params.shape.x+id.x/2u)*3u;
    let red = source[nearest];
    let green = source[nearest+1u];
    let bguide = source[nearest+2u];
    let chroma = precise_divide(fma(bguide, -2., precise_add(red, green)), max(.0001, bguide));
    let gate = precise_add(1., -precise_divide(params.controls.x, precise_add(exp(fma(chroma, -4., 7.)), 1.)));
    if ratio >= 1. {
        ratio = fma(gate, precise_add(ratio, -1.), 1.);
    }
    else {
        ratio = precise_divide(1., fma(gate, precise_add(precise_divide(1., ratio), -1.), 1.));
    }
    residual[i] = clamp(ratio, MIN_RESIDUAL_GAIN, MAX_RESIDUAL_GAIN);
    for (var c = 0u;c<3u;c++) {
        rgb[i*3u+c] = trunc(clamp(precise_add(precise_divide(channels[c], total), .5), 0., RGB_CODE_MAX));
    }
}

@compute @workgroup_size(8, 8)
fn reduced_blue(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x >= params.shape.x || id.y >= params.shape.y {
        return;
    }
    let p = (id.y * 2u) * params.shape.z + id.x * 2u;
    repaired[id.y * params.shape.x + id.x] =
        (blue[p] + blue[p + 1u] + blue[p + params.shape.z] + blue[p + params.shape.z + 1u]) * CELL_MEAN_WEIGHT;
}

@compute @workgroup_size(8, 8)
fn reduced_restore(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x >= params.shape.x || id.y >= params.shape.y {
        return;
    }
    let i = id.y * params.shape.x + id.x;
    let guide_blue = source[i * 3u + 2u];
    var ratio = 1.;
    if guide_blue > 0. {
        ratio = (max(blue[i], 0.) + BLUE_RATIO_OFFSET) / (guide_blue + BLUE_RATIO_OFFSET);
        // The same-size route fades against the source guide, as in the LOW helper.
        if guide_blue >= HIGHLIGHT_FADE_START && ratio < 1. {
            ratio = fma(ratio - 1., 1. - clamp((guide_blue - HIGHLIGHT_FADE_START) / HIGHLIGHT_FADE_SPAN, 0., 1.), 1.);
        }
    }
    residual[i] = clamp(ratio, MIN_RESIDUAL_GAIN, MAX_RESIDUAL_GAIN);
    for (var c = 0u; c < 3u; c++) {
        rgb[i * 3u + c] = trunc(clamp(color[i * 3u + c], 0., RGB_CODE_MAX));
    }
}
