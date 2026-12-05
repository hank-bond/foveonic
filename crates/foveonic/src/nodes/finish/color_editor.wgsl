// Shared guide selects colors; edits preserve the source's reconstruction and code units.
struct Params {
    shape: vec4<u32>, values: vec4<f32>, bands: array<vec4<f32>, 8>,
    master: vec4<f32>, luma: vec4<f32>, guide_matrix: array<vec4<f32>, 3>,
    to_srgb: array<vec4<f32>, 3>, from_srgb: array<vec4<f32>, 3>,
    protection: vec4<f32>,
}
@group(0) @binding(0) var<storage, read> src: array<f32>;
@group(0) @binding(1) var<uniform> p: Params;
@group(0) @binding(2) var<storage, read_write> dst: array<f32>;
@group(0) @binding(3) var<storage, read> aux: array<f32>;
const MAX_TRANSFER_STOPS: f32 = 6.;
const RANGE_SIGMA_STOPS: f32 = 0.5;
const SPATIAL_SIGMA_FRACTION: f32 = 0.5;
// Normalized Hue ±1 rotates chroma by ±30 degrees.
const MAX_HUE_RADIANS: f32 = 0.5235987756;
fn valid(id: vec3<u32>) -> bool { return all(id.xy < p.shape.xy); }
fn rgb(i: u32) -> vec3<f32> { let n=i*3u; return vec3(src[n],src[n+1u],src[n+2u]); }
fn transform(v: vec3<f32>, rows: array<vec4<f32>,3>) -> vec3<f32> {
    return vec3(dot(v,rows[0].xyz),dot(v,rows[1].xyz),dot(v,rows[2].xyz));
}
// Each adjustment carries its guide's log brightness, so smoothing never rereads
// the guide. Lightness-only and monochrome edits store only gain and brightness.
fn stride() -> u32 { if p.values.y==0. { return 2u; } return 4u; }
fn store_adjustment(i: u32, v: vec3<f32>, log_y: f32) {
    let n=i*stride();
    if p.values.y==0. { dst[n]=v.z; dst[n+1u]=log_y; }
    else { dst[n]=v.x; dst[n+1u]=v.y; dst[n+2u]=v.z; dst[n+3u]=log_y; }
}
// Horizontal smoothing reads the map from `src`; the apply pass reads it from `aux`.
fn adjustment_value(in_aux: bool, n: u32) -> f32 { if in_aux { return aux[n]; } return src[n]; }
fn adjustment_at(in_aux: bool, i: u32) -> vec4<f32> {
    let n=i*stride();
    if p.values.y==0. { return vec4(0.,0.,adjustment_value(in_aux,n),adjustment_value(in_aux,n+1u)); }
    return vec4(adjustment_value(in_aux,n),adjustment_value(in_aux,n+1u),
        adjustment_value(in_aux,n+2u),adjustment_value(in_aux,n+3u));
}
fn log_brightness(guide: vec3<f32>) -> f32 {
    return log2(max(dot(guide,p.luma.xyz),p.values.x*SIGNAL_FLOOR));
}
const BOUNDARY: u32 = BOUNDARY_CLAMP;
// Edge-aware smoothing along one axis, weighted by distance and brightness difference.
fn smoothed(in_aux: bool, id: vec2<u32>, axis: u32) -> vec4<f32> {
    let center=adjustment_at(in_aux,id.y*p.shape.x+id.x).w;
    let radius=i32(p.shape.z);
    var sum=vec3(0.); var total=0.;
    for(var k=-radius;k<=radius;k++) {
        var q=vec2<i32>(id);
        if axis==0u { q.x+=k; } else { q.y+=k; }
        let read=boundary(q,p.shape.xy,BOUNDARY);
        let value=adjustment_at(in_aux,read.y*p.shape.x+read.x);
        let difference=(value.w-center)/RANGE_SIGMA_STOPS;
        let distance=f32(k)/max(f32(radius)*SPATIAL_SIGMA_FRACTION,1.);
        let weight=exp(-0.5*(distance*distance+difference*difference));
        sum+=value.xyz*weight;
        total+=weight;
    }
    return vec4(sum/total,center);
}
@compute @workgroup_size(8,8)
fn color_editor_filter(@builtin(global_invocation_id) id: vec3<u32>) {
    if !valid(id) { return; }
    let value=smoothed(false,id.xy,0u);
    store_adjustment(id.y*p.shape.x+id.x,value.xyz,value.w);
}
@compute @workgroup_size(8,8)
fn color_editor_apply(@builtin(global_invocation_id) id: vec3<u32>) {
    if !valid(id) { return; }
    let i=id.y*p.shape.x+id.x; let n=i*3u;
    // The vertical pass runs here, so its result never needs its own image.
    let control=smoothed(true,id.xy,1u).xyz;
    var result=rgb(i)*exp2(control.z);
    // Lightness-only edits avoid all color-space round trips, including in monochrome.
    if control.x!=0. || control.y!=0. {
        var normalized=result/p.values.z;
        var lab=to_lab(transform(normalized,p.to_srgb));
        let angle=control.x*MAX_HUE_RADIANS;
        if angle!=0. {
            lab=rotate_chroma(lab,angle);
            normalized=transform(from_lab(lab),p.from_srgb);
        }
        let graded=perceptual_saturate(normalized,lab,control.y,0.,p.protection.x!=0.,p.from_srgb);
        if angle!=0. || any(graded!=normalized) { result=graded*p.values.z; }
    }
    dst[n]=result.x; dst[n+1u]=result.y; dst[n+2u]=result.z;
}
