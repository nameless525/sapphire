// The water surface (M6 W3b; `sapphire_render::water`, whose docs have the design): a lake's or a river's
// cooked mesh (`sapphire_zone::water::drawn`), drawn in the main pass after the transparent surfaces and before
// the fog cards, blended over what the pass drew under it and writing no depth. The program is frame.wgsl,
// materials.wgsl, lights.wgsl, ambient.wgsl, the probes' read and reflections.wgsl (the light, fog and probe
// helpers it shares with the environment, called as they stand), then rings.wgsl (W7's ring include), waves.wgsl
// (H1a's waves), ocean_grid.wgsl (H1b's ring grid) and this file.
//
// - **The sea** (M6 H1b) draws through its own pair of pipelines: `vs_ocean` stands each ring's vertex of the grid
//   that follows the camera (`ocean_grid.wgsl`) at the sea's height (`WaterBody::shape.y`), and the same
//   fragments shade it, its info texture one texel of open water: deep and far from any shore.
// - **Waves** (M6 H1a): each cooked vertex moves by the body's waves at the frame's sea state (`waves.wgsl`,
//   `WATER_WAVES` of them at most, the tier's), and each pixel bends by their slope at its rest point, which the
//   vertex stage passes on; the CPU's twin (`sapphire_look::water::ResolvedWaves`) sums the same. A calm body sums
//   none and draws as flat water did.
// - **Depth:** the bed's, from the body's info texture (R, 0.1 m a step), and where the frame has a readable
//   scene depth (`WATER_SCENE_DEPTH`: the desktops, whose temporal AA runs the scene prepass) the water's own
//   thickness down to whatever the prepass holds behind it, if that's shallower: a rock, a pier's post, a
//   swimmer's body. Alpha follows it (`water_alpha`), so every shore and everything standing in the water fades
//   in without a seam, on every tier.
// - **Bands:** the bed's colour through the shallows (`WATER_BED_BAND`: the desktops; the phones start at the
//   middle band), the middle and the deep, their edges soft; or a ramp's row across depth.
// - **The info texture** is sampled bilinearly at `(xz − origin) / (size · texel)`. Its G is a signed distance
//   to the shore in metres, which across a straight shore is linear in position whatever its direction, so the
//   filtered value draws a diagonal river's banks (2 m texels on the desktops) straight, never stair-stepped.
// - **Ripples:** a normal map read at two sizes scrolling two ways (`WATER_RIPPLE_LAYERS`, one on Mobile-Low), or
//   with none bound, the renderer's own gradient noise; then the waves' slope (`water_wave_slope`) and the live
//   rings' slopes (`rings.wgsl`).
// - **Light:** the bands lit by the key light (its cascades' shadow, tinted) and the frame's ambient; the sun's
//   highlight; **sparkles**, footprint-sized glints of the sun, one a world cell where its hash passes the
//   threshold, their edges filtered over the pixel's footprint so a turn of the camera moves their light little
//   (`WATER_SPARKLES`, off on the phones); a foam line by the shore distance; and on land, inside the drawn
//   margin, a wet film darkening the bank.
// - **Reflection:** Fresnel's share of the body's reflection probe, through its box (`WATER_REFLECTION` 2, the
//   desktops), along the reflected ray as it is (1, Mobile-High), or the sky alone (0, Mobile-Low), and the sky
//   where the body has no probe shown.
// - **Out:** premultiplied, `One, OneMinusSrcAlpha`: the background keeps what neither the water's body nor the
//   reflection covers. The fog in front covers it as it does any surface, for the share it covers. Scene
//   colour's alpha (post's character mask) is kept.
// - **The underside** (`fs_water_underside`, its own pipeline, culling the faces that look up) draws only from
//   below: Snell's window of the sky through the surface, total reflection of the deep band past it.

