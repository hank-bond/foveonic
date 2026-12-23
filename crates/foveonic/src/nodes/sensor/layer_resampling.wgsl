// Four-point resampling shared by the steps that move sensor layers. The step
// defines `sample`, which reads one layer and repeats the frame's edge.

// Cubic interpolation keeps more fine detail than a linear blend and returns
// the sample itself at a whole position.
fn cubic(t: f32) -> vec4<f32> {
    let t2 = t * t;
    let t3 = t2 * t;
    return 0.5 * vec4(2. * t2 - t3 - t, 3. * t3 - 5. * t2 + 2., 4. * t2 - 3. * t3 + t, t3 - t2);
}

fn resample(layer: u32, cell: vec2<u32>, offset: vec2<f32>) -> f32 {
    let whole = floor(offset);
    let horizontal = cubic(offset.x - whole.x);
    let vertical = cubic(offset.y - whole.y);
    let first = vec2<i32>(cell) + vec2<i32>(whole) - 1;
    var value = 0.;
    for (var y = 0; y < 4; y++) {
        var row = 0.;
        for (var x = 0; x < 4; x++) {
            row += horizontal[x] * sample(layer, first + vec2(x, y));
        }
        value += vertical[y] * row;
    }
    return value;
}
