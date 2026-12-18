@compute @workgroup_size(1)
fn dehaze_estimate() {
    for(var b=0u;b<256u;b++) { histogram[b]=vec4(0u); }
    var count=0u;
    let radius=p.selection.x;
    for(var y=0u;y<p.shape.w;y++) { for(var x=0u;x<p.shape.z;x++) {
        let index=y*p.shape.z+x;
        let rgb=pixels[index];
        histogram[rgb.x>>8u].x++;
        histogram[rgb.y>>8u].y++;
        histogram[rgb.z>>8u].z++;
        // The serial test oracle also covers manual brightness calibration.
        if p.normalization.y>0.5 { continue; }
        if x<radius || y<radius || x+radius>=p.shape.z || y+radius>=p.shape.w { continue; }
        let score=dark[index];
        if score==0u || rgb.w>p.selection.y { continue; }
        let candidate=vec4(score,rgb.w,index,0u);
        if count<p.selection.z {
            var child=count; count++;
            loop {
                if child==0u { break; }
                let parent=(child-1u)/2u;
                if !worse(candidate,heap[parent]) { break; }
                heap[child]=heap[parent]; child=parent;
            }
            heap[child]=candidate;
        } else if worse(heap[0],candidate) {
            var parent=0u;
            loop {
                var child=parent*2u+1u;
                if child>=count { break; }
                if child+1u<count { if worse(heap[child+1u],heap[child]) { child++; } }
                if !worse(heap[child],candidate) { break; }
                heap[parent]=heap[child]; parent=child;
            }
            heap[parent]=candidate;
        }
    }}
    var sum=vec3(0u);
    for(var i=0u;i<count;i++) { sum+=pixels[heap[i].z].xyz; }
    let color=vec3<f32>(sum)/(65535.*f32(max(count,1u)));
    write_estimate(color, count);
}