// The body's reflection probe when it has none shown (`water::NO_PROBE`).
const NO_WATER_PROBE: u32 = 0xffffffffu;
// The band map's and the normal map's slots (`WaterMaterial::BAND_MAP`, `NORMAL_MAP`).
const WATER_BAND_MAP: u32 = 0u;
const WATER_NORMAL_MAP: u32 = 1u;
// The info texture's steps (`sapphire_zone::water::drawn`'s `DEPTH_STEP`, `SHORE_STEP`, `SIGNED_ZERO`).
const WATER_DEPTH_STEP: f32 = 0.1;
const WATER_SHORE_STEP: f32 = 0.25;
const WATER_SIGNED_ZERO: f32 = 128.0;
// The shaders' clock's period (`material::SHADER_TIME_PERIOD`): drifts are whole cycles in it.
const WATER_TIME_PERIOD: f32 = 3600.0;
// Water's reflectance head on (Schlick's F0 for an index of 1.33).
const WATER_F0: f32 = 0.02;
// How far onto the bank the foam fades out, in metres.
const WATER_FOAM_BANK: f32 = 0.1;
// How dark the wet film on the bank is at the waterline, and how much of the bank it covers there.
const WATER_WET_FILM: f32 = 0.35;
// Over how many metres of depth the reflection and highlights fade in from the waterline, so the edge is soft.
const WATER_EDGE: f32 = 0.08;
// The sparkles' twinkle, in cycles a second: whole cycles an hour.
const WATER_TWINKLE: f32 = 0.5;
// How sharp a sparkle's sun lobe is.
const WATER_SPARKLE_LOBE: f32 = 64.0;
// Air into water's index ratio, and the critical angle's cosine past which the underside reflects whole.
const WATER_IOR: f32 = 1.33;

// Whether the frame's scene prepass depth is read (the desktops).
override WATER_SCENE_DEPTH: bool = false;
// 0 the sky alone, 1 the body's probe along the reflected ray, 2 through the probe's box.
override WATER_REFLECTION: u32 = 0u;
// How many ripple layers are read: 1 or 2.
override WATER_RIPPLE_LAYERS: u32 = 2u;
// Whether sparkles are drawn.
override WATER_SPARKLES: bool = false;
// Whether the bed's band is drawn (the desktops).
override WATER_BED_BAND: bool = false;
// The most Gerstner waves summed, 0 to 4 (M6 H1a; `WaterSettings::waves`).
override WATER_WAVES: u32 = 4u;
// The sea's grid's squares a ring side (M6 H1b; `OceanSettings::cells`).
override OCEAN_CELLS: u32 = 64u;

// One body's uniforms (`water::GpuWaterBody`). 416 bytes.
struct WaterBody {
    params: WaterParams,
    // xy: the info texture's origin (x, z), metres; zw: one over its width and its height, metres.
    info: vec4<f32>,
    // x: how far the drawn surface runs onto land, metres; y: the sea's height, metres; zw: 0.
    shape: vec4<f32>,
    // x: the body's reflection probe, its place among the probes shown, or `NO_WATER_PROBE`; yzw: 0.
    probe: vec4<u32>,
}

@group(2) @binding(0) var<uniform> water_body: WaterBody;
// The body's info texture: R the bed's depth, G the signed shore distance, B and A the flow.
@group(2) @binding(1) var water_info: texture_2d<f32>;
// The scene prepass's depth where `WATER_SCENE_DEPTH`, else a 1×1 stand-in nothing reads.
@group(2) @binding(2) var water_scene_depth: texture_depth_2d;
// Linear and clamped, level 0.
@group(2) @binding(3) var water_info_sampler: sampler;

// The water family's group 3 (`WaterMaterial::TEXTURE_SLOTS`).
@group(3) @binding(0) var water_band_map: texture_2d<f32>;
@group(3) @binding(1) var water_normal_map: texture_2d<f32>;
@group(3) @binding(8) var material_sampler: sampler;
@group(3) @binding(9) var ramp_sampler: sampler;

struct WaterVertex {
    // On the rest surface, in the zone's space.
    @location(0) position: vec3<f32>,
    // A lake's (x, z); a river's (across, along), metres.
    @location(1) uv: vec2<f32>,
}

struct WaterVaryings {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) world_position: vec3<f32>,
    @location(1) uv: vec2<f32>,
    // Where the point was at rest (world X and Z), which the waves' slope is read at.
    @location(2) rest: vec2<f32>,
}

// The waves (M6 H1a): how far the rest surface's point `rest` moves at `time`, metres.
fn water_displacement(rest: vec3<f32>, time: f32) -> vec3<f32> {
    return waves_displacement(water_body.params.waves, WATER_WAVES, rest.xz, time);
}

// The waves: the surface's slope (rise per metre along world X and Z) where the point at rest at `rest` has moved
// to at `time`.
fn water_wave_slope(rest: vec2<f32>, time: f32) -> vec2<f32> {
    return waves_slope(water_body.params.waves, WATER_WAVES, rest, time);
}

