// --- Cloud shadows (M6 V12)
//
// The storm deck's body, the one copy every reader of the deck computes it from: the receivers' shadow
// (`frame.wgsl`'s `cloud_shadow`, after which every scene program includes this file) and light shafts'
// mask (M6 V16, `post_shafts.wgsl`, after which post's program includes it). Pure functions and constants:
// it binds nothing.
//
// The storm deck's shadow on the world (`sapphire_render::shadows::clouds`, whose docs have the design):
// the deck's body where the key light's ray through a point meets the deck's base, from the same hash,
// lattice and seed the sky's noise texture is made from (`sky::storm`), its two coarsest octaves (the
// 600 m shapes and the 300 m ones; the finer two at their mean), drifting as the sky's deck does. Its
// cover thresholds it as the deck dissolves, softened, and its thickness says how much of the key light
// it takes: a thin part a share, a thick core all of `shadows.clouds.w`. No texture: the world's
// fragment stages have no slot to spare.

// Every receiver takes the deck's shadow (`ShadowSettings::clouds`: Desktop-High, Desktop-Low and
// Mobile-High), and light shafts' mask the deck's gaps (M6 V16), by the same flag. Off, `cloud_shadow` is
// 1, the mask reads open sky as it did, and both compile as they were without it.
override CLOUD_SHADOWS: bool = false;

// Noise tiles a meter of the deck (`sky::storm::TILES_PER_METRE`): a tile is 2.4 km.
const CLOUD_TILES_PER_METER: f32 = 1.0 / 2400.0;
// The deck's body's seed and its contrast's stretch (`sky::storm`'s R channel).
const CLOUD_SEED: u32 = 0x5EED0001u;
const CLOUD_STRETCH: f32 = 2.2;
// The body's densities its thickness runs between, as the deck paints its bands (sky.wgsl's DECK_THICK).
const CLOUD_THICK: vec2<f32> = vec2<f32>(0.3, 0.8);
// How far either side of the cover's threshold the shadow's edge fades, in the body's density: the edge
// the sky paints (sky.wgsl's DECK_SOFTNESS), about 49 m of ground at the median.
const CLOUD_SOFTNESS: f32 = 0.04;
// The share of the key light's loss under a thin part of the deck, against its thickest.
const CLOUD_THIN: f32 = 0.3;
// The key light's least height the projection takes, lifted (about 15°), so the shadows hold still as the
// light nears the horizon rather than racing across the ground.
const CLOUD_LEAST_HEIGHT: f32 = 0.35;
// What the projection adds to the light's height: sky.wgsl's DECK_LIFT, which its deck's directions take, so
// the deck casts where it is painted.
const CLOUD_LIFT: f32 = 0.1;
// The directions' heights over which the sky's deck thins away toward the horizon (sky.wgsl's DECK_GAP),
// leaving the open band a low sun shines through.
const CLOUD_GAP: vec2<f32> = vec2<f32>(0.015, 0.12);

// The noise's lattice hash (`sky::storm::hash`).
fn cloud_hash(x: u32, y: u32, seed: u32) -> u32 {
    var h = (x * 0x8DA6B343u) ^ (y * 0xD8163841u) ^ (seed * 0xCB1AB31Fu);
    h ^= h >> 15u;
    h *= 0x2C1B3C6Du;
    h ^= h >> 12u;
    h *= 0x297A2D39u;
    return h ^ (h >> 15u);
}

// The lattice cell about `at` (0 to 1 across the tile) on a lattice of `period` cells, wrapping: its corners'
// columns `x` (left, right) and rows `y` (bottom, top), and the eased weights between them `s`.
struct CloudCell {
    x: vec2<u32>,
    y: vec2<u32>,
    s: vec2<f32>,
}

fn cloud_cell(at: vec2<f32>, period: u32) -> CloudCell {
    let f = at * f32(period);
    let cell = floor(f);
    let t = f - cell;
    let s = t * t * (3.0 - 2.0 * t);
    let x0 = u32(cell.x) % period;
    let y0 = u32(cell.y) % period;
    let x1 = (x0 + 1u) % period;
    let y1 = (y0 + 1u) % period;
    return CloudCell(vec2<u32>(x0, x1), vec2<u32>(y0, y1), s);
}

// Value noise between a cell's four corner values by its eased weights `s`: whatever gave the values, the hash or
// the receivers' table of them (M6 Y4c, `frame.wgsl`'s `cloud_value_table`), the same arithmetic.
fn cloud_mix(c00: f32, c10: f32, c01: f32, c11: f32, s: vec2<f32>) -> f32 {
    let bottom = c00 + (c10 - c00) * s.x;
    let top = c01 + (c11 - c01) * s.x;
    return bottom + (top - bottom) * s.y;
}

