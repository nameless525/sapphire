@fragment
fn fs_opaque(
    in: TerrainVaryings,
    @builtin(barycentric_no_perspective) weights: vec3<f32>,
) -> @location(0) vec4<f32> {
    return triangle_color(terrain_color(in), weights);
}

@fragment
fn fs_opaque_debug(
    in: TerrainVaryings,
    @builtin(barycentric_no_perspective) weights: vec3<f32>,
) -> @location(0) vec4<f32> {
    return triangle_color(terrain_debug(in), weights);
}
