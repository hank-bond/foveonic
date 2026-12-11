struct Params {
    // Width, entry count, invocations per dispatch row, reserved.
    shape: vec4<u32>
}
@group(0) @binding(0) var<uniform> p: Params;
// Pixel index and nonzero state, sorted and unique by index.
@group(0) @binding(1) var<storage, read> entries: array<vec2<u32>>;
@group(0) @binding(2) var<storage, read_write> defects: array<atomic<u32>>;

// Neighbouring entries can share a word, so each sets its own bits atomically.
@compute @workgroup_size(64)
fn expand_defects(@builtin(global_invocation_id) id: vec3<u32>) {
    let slot = id.y * p.shape.z + id.x;
    if slot < p.shape.y {
        let entry = entries[slot];
        let x = entry.x % p.shape.x;
        let y = entry.x / p.shape.x;
        atomicOr(&defects[defect_word(x, y, p.shape.x)], entry.y << defect_shift(x));
    }
}
