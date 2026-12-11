// Precise arithmetic, prepended to every kernel that calls a `precise_` function.
// Explicit fma fixes each rounding step: with plain operators the backend may
// fuse a product into a sum and lose the residual terms. A pair (high, low) is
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

// The exact product as a pair.
fn precise_product(a: f32, b: f32) -> vec2<f32> {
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

// Plain operators, adding the low parts one at a time.
fn precise_pair_add_plain(a: vec2<f32>, b: vec2<f32>) -> vec2<f32> {
    let hi = a.x + b.x;
    let v = hi - a.x;
    let lo = ((b.x - v) + (a.x - (hi - v))) + a.y + b.y;
    let result = hi + lo;
    return vec2(result, lo - (result - hi));
}

fn precise_pair_scale(a: vec2<f32>, b: f32) -> vec2<f32> {
    return precise_pair_add(precise_product(a.x, b), precise_product(a.y, b));
}

fn precise_pair_multiply(a: vec2<f32>, b: vec2<f32>) -> vec2<f32> {
    return precise_pair_add(precise_product(a.x, b.x), vec2(fma(a.x, b.y, a.y * b.x), a.y * b.y));
}

// Leaves out the product of the two low parts.
fn precise_pair_multiply_without_low_product(a: vec2<f32>, b: vec2<f32>) -> vec2<f32> {
    return precise_pair_add(precise_product(a.x, b.x), vec2(fma(a.x, b.y, a.y * b.x), 0.));
}

// Plain operators, which the backend may fuse.
fn precise_pair_multiply_plain(a: vec2<f32>, b: vec2<f32>) -> vec2<f32> {
    let hi = a.x * b.x;
    let lo = fma(a.x, b.x, -hi) + a.x * b.y + a.y * b.x;
    let result = hi + lo;
    return vec2(result, lo - (result - hi));
}

// A value times a pair, rounded to one f32, with plain operators.
fn precise_scale_by_pair(value: f32, gain: vec2<f32>) -> f32 {
    let product = value * gain.x;
    let error = fma(value, gain.x, -product);
    return product + (error + value * gain.y);
}

// Metal's division may be off by one ulp. One correction step from the
// remainder restores the rounded quotient.
fn precise_divide(a: f32, b: f32) -> f32 {
    let q = a / b;
    return fma(1., q, fma(-q, b, a) / b);
}

// As `precise_divide`, but zero operands, NaN and overflow return the plain quotient.
fn precise_divide_guarded(a: f32, b: f32) -> f32 {
    let q = a / b;
    if a == 0. || b == 0. || q != q || abs(q) > 3.402823e38 {
        return q;
    }
    return precise_add(q, fma(-q, b, a) / b);
}

// As `precise_divide`, multiplying the remainder by the reciprocal.
fn precise_divide_by_reciprocal(a: f32, b: f32) -> f32 {
    let quotient = a / b;
    return fma(fma(-quotient, b, a), 1. / b, quotient);
}

// A pair divided by a value, with the remainder taken as a pair.
fn precise_pair_divide(a: vec2<f32>, b: f32) -> vec2<f32> {
    let q = a.x / b;
    let r = precise_pair_add(a, -precise_product(q, b));
    return precise_pair_add(vec2(q, 0.), vec2((r.x + r.y) / b, 0.));
}

// A pair divided by a value, with the remainder from one fma.
fn precise_pair_divide_fma_remainder(a: vec2<f32>, b: f32) -> vec2<f32> {
    let q = a.x / b;
    let residual = fma(-q, b, a.x) + a.y;
    return precise_pair_add(vec2(q, 0.), vec2(residual / b, 0.));
}
