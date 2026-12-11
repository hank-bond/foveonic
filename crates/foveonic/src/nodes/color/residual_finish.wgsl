struct Params {
    shape: vec4<u32>, controls: vec4<f32>
}
@group(0) @binding(0) var<storage, read> source: array<f32>;
@group(0) @binding(1) var<storage, read> residual: array<f32>;
@group(0) @binding(2) var<storage, read> mask: array<u32>;
@group(0) @binding(3) var<uniform> params: Params;
@group(0) @binding(4) var<storage, read_write> destination: array<f32>;

fn signed16(value: f32)->f32 {
    let word = u32(i32(value))&65535u;
    return f32(select(i32(word), i32(word)-65536, word >= 32768u));
}

fn corrected(i: u32)->vec3<f32> {
    let gain = residual[i];
    return max(vec3(0.), vec3(precise_multiply(source[i*3u], gain), precise_multiply(source[i*3u+1u], gain), precise_multiply(source[i*3u+2u], gain)));
}

fn luma(c: vec3<f32>, factor: f32)->f32 {
    return precise_multiply(fma(c.z, .114, fma(c.x, .299, precise_multiply(c.y, .587))), factor);
}

fn doubling_weights(coordinate: u32)->vec4<i32> {
    return select(vec4(-3, 29, 111, -9), vec4(-9, 111, 29, -3), (coordinate%2u) != 0u);
}

// A half-size mask is doubled where it is read, so no full-size copy is stored.
// Each phase coefficient is an exact integer divided by 128, so the separable
// cubic has this exact numerator, bounded below 6 million for byte inputs.
// Clamping before the integer division preserves the reference's truncation.
fn mask_value(x: u32, y: u32)->u32 {
    if params.shape.w == 0u {
        return byte_value(mask[byte_word(x, y, params.shape.x)], x);
    }
    let size = params.shape.xy/2u;
    let wx = doubling_weights(x);
    let wy = doubling_weights(y);
    let left = i32((x+1u)/2u)-2;
    let top = i32((y+1u)/2u)-2;
    var sum = 0;
    for (var dy = 0u;dy<4u;dy++) {
        let sy = u32(clamp(top+i32(dy), 0, i32(size.y)-1));
        for (var dx = 0u;dx<4u;dx++) {
            let sx = u32(clamp(left+i32(dx), 0, i32(size.x)-1));
            sum += i32(byte_value(mask[byte_word(sx, sy, size.x)], sx))*wx[dx]*wy[dy];
        }
    }
    return u32(clamp(sum, 0, 255*16384)/16384);
}

@compute @workgroup_size(8, 8)

fn residual_sharp(@builtin(global_invocation_id) id: vec3<u32>) {
    let w = params.shape.x;
    let h = params.shape.y;
    if id.x >= w || id.y >= h {
        return;
    }
    let i = id.y*w+id.x;
    if id.x == 0u || id.y == 0u || id.x+1u == w || id.y+1u == h {
        destination[i] = 0.;
        return;
    }
    let scale = params.controls.x;
    let threshold = params.controls.y;
    let stronger = params.shape.z>1u;
    let factor = select(1., 3., stronger);
    let dead = select(precise_multiply(scale, min(threshold, 40.)), min(precise_multiply(scale, threshold), 320.), stronger);
    let absolute = select(precise_divide_guarded(2000., scale), 6000., stronger);
    let relative = select(.2, .35, stronger);
    let original = corrected(i);
    let center = luma(original, factor);
    var sums = corrected(i-w-1u);
    for (var j = 1u;j<9u;j++) {
        let delta = (i32(j/3u)-1)*i32(w)+i32(j%3u)-1;
        let c = corrected(u32(i32(i)+delta));
        sums = vec3(precise_add(sums.x, c.x), precise_add(sums.y, c.y), precise_add(sums.z, c.z));
    }
    let mean = vec3(precise_multiply(precise_add(sums.x, -original.x), .125), precise_multiply(precise_add(sums.y, -original.y), .125), precise_multiply(precise_add(sums.z, -original.z), .125));
    let difference = precise_add(center, -luma(mean, factor));
    var result = 0.;
    if abs(difference) >= dead {
        result = precise_multiply(precise_add(abs(difference), -dead), sign(difference));
    }
    result = clamp(result, -absolute, absolute);
    let limit = precise_multiply(relative, center);
    result = clamp(result, -limit, limit);
    result = clamp(result, -32760., 32760.);
    var sharp = signed16(precise_add(precise_multiply(result, 4.), .5));
    let damping = mask_value(id.x, id.y);
    if damping != 0u {
        let base = fma(params.controls.w, .25, 1.25);
        let delta = precise_multiply(base, precise_multiply(f32(damping), -.0039));
        // Native widens delta before adding one and multiplying signed detail.
        // The sum/product pair keeps an integer truncation boundary without Float64.
        let term = precise_multiply(delta, sharp);
        let low = fma(delta, sharp, -term);
        let high = precise_add(sharp, term);
        let vb = precise_add(high, -sharp);
        let error = precise_add(precise_add(precise_add(sharp, -precise_add(high, -vb)), precise_add(term, -vb)), low);
        var integer = trunc(high);
        if high == integer {
            if high>0. && error<0. {
                integer -= 1.;
            }
            else if high<0. && error>0. {
                integer += 1.;
            }
        }
        sharp = signed16(integer);
    }
    destination[i] = sharp;
}

fn residual_gain(i: u32) -> f32 {
    let r = residual[i];
    let adaptive = params.controls.z;
    var gain = 0.;
    if r>1. {
        gain = fma(precise_add(r, -1.), adaptive, 1.);
    }
    else {
        gain = precise_divide_guarded(-r, precise_add(fma(r, adaptive, -r), -adaptive));
    }
    return gain;
}

fn apply_residual_gain(gain: f32, value: f32) -> f32 {
    return trunc(clamp(precise_multiply(gain, value), 0., 65535.));
}

@compute @workgroup_size(8, 8)
fn residual_finish(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x >= params.shape.x || id.y >= params.shape.y {
        return;
    }
    let i = id.y*params.shape.x+id.x;
    let gain = residual_gain(i);
    for (var c = 0u;c<3u;c++) {
        destination[i*3u+c] = apply_residual_gain(gain, source[i*3u+c]);
    }
}

@compute @workgroup_size(8, 8)
fn residual_finish_in_place(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x >= params.shape.x || id.y >= params.shape.y {
        return;
    }
    let i = id.y*params.shape.x+id.x;
    let gain = residual_gain(i);
    for (var c = 0u;c<3u;c++) {
        destination[i*3u+c] = apply_residual_gain(gain, destination[i*3u+c]);
    }
}
