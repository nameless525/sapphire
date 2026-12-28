// Diagnostic only. Compare both planes at one sample per output pixel.
@group(0) @binding(0) var xy: texture_2d<f32>;
@group(0) @binding(1) var xz: texture_3d<f32>;
@group(0) @binding(2) var samp: sampler;

@vertex fn vs(@builtin(vertex_index) index: u32) -> @builtin(position) vec4f {
    let positions = array(vec2f(-1, -1), vec2f(3, -1), vec2f(-1, 3));
    return vec4f(positions[index], 0, 1);
}

@fragment fn fs(@builtin(position) pos: vec4f) -> @location(0) u32 {
    // Enlarge each of the 20x20 fields from 24x24 to 96x96 px.
    let pixel = vec2u(pos.xy);
    let origin = vec2f(pixel / 96u * 25u);
    let local = (vec2f(pixel % 96u) + 0.5) * 0.25;
    let safe = clamp(local, vec2f(0.5), vec2f(23.5));
    let uv = (origin + safe) / vec2f(1024, 512);
    let raw = (origin + local) / vec2f(1024, 512);
    let a = textureSampleLevel(xy, samp, uv, 0.0).r;
    let b = textureSampleLevel(xz, samp, vec3f(uv.x, 0.5, uv.y), 0.0).r;
    // Deliberately omit the clamp on a second XZ sample.
    let c = textureSampleLevel(xz, samp, vec3f(raw.x, 0.5, raw.y), 0.0).r;
    // Cross-GPU portable tolerance (1/512 = 0.5 LSB of 8-bit UNORM) accounts for
    // 8-bit 3D vs 9-bit 2D sub-texel filter weights on Adreno/Mali while staying
    // exact on Apple M5; unclamped guard diffs are >= 32/255 >> 1/512.
    let tol = 1.0 / 512.0;
    return u32(abs(a - b) <= tol) | (u32(abs(a - c) > tol) << 1u);
}
