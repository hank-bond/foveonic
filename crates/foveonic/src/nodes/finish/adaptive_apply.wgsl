// Estimation keeps its original integer lookup. Only application samples a
// different grid, with bilinear interpolation between compact cell centers.
// Gain anchors carry their block step. Map their center before changing lattices.
fn application_guide(point: vec2<f32>) -> f32 {
    if context.guide.shape.z == 0u { return encoded_guide(vec2<u32>(point)); }
    if SAME_GRID_APPLICATION {
        // Whole application also calculates padding anchors beside the photo.
        var sampling = context.guide;
        sampling.bounds = vec4<u32>(0u, 0u, sampling.shape.xy);
        let sample = brightness_sample(point, sampling);
        let top = mix(base_mask[sample.indices.x],base_mask[sample.indices.y],sample.phase.x);
        let bottom = mix(base_mask[sample.indices.z],base_mask[sample.indices.w],sample.phase.x);
        return mix(top,bottom,sample.phase.y);
    }
    let sample = brightness_sample(point, context.guide);
    let top = mix(base_mask[sample.indices.x],base_mask[sample.indices.y],sample.phase.x);
    let bottom = mix(base_mask[sample.indices.z],base_mask[sample.indices.w],sample.phase.x);
    return mix(top,bottom,sample.phase.y);
}
fn guide_ev(point:vec2<i32>)->f32 {
    if SAME_GRID_APPLICATION {
        // Same-grid Whole probes clamp to the photo, then use the containing
        // cell. Mapping the raw probe avoids clamping to a regional RGB halo.
        let p = vec3<f32>(vec2<f32>(point), 1.0);
        let mapped = vec2<f32>(dot(context.guide.mapping[0].xyz, p), dot(context.guide.mapping[1].xyz, p));
        let sample = vec2<u32>(clamp(mapped, vec2<f32>(context.guide.bounds.xy), vec2<f32>(context.guide.bounds.zw) - 1.0));
        return base_mask[brightness_cell_index(sample, context.guide.shape.xy, context.guide.shape.z)] * 8.0 - 8.0;
    }
    let p=vec2<u32>(clamp(point,vec2<i32>(context.bounds.xy),vec2<i32>(context.bounds.zw)-1));
    if context.guide.shape.z != 0u { return application_guide(vec2<f32>(point))*8.0-8.0; }
    return encoded_guide(p)*8.0-8.0;
}
fn local_structure(point:vec2<u32>)->f32 {
    let p=vec2<i32>(point);
    let fine = light_gradient(p, i32(context.toe.z));
    let broad = vec2<f32>(guide_ev(p+vec2<i32>(i32(context.toe.w),0))-guide_ev(p-vec2<i32>(i32(context.toe.w),0)), guide_ev(p+vec2<i32>(0,i32(context.toe.w)))-guide_ev(p-vec2<i32>(0,i32(context.toe.w))));
    // Require a native gradient that agrees with the existing filtered brightness guide.
    let coherence=clamp(sqrt(max(dot(fine,broad),0.0))/0.3,0.0,1.0);
    return smoothstep(0.05,0.25,coherence);
}
fn rescue_black(point:vec2<u32>,light:f32,base:f32,amounts:vec4<f32>,gain:f32)->f32 {
    if context.limits.w<=0.0 || context.toe.y<=0.0 || light<=-14.0 || any(point<context.bounds.xy) || any(point>=context.bounds.zw) { return gain; }
    let distance=min(max(0.0,context.toe.x-light-log2(max(gain,1e-8))),32.0);
    if distance<=0.0 { return gain; }
    let confidence=local_structure(point);
    if confidence<=0.0 { return gain; }
    let model=hdr_gain(light-context.values.y,base-context.values.y,amounts);
    let full=hdr_gain(light-context.values.y,base-context.values.y,vec4<f32>(1.0,amounts.yzw));
    let available=max(0.0,full/max(model,1e-8)-1.0);
    if available<=0.0 { return gain; }
    // A soft toe retains separation between dark tones and reaches exact black continuously.
    let desired=exp2(context.toe.y*distance*distance/(1.0+distance))-1.0;
    let amount=min(context.limits.w,desired/available)*confidence;
    return gain*(1.0+amount*available);
}
fn fitted_amounts(offset: u32) -> vec4<f32> {
    return vec4<f32>(0.0,fitted[offset],fitted[offset+1u],fitted[offset+2u]);
}
fn apply_gain(id: vec3<u32>) {
    let step = context.sampling.y;
    let half = (context.shape.xy+step-1u)/step;
    if any(id.xy >= half) { return; }
    let point = min(id.xy*step,context.shape.xy-1u);
    var brightness = 0.0;
    for(var dy=0u;dy<step;dy++) { for(var dx=0u;dx<step;dx++) {
        brightness += dot(pixel(min(point+vec2<u32>(dx,dy),context.shape.xy-1u)),context.luma.xyz);
    } }
    let light = log2(max(brightness/(f32(step*step)*context.values.x),exp2(-16.0)));
    let base = application_guide(vec2<f32>(point))*8.0-8.0;
    let amounts=capped(fitted_amounts(FITTED_SELECTED),context.limits);
    var gain=hdr_gain(light-context.values.y,base-context.values.y,amounts);
    let transition=smoothstep(0.20,0.35,tone(light));
    if transition<1.0 {
        let caps=select(context.limits,min(context.limits,context.natural_limits),context.values.z>0.5);
        let anchor=capped(fitted_amounts(FITTED_REFERENCE),caps);
        var floor_gain=hdr_gain(light-context.values.y,base-context.values.y,anchor);
        if context.values.z>0.5 {
            let global_amounts=capped(fitted_amounts(FITTED_INITIAL),caps);
            let global_gain=hdr_gain(light-context.values.y,base-context.values.y,global_amounts);
            floor_gain=max(floor_gain,mix(global_gain,floor_gain,transition));
        }
        gain=max(gain,mix(floor_gain,gain,transition));
    }
    gains_out[id.y*half.x+id.x]=rescue_black(point,light,base,amounts,gain);
}
