// Same two read-only G2 bindings on both paths. Three byte offsets follow
// the original 48-byte draw in this diagnostic instance bank.
@group(2) @binding(0) var<storage, read> draws: array<u32>;
@group(2) @binding(2) var<storage, read> words: array<u32>;

struct Raw {
    pos: vec2u,
    oct: vec2u,
    surface: vec2u,
}

fn pull(base: u32, j: u32) -> Raw {
    let a = draws[base + 12u];
    let b = draws[base + 13u] >> 2u;
    let c = (draws[base + 14u] >> 2u) + j*2u;
    let uv = vec2u(words[c], words[c+1u]);
    if (a & 0x80000000u) != 0u {
        let z = (a & 0x7fffffffu) >> 2u;
        return Raw(vec2u(uv.x, words[z]), vec2u(words[b], words[b+1u]), uv);
    }
    let p = (a >> 2u) + j*2u;
    let n = b + j*2u;
    return Raw(vec2u(words[p], words[p+1u]), vec2u(words[n], words[n+1u]), uv);
}

// Diagnostic only. Input slots compare normalized hardware attributes
// independently. The pulled data and all addresses are independent of them.
struct Point {
    @builtin(position) clip: vec4f,
    @location(0) @interpolate(flat) a: vec4u,
    @location(1) @interpolate(flat) b: vec4u,
    @location(2) @interpolate(flat) mismatch: u32,
}
struct Targets {
    @location(0) a: vec4u,
    @location(1) b: vec4u,
    @location(2) mismatch: u32,
}

// q/(2^16-1) has the repeating binary expansion 0.qqq... . Shift to the
// hidden one; seq already repeats q across bits 0..31 (0/65536 mismatches).
fn exact16(q: u32) -> f32 {
    let seq = (q << 16u) | q;
    let k = countLeadingZeros(seq | 1u);
    let top = seq << k;
    let bits = ((125u - k) << 23u) + (top >> 8u) + ((top >> 7u) & 1u);
    return bitcast<f32>(select(bits,0u,q==0u));
}
fn exact_pair(v: u32) -> vec2f {
    return vec2f(exact16(v & 65535u), exact16(v >> 16u));
}

// Compare the physical f32 bits, including the sign of zero.
fn mismatch4(x: vec4f, y: vec4f) -> u32 {
    return u32(any(bitcast<vec4u>(x) != bitcast<vec4u>(y)));
}
fn mismatch2(x: vec2f, y: vec2f) -> u32 {
    return u32(any(bitcast<vec2u>(x) != bitcast<vec2u>(y)));
}

@vertex fn vs(@builtin(vertex_index) j: u32, @builtin(instance_index) draw: u32,
              @location(0) p: vec4f, @location(1) n: vec2f,
              @location(2) o: vec2f, @location(3) uv: vec2f, @location(4) color: vec4f) -> Point {
    let base = draw*16u;
    let v = pull(base, j);
    let pos = vec4f(unpack2x16unorm(v.pos.x), unpack2x16unorm(v.pos.y));
    let normals = (mismatch2(unpack2x16snorm(v.oct.x), n) << 1u) |
                  (mismatch2(unpack2x16snorm(v.oct.y), o) << 2u);
    var builtin_flags = normals | mismatch4(pos, p);
    builtin_flags |= mismatch2(unpack2x16unorm(v.surface.x), uv) << 3u;
    builtin_flags |= mismatch4(unpack4x8unorm(v.surface.y), color) << 4u;

    // M5 candidate. Multiply converted unsigned integers by the rounded
    // binary32 reciprocals. Qualify lowering and exact fetch on each backend.
    let rgb = (vec4u(v.surface.y) >> vec4u(0,8,16,24)) & vec4u(255);
    let q = vec4u(v.pos.x&65535u, v.pos.x>>16u, v.pos.y&65535u, v.pos.y>>16u);
    let tex = vec2u(v.surface.x&65535u, v.surface.x>>16u);
    var mul_flags = normals | mismatch4(vec4f(q)*(1./65535.), p);
    mul_flags |= mismatch2(vec2f(tex)*(1./65535.), uv) << 3u;
    mul_flags |= mismatch4(vec4f(rgb)*(1./255.), color) << 4u;

    let accurate = vec4f(exact_pair(v.pos.x), exact_pair(v.pos.y));
    let rgba = vec4f(exact16(rgb.x*257u),exact16(rgb.y*257u),exact16(rgb.z*257u),exact16(rgb.w*257u));
    var exact_flags = normals | mismatch4(accurate, p);
    exact_flags |= mismatch2(exact_pair(v.surface.x), uv) << 3u;
    exact_flags |= mismatch4(rgba, color) << 4u;
    let mismatch = builtin_flags | (mul_flags << 8u) | (exact_flags << 16u);
    let xy = vec2f(vec2u(j & 255u, j >> 8u)) + 0.5;
    let clip = vec4f(xy * vec2f(1./128., -1./64.) + vec2f(-1., 1.), 0., 1.);
    return Point(clip, vec4u(v.pos, v.oct),
                 vec4u(v.surface, draws[base], draws[base+1u]), mismatch);
}

@fragment fn fs(v: Point) -> Targets {
    return Targets(v.a, v.b, v.mismatch);
}
