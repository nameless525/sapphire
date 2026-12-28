@fragment
fn fs_opaque(
    in: FoliageVaryings,
    @builtin(barycentric_no_perspective) weights: vec3<f32>,
) -> @location(0) vec4<f32> {
    return triangle_color(foliage_color(shade_foliage(in)), weights);
}