@vertex
fn vs_water(vertex: WaterVertex) -> WaterVaryings {
    let world = vertex.position + water_displacement(vertex.position, frame.time.x);
    var out: WaterVaryings;
    out.clip_position = view.clip_from_world * vec4<f32>(world, 1.0);
    out.world_position = world;
    out.uv = vertex.uv;
    out.rest = vertex.position.xz;
    return out;
}

// The sea's grid (M6 H1b): vertex `index` of the ring this draw's instance names (xy its −X −Z corner, z its
// squares' side, w 1 where a coarser ring meets its outer edge), at the sea's height.
@vertex
fn vs_ocean(@builtin(vertex_index) index: u32, @location(0) ring: vec4<f32>) -> WaterVaryings {
    let point = ocean_point(index, ring, OCEAN_CELLS, water_body.params.waves, WATER_WAVES, view.position.xz, frame.time.x);
    let world = vec3<f32>(point.rest.x, water_body.shape.y, point.rest.y) + point.moved;
    var out: WaterVaryings;
    out.clip_position = view.clip_from_world * vec4<f32>(world, 1.0);
    out.world_position = world;
    out.uv = point.rest;
    out.rest = point.rest;
    return out;
}

// What the body's info texture says at a point: the bed's depth and the signed shore distance, metres.
struct WaterInfo {
    depth: f32,
    shore: f32,
}

fn water_info_at(ground: vec2<f32>) -> WaterInfo {
    let uv = (ground - water_body.info.xy) * water_body.info.zw;
    let texel = textureSampleLevel(water_info, water_info_sampler, uv, 0.0);
    var info: WaterInfo;
    info.depth = texel.r * 255.0 * WATER_DEPTH_STEP;
    info.shore = (texel.g * 255.0 - WATER_SIGNED_ZERO) * WATER_SHORE_STEP;
    return info;
}

// 0 below `edge0`, 1 above `edge1`, eased; a step where they meet.
fn water_step(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = saturate((x - edge0) / max(edge1 - edge0, 1e-6));
    return t * t * (3.0 - 2.0 * t);
}

// The bands' colour `depth` metres down, without a band map (`material::band_color`, the CPU model): the bed's
// through the shallows where `bed_band`, the middle, the deep, each edge `params.deep.a` wide.
fn water_band(params: WaterParams, depth: f32, bed_band: bool) -> vec3<f32> {
    let soft = max(params.deep.a, 1e-4);
    var shallow = params.middle.rgb;
    if bed_band {
        shallow = mix(params.bed.rgb, params.middle.rgb, water_step(params.bed.a - 0.5 * soft, params.bed.a + 0.5 * soft, depth));
    }
    return mix(shallow, params.deep.rgb, water_step(params.middle.a - 0.5 * soft, params.middle.a + 0.5 * soft, depth));
}

// How much of what's behind the water hides at `depth` metres (`material::depth_alpha`).
fn water_alpha(params: WaterParams, depth: f32) -> f32 {
    let t = saturate(depth / max(params.depths.x, 1e-4));
    return t * (2.0 - t);
}

// How much foam covers a point `shore` metres from the shore in the water (`material::foam_cover`).
fn water_foam(params: WaterParams, shore: f32) -> f32 {
    let width = params.foam.a;
    let soft = clamp(params.surface.x, 1e-4, max(width, 1e-4));
    // None on the bank past the waterline's tenth of a metre: the drawn margin there is the wet film's.
    let bank = water_step(-WATER_FOAM_BANK, 0.0, shore);
    return select(0.0, (1.0 - water_step(width - soft, width, max(shore, 0.0))) * bank, width > 0.0);
}

// An integer hash of a lattice point, 0 to 1, the same on every backend.
fn water_hash(cell: vec2<i32>, salt: u32) -> f32 {
    var h = (bitcast<u32>(cell.x) * 0x8da6b343u) ^ (bitcast<u32>(cell.y) * 0xd8163841u) ^ (salt * 0xcb1ab31fu);
    h = (h ^ (h >> 16u)) * 0x7feb352du;
    h = (h ^ (h >> 15u)) * 0x846ca68bu;
    h = h ^ (h >> 16u);
    return f32(h >> 8u) * (1.0 / 16777216.0);
}

