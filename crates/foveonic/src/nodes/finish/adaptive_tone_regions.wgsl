// Regional scoring in calibrated, color-mode RGB.
struct Region {
    all: vec4<f32>, // mean log light, mean base, coherent structure, log standard deviation
    bright: vec4<f32>, // mean light, base, peak offset, log standard deviation
    dark: vec4<f32>, // mean light, base, coherent structure, log standard deviation
    support: vec4<f32>, // bright count, dark count, valid count, reserved
}
@group(0) @binding(8) var<storage, read_write> samples: array<vec4<f32>>;
@group(0) @binding(9) var<storage, read_write> regions: array<Region>;
const REGION_COUNT: u32 = 1235u; // 31² + 15² + 7² overlapping windows

@compute @workgroup_size(8,8)
fn sample_regions(@builtin(global_invocation_id) id: vec3<u32>) {
    if any(id.xy >= context.shape.zw) { return; }
    let point = analysis_point(id.xy);
    let rgb = pixel(point);
    let y = dot(rgb,context.luma.xyz)/context.values.x;
    let index = id.y*context.shape.z+id.x;
    if y<=exp2(-14.0) { samples[index]=vec4<f32>(-32.0,0.0,0.0,0.0); return; }
    let p=vec2<i32>(point);
    let g2 = light_gradient(p, i32(context.toe.z));
    let g8 = light_gradient(p, i32(context.toe.w));
    let coherence=clamp(sqrt(max(dot(g2,g8),0.0))/0.3,0.0,1.0);
    let peak=max(max(rgb.x,rgb.y),rgb.z)/context.values.x;
    samples[index]=vec4<f32>(log2(y),encoded_guide(point)*8.0-8.0,max(0.0,log2(max(peak/y,1.0))),coherence);
}
fn window(index:u32)->vec3<u32> {
    if index<961u { return vec3<u32>((index%31u)*8u,(index/31u)*8u,16u); }
    let middle=index-961u;
    if middle<225u { return vec3<u32>((middle%15u)*16u,(middle/15u)*16u,32u); }
    let large=middle-225u;
    return vec3<u32>((large%7u)*32u,(large/7u)*32u,64u);
}
// One workgroup summarizes each region with the fixed-stride, fixed-tree
// pattern of the candidate scores, in 64 lanes for windows of up to 64 x 64.
const SUMMARY_LANES: u32 = 64u;
var<workgroup> summary_parts: array<array<vec4<f32>,4>,SUMMARY_LANES>; // all, bright, dark, support
@compute @workgroup_size(SUMMARY_LANES)
fn summarize_regions(@builtin(workgroup_id) group:vec3<u32>, @builtin(local_invocation_index) lane:u32) {
    if group.x>=REGION_COUNT { return; }
    let w=window(group.x);
    var sum=vec4<f32>(0.0);
    var high=vec4<f32>(0.0);
    var low=vec4<f32>(0.0);
    var support=vec4<f32>(0.0);
    for(var i=lane;i<w.z*w.z;i+=SUMMARY_LANES) {
        let v=samples[(w.y+i/w.z)*context.shape.z+w.x+i%w.z];
        if v.x < -20.0 { continue; }
        sum+=vec4<f32>(v.x,v.y,v.w,v.x*v.x);
        support.z+=1.0;
        let bright_weight=smoothstep(0.80,0.90,tone(v.x+v.z));
        let dark_weight=(1.0-smoothstep(0.15,0.25,tone(v.x)))*smoothstep(0.03,0.08,v.w);
        high+=bright_weight*vec4<f32>(v.x,v.y,v.z,v.x*v.x);
        low+=dark_weight*vec4<f32>(v.x,v.y,v.w,v.x*v.x);
        support.x+=bright_weight;
        support.y+=dark_weight;
    }
    summary_parts[lane]=array<vec4<f32>,4>(sum,high,low,support);
    for(var stride=SUMMARY_LANES/2u;stride>0u;stride/=2u) {
        workgroupBarrier();
        if lane<stride {
            for(var k=0u;k<4u;k++) { summary_parts[lane][k]+=summary_parts[lane+stride][k]; }
        }
    }
    workgroupBarrier();
    if lane!=0u { return; }
    sum=summary_parts[0][0];high=summary_parts[0][1];low=summary_parts[0][2];support=summary_parts[0][3];
    sum/=max(support.z,1.0);
    high/=max(support.x,1.0);
    low/=max(support.y,1.0);
    sum.w=sqrt(max(sum.w-sum.x*sum.x,0.0));
    high.w=sqrt(max(high.w-high.x*high.x,0.0));
    low.w=sqrt(max(low.w-low.x*low.x,0.0));
    regions[group.x]=Region(sum,high,low,support);
}
fn displayed_peak(light:f32,base:f32,offset:f32,amounts:vec4<f32>)->f32 {
    let gain=log2(max(hdr_gain(light-context.values.y,base-context.values.y,amounts),1e-8));
    return tone(light+offset+gain);
}
// Every lane of the workgroup must call it and receives the score.
fn regional_score(amounts:vec4<f32>,strength:f32,lane:u32)->f32 {
    var bright_sum=0.0; var bright_max=0.0; var bright_count=0.0;
    var dark_sum=0.0; var dark_count=0.0; var guard=0.0;
    let anchor=reference_amounts();
    for(var i=lane;i<REGION_COUNT;i+=SCORE_LANES) {
        let r=regions[i];
        // Fade small supports in smoothly as exposure moves samples between ranges.
        let bright_weight=smoothstep(2.0,6.0,r.support.x);
        let dark_weight=smoothstep(2.0,6.0,r.support.y);
        if bright_weight>0.0 {
            let peak=r.bright.x+r.bright.z;
            let prominence=max(0.0,tone(peak)-tone(r.all.x));
            let ceiling_target=0.98-0.10*smoothstep(0.10,0.50,prominence)-0.03*strength;
            let gain=log2(max(hdr_gain(r.bright.x-context.values.y,r.bright.y-context.values.y,amounts),1e-8));
            let rendered_peak=tone(peak+gain);
            let glare=pow(max(0.0,(rendered_peak-ceiling_target)/(1.0-ceiling_target)),2.0);
            let delta=clamp(r.bright.w,0.02,0.4);
            let contrast=max(0.0,displayed_peak(r.bright.x+delta,r.bright.y,r.bright.z,amounts)-displayed_peak(r.bright.x-delta,r.bright.y,r.bright.z,amounts));
            let desired=min(0.06,r.bright.w*0.10);
            let detail=pow(max(0.0,1.0-contrast/max(desired,0.001)),2.0)*smoothstep(0.02,0.20,r.bright.w)*r.all.z;
            let loss=glare+0.25*detail;
            bright_sum+=bright_weight*loss; bright_max=max(bright_max,bright_weight*loss); bright_count+=bright_weight;
        }
        if dark_weight>0.0 {
            let after=displayed(r.dark.x,r.dark.y,amounts);
            let delta=clamp(r.dark.w,0.02,0.4);
            let contrast=max(0.0,displayed(r.dark.x+delta,r.dark.y,amounts)-displayed(r.dark.x-delta,r.dark.y,amounts));
            let desired=mix(0.008,0.012,strength);
            dark_sum+=dark_weight*pow(max(0.0,1.0-contrast/desired),2.0)*r.dark.z;
            dark_count+=dark_weight;
            let natural=displayed(r.dark.x,r.dark.y,anchor);
            let natural_contrast=max(0.0,displayed(r.dark.x+delta,r.dark.y,anchor)-displayed(r.dark.x-delta,r.dark.y,anchor));
            guard=max(guard,dark_weight*200.0*(pow(max(0.0,natural-after-0.002),2.0)+pow(max(0.0,natural_contrast-contrast-0.002),2.0)));
        }
    }
    score_sums[lane]=vec4<f32>(bright_sum,bright_count,dark_sum,dark_count);
    score_peaks[lane]=vec4<f32>(bright_max,guard,0.0,0.0);
    reduce_score_lanes(lane);
    let sums=score_sums[0];
    let peaks=score_peaks[0];
    workgroupBarrier();
    return peaks.y+0.02*sums.x/max(sums.y,1.0)+0.02*peaks.x+0.015*sums.z/max(sums.w,1.0);
}
@compute @workgroup_size(SCORE_LANES)
fn fit_regions(@builtin(workgroup_id) group: vec3<u32>, @builtin(local_invocation_index) lane: u32) {
    if group.x>=CANDIDATES { return; }
    let amounts=adjustment(group.x);
    let score=global_score(amounts,context.values.z,lane)+regional_score(amounts,context.values.z,lane);
    if lane==0u { candidates[group.x]=vec4<f32>(score,amounts.yzw); }
}
