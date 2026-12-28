// AN6 diagnostic. Unclamped exponential above base, constant source.
// The fourth channel rounds vertex values to half before f32 interpolation.
struct Varyings {
    @builtin(position) clip: vec4f,
    @location(0) eye: vec3f,
    @location(1) @interpolate(flat) medium: vec2f,
    @location(2) values: vec2f,
    @location(3) @interpolate(linear) affine: f32,
}

fn transmission(p: vec3f, medium: vec2f) -> f32 {
    let h = medium.y * p.y;
    var mean = 1.0 - h * (0.5 - h / 6.0);
    if abs(h) > 0.01 { mean = (1.0 - exp(-h)) / h; }
    return exp(-length(p) * medium.x * mean);
}

@vertex fn haze_vs(@builtin(vertex_index) i: u32, @location(0) p: vec3f,
                   @location(1) medium: vec2f) -> Varyings {
    // One triangle per quadrant. Identical perspective and coverage for all paths.
    let tile = i / 3u;
    let offset = vec2f(f32(tile & 1u)*2.0 - 1.0, 1.0 - f32(tile >> 1u)*2.0);
    let xy = (p.xy * vec2f(0.75, 1.5) + p.z * offset) * 0.5;
    let t = transmission(p, medium);
    let half_t = unpack2x16float(pack2x16float(vec2f(t, 0.0))).x;
    return Varyings(vec4f(xy, p.z*0.5, p.z), p, medium, vec2f(t, half_t), t);
}

@fragment fn haze_fs(in: Varyings) -> @location(0) vec4f {
    return vec4f(in.values.x, transmission(in.eye, in.medium), in.affine, in.values.y);
}
