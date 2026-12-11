// Neighbouring cells share output words, so they set their bytes atomically (byte_mask.wgsl).
@group(0) @binding(2) var<storage, read_write> destination: array<atomic<u32>>;

// Coverage masks keep each cell's maximum and recovery flags their union.
@compute @workgroup_size(8, 8)
fn pool_mask(@builtin(global_invocation_id) id: vec3<u32>) {
    if any(id.xy >= p.origin.zw) { return; }
    let cell = cell_bounds(id.xy);
    var category = 0u;
    for (var y = cell.first.y; y < cell.end.y; y++) {
        for (var x = cell.first.x; x < cell.end.x; x++) {
            let value = byte_value(source[byte_word(x, y, p.shape.x)], x);
            if p.controls.z == 1u { category = max(category, value); }
            else { category |= value; }
        }
    }
    if category == 0u { return; }
    for (var y = cell.output_first.y; y < cell.output_end.y; y++) {
        for (var x = cell.output_first.x; x < cell.output_end.x; x++) {
            atomicOr(&destination[byte_word(x, y, p.shape.z)], category << byte_shift(x));
        }
    }
}
