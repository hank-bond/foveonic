fn analysis_point(id: vec2<u32>) -> vec2<u32> {
    return context.bounds.xy + min(vec2<u32>((vec2<f32>(id)+0.5) * vec2<f32>(context.bounds.zw-context.bounds.xy) / vec2<f32>(context.shape.zw)), context.bounds.zw-context.bounds.xy-1u);
}
@compute @workgroup_size(8,8)
fn histogram(@builtin(global_invocation_id) id: vec3<u32>) {
    if any(id.xy >= context.shape.zw) { return; }
    let point = analysis_point(id.xy);
    let rgb = pixel(point);
    let y = dot(rgb, context.luma.xyz) / context.values.x;
    if y <= exp2(-14.0) { return; }
    let light = log2(y);
    let base = encoded_guide(point) * 8.0 - 8.0;
    let residual = light-base;
    let peak = max(max(rgb.x,rgb.y),rgb.z) / context.values.x;
    let peak_ratio = max(0.0, log2(max(peak/y,1.0)));
    let b = u32(clamp(floor((base+12.0)*4.0),0.0,63.0));
    let d = u32(clamp(floor((residual+1.0)*4.0),0.0,7.0));
    let c = u32(clamp(round(peak_ratio*2.0),0.0,7.0));
    let slot = (b*8u+d)*8u+c;
    let p = vec2<i32>(point);
    let g2 = light_gradient(p, i32(context.toe.z));
    let g8 = light_gradient(p, i32(context.toe.w));
    // A cross-scale structure proxy, not a calibrated noise or HVS model.
    let structure = clamp(sqrt(max(dot(g2,g8),0.0))/0.3,0.0,1.0);
    atomicAdd(&counts[slot],1u);
    // The lattice holds 2^16 samples, so these sums stay far below 2^32.
    atomicAdd(&counts[BIN_COUNT+slot], u32(round(structure*1024.0)));
}
fn reference_amounts() -> vec4<f32> {
    return vec4<f32>(0.0,reference[0],reference[1],reference[2]);
}
fn trial_count() -> u32 { return select(CANDIDATES,REFINE_TRIALS,context.analysis.z>0.0); }
fn adjustment(id: u32) -> vec4<f32> {
    if context.analysis.z>0.0 {
        if id==27u { return reference_amounts(); }
        if id==28u { return vec4<f32>(0.0); }
        let offset=vec3<f32>(f32(id%3u)-1.0,f32((id/3u)%3u)-1.0,f32(id/9u)-1.0);
        let center=vec3<f32>(chosen[0],-chosen[1],-chosen[2]);
        let point=clamp(center+offset*context.analysis.z,vec3<f32>(0.0),vec3<f32>(1.0));
        return vec4<f32>(0.0,point.x,-point.y,-point.z);
    }
    // Search positions stay fixed as the user changes a profile cap.
    return vec4<f32>(0.0,f32(id/24u)/3.0,-f32((id/6u)%4u)/3.0,-f32(id%6u)/5.0);
}
fn displayed(light: f32, base: f32, amounts: vec4<f32>) -> f32 {
    return tone(light + log2(max(hdr_gain(light-context.values.y,base-context.values.y,amounts),1e-8)));
}
// Each candidate's score sums thousands of independent terms. One workgroup
// scores one candidate: every lane sums a fixed stride of terms, then a tree
// adds the lanes. The order depends only on term indices, so it is the same
// for every section and Whole render.
const SCORE_LANES: u32 = 256u;
var<workgroup> score_sums: array<vec4<f32>, SCORE_LANES>;
var<workgroup> score_peaks: array<vec4<f32>, SCORE_LANES>;
// Adds the lanes' sums and keeps their largest peaks. Every lane must call it;
// the result is in element 0.
fn reduce_score_lanes(lane: u32) {
    for(var stride=SCORE_LANES/2u;stride>0u;stride/=2u) {
        workgroupBarrier();
        if lane<stride {
            score_sums[lane] += score_sums[lane+stride];
            score_peaks[lane] = max(score_peaks[lane],score_peaks[lane+stride]);
        }
    }
    workgroupBarrier();
}
// One histogram bin's loss factor and sample count. Empty bins return zero count.
fn global_term(slot: u32, amounts: vec4<f32>, strength: f32) -> vec2<f32> {
    let floor_target = mix(0.055,0.08,strength);
    let ceiling = mix(0.96,0.92,strength);
    let n = f32(atomicLoad(&counts[slot]));
    if n == 0.0 { return vec2<f32>(0.0); }
    let structure = f32(atomicLoad(&counts[BIN_COUNT+slot]))/(n*1024.0);
    let base = -12.0+(f32(slot/64u)+0.5)/4.0;
    let residual = -1.0+(f32((slot/8u)%8u)+0.5)/4.0;
    let peak_offset = f32(slot%8u)*0.5;
    let light = base+residual;
    let gain_ev = log2(max(hdr_gain(light-context.values.y,base-context.values.y,amounts),1e-8));
    let before = tone(light);
    let after = tone(light+gain_ev);
    let peak_after = tone(light+peak_offset+gain_ev);
    let dark_loss = pow(max(0.0,(floor_target-after)/floor_target),2.0)*structure;
    let clip_loss = pow(max(0.0,(peak_after-ceiling)/(1.0-ceiling)),2.0)*(0.15+structure);
    let delta = 0.04+0.12*structure;
    let contrast_before = max(0.0,tone(light+delta)-tone(light-delta));
    let contrast_after = max(0.0,displayed(light+delta,base,amounts)-displayed(light-delta,base,amounts));
    let threshold = mix(0.006,0.01,strength);
    let visible_loss = pow(max(0.0,1.0-contrast_after/threshold),2.0)*structure;
    let contrast_loss = pow(max(0.0,1.0-contrast_after/max(contrast_before,threshold)),2.0)*structure;
    let useful_middle = smoothstep(0.08,0.2,before)*(1.0-smoothstep(0.7,0.95,before));
    let middle_loss = gain_ev*gain_ev*useful_middle*mix(0.25,0.10,strength);
    let shadow_risk = max(gain_ev,0.0)*max(gain_ev,0.0)*(1.0-structure)*0.03;
    return vec2<f32>(4.0*dark_loss+3.0*clip_loss+visible_loss+0.5*contrast_loss+middle_loss+shadow_risk, n);
}
// Every lane of the workgroup must call it and receives the score.
fn global_score(amounts: vec4<f32>, strength: f32, lane: u32) -> f32 {
    var score = 0.0;
    var total = 0.0;
    for(var slot=lane;slot<BIN_COUNT;slot+=SCORE_LANES) {
        let term = global_term(slot,amounts,strength);
        score += term.y*term.x;
        total += term.y;
    }
    score_sums[lane] = vec4<f32>(score,total,0.0,0.0);
    score_peaks[lane] = vec4<f32>(0.0);
    reduce_score_lanes(lane);
    let sums = score_sums[0];
    workgroupBarrier();
    return sums.x/max(sums.y,1.0)+0.003*dot(amounts,amounts);
}
@compute @workgroup_size(SCORE_LANES)
fn fit(@builtin(workgroup_id) group: vec3<u32>, @builtin(local_invocation_index) lane: u32) {
    if group.x >= CANDIDATES { return; }
    let amounts = adjustment(group.x);
    let score = global_score(amounts,context.values.z,lane);
    if lane == 0u { candidates[group.x] = vec4<f32>(score,amounts.yzw); }
}
@compute @workgroup_size(1)
fn select_fit() {
    let n=trial_count();
    var best=candidates[0].x;
    for(var i=1u;i<n;i++) { best=min(best,candidates[i].x); }
    var sum=vec3<f32>(0.0); var weight=0.0;
    // Blend nearly tied solutions to avoid whole-correction jumps.
    for(var i=0u;i<n;i++) {
        let w=exp(clamp((best-candidates[i].x)/0.006,-80.0,0.0));
        sum+=w*candidates[i].yzw; weight+=w;
    }
    var amounts=vec4<f32>(0.0,sum/max(weight,1e-30));
    let neutral_score=candidates[select(0u,28u,context.analysis.z>0.0)].x;
    // No measured improvement should produce no correction, even for a flat photo.
    let confidence_span=select(0.01,0.0001,context.analysis.w>0.5);
    amounts*=smoothstep(0.0,confidence_span,max(0.0,neutral_score-best));
    chosen[0]=amounts.y; chosen[1]=amounts.z; chosen[2]=amounts.w;
    chosen[3]=best; chosen[4]=neutral_score;
}
@compute @workgroup_size(SCORE_LANES)
fn refine(@builtin(workgroup_id) group: vec3<u32>, @builtin(local_invocation_index) lane: u32) {
    if group.x>=trial_count() { return; }
    let amounts=adjustment(group.x);
    var score=global_score(amounts,context.values.z,lane);
    if context.analysis.w>0.5 { score+=regional_score(amounts,context.values.z,lane); }
    if lane == 0u { candidates[group.x]=vec4<f32>(score,amounts.yzw); }
}