// Value noise's gradient at `p`, quintic between lattice points: the renderer's own ripples.
fn water_noise_slope(p: vec2<f32>, salt: u32) -> vec2<f32> {
    let cell = vec2<i32>(floor(p));
    let f = fract(p);
    let u = f * f * f * (f * (f * 6.0 - 15.0) + 10.0);
    let du = 30.0 * f * f * (f * (f - 2.0) + 1.0);
    let a = water_hash(cell, salt);
    let b = water_hash(cell + vec2<i32>(1, 0), salt);
    let c = water_hash(cell + vec2<i32>(0, 1), salt);
    let d = water_hash(cell + vec2<i32>(1, 1), salt);
    return du * vec2<f32>(b - a + (a - b - c + d) * u.y, c - a + (a - b - c + d) * u.x);
}

// One ripple layer's slope at `uv` (metres along the surface's UV), drifting at `rate` repeats a second.
fn water_ripple(uv: vec2<f32>, size: f32, rate: vec2<f32>, layer: u32, dx: vec2<f32>, dy: vec2<f32>) -> vec2<f32> {
    let scale = 1.0 / max(size, 1e-3);
    let repeats = round(rate * WATER_TIME_PERIOD);
    let drift = fract(repeats * (frame.time.x / WATER_TIME_PERIOD));
    let at = uv * scale + drift;
    var slope: vec2<f32>;
    if material_has_texture(water_body.params.modes, WATER_NORMAL_MAP) {
        let sampled = material_sample(water_normal_map, material_sampler, MaterialUv(at, dx * scale, dy * scale));
        let n = material_swizzle(sampled, water_body.params.swizzles, WATER_NORMAL_MAP).xy * 2.0 - 1.0;
        slope = n;
    } else {
        // Two octaves of noise, a repeat four cells wide, read as a height's slope.
        slope = 0.25 * water_noise_slope(at * 4.0, layer) + 0.125 * water_noise_slope(at * 8.0 + 0.37, layer + 2u);
    }
    return slope;
}

// The share of a sparkle's light a pixel at `ground` takes, whose footprint is `footprint` metres across: one
// disc a world cell, `size` metres across, where the cell's hash passes `threshold`, its edge filtered over the
// footprint, so its light holds as the camera turns.
fn water_sparkle_cover(ground: vec2<f32>, size: f32, threshold: f32, footprint: f32) -> f32 {
    let cells = ground / max(size * 2.0, 1e-3);
    let cell = vec2<i32>(floor(cells));
    let centre = vec2<f32>(water_hash(cell, 7u), water_hash(cell, 11u)) * 0.5 + 0.25;
    let reach = length(fract(cells) - centre) * size * 2.0;
    let radius = 0.5 * size;
    let edge = max(0.5 * footprint, 1e-4);
    let disc = 1.0 - water_step(radius - edge, radius + edge, reach);
    return select(0.0, disc, water_hash(cell, 3u) >= threshold);
}

// How bright a cell's sparkle is at `time`: a twinkle at its own phase, whole cycles an hour.
fn water_twinkle(ground: vec2<f32>, size: f32, time: f32) -> f32 {
    let cell = vec2<i32>(floor(ground / max(size * 2.0, 1e-3)));
    let phase = water_hash(cell, 5u);
    let wave = max(sin(6.2831853 * fract(WATER_TWINKLE * time + phase)), 0.0);
    return wave * wave;
}

// GGX's distribution for the sun's highlight.
fn water_ggx(n_dot_h: f32, roughness: f32) -> f32 {
    let alpha = max(roughness * roughness, 2e-3);
    let alpha2 = alpha * alpha;
    let d = n_dot_h * n_dot_h * (alpha2 - 1.0) + 1.0;
    return alpha2 / (3.14159265 * d * d);
}

// The light the surface reflects along `reflected` at `roughness` at `position`: the body's probe where it has
// one shown and the tier reads probes, through its box on the desktops, else the sky.
fn water_reflection(position: vec3<f32>, reflected: vec3<f32>, roughness: f32) -> vec3<f32> {
    var light = sky_color(reflected);
    let index = water_body.probe.x;
    if WATER_REFLECTION != 0u && index < reflection.cells.w {
        let probe = reflection.probes[index];
        var direction = reflected;
        if WATER_REFLECTION == 2u {
            // Where the ray leaves the box, seen from where the probe was baked (as `environment_reflection`).
            let toward = select(reflected, vec3<f32>(1e-6), abs(reflected) < vec3<f32>(1e-6));
            let far = max((probe.box_max.xyz - position) / toward, (probe.box_min.xyz - position) / toward);
            let distance = max(min(min(far.x, far.y), far.z), 0.0);
            direction = position + reflected * distance - probe.position.xyz;
        }
        let level = roughness * (probe_cube_levels() - 1.0);
        light = probe_cube_sample(direction, index, level);
    }
    return light;
}

