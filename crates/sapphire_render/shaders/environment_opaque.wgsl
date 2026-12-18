@fragment
fn fs_opaque(
    in: EnvironmentVaryings,
    @builtin(barycentric_no_perspective) weights: vec3<f32>,
) -> @location(0) vec4<f32> {
    return triangle_color(shade_environment(in), weights);
}
