const BRIGHTNESS_OFFSET=5.;
@group(0) @binding(4) var<storage,read_write> output:array<f32>;




@compute @workgroup_size(8,8)
fn highlight_prepare(@builtin(global_invocation_id) id:vec3<u32>){
 let x=id.x;let y=id.y;if x>=p.shape.x||y>=p.shape.y{return;}let n=y*p.shape.x+x;let i=n*3u;
 let source=vec3(pixels[i],pixels[i+1u],pixels[i+2u]);let weighted=min(source,vec3(p.thresholds.x))*p.gains.xyz;store_rgb(n,weighted);
 work[p.shape.z*GREEN_MARKER+n]=f32(source.y>=p.thresholds.y);
 let flags=vec3<f32>(weighted>=p.gains.xyz*p.thresholds.x);work[p.shape.z*CLIPPED_MARKER+n]=f32(fma(1.,fma(1.,flags.x,flags.y),flags.z)>=1.);
 let converted=color(weighted,0u);let minimum=min(converted.x,min(converted.y,converted.z));work[p.shape.z*LOW_CAMERA_MARKER+n]=f32(f32(i32(minimum))<p.thresholds.z);
 var total=0.;if x>=2u&&x<p.shape.x-2u&&y>=2u&&y<p.shape.y-1u{
   // Only the central three rows have nonzero convolution weights.
   for(var dy=-1;dy<=1;dy++){for(var dx=-1;dx<=1;dx++){let weight=select(1.,0.25,dx!=0&&dy!=0);let neighbor=u32(i32(y)+dy)*p.shape.x+u32(i32(x)+dx);total=fma(weight,f32(original_rgb(neighbor).y>=p.thresholds.y),total);}}
 }
 store_green_mask(x,y,n,total);
}
@compute @workgroup_size(8,8)
fn highlight_classify(@builtin(global_invocation_id) id:vec3<u32>){
 let x=id.x;let y=id.y;if x>=p.shape.x||y>=p.shape.y{return;}let n=y*p.shape.x+x;let cells=p.shape.z;if p.controls.x!=0u{work[cells*DIRECTIONAL_MARKER+n]=select(0.,evidence_vector(n*2u).w,evidence_valid(n));return;}var ring=work[cells*CLIPPED_MARKER+n];
 if x>0u&&y>0u&&x<p.shape.x-1u&&y<p.shape.y-1u{var any_set=false;var any_clear=false;for(var dy=-1;dy<=1;dy++){for(var dx=-1;dx<=1;dx++){let v=work[cells*CLIPPED_MARKER+u32(i32(y)+dy)*p.shape.x+u32(i32(x)+dx)];any_set=any_set||v!=0.;any_clear=any_clear||v==0.;}}ring=f32(any_set&&any_clear);}
 var directional=0.;if x>=p.rectangle.x&&y>=p.rectangle.y&&x<p.rectangle.z&&y<p.rectangle.w&&work[cells*GREEN_MARKER+n]==0.{
   var count=0.;for(var dy=-1;dy<=1;dy++){for(var dx=-1;dx<=1;dx++){if dx!=0||dy!=0{count=count+work[cells*GREEN_MARKER+u32(i32(y)+dy)*p.shape.x+u32(i32(x)+dx)];}}}
   let value=load_rgb(n);let rg=(value.x+0.01)/(value.y+0.01);let bg=(value.z+0.01)/(value.y+0.01);
   if count>=1.&&(rg<NEUTRAL_RATIO_MIN||rg>NEUTRAL_RATIO_MAX||bg<NEUTRAL_RATIO_MIN||bg>NEUTRAL_RATIO_MAX){
    let offsets=array<i32,4>(-1,1,-i32(p.shape.x),i32(p.shape.x));for(var k=0u;k<4u;k++){let other=u32(i32(n)+offsets[k]);if work[cells*GREEN_MARKER+other]!=0.&&(load_rgb(other).y-value.y)/p.gains.y>p.thresholds.w{if k<2u{if directional!=1.{directional=directional+1.;}}else{directional=directional+2.;}}}
   }
 }
 work[cells*DIRECTIONAL_MARKER+n]=min(1.,fma(work[cells*LOW_CAMERA_MARKER+n],ring,directional));
}
fn is_directional(index:u32)->bool{return work[p.shape.z*DIRECTIONAL_MARKER+index]!=0.;}
// Fill a directional pixel linearly between the nearest anchors on its line,
// then match the source brightness. A run that reaches the edge keeps its
// source. Most runs cross a clipped rim and are short; a run along a straight
// edge costs each of its pixels at most one line length, no more than a
// per-line sweep.
fn interpolate_pixel(pixel:vec2<u32>,source:vec3<f32>,vertical:bool)->vec3<f32>{
 let length=select(p.shape.x,p.shape.y,vertical);
 let stride=select(1u,p.shape.x,vertical);
 let line=select(pixel.y*p.shape.x,pixel.x,vertical);
 let coordinate=select(pixel.x,pixel.y,vertical);
 var prior=coordinate;
 while prior>0u&&is_directional(line+(prior-1u)*stride){prior--;}
 var next=coordinate+1u;
 while next<length&&is_directional(line+next*stride){next++;}
 var interpolated=source;
 if prior>0u&&next<length{
  prior--;
  let start=load_rgb(line+prior*stride);
  let end=load_rgb(line+next*stride);
  interpolated=start+((end-start)*f32(coordinate-prior))/f32(next-prior);
 }
 let sm=fma(1.,fma(1.,source.x,source.y),source.z);let im=fma(1.,fma(1.,interpolated.x,interpolated.y),interpolated.z);
 let a=sm/3.+BRIGHTNESS_OFFSET;let b=im/3.+BRIGHTNESS_OFFSET;var ratio=1.;
 if sm!=0.&&im!=0.&&a!=0.&&b!=0.{ratio=a/b;if vertical{ratio=(a+BRIGHTNESS_OFFSET)/(b+BRIGHTNESS_OFFSET);}}
 return interpolated*ratio;
}
@compute @workgroup_size(8,8)
fn highlight_finish(@builtin(global_invocation_id) id:vec3<u32>){
 if id.x>=p.shape.x||id.y>=p.shape.y{return;}let n=id.y*p.shape.x+id.x;var value=load_rgb(n);
 let coverage=work[p.shape.z*DIRECTIONAL_MARKER+n];
 if coverage>0.{
  let a=interpolate_pixel(id.xy,value,false);
  let b=interpolate_pixel(id.xy,value,true);
  let square=fma(a,a,fma(b,b,vec3(0.)));
  let recovered=sqrt(square*0.5);
  if p.controls.x==0u||coverage==1.{value=recovered;}else{value=mix(value,recovered,coverage);}
 }
 value=finite(value);if p.shape.w==CHANNEL_EXTENSION{value=value/p.gains.xyz;let i=n*3u;output[i]=value.x;output[i+1u]=value.y;output[i+2u]=value.z;return;}if evidence_valid(n){value=(value+evidence_vector(n*2u+1u).xyz)/p.gains.xyz;}else{let amount=neutralization_weight(value);let transformed=color(value,INVERSE_CAMERA_MATRIX);let other=1.-amount;
 value=vec3(fma(amount,transformed.x,value.x*other),fma(amount,transformed.y,value.y*other),fma(amount,transformed.z,value.z*other))/p.gains.xyz;}let i=n*3u;output[i]=value.x;output[i+1u]=value.y;output[i+2u]=value.z;
}
