// Precise arithmetic, prepended to every kernel that calls a `precise_` function.
// Steps whose rounding error is kept are written as fma: with plain operators
// the backend may fuse them and lose the residual terms. A pair (high, low) is
// an unevaluated sum carrying about twice the precision of one f32.

fn precise_add(a: f32, b: f32) -> f32 {
    return fma(1., a, b);
}

fn precise_subtract(a: f32, b: f32) -> f32 {
    return fma(-1., b, a);
}

fn precise_multiply(a: f32, b: f32) -> f32 {
    return fma(a, b, 0.);
}

fn precise_two_product(a: f32, b: f32) -> vec2<f32> {
    let high = fma(a, b, 0.);
    return vec2(high, fma(a, b, -high));
}

fn precise_pair_add(a: vec2<f32>, b: vec2<f32>) -> vec2<f32> {
    let sum = fma(1., a.x, b.x);
    let virtual_b = fma(-1., a.x, sum);
    let remainder_a = fma(-1., fma(-1., virtual_b, sum), a.x);
    let remainder_b = fma(-1., virtual_b, b.x);
    let error = fma(1., fma(1., remainder_a, remainder_b), fma(1., a.y, b.y));
    let high = fma(1., sum, error);
    return vec2(high, fma(-1., fma(-1., sum, high), error));
}

fn precise_pair_scale(a: vec2<f32>, b: f32) -> vec2<f32> {
    return precise_pair_add(precise_two_product(a.x, b), precise_two_product(a.y, b));
}

// A row of three pairs times a vector, summed y, x, z: callers' outputs were
// fixed with that order, and another order rounds differently.
fn precise_pair_dot(x: vec2<f32>, y: vec2<f32>, z: vec2<f32>, v: vec3<f32>) -> vec2<f32> {
    return precise_pair_add(precise_pair_add(precise_pair_scale(y, v.y), precise_pair_scale(x, v.x)), precise_pair_scale(z, v.z));
}

fn precise_pair_multiply(a: vec2<f32>, b: vec2<f32>) -> vec2<f32> {
    return precise_pair_add(precise_two_product(a.x, b.x), vec2(fma(a.x, b.y, a.y * b.x), a.y * b.y));
}

const PRECISE_LARGEST_CORRECTED_QUOTIENT: f32 = 3.402823e38;

// Metal's division may be off by one ulp. One correction step from the
// remainder restores the rounded quotient. Zero operands, NaN and overflow
// return the plain quotient, keeping signed zeros and nonfinite results.
fn precise_divide(a: f32, b: f32) -> f32 {
    let q = a / b;
    if a == 0. || b == 0. || q != q || abs(q) > PRECISE_LARGEST_CORRECTED_QUOTIENT {
        return q;
    }
    return precise_add(q, fma(-q, b, a) / b);
}

// A pair divided by a value, with the remainder taken as a pair.
fn precise_pair_divide(a: vec2<f32>, b: f32) -> vec2<f32> {
    let q = a.x / b;
    let r = precise_pair_add(a, -precise_two_product(q, b));
    return precise_pair_add(vec2(q, 0.), vec2(precise_divide(precise_add(r.x, r.y), b), 0.));
}
