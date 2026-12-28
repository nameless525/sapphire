@fragment
fn fs_opaque(
    in: CharacterVaryings,
    @builtin(front_facing) front: bool,
    @builtin(barycentric_no_perspective) weights: vec3<f32>,
) -> @location(0) vec4<f32> {
    return triangle_color(character_pixel(facing(in, front)).color, weights);
}
