// Give each instance a 24 by 25 cell. The last row checks the exact data
// seen by the vertex stage, including words that have no visual meaning here.
struct Record {
    xy: u32, wh: u32, rgba: u32, payload_a: u32, payload_b: u32, selector: u32,
}
struct AtlasConfig {
    glyph_stride: u32,
    glyph_height: u32,
    zone_b_bytes: u32,
    zone_b_x: u32,
    zone_c_bytes: u32,
    zone_c_x: u32,
    zone_c_width_shift: u32,
    a_overflow_z_max: u32,
}
@group(0) @binding(0) var<storage, read> records: array<Record>;
@group(0) @binding(1) var<uniform> page: array<vec4u, 644>;
@group(0) @binding(2) var<uniform> theme: array<vec4u, 128>;
@group(0) @binding(3) var atlas: texture_3d<f32>;
@group(0) @binding(4) var<uniform> atlas_cfg: AtlasConfig;

struct Vertex {
    @builtin(position) pos: vec4f,
    @location(0) @interpolate(flat) words: vec4u,
    @location(1) @interpolate(flat) rest: vec3u,
    @location(2) @interpolate(flat) block: vec4u,
    @location(3) @interpolate(flat) style: vec4u,
}

@vertex fn vs(@builtin(vertex_index) v: u32, @builtin(instance_index) i: u32) -> Vertex {
    let corner = vec2u(v & 1u, v >> 1u);
    let q = page[0].x + i;
    let cell = vec2u(q % 64u, q / 64u) + corner;
    let clip = vec2f(cell) / vec2f(32, -17.5) + vec2f(-1, 1);
    let row = records[q];
    var p = vec4u(0);
    var t = vec4u(0);
    if i < 644u { p = page[i]; }
    if i < 128u && q == i { t = theme[i]; }
    return Vertex(vec4f(clip, 0, 1), vec4u(row.xy, row.wh, row.rgba, row.payload_a),
                  vec3u(row.payload_b, row.selector, q), p, t);
}

fn unpack(word: u32) -> vec4u {
    return (vec4u(word) >> vec4u(0, 8, 16, 24)) & vec4u(255);
}

fn byte_at(a: u32, b: u32, y: u32, dims: vec3u) -> u32 {
    let tag = a >> 30u;
    let stride = atlas_cfg.glyph_stride;
    let height = atlas_cfg.glyph_height;
    let zone_b = atlas_cfg.zone_b_bytes;
    let zone_c_end = zone_b + atlas_cfg.zone_c_bytes;
    let c_shift = atlas_cfg.zone_c_width_shift;
    let c_mask = (1u << c_shift) - 1u;
    var c = vec3u(0u);
    if tag == 3u {
        // Tag 11: folded pins in the reserved SDF gutter (two rows per Z slice).
        c = vec3u(
            (a & 65535u) + stride * (y & 1u) + b,
            0u,
            ((a >> 16u) & 16383u) + (y >> 1u),
        );
    } else if tag == 2u {
        // Tag 10: vertical pins in Zone A. When A_overflow [0,512)x[372,500) is active,
        // clamp z <= 371 to prevent the 1,296 B [500,512)x[372,480) collision.
        let z_raw = ((a >> 16u) & 16383u) + y;
        let z_cap = select(dims.z - 1u, 371u, atlas_cfg.a_overflow_z_max > 0u);
        c = vec3u((a & 65535u) + b, 0u, min(z_raw, z_cap));
    } else {
        // Tag 00 (linear pins) or Tag 01 (two complete strips) in Zone B / C / A_overflow.
        var i = (a & 0x3fffffffu) + stride * y + b;
        if tag == 1u {
            let w = min((a >> 26u) & 15u, stride);
            if b < w {
                i = (a & 8191u) * height + y * w + b;
            } else {
                i = ((a >> 13u) & 8191u) * height + y * (stride - w) + (b - w);
            }
        }
        if i < zone_b {
            c = vec3u(atlas_cfg.zone_b_x + (i & 511u), 0u, i >> 9u);
        } else if i < zone_c_end {
            // Parameterized Zone C / C2 width (ML: 256-wide shift=8; Desktop/MH 1024^2: 512-wide shift=9).
            let ci = i - zone_b;
            c = vec3u(
                atlas_cfg.zone_c_x + (ci & c_mask),
                0u,
                (zone_b >> 9u) + (ci >> c_shift),
            );
        } else {
            // 3rd branch: disjoint Zone A overflow [0, 512) x [372, a_overflow_z_max] (z <= 499 on ML),
            // never leaking into folded pins at [0, 480) x [500, 512).
            let ov = i - zone_c_end;
            let ov_z_cap = select(dims.z - 1u, atlas_cfg.a_overflow_z_max, atlas_cfg.a_overflow_z_max > 0u);
            c = vec3u(ov & 511u, 0u, min(372u + (ov >> 9u), ov_z_cap));
        }
    }
    let safe_c = min(c, dims - vec3u(1u));
    return u32(round(textureLoad(atlas, safe_c, 0).r * 255.0));
}

// Coalesce adjacent (x0, y) & (x1, y) nibble loads whenever they share a byte (-50% 3D loads on even x).
fn nibble_pair(a: u32, x0: u32, x1: u32, y: u32, dims: vec3u) -> vec2u {
    let b0 = x0 >> 1u;
    let b1 = x1 >> 1u;
    let v0 = byte_at(a, b0, y, dims);
    let n0 = (v0 >> ((x0 & 1u) * 4u)) & 15u;
    if b0 == b1 {
        let n1 = (v0 >> ((x1 & 1u) * 4u)) & 15u;
        return vec2u(n0, n1);
    }
    let v1 = byte_at(a, b1, y, dims);
    let n1 = (v1 >> ((x1 & 1u) * 4u)) & 15u;
    return vec2u(n0, n1);
}

@fragment fn fs(in: Vertex) -> @location(0) vec4u {
    let x = u32(in.pos.x) % 24u;
    let y = u32(in.pos.y) % 25u;
    if y == 24u {
        if x < 4u { return unpack(in.words[x]); }
        if x < 6u { return unpack(in.rest[x - 4u]); }
        if x < 10u { return unpack(in.block[x - 6u]); }
        if x < 14u { return unpack(in.style[x - 10u]); }
        return vec4u(0);
    }
    if in.rest.z < 201u { return vec4u(0); }
    let max_x = atlas_cfg.glyph_stride * 2u - 1u;
    let max_y = atlas_cfg.glyph_height - 1u;
    let cx = min(x, max_x);
    let cy = min(y, max_y);
    let r = min(cx + 1u, max_x);
    let d = min(cy + 1u, max_y);
    let a = in.words.w;
    let dims = textureDimensions(atlas, 0);
    let top = nibble_pair(a, cx, r, cy, dims);
    if cy == d {
        return vec4u(top.x, top.y, top.x, top.y);
    }
    let bot = nibble_pair(a, cx, r, d, dims);
    return vec4u(top.x, top.y, bot.x, bot.y);
}
