// Dark-channel candidate selection on a stable linear RGB analysis grid.
struct Basis {
    to_camera:array<vec4<f32>,3>, from_camera:array<vec4<f32>,3>,
    to_srgb:array<vec4<f32>,3>, from_srgb:array<vec4<f32>,3>, luma:vec4<f32>,
}
struct Estimate {
    shape: vec4<u32>, region: vec4<u32>, selection: vec4<u32>, partitions: vec4<u32>,
    normalization: vec4<f32>, basis:Basis,
}
@group(0) @binding(0) var<storage,read> src: array<f32>;
@group(0) @binding(1) var<uniform> p: Estimate;
@group(0) @binding(2) var<storage,read_write> pixels: array<vec4<u32>>;
@group(0) @binding(3) var<storage,read_write> horizontal: array<u32>;
@group(0) @binding(4) var<storage,read_write> dark: array<u32>;
@group(0) @binding(5) var<storage,read_write> result: array<vec4<f32>>;
var<workgroup> heap: array<vec4<u32>,1000>;
var<workgroup> histogram: array<vec4<u32>,256>;

fn analysis_rgb(point: vec2<u32>) -> vec3<u32> {
    let start=p.region.xy+point*p.region.zw/p.shape.zw;
    let end=p.region.xy+(point+1u)*p.region.zw/p.shape.zw;
    var sum=vec3(0.); var count=0u;
    for(var y=start.y;y<end.y;y++) { for(var x=start.x;x<end.x;x++) {
        let n=(y*p.shape.x+x)*3u;
        var rgb=vec3(src[n],src[n+1u],src[n+2u])*p.normalization.x;
        if p.selection.w!=0u { rgb=vec3(rgb.y); }
        else { rgb=vec3(dot(rgb,p.basis.to_camera[0].xyz),dot(rgb,p.basis.to_camera[1].xyz),dot(rgb,p.basis.to_camera[2].xyz)); }
        sum+=rgb; count++;
    }}
    return vec3<u32>(clamp(sum/f32(max(count,1u)),vec3(0.),vec3(1.))*65535.+0.5);
}
fn write_brightness_calibration() {
    let percentile_count=max(1u,p.shape.z*p.shape.w/100u);
    var lows=vec3(0.); var highs=vec3(1.);
    var low_count=vec3(0u); var high_count=vec3(0u);
    for(var b=0u;b<256u;b++) {
        let lc=histogram[b].xyz; let hc=histogram[255u-b].xyz;
        lows=select(lows,vec3(f32(b)/255.),low_count<vec3(percentile_count));
        highs=select(highs,vec3(f32(255u-b)/255.),high_count<vec3(percentile_count));
        low_count+=lc; high_count+=hc;
    }
    lows=min(lows,vec3(.95)); highs=max(highs,vec3(.05));
    let center=sqrt(lows*highs);
    let narrow=highs<=4.*lows;
    lows=select(lows,min(vec3(.95),.5*center),narrow);
    highs=select(highs,max(vec3(.05),2.*center),narrow);
    result[1]=vec4(min(lows.x,min(lows.y,lows.z)),max(highs.x,max(highs.y,highs.z)),0.,0.);
}

fn write_estimate(camera_color: vec3<f32>, count: u32) {
    var color = camera_color;
    if p.selection.w==0u {
        color=vec3(dot(color,p.basis.to_srgb[0].xyz),dot(color,p.basis.to_srgb[1].xyz),dot(color,p.basis.to_srgb[2].xyz));
    }
    // Canonical storage and the swatch share this bounded color. Auto and manual
    // both convert it back through the same basis, so freezing Auto is exact.
    color=clamp(color,vec3(0.),vec3(1.));
    result[0]=vec4(color,select(0.,1.,count>0u && any(color>vec3(0.))));
    write_brightness_calibration();
}

// Smaller dark minima and brighter ties are worse candidates. Coordinates settle exact ties.
fn worse(a:vec4<u32>,b:vec4<u32>)->bool {
    return a.x<b.x || (a.x==b.x && (a.y>b.y || (a.y==b.y && a.z>b.z)));
}
