@group(0) @binding(2) var<storage, read_write> destination: array<u32>;

@compute @workgroup_size(8, 8)
fn pool_signal(@builtin(global_invocation_id) id: vec3<u32>) {
    if any(id.xy >= p.origin.zw) { return; }
    let cell = cell_bounds(id.xy);
    if p.controls.x == 1u {
        let input = (cell.first.y * p.shape.x + cell.first.x) * p.controls.y;
        for (var y = cell.output_first.y; y < cell.output_end.y; y++) {
            for (var x = cell.output_first.x; x < cell.output_end.x; x++) {
                let output = (y * p.shape.z + x) * p.controls.y;
                for (var c = 0u; c < p.controls.y; c++) { destination[output+c] = source[input+c]; }
            }
        }
        return;
    }
    // Keep the same row-mean then column-mean arithmetic for RGB and blue.
    // RGB components share loads and addressing instead of separate channel loops.
    var total = vec3(0.);
    for (var y = cell.first.y; y < cell.end.y; y++) {
        var row = vec3(0.);
        for (var x = cell.first.x; x < cell.end.x; x++) {
            let input = (y * p.shape.x + x) * p.controls.y;
            if p.controls.y == 3u {
                row += bitcast<vec3<f32>>(vec3(source[input], source[input+1u], source[input+2u]));
            } else { row.x += bitcast<f32>(source[input]); }
        }
        total += row / f32(cell.end.x - cell.first.x);
    }
    var mean = total / f32(cell.end.y - cell.first.y);
    if p.controls.z == 3u { mean = sign(mean) * floor(abs(mean) + vec3(0.5)); }
    for (var y = cell.output_first.y; y < cell.output_end.y; y++) {
        for (var x = cell.output_first.x; x < cell.output_end.x; x++) {
            let output = (y * p.shape.z + x) * p.controls.y;
            destination[output] = bitcast<u32>(mean.x);
            if p.controls.y == 3u {
                destination[output+1u] = bitcast<u32>(mean.y);
                destination[output+2u] = bitcast<u32>(mean.z);
            }
        }
    }
}
