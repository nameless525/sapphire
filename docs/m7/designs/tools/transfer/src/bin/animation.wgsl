// CR3 vertex lookups. Single shared 64x8x24 R32Uint ML array (48.0 KiB = 49,152 B,
// zero VRAM doubling): exact integer BMT loads + manual 2-tap unpacked 10-10-10-2
// linear VAT lerp clamped strictly to frame columns 0..=47 (zero column-48 BMT bleed).
@group(0) @binding(0) var vat: texture_2d<f32>;
@group(0) @binding(1) var bmt: texture_2d<u32>;
@group(0) @binding(2) var bank: texture_2d_array<u32>;
@group(0) @binding(3) var linear_sampler: sampler;

fn shared_word(bone: u32, row: u32, lane: u32) -> u32 {
    let b = min(bone, 31u);
    let ry = min(row, 95u);
    let ln = min(lane, 1u);
    var p = vec3u(2u * b + ln, ry & 7u, 16u + (ry >> 3u));
    if ry >= 64u {
        let r = 4u * (ry - 64u) + (b >> 3u);
        p = vec3u(48u + 2u * (b & 7u) + ln, r & 7u, r >> 3u);
    }
    return textureLoad(bank, p.xy, p.z, 0).x;
}

fn unpack_rgb10a2_codes(w: u32) -> vec4f {
    return vec4f(vec4u(w & 1023u, (w >> 10u) & 1023u, (w >> 20u) & 1023u, w >> 30u));
}

fn sample_shared_vat(v: u32, frame: u32, phase: u32) -> vec4f {
    let vc = min(v, 127u);
    let f0 = min(frame, 47u);
    let f1 = min(frame + 1u, 47u);
    let y = vc & 7u;
    let layer = vc >> 3u;
    let a = unpack_rgb10a2_codes(textureLoad(bank, vec2u(f0, y), layer, 0).x);
    let b = unpack_rgb10a2_codes(textureLoad(bank, vec2u(f1, y), layer, 0).x);
    let frac = clamp(f32(phase) * 0.125, 0.0, 1.0);
    return (a * (1.0 - frac) + b * frac) / vec4f(1023.0, 1023.0, 1023.0, 3.0);
}

struct Point {
    @builtin(position) pos: vec4f,
    @location(0) @interpolate(flat) bits: vec4u,
}

@vertex fn vs(@builtin(vertex_index) k: u32, @builtin(instance_index) plane: u32) -> Point {
    var pixel: vec2u;
    var bits: vec4u;
    if plane < 18u {
        // Each phase occupies 48 rows. Reference on left, shared on right.
        let v = k % 128u;
        let frame = k / 128u;
        let phase = plane / 2u;
        let side = plane % 2u;
        let t = clamp(min(47.0, f32(frame) + f32(phase) / 8.0) + 0.5, 0.5, 47.5);
        pixel = vec2u(v + 128u * side, frame + 48u * phase);
        if side == 0u {
            let uv = vec2f(f32(v) + 0.5, t) / vec2f(128, 48);
            bits = bitcast<vec4u>(textureSampleLevel(vat, linear_sampler, uv, 0.0));
        } else {
            bits = bitcast<vec4u>(sample_shared_vat(v, frame, phase));
        }
    } else {
        // Remaining 12 rows pack 32 x 96 pairs of original and recovered texels.
        let x = k % 32u;
        let y = k / 32u;
        pixel = vec2u(k % 256u, 432u + k / 256u);
        bits = vec4u(textureLoad(bmt, vec2u(x, y), 0).xy,
                     shared_word(x, y, 0u), shared_word(x, y, 1u));
    }
    let clip = (vec2f(pixel) + 0.5) / vec2f(128, -222) + vec2f(-1, 1);
    return Point(vec4f(clip, 0, 1), bits);
}

@fragment fn fs(p: Point) -> @location(0) vec4u {
    return p.bits;
}
