// Deep snow's press (M6 V8a, `sapphire_render::snow_press`): a channel of grass's interaction buffer, its own
// square about the same eye, refilled in the `grass trail` pass by a dispatch of its own. A program of its own,
// so foliage's is untouched.
//
// The press is a square of `press.counts.x` texels a side laid toroidally about the eye as the trail is
// (`press_cell`, `grass_trail::cell_of`), each texel how far bodies have pressed the snow there, in whole units of
// 1/65535: 0 is untouched snow, 65535 pressed to the ground. It lives in the trenches' buffer (M6 V8b,
// `trenches::TrenchBuffer`, `trench.wgsl`'s `snow_trench`), after its header, two texels a word, row by row, the
// low half the first, then in the same order the height of the surface each texel was pressed on, and the cover reads
// it there. The refill (`cs_snow_press`, M6 V8c) takes each word in place: a texel's next value reads only its own
// last one, so no copy of last frame's is kept. Each texel the camera's move brought in starts at rest, the rest fill
// back by the frame's whole units of snowfall, and each body's footprint, swept from where it stood the frame before,
// is kept where it presses deeper, or where the texel held another surface's press. It takes the words of
// `press.rect` alone, carried on past the square's edge by its wrap: the whole square on every tier, or under the
// rectangle's arm (M6 V8d, `snow_press::refill_rect`) the texels that can change, every one it leaves out holding
// rest and staying at rest.

const PRESS_MAX_BODIES: u32 = 8u;
const PRESS_UNITS: f32 = 65535.0;
// Words before the texels: the trenches' header (`trenches::TrenchHeader`, 512 bytes).
const PRESS_HEADER_WORDS: u32 = 128u;

// The heights' steps a metre, and how many steps apart are one surface still (`snow_press::SAME_SURFACE`).
const PRESS_HEIGHT_STEPS: f32 = 128.0;
const PRESS_SAME_SURFACE: u32 = 192u;

struct PressBody {
    // Its place (x, z), the height of what it stands on (y) and its radius (w).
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
    // The words the refill takes: the first word and row (xy), and how many of each (zw), wrapping.
    rect: vec4<u32>,
    bodies: array<PressBody, 8>,
}

@group(0) @binding(0) var<uniform> press: SnowPressUniforms;
// The trenches' buffer: its header, then the press.
@group(0) @binding(1) var<storage, read_write> snow_press: array<u32>;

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

// Whether two heights, in steps wrapped to 16 bits, are one surface's.
fn same_surface(a: u32, b: u32) -> bool {
    return ((a - b + PRESS_SAME_SURFACE) & 0xffffu) <= 2u * PRESS_SAME_SURFACE;
}

// This frame's units at `texel` (x) and the height they were pressed at (y, 0 at rest), which held `last` the frame
// before.
fn press_texel(texel: vec2<i32>, last: vec2<u32>) -> vec2<u32> {
    let n = i32(press.counts.x);
    let now = press_cell(texel, press.origin.xy, n);
    let then = press_cell(texel, press.origin.zw, n);
    var units = select(i32(last.x), 0, press.counts.z != 0u || any(now != then));
    // Snowfall fills it back by the frame's whole units.
    units = max(units - i32(press.fill.x), 0);
    let next = vec2<u32>(u32(units), select(0u, last.y, units > 0));
    // The frame's bodies: the deepest of those on the first one's surface, the nearest the eye's.
    let p = (vec2<f32>(now) + 0.5) * press.grid.x;
    var pressed = vec2<u32>(0u);
    let bodies = min(press.counts.y, PRESS_MAX_BODIES);
    for (var i = 0u; i < bodies; i++) {
        var body = press.bodies[i];
        let depth = u32(clamp(round(press_body(body, p) * PRESS_UNITS), 0.0, PRESS_UNITS));
        let height = bitcast<u32>(i32(floor(press.bodies[i].base.y * PRESS_HEIGHT_STEPS))) & 0xffffu;
        if depth > pressed.x && (pressed.x == 0u || same_surface(height, pressed.y)) {
            pressed = vec2<u32>(depth, height);
        }
    }
    // Over what's there where they press deeper, and over another surface's whatever that is.
    if pressed.x > 0u && (pressed.x >= next.x || !same_surface(pressed.y, next.y)) {
        return pressed;
    }
    return next;
}

// A word of this frame's press: two texels side by side in a row, `id` words and rows into its rectangle. The
// square's sides are powers of two, so the wrap is a mask.
@compute @workgroup_size(8, 8, 1)
fn cs_snow_press(@builtin(global_invocation_id) id: vec3<u32>) {
    let n = press.counts.x;
    let words = n / 2u;
    if id.x < press.rect.z && id.y < press.rect.w {
        let word = (press.rect.x + id.x) & (words - 1u);
        let row = (press.rect.y + id.y) & (n - 1u);
        let at = PRESS_HEADER_WORDS + row * words + word;
        let at_height = at + n * words;
        let last = snow_press[at];
        let last_height = snow_press[at_height];
        let texel = vec2<i32>(i32(2u * word), i32(row));
        let low = press_texel(texel, vec2<u32>(last & 0xffffu, last_height & 0xffffu));
        let high = press_texel(texel + vec2<i32>(1, 0), vec2<u32>(last >> 16u, last_height >> 16u));
        snow_press[at] = low.x | (high.x << 16u);
        snow_press[at_height] = low.y | (high.y << 16u);
    }
}
