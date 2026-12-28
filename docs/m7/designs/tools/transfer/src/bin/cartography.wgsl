// Two UI bindings, one sampled type for both ordinary and packed views.
@group(0) @binding(0) var tile: texture_2d<f32>;
@group(0) @binding(1) var fog: texture_2d<f32>;
@group(0) @binding(2) var linear_clamp: sampler;

@vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
    let positions = array(vec2f(-1, -1), vec2f(3, -1), vec2f(-1, 3));
    return vec4f(positions[i], 0, 1);
}

// Coalesce horizontal pair loads when x0 and x1 occupy the same RGBA pair texel (-50% loads on even columns).
fn map_pair(x0: u32, x1: u32, y: u32) -> vec4f {
    let p0 = vec2u((y & 31u) * 128u + (x0 >> 1u), y >> 5u);
    let t0 = textureLoad(tile, p0, 0);
    let v0 = select(t0.rg, t0.ba, (x0 & 1u) != 0u);
    if (x0 >> 1u) == (x1 >> 1u) {
        let v1 = select(t0.rg, t0.ba, (x1 & 1u) != 0u);
        return vec4f(v0, v1);
    }
    let p1 = vec2u((y & 31u) * 128u + (x1 >> 1u), y >> 5u);
    let t1 = textureLoad(tile, p1, 0);
    let v1 = select(t1.rg, t1.ba, (x1 & 1u) != 0u);
    return vec4f(v0, v1);
}

fn fog_texel(pos: vec2i) -> f32 {
    let p = vec2u(clamp(pos, vec2i(0), vec2i(127)));
    return textureLoad(fog, vec2u((p.y & 15u) * 128u + p.x, p.y >> 4u), 0).r;
}

@fragment fn fs(@builtin(position) position: vec4f) -> @location(0) vec4u {
    let pixel = vec2i(position.xy);
    let packed = textureDimensions(tile).x == 4096u;
    var values: vec4f;
    if pixel.y < 514 {
        let green = pixel.y >= 257;
        let q = vec2i(pixel.x, pixel.y % 257);
        if packed {
            let a = q - 1;
            let x0 = u32(clamp(a.x, 0, 255));
            let x1 = u32(clamp(a.x + 1, 0, 255));
            let y0 = u32(clamp(a.y, 0, 255));
            let y1 = u32(clamp(a.y + 1, 0, 255));
            let bot = map_pair(x0, x1, y1);
            let top = map_pair(x0, x1, y0);
            values = select(vec4f(bot.r, bot.b, top.b, top.r), vec4f(bot.g, bot.a, top.a, top.g), green);
        } else if green {
            values = textureGather(1, tile, linear_clamp, vec2f(q) / 256.0);
        } else {
            values = textureGather(0, tile, linear_clamp, vec2f(q) / 256.0);
        }
    } else if pixel.x < 129 {
        let q = pixel - vec2i(0, 514);
        if packed {
            let a = q - 1;
            values = vec4f(fog_texel(a + vec2i(0, 1)), fog_texel(a + vec2i(1, 1)),
                           fog_texel(a + vec2i(1, 0)), fog_texel(a));
        } else {
            values = textureGather(0, fog, linear_clamp, vec2f(q) / 128.0);
        }
    } else {
        return vec4u(73u);
    }
    return vec4u(round(values * 255.0));
}