// A premultiplied colour with the frame's fog in front of it, for the share of the pixel it covers.
fn water_fogged(color: vec4<f32>, position: vec3<f32>) -> vec4<f32> {
    var result = color;
    if fog_on() {
        let offset = position - view.position.xyz;
        let distance = length(offset);
        let ray = fog_ray(view.position.xyz, offset / max(distance, 1e-6), distance, 1.0);
        let fog = (ray.light + ray.sun) * (1.0 - ray.transmittance);
        result = vec4<f32>(color.rgb * ray.transmittance + fog * color.a, color.a);
    }
    return result;
}

// The surface's slope at a pixel: the ripples, the waves and the live rings.
fn water_slope(in: WaterVaryings, uv_dx: vec2<f32>, uv_dy: vec2<f32>) -> vec2<f32> {
    let params = water_body.params;
    var slope = water_ripple(in.uv, params.ripple_sizes.x, params.ripple_scroll.xy, 0u, uv_dx, uv_dy);
    if WATER_RIPPLE_LAYERS > 1u {
        slope += water_ripple(in.uv, params.ripple_sizes.y, params.ripple_scroll.zw, 1u, uv_dx, uv_dy);
    }
    slope *= params.surface.y;
    slope += water_wave_slope(in.rest, frame.time.x);
    for (var ring = 0u; ring < ring_events(); ring++) {
        slope += ring_slope(ring, in.world_position.xz, frame.time.x);
    }
    return slope;
}

