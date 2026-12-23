@compute @workgroup_size(16, 8)
fn uv_convert(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x >= params.shape.x || id.y >= params.shape.y { return; }
    let i = (id.y * params.shape.x + id.x) * 3u;
    write_converted(i, vec3<f32>(source[i], source[i + 1u], source[i + 2u]));
}