// Value noise at `at` (0 to 1 across the tile) on a lattice of `period` cells, wrapping
// (`sky::storm::value_noise`): each corner's value hashed.
fn cloud_value(at: vec2<f32>, period: u32, seed: u32) -> f32 {
    let cell = cloud_cell(at, period);
    let unit = 1.0 / 16777216.0;
    let c00 = f32(cloud_hash(cell.x.x, cell.y.x, seed) >> 8u) * unit;
    let c10 = f32(cloud_hash(cell.x.y, cell.y.x, seed) >> 8u) * unit;
    let c01 = f32(cloud_hash(cell.x.x, cell.y.y, seed) >> 8u) * unit;
    let c11 = f32(cloud_hash(cell.x.y, cell.y.y, seed) >> 8u) * unit;
    return cloud_mix(c00, c10, c01, c11, cell.s);
}

// The deck's body at `at` (0 to 1 across the tile): its four octaves' two coarsest, the finer two at
// their mean, stretched as the noise texture's R is.
fn cloud_body(at: vec2<f32>) -> f32 {
    return cloud_stretch(cloud_sum(at));
}

// The body's sum at `at` before its stretch: smooth, so the baked window holds it (M6 Y4b, `frame.wgsl`'s
// `cloud_body_baked`) and stretches what it reads.
fn cloud_sum(at: vec2<f32>) -> f32 {
    return cloud_octaves(cloud_value(at, 4u, CLOUD_SEED), cloud_value(at, 8u, CLOUD_SEED + 1u));
}

// The body's sum from its two octaves' values, `coarse` on the lattice of 4 and `fine` on that of 8.
fn cloud_octaves(coarse: f32, fine: f32) -> f32 {
    let octaves = coarse + 0.5 * fine;
    return (octaves + 0.5 * (0.25 + 0.125)) / 1.875;
}

// The body from its sum: its contrast about a half stretched, within 0 to 1.
fn cloud_stretch(sum: f32) -> f32 {
    return saturate((sum - 0.5) * CLOUD_STRETCH + 0.5);
}

// How much of the deck stands where its body is `body` under `cover` (0 to 1): none in a gap, all of it
// past the cover's threshold, softened either side as the sky's deck dissolves (sky.wgsl's `storm_deck`:
// at full cover even its thinnest parts cover).
fn cloud_covered(body: f32, cover: f32) -> f32 {
    let threshold = 1.0 - 1.3 * cover;
    return smoothstep(threshold - CLOUD_SOFTNESS, threshold + CLOUD_SOFTNESS, body);
}

// The key light kept at world `position` under the deck `clouds` (`ShadowUniforms::clouds`) lit from
// `light` (unit, toward it): 1 under none of it, down to 1 − `clouds.w` under its thickest. The point
// moves along the light to the height of the world's origin, where `clouds.xy` holds the deck's place.
fn deck_shadow(position: vec3<f32>, light: vec3<f32>, clouds: vec4<f32>) -> f32 {
    return deck_light(cloud_body(deck_place(position, light, clouds)), clouds);
}

// Where the deck's noise lies over world `position` lit from `light` under the deck `clouds`, 0 to 1 across the
// tile: the point moved along the light to the height of the world's origin, where `clouds.xy` holds its place.
fn deck_place(position: vec3<f32>, light: vec3<f32>, clouds: vec4<f32>) -> vec2<f32> {
    let slant = light.xz / max(light.y + CLOUD_LIFT, CLOUD_LEAST_HEIGHT);
    return fract((position.xz - slant * position.y) * CLOUD_TILES_PER_METER + clouds.xy);
}

// The key light kept where the deck's body is `body` under the deck `clouds`.
fn deck_light(body: f32, clouds: vec4<f32>) -> f32 {
    let covered = cloud_covered(body, clouds.z);
    let thick = smoothstep(CLOUD_THICK.x, CLOUD_THICK.y, body);
    return 1.0 - clouds.w * covered * mix(CLOUD_THIN, 1.0, thick);
}

// The share of the sky toward `dir` (unit, world) the deck `deck` leaves open, as the sky paints it (M6 V16,
// light shafts' mask): 1 in a gap, 0 where the deck stands, whatever its thickness, since a cloud breaks a
// shaft where it diffuses the light. The deck is read where the sky paints it, along its own lifted
// projection (sky.wgsl's `storm_deck`), not along `deck_shadow`'s, which holds the light at least
// `CLOUD_LEAST_HEIGHT` high and so parts from the painting below about 15°, where a low sun's shafts stream:
// `deck.xy` is the noise's place over the camera (the sky's anchored drift), `deck.z` the tiles a unit of a
// direction's lifted run crosses (the deck's height over the camera, in tiles), `deck.w` its cover. It thins
// away toward the horizon as the painted deck does, so a low sun under its edge shines through the band.
fn deck_open(dir: vec3<f32>, deck: vec4<f32>) -> f32 {
    let lift = max(dir.y + CLOUD_LIFT, 0.5 * CLOUD_LIFT);
    let at = fract(dir.xz / lift * deck.z + deck.xy);
    let covered = cloud_covered(cloud_body(at), deck.w) * smoothstep(CLOUD_GAP.x, CLOUD_GAP.y, dir.y);
    return 1.0 - covered;
}