@fragment
fn fs_water(in: WaterVaryings) -> @location(0) vec4<f32> {
    let params = water_body.params;
    // Derivatives first, in uniform control flow: the maps are sampled on branches.
    let uv_dx = dpdx(in.uv);
    let uv_dy = dpdy(in.uv);
    let footprint = max(length(dpdx(in.world_position)), length(dpdy(in.world_position)));

    let offset = in.world_position - view.position.xyz;
    let distance = max(length(offset), 1e-6);
    let dir = offset / distance;
    let info = water_info_at(in.world_position.xz);
    var depth = info.depth;
    if WATER_SCENE_DEPTH {
        // Reverse-Z with an infinite far plane: view depth is near / depth, and a pixel nothing covered (depth 0)
        // is as far as the sky. The view depth between the surface and what lies behind it, along the ray and
        // then straight down.
        let near = view.clip_from_view[3][2];
        let behind = textureLoad(water_scene_depth, vec2<i32>(in.clip_position.xy), 0);
        let scene = select(FOG_SKY_DISTANCE, near / behind, behind > 0.0);
        let surface = near / in.clip_position.z;
        let through = max(scene - surface, 0.0) * (distance / max(surface, 1e-6)) * abs(dir.y);
        depth = min(depth, through);
    }

    let slope = water_slope(in, uv_dx, uv_dy);
    let n = normalize(vec3<f32>(-slope.x, 1.0, -slope.y));
    let v = -dir;
    let n_dot_v = saturate(dot(n, v));
    let l = frame.sun_direction.xyz;
    let up = vec3<f32>(0.0, 1.0, 0.0);
    let lit = cascade_visibility(in.world_position, up);
    let sun = frame.sun_radiance.rgb * mix(frame.shadow_tint.rgb, vec3<f32>(1.0), lit);

    // The water's body: its band at this depth, lit; foam along the shore over it.
    var band: vec3<f32>;
    if material_has_texture(params.modes, WATER_BAND_MAP) {
        var u = saturate(depth / max(params.depths.y, 1e-4));
        if !WATER_BED_BAND {
            // The phones draw no bed band: the ramp is read from where the middle band begins.
            u = max(u, saturate(params.bed.a / max(params.depths.y, 1e-4)));
        }
        let size = vec2<f32>(textureDimensions(water_band_map));
        let at = vec2<f32>((u * (size.x - 1.0) + 0.5) / size.x, (params.depths.z + 0.5) / size.y);
        let sampled = textureSampleLevel(water_band_map, ramp_sampler, at, 0.0);
        band = material_swizzle(sampled, params.swizzles, WATER_BAND_MAP).rgb;
    } else {
        band = water_band(params, depth, WATER_BED_BAND);
    }
    let foam = water_foam(params, info.shore);
    let diffuse_light = sun * saturate(dot(up, l)) + ambient_light(up);
    let body = mix(band, params.foam.rgb, foam) * diffuse_light;
    let cover = max(water_alpha(params, depth), foam);

    // What it reflects: Fresnel's share of the probe or the sky, the sun's highlight and sparkles, all fading in
    // from the waterline.
    let edge = water_step(0.0, WATER_EDGE, depth) * (1.0 - foam);
    let reflected_dir = reflect(dir, n);
    let roughness = params.surface.z;
    let fresnel = (WATER_F0 + (1.0 - WATER_F0) * pow(1.0 - n_dot_v, 5.0)) * params.surface.w * edge;
    let env = water_reflection(in.world_position, vec3<f32>(reflected_dir.x, abs(reflected_dir.y), reflected_dir.z), roughness);
    let h = normalize(l + v);
    // The sun's glint, painted: its size a multiple of the roughness, its peak stepped into bands where the
    // material asks, tinted and scaled (the defaults give the plain lobe).
    let glint_roughness = max(roughness * params.depths.w, 0.02);
    var lobe_d = water_ggx(saturate(dot(n, h)), glint_roughness);
    let steps = params.ripple_sizes.w;
    if steps > 0.0 {
        let peak = water_ggx(1.0, glint_roughness);
        lobe_d = peak * floor(saturate(lobe_d / peak) * steps + 0.5) / steps;
    }
    let tint = unpack4x8unorm(params.modes.y).rgb * params.ripple_sizes.z;
    let highlight = lobe_d * saturate(dot(n, l)) * 0.25;
    var shine = sun * tint * (highlight * fresnel);
    if WATER_SPARKLES {
        let sparkle = params.sparkles;
        let lobe = pow(saturate(dot(reflect(-l, n), v)), WATER_SPARKLE_LOBE);
        let glint = water_sparkle_cover(in.world_position.xz, sparkle.x, sparkle.y, footprint)
            * water_twinkle(in.world_position.xz, sparkle.x, frame.time.x);
        shine += sun * (sparkle.z * glint * lobe * edge * lit);
    }

    // The bank inside the drawn margin: a wet film, darker at the waterline.
    let margin = max(water_body.shape.x, 1e-3);
    let film = WATER_WET_FILM * (1.0 - water_step(0.0, margin, -info.shore)) * f32(info.shore < 0.0);

    let water_cover = 1.0 - (1.0 - cover) * (1.0 - fresnel);
    let rgb = body * cover * (1.0 - fresnel) + env * fresnel + shine;
    let alpha = 1.0 - (1.0 - water_cover) * (1.0 - film);
    return water_fogged(vec4<f32>(rgb * (1.0 - film), alpha), in.world_position);
}

@fragment
fn fs_water_underside(in: WaterVaryings) -> @location(0) vec4<f32> {
    let params = water_body.params;
    let uv_dx = dpdx(in.uv);
    let uv_dy = dpdy(in.uv);
    let offset = in.world_position - view.position.xyz;
    let distance = max(length(offset), 1e-6);
    let dir = offset / distance;
    let slope = water_slope(in, uv_dx, uv_dy);
    // Seen from below, the surface's normal looks down.
    let n = normalize(vec3<f32>(slope.x, -1.0, slope.y));
    let cos_in = saturate(dot(-dir, n));
    // Snell's window: inside the critical angle the sky shows through, bent; past it the deep band reflects whole.
    let sin_out = WATER_IOR * sqrt(max(1.0 - cos_in * cos_in, 0.0));
    let window = 1.0 - water_step(0.92, 1.0, sin_out);
    let through = refract(dir, n, WATER_IOR);
    let sky = sky_color(select(vec3<f32>(0.0, 1.0, 0.0), through, dot(through, through) > 0.0));
    let deep = params.deep.rgb * ambient_light(vec3<f32>(0.0, -1.0, 0.0));
    let color = mix(deep, sky, window);
    return water_fogged(vec4<f32>(color, 1.0), in.world_position);
}
