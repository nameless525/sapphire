// Deep snow's press (M6 V8a, `sapphire_render::snow_press`): a channel of grass's interaction buffer, its own
// R16 square about the same eye, refilled in the `grass trail` pass by a draw of its own. A program of its own,
// so foliage's is untouched.
//
// The press is a square of `press.counts.x` texels a side laid toroidally about the eye as the trail is
// (`press_cell`, `grass_trail::cell_of`), each texel how far bodies have pressed the snow there, in whole units of
// 1/65535: 0 is untouched snow, 65535 pressed to the ground. The refill (`fs_snow_press`) reads last frame's copy,
// starts each texel the camera's move brought in at rest, fills the rest back by the frame's whole units of
// snowfall, and keeps each body's footprint, swept from where it stood the frame before, where it presses deeper.

const PRESS_MAX_BODIES: u32 = 8u;
const PRESS_UNITS: f32 = 65535.0;

struct PressBody {
    // Its ground point (x, z), height (y) and radius (w).
    base: vec4<f32>,
    // Its velocity across the ground (x, z: metres a second) and how deep it presses (z, 0 to 1).
    motion: vec4<f32>,
}

// `snow_press::PressUniforms`.
struct SnowPressUniforms {
    // The square's first cell this frame (xy) and last frame's (zw).
    origin: vec4<i32>,
    // x: metres a texel; y: the seconds since the last frame a moving body's footprint is swept over.
    grid: vec4<f32>,
    // Texels a side, bodies, and 1 where every texel starts at rest.
    counts: vec4<u32>,
    // x: the units snowfall fills back this frame.
    fill: vec4<u32>,
    bodies: array<PressBody, 8>,
}

@group(0) @binding(0) var<uniform> press: SnowPressUniforms;
@group(0) @binding(1) var snow_press_previous: texture_2d<f32>;

// The cell `texel` holds in a square of `n` a side whose first cell is `origin` (`grass_trail::cell_of`).
fn press_cell(texel: vec2<i32>, origin: vec2<i32>, n: i32) -> vec2<i32> {
    return origin + ((texel - origin) % n + n) % n;
}

// How deep `body` presses at ground point `p`: its footprint, swept from where it stood the frame before. Its edge
// is soft from a quarter of its radius out, so a trench's walls are a quarter metre wide and read as slopes (M6 V8b).
fn press_body(body: PressBody, p: vec2<f32>) -> f32 {
    let swept = body.motion.xy * press.grid.y;
    let was = body.base.xz - swept;
    let along = clamp(dot(p - was, swept) / max(dot(swept, swept), 1e-12), 0.0, 1.0);
    let distance = length(p - (was + swept * along));
    let radius = body.base.w;
    return (1.0 - smoothstep(0.25 * radius, 1.1 * radius, distance)) * body.motion.z;
}

// The refill's full-screen triangle.
@vertex
fn vs_snow_press(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    let uv = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    return vec4<f32>(uv * 2.0 - 1.0, 0.0, 1.0);
}

// A texel of this frame's press.
@fragment
fn fs_snow_press(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    let texel = vec2<i32>(at.xy);
    let n = i32(press.counts.x);
    let now = press_cell(texel, press.origin.xy, n);
    let then = press_cell(texel, press.origin.zw, n);
    var units = i32(round(textureLoad(snow_press_previous, texel, 0).r * PRESS_UNITS));
    units = select(units, 0, press.counts.z != 0u || any(now != then));
    // Snowfall fills it back by the frame's whole units.
    units = max(units - i32(press.fill.x), 0);
    // The frame's bodies, where they press deeper than what's there.
    let p = (vec2<f32>(now) + 0.5) * press.grid.x;
    var pressed = 0.0;
    let bodies = min(press.counts.y, PRESS_MAX_BODIES);
    for (var i = 0u; i < bodies; i++) {
        pressed = max(pressed, press_body(press.bodies[i], p));
    }
    units = clamp(max(units, i32(round(pressed * PRESS_UNITS))), 0, 65535);
    return vec4<f32>(f32(units) / PRESS_UNITS, 0.0, 0.0, 1.0);
}
