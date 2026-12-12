struct Params { shape: vec4<u32>, controls: vec4<f32>, gains: vec4<f32> }
@group(0) @binding(0) var<storage, read> original: array<f32>;
@group(0) @binding(1) var<storage, read> filtered: array<f32>;
@group(0) @binding(2) var<storage, read> guide: array<i32>;
@group(0) @binding(3) var<storage, read> mask: array<u32>;
@group(0) @binding(4) var<uniform> params: Params;
@group(0) @binding(5) var<storage, read_write> destination: array<f32>;
@compute @workgroup_size(8, 8)
fn rgb_prefilter_blend(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x >= params.shape.x || id.y >= params.shape.y { return; }
    let pixel = id.y * params.shape.x + id.x;
    var factor = 0.0;
    if mask[pixel] == 2u { factor = 1.0; }
    else if mask[pixel] == 1u {
        let level = f32(guide[pixel]);
        let upper = fma(1.0, params.controls.y, params.controls.z);
        if level <= params.controls.y { factor = 1.0; }
        else if level < upper {
            let numerator = fma(-1.0, level, upper);
            let quotient = numerator / params.controls.z;
            factor = fma(1.0, quotient, fma(-quotient, params.controls.z, numerator) / params.controls.z);
        }
    }
    let complement = precise_pair_add(vec2<f32>(1.0, 0.0), vec2<f32>(-factor, 0.0));
    for (var ch = 0u; ch < 3u; ch++) {
        let i = pixel * 3u + ch;
        let term = precise_pair_scale(complement, filtered[i]);
        let narrowed = fma(1.0, term.x, term.y);
        destination[i] = fma(1.0, fma(original[i], factor, 0.0), narrowed);
    }
}
