// One diagnostic draw per run. The left instance inspects the entire atlas
// and SDF cell boundaries. The other instances decode all 702 resident masks.
struct Record {
    xy: u32, wh: u32, rgba: u32, payload_a: u32, payload_b: u32, selector: u32,
}
@group(0) @binding(0) var<storage, read> records: array<Record>;
// Plane::shader specializes ATLAS_TYPE, ATLAS_TEXEL and ATLAS_UV together.
@group(0) @binding(1) var atlas: ATLAS_TYPE<f32>;
@group(0) @binding(2) var linear_sampler: sampler;

fn read_byte(xy: vec2u) -> u32 {
    return u32(round(textureLoad(atlas, ATLAS_TEXEL, 0).r * 255.0));
}

struct Vertex {
    @builtin(position) pos: vec4f,
    @location(0) @interpolate(flat) address: u32,
}
@vertex fn vs(@builtin(vertex_index) v: u32, @builtin(instance_index) slot: u32) -> Vertex {
    let corners = array(vec2u(0, 0), vec2u(0, 1), vec2u(1, 0),
                        vec2u(1, 0), vec2u(0, 1), vec2u(1, 1));
    let corner = corners[v];
    let cell = vec2u(slot % 32u, slot / 32u);
    let tile = vec2u(1024, 0) + 24u * (cell + corner);
    let pixel = select(tile, vec2u(1024, 528) * corner, slot == 702u);
    let clip = vec2f(pixel) / vec2f(896, -264) + vec2f(-1, 1);
    return Vertex(vec4f(clip, 0, 1), records[slot].payload_a);
}

fn mask_texel(address: u32, x: u32, y: u32) -> vec2u {
    if (address & 0x80000000u) != 0u {
        let origin = vec2u(address & 0xffffu, (address >> 16u) & 0x3fffu);
        if (address & 0x40000000u) != 0u {
            return origin + vec2u(12u * (y & 1u) + (x >> 1u), y >> 1u);
        }
        return origin + vec2u(x >> 1u, y);
    }
    let i = address + 12u * y + (x >> 1u);
    if i < 131072u {
        return vec2u(512u + (i & 511u), i >> 9u);
    } else if i < 196608u {
        let j = i - 131072u;
        return vec2u(768u + (j & 255u), 256u + (j >> 8u));
    } else {
        // 3rd branch: Zone A_overflow [0, 512) x [372, 500), never leaking into folded pins [0, 480) x [500, 512).
        let ov = i - 196608u;
        return vec2u(ov & 511u, min(372u + (ov >> 9u), 499u));
    }
}

fn sdf_edge(i: u32) -> u32 {
    // Sample just outside and beyond the poisoned separator for every corner.
    let cell = i / 8u;
    let origin = vec2f(vec2u(cell % 20u, cell / 20u) * 25u);
    let distance = select(0.25, 1.25, (i & 4u) != 0u);
    let high = (vec2u(i) & vec2u(1, 2)) != vec2u(0);
    let local = select(vec2f(-distance), vec2f(24.0 + distance), high);
    let uv = (origin + clamp(local, vec2f(0.5), vec2f(23.5))) / vec2f(1024, 512);
    return u32(round(textureSampleLevel(atlas, linear_sampler, ATLAS_UV, 0.0).r * 255.0));
}

@fragment fn fs(in: Vertex) -> @location(0) u32 {
    let col = u32(in.pos.x);
    let row = u32(in.pos.y) % 528u;
    if col < 1024u {
        if row < 512u {
            return read_byte(vec2u(col, row));
        }
        let edge = (row - 512u) * 1024u + col;
        if edge < 3200u { return sdf_edge(edge); }
        return 0u;
    }
    let x = (col - 1024u) % 24u;
    let texel = mask_texel(in.address, x, row % 24u);
    let b = read_byte(texel);
    return (b >> ((x & 1u) * 4u)) & 15u;
}
