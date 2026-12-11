// Pooling geometry shared by float signals (pool.wgsl) and byte masks (pool_mask.wgsl).
struct Params { shape: vec4<u32>, controls: vec4<u32>, origin: vec4<u32>, start: vec4<u32> }
@group(0) @binding(0) var<storage, read> source: array<u32>;
@group(0) @binding(1) var<uniform> p: Params;

// A cell's input samples and the output pixels it writes. Each edge cell owns
// its adjacent halo, so its reduction runs only once.
struct Cell { first: vec2<u32>, end: vec2<u32>, output_first: vec2<u32>, output_end: vec2<u32> }
fn cell_bounds(cell: vec2<u32>) -> Cell {
    let first = p.start.xy + cell * p.controls.x;
    return Cell(
        first,
        min(p.shape.xy, first + vec2(p.controls.x)),
        select(p.origin.xy + cell, vec2<u32>(0), cell == vec2<u32>(0)),
        select(p.origin.xy + cell + vec2<u32>(1), p.shape.zw, cell + vec2<u32>(1) == p.origin.zw),
    );
}
