// Ordered color-cell inference follows the independently checked reference equations.
const CELL_SIDE=16u;
const CELL_MEAN_WEIGHT=1./256.;
const VALID_CELL_LOW=0.5;
const VALID_CELL_HIGH=1.;
const COLOR_COMPATIBILITY=0.015;
const MIN_FIT_CELLS=101u;
const MIN_STANDARD_DEVIATION=0.001;
const RECOVERY_START=0.95;
const RECOVERY_SPAN=0.050000012;
const BRIGHTNESS_OFFSET=5.;
const DEFAULT_SLOPES=vec3(0.4909, 2.4285, 0.7424);
const DEFAULT_INTERCEPTS=vec3(0.4948, -1.4353, 0.2762);
// Only a well-conditioned fitted G/B slope replaces the fallback regression.
const GB_SLOPE_MIN=0.3712;
const GB_SLOPE_MAX=2.9696;
const ORIGINAL_CELL=1.;
const PROPAGATED_CELL=2.;
@group(0) @binding(4) var<storage, read_write> grid: array<vec4<f32>>;
@group(0) @binding(6) var<storage, read_write> recovery_mask: array<atomic<u32>>;
@group(0) @binding(7) var<storage, read_write> coefficients: array<f32>;

fn ratios(value: vec3<f32>)->vec3<f32> {
    return vec3(precise_divide_guarded(value.x, max(1., value.y)), precise_divide_guarded(value.x, max(1., value.z)), precise_divide_guarded(value.y, max(1., value.z)));
}
fn median(v: vec3<f32>)->f32 {
    return max(min(v.x, v.y), min(max(v.x, v.y), v.z));
}
@compute @workgroup_size(8, 8)
fn dynamic_range_prepare(@builtin(global_invocation_id) id: vec3<u32>) {
    let x=id.x;
    let y=id.y;
    if x>=p.shape.x||y>=p.shape.y {
        return;
    }
    let n=y*p.shape.x+x;
    let i=n*3u;
    let source=vec3(pixels[i], pixels[i+1u], pixels[i+2u]);
    let limits=p.ceilings.xyz*p.gains.xyz;
    var value=min(source, p.ceilings.xyz)*p.gains.xyz;
    let flags=vec3<u32>(value>=limits);
    let count=flags.x+flags.y+flags.z;
    let original=original_rgb(n);
    work[p.shape.z*GREEN_MARKER+n]=f32(source.y>=p.thresholds.y);
    work[p.shape.z*CLIPPED_MARKER+n]=f32(count>=1u);
    if p.controls.x!=0u {work[p.shape.z*CLIPPED_MARKER+n]=f32(any(original>=p.ceilings.xyz));}
    if count>=2u {
        value=vec3(median(limits));
    }
    store_rgb(0u, n, value);
    var total=0.;
    if x>=2u&&x<p.shape.x-2u&&y>=2u&&y<p.shape.y-1u {
        for(var dy=-1;dy<=1;dy++) {
            for(var dx=-1;dx<=1;dx++) {
                let weight=select(1., 0.25, dx!=0&&dy!=0);
                let index=u32(i32(y)+dy)*p.shape.x+u32(i32(x)+dx);
                total=fma(weight, f32(original_rgb(index).y>=p.thresholds.y), total);
            }
        }
    }
    store_green_mask(id.x, id.y, n, total);
}
@compute @workgroup_size(8, 8)
fn dynamic_range_cells(@builtin(global_invocation_id) id: vec3<u32>) {
    let width=(p.shape.x+CELL_SIDE-1u)/CELL_SIDE;
    let height=(p.shape.y+CELL_SIDE-1u)/CELL_SIDE;
    if id.x>=width||id.y>=height {
        return;
    }
    let index=id.y*width+id.x;
    var sum=vec3(0.);
    var maximum=0.;
    let limits=p.ceilings.xyz*p.gains.xyz;
    // Only complete cells inside the active rectangle supply color evidence.
    // Partial edge cells remain invalid but still give every pixel a safe grid slot.
    if id.x>=p.rectangle.x/CELL_SIDE&&id.x<p.rectangle.z/CELL_SIDE&&id.y>=p.rectangle.y/CELL_SIDE&&id.y<p.rectangle.w/CELL_SIDE {
        for(var y=0u;y<CELL_SIDE;y++) {
            for(var x=0u;x<CELL_SIDE;x++) {
                let n=(id.y*CELL_SIDE+y)*p.shape.x+id.x*CELL_SIDE+x;
                let value=load_rgb(0u, n);
                sum=vec3(fma(value.x, CELL_MEAN_WEIGHT, sum.x), fma(value.y, CELL_MEAN_WEIGHT, sum.y), fma(value.z, CELL_MEAN_WEIGHT, sum.z));
                maximum=max(maximum, max(precise_divide_guarded(value.x, limits.x), max(precise_divide_guarded(value.y, limits.y), precise_divide_guarded(value.z, limits.z))));
                if p.controls.x!=0u&&work[p.shape.z*CLIPPED_MARKER+n]!=0. {maximum=max(maximum,1.);}
            }
        }
    }
    grid[index]=vec4(sum, f32(maximum>VALID_CELL_LOW&&maximum<VALID_CELL_HIGH));
}
fn relative(a: f32, b: f32)->f32 {
    return abs(precise_divide_guarded(precise_add(a, -b), precise_add(a, b)));
}
fn propagate(destination_index: u32, a: u32, b: u32) {
    if grid[destination_index].w!=0.||grid[a].w==0.||grid[b].w==0. {
        return;
    }
    let av=grid[a].xyz;
    let bv=grid[b].xyz;
    let tv=grid[destination_index].xyz;
    let ar=vec2(precise_divide_guarded(av.x, av.y), precise_divide_guarded(av.y, av.z));
    let br=vec2(precise_divide_guarded(bv.x, bv.y), precise_divide_guarded(bv.y, bv.z));
    let tr=vec2(precise_divide_guarded(tv.x, tv.y), precise_divide_guarded(tv.y, tv.z));
    if !(relative(ar.x, br.x)<COLOR_COMPATIBILITY&&relative(ar.y, br.y)<COLOR_COMPATIBILITY) {
        return;
    }
    if !((relative(ar.x, tr.x)<COLOR_COMPATIBILITY&&relative(br.x, tr.x)<COLOR_COMPATIBILITY)||(relative(ar.y, tr.y)<COLOR_COMPATIBILITY&&relative(br.y, tr.y)<COLOR_COMPATIBILITY)) {
        return;
    }
    let am=precise_divide_guarded(precise_add(precise_add(av.x, av.y), av.z), 3.);
    let bm=precise_divide_guarded(precise_add(precise_add(bv.x, bv.y), bv.z), 3.);
    grid[destination_index]=vec4(select(bv, av, am>=bm), PROPAGATED_CELL);
}
@compute @workgroup_size(1)
fn dynamic_range_fit() {
    let width=(p.shape.x+CELL_SIDE-1u)/CELL_SIDE;
    let height=(p.shape.y+CELL_SIDE-1u)/CELL_SIDE;
    let cells=width*height;
    for(var y=1u;y<height;y++) {
        for(var x=1u;x<width;x++) {
            let i=y*width+x;
            propagate(i, i-1u, i-width);
        }
    }
    for(var y=i32(height)-2;y>0;y--) {
        for(var x=i32(width)-2;x>0;x--) {
            let i=u32(y)*width+u32(x);
            propagate(i, i+1u, i+width);
        }
    }
    var count=0u;
    var sum=vec3(0.);
    for(var i=0u;i<cells;i++) {
        if grid[i].w==ORIGINAL_CELL {
            let v=ratios(grid[i].xyz);
            sum=vec3(precise_add(sum.x, v.x), precise_add(sum.y, v.y), precise_add(sum.z, v.z));
            count++;
        }
    }
    var slopes=DEFAULT_SLOPES;
    var intercepts=DEFAULT_INTERCEPTS;
    if count>=MIN_FIT_CELLS {
        let denominator=f32(count+1u);
        let means=vec3(precise_divide_guarded(precise_add(sum.x, 1.), denominator), precise_divide_guarded(precise_add(sum.y, 1.), denominator), precise_divide_guarded(precise_add(sum.z, 1.), denominator));
        var variance=vec3(0.);
        var covariance=vec3(0.);
        for(var i=0u;i<cells;i++) {
            if grid[i].w==ORIGINAL_CELL {
                let delta=means-ratios(grid[i].xyz);
                variance=vec3(fma(delta.x, delta.x, variance.x), fma(delta.y, delta.y, variance.y), fma(delta.z, delta.z, variance.z));
                covariance=vec3(fma(delta.x, delta.y, covariance.x), fma(delta.y, delta.z, covariance.y), fma(delta.z, delta.x, covariance.z));
            }
        }
        let delta=means-vec3(1.);
        let sd=sqrt(vec3(precise_divide_guarded(fma(delta.x, delta.x, variance.x), denominator), precise_divide_guarded(fma(delta.y, delta.y, variance.y), denominator), precise_divide_guarded(fma(delta.z, delta.z, variance.z), denominator)));
        let bounded=max(sd, vec3(MIN_STANDARD_DEVIATION));
        covariance=vec3(precise_divide_guarded(fma(delta.x, delta.y, covariance.x), denominator), precise_divide_guarded(fma(delta.y, delta.z, covariance.y), denominator), precise_divide_guarded(fma(delta.z, delta.x, covariance.z), denominator));
        let correlation=vec3(precise_divide_guarded(precise_divide_guarded(covariance.x, bounded.y), bounded.x), precise_divide_guarded(precise_divide_guarded(covariance.y, bounded.z), bounded.y), precise_divide_guarded(precise_divide_guarded(covariance.z, bounded.x), bounded.z));
        slopes=vec3(precise_divide_guarded(precise_multiply(sd.x, correlation.x), bounded.y), precise_divide_guarded(precise_multiply(sd.y, correlation.y), bounded.z), precise_divide_guarded(precise_multiply(sd.z, correlation.z), bounded.x));
        intercepts=vec3(fma(-slopes.x, means.y, means.x), fma(-slopes.y, means.z, means.y), fma(-slopes.z, means.x, means.z));
    }
    coefficients[0]=slopes.x;
    coefficients[1]=intercepts.x;
    coefficients[2]=slopes.y;
    coefficients[3]=intercepts.y;
    coefficients[4]=slopes.z;
    coefficients[5]=intercepts.z;
    coefficients[6]=f32(count);
}
@compute @workgroup_size(8, 8)
fn dynamic_range_apply(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x>=p.shape.x||id.y>=p.shape.y {
        return;
    }
    let n=id.y*p.shape.x+id.x;
    let source=load_rgb(0u, n);
    let limits=p.ceilings.xyz*p.gains.xyz;
    var result=source;
    var mask=0u;
    if p.shape.w==CHANNEL_EXTENSION {
        let normalized=vec3(precise_divide_guarded(source.x, limits.x), precise_divide_guarded(source.y, limits.y), precise_divide_guarded(source.z, limits.z));
        var classified=normalized;
        if p.controls.x!=0u {classified=max(normalized,original_rgb(n)/p.ceilings.xyz);}
        let maximum=max(classified.x, max(classified.y, classified.z));
        let cell=grid[(id.y/CELL_SIDE)*((p.shape.x+CELL_SIDE-1u)/CELL_SIDE)+id.x/CELL_SIDE];
        let cell_ratios=vec3(precise_divide_guarded(cell.x, cell.z), precise_divide_guarded(cell.x, cell.y), precise_divide_guarded(cell.y, cell.z));
        var gb_slope=coefficients[4];
        var gb_intercept=coefficients[5];
        if !(gb_slope>=GB_SLOPE_MIN&&gb_slope<=GB_SLOPE_MAX) {
            gb_slope=DEFAULT_SLOPES.z;
            gb_intercept=DEFAULT_INTERCEPTS.z;
        }
        for(var channel=0u;channel<3u;channel++) {
            let a=(channel+1u)%3u;
            let b=(channel+2u)%3u;
            if !(classified[channel]>RECOVERY_START&&classified[channel]==maximum&&classified[a]<1.&&classified[b]<1.) {
                continue;
            }
            let amount=clamp(precise_divide_guarded(precise_add(classified[channel], -RECOVERY_START), RECOVERY_SPAN), 0., 1.);
            var reconstructed=0.;
            if channel==0u {
                reconstructed=precise_multiply(source.z, fma(precise_divide_guarded(source.y, max(1., source.z)), coefficients[2], coefficients[3]));
            }
            else if channel==1u {
                reconstructed=precise_divide_guarded(source.x, max(MIN_STANDARD_DEVIATION, fma(precise_divide_guarded(source.x, max(1., source.z)), coefficients[0], coefficients[1])));
            }
            else {
                reconstructed=precise_divide_guarded(source.y, max(MIN_STANDARD_DEVIATION, fma(precise_divide_guarded(source.x, max(1., source.y)), gb_slope, gb_intercept)));
            }
            var ratio=precise_divide_guarded(reconstructed, source.z);
            if channel==1u {
                ratio=precise_divide_guarded(source.x, reconstructed);
            }
            else if channel==2u {
                ratio=precise_divide_guarded(source.y, reconstructed);
            }
            if cell.w!=0.&&precise_multiply(precise_add(cell_ratios.z, -1.), precise_add(ratio, -1.))<0. {
                if channel==0u {
                    reconstructed=precise_multiply(cell_ratios.x, source.z);
                }
                else if channel==1u {
                    reconstructed=precise_divide_guarded(source.x, cell_ratios.y);
                }
                else {
                    reconstructed=precise_divide_guarded(source.y, cell_ratios.z);
                }
            }
            var candidate=result;
            candidate[channel]=fma(reconstructed, amount, precise_multiply(precise_add(1., -amount), source[channel]));
            let old_sum=precise_add(precise_add(precise_add(source.x, source.y), source.z), BRIGHTNESS_OFFSET);
            let new_sum=precise_add(precise_add(precise_add(candidate.x, candidate.y), candidate.z), BRIGHTNESS_OFFSET);
            result=vec3(precise_divide_guarded(precise_multiply(candidate.x, old_sum), new_sum), precise_divide_guarded(precise_multiply(candidate.y, old_sum), new_sum), precise_divide_guarded(precise_multiply(candidate.z, old_sum), new_sum));
            mask=mask|(1u<<channel);
        }
        let clipped=vec3<u32>(normalized>=vec3(1.));
        if clipped.x+clipped.y+clipped.z==2u {
            result=vec3(median(limits));
        }
    }
    store_rgb(0u, n, result);
    if mask!=0u {
        atomicOr(&recovery_mask[byte_word(id.x, id.y, p.shape.x)], mask<<byte_shift(id.x));
    }
    let converted=color(result, 0u);
    let minimum=min(converted.x, min(converted.y, converted.z));
    work[p.shape.z*LOW_CAMERA_MARKER+n]=f32(f32(i32(minimum))<p.thresholds.z);
}
