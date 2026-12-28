@group(0) @binding(0) var<uniform> scale_bias: vec4<f32>;
@group(1) @binding(0) var atlas: texture_2d<f32>;
@group(1) @binding(1) var linear_sampler: sampler;
@group(1) @binding(2) var noise: texture_2d<f32>;
@group(1) @binding(3) var<uniform> draw: array<vec4<u32>, 8>;

struct Overlay {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@vertex fn rect(@location(0) position: vec2<f32>, @location(1) uv: vec2<f32>) -> Overlay {
    let xy = position * scale_bias.xy + scale_bias.zw;
    return Overlay(vec4<f32>(xy, 0.0, 1.0), uv);
}

fn dissolve(uv: vec2<f32>) -> f32 {
    return smoothstep(0.4, 0.5, textureSampleLevel(noise, linear_sampler, uv, 0.0).r);
}

@fragment fn shade(input: Overlay) -> @location(0) vec4<f32> {
    var color = textureSample(atlas, linear_sampler, input.uv);
    // optional dissolve
    return color;
}
