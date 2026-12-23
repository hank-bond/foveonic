// Native mono high-pass and quarter-code brightness-proportional final sharpening.
// Adapted with owner permission from Foveonic sharpen.rs at e47af35.
struct ScalarParams{source:vec4<u32>,value:vec4<f32>}
@group(0) @binding(0) var<storage,read> rgb:array<f32>;
@group(0) @binding(1) var<storage,read> detail:array<f32>;
@group(0) @binding(2) var<uniform> params:ScalarParams;
@group(0) @binding(3) var<storage,read_write> output_pixels:array<f32>;
fn color(p:u32)->vec3<f32>{return vec3(rgb[p*3u],rgb[p*3u+1u],rgb[p*3u+2u]);}
fn brightness(p:u32)->f32{let v=max(color(p),vec3(0.0));return min((v.x+v.y)+v.z,32767.0);}
