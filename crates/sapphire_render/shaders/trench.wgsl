// Trenches in deep snow (M6 V8b, `sapphire_render::trenches`): deep snow's press (M6 V8a, `snow_press.wgsl`) read where
// the weather's snow lies, for the surfaces that take its cover: the environment's and terrain's cover pipelines, and
// footprints' stamps, so a print in a trench isn't shaded twice. It follows frame.wgsl and cover.wgsl, whose `Cover` it
// reads, and binds the press as a buffer, since no family has a texture slot left.
//
// - **The press** (`trench_press`): how far bodies pressed the snow at a point of a surface, 0 to 1, and its
//   slope a metre, by a 3 x 3 quadratic B-spline of the texels, so their steps don't show. A texel pressed on another
//   surface, a bridge over this ground or the ground under this bridge, counts as untouched. It fades to nothing over
//   TRENCH_FADE inside the square's edge. Where nothing is pressed it is exactly 0, and every function here gives back
//   what it was given.
// - **The shape** (`trench_lift`): the snow's surface over the untouched snow's, in shares of its depth: down by the
//   press, but for a rim pushed up along the trench's edge where the press is light. Its slope bends the normal
//   (`trench_normal`), so the light's own terminator draws a lit side and a shaded side.
// - **The relief** (`trench_at`): the eye's sight carried down into the trench over the rest of COVER_TRENCHES' reads
//   of the press, so a trench hides its near wall at a low camera.
// - **The floor** (`trench_floor`): pressed snow, darker and cooler, its glints gone, and worn through where the snow
//   is thin.
//
// The buffer also holds the window of the cover patches' lattice about the camera (M6 V5e, `cover_surfaces::lattice`),
// after the press's texels and heights, which every program that takes the cover reads through `cover_window_level`
// (foliage's too, which includes this file for it).

// The most reads of the press a pixel may take: 0 where nothing reads it (the tier has no press), 1 without relief.
override COVER_TRENCHES: u32 = 0u;
// Whether the cover's patches read their lattice from the window (M6 V5e, `CoverLattice::Window`): off, the cover's
// level is cover.wgsl's hash, the shader as it was before the window.
override COVER_WINDOW: bool = false;

// The press as the fragment stage reads it (`trenches::TrenchHeader`, then the texels): what its last refill left,
// copied after it.
struct SnowTrench {
    // The square's first cell (x, z).
    origin: vec2<i32>,
    // Metres a texel, and texels a side, a power of two: 0 for no press.
    texel: f32,
    texels: u32,
    // Where anything is pressed, world (min x, min z, max x, max z), past which the press reads 0 with no texel read:
    // every pressed texel's reach. Empty (min over max) where nothing is.
    bounds: vec4<f32>,
    // The cover patches' window (M6 V5e): its first cell (x, z), cells a side (a power of two; 0 for none, which reads
    // as a window everything is past) and the word of `words` where its first slot starts, after the press's heights.
    // Four words a slot, the corners' values as `cover_corners` orders them, slot (x mod side, z mod side) row by row.
    lattice: vec4<i32>,
    // To the copy's alignment.
    unused: array<vec4<u32>, 29>,
    // Two texels a word, the first in the low half, row by row: each 0 (untouched) to 65535 (pressed to the ground).
    // Then the height each was pressed at, in the same order (`snow_press::press_height`).
    words: array<u32>,
}

@group(0) @binding(26) var<storage, read> snow_trench: SnowTrench;

// Metres inside the square's edge over which the press fades to nothing.
const TRENCH_FADE: f32 = 2.0;
// How deep the weather's whole snow lies, metres: what a full press takes down.
const TRENCH_DEPTH: f32 = 0.3;
// The press under which its edge is a rim, and how high the rim stands, in shares of the snow's depth.
const TRENCH_RIM: f32 = 0.3;
const TRENCH_RIM_LIFT: f32 = 0.1;
// The slope a metre over which the rim comes in: a fresh wall (about 2 a metre) keeps it whole, a filling trench's
// shallow wall little of it, a trench's middle (no slope) none, so a trench never stands above the snow.
const TRENCH_RIM_SLOPE: f32 = 0.5;
// The presses between which the floor comes in, what pressed snow is to the snow about it, and how much brighter the
// rim's loose snow.
const TRENCH_FLOOR: vec2<f32> = vec2<f32>(0.08, 0.4);
const TRENCH_FLOOR_TINT: vec3<f32> = vec3<f32>(0.8, 0.86, 0.95);
const TRENCH_RIM_TINT: f32 = 0.02;
// How much of the key light the floor loses, so it takes snow's own cool shade, and how much of the sky's light the
// trench loses at its floor (it sees less of the sky).
const TRENCH_FLOOR_SHADE: f32 = 0.6;
const TRENCH_FLOOR_SKY: f32 = 0.35;
// The heights' steps a metre, and how many steps apart are one surface still (`snow_press::SAME_SURFACE`).
const PRESS_HEIGHT_STEPS: f32 = 128.0;
const PRESS_SAME_SURFACE: u32 = 192u;
// The least the sight falls, as a share of its length, for the relief's reach: lower sights reach no farther.
const TRENCH_GRAZING: f32 = 0.2;

// A trench at a pixel: the press there (0 for none), its slope a metre, and how deep the snow lies, metres.
struct Trench {
    press: f32,
    slope: vec2<f32>,
    depth: f32,
}

// Word `at` of the buffer's words.
fn trench_word(at: u32) -> u32 {
    return snow_trench.words[at];
}

// Three halves in a row of the two words `low` and `high`, from the first or, where `odd`, the second.
fn trench_halves(low: u32, high: u32, odd: bool) -> vec3<u32> {
    let even_halves = vec3<u32>(low & 0xffffu, low >> 16u, high & 0xffffu);
    let odd_halves = vec3<u32>(low >> 16u, high & 0xffffu, high >> 16u);
    return select(even_halves, odd_halves, odd);
}

// Three texels of row `row` from column `first`, wrapped across the square, 0 to 1 each, as the surface at `height`
// shows them (0 for one pressed on another): two words, and their heights' two where any is pressed.
fn trench_row(row: u32, first: u32, height: u32) -> vec3<f32> {
    let words = snow_trench.texels >> 1u;
    let at = first >> 1u;
    let next = (at + 1u) & (words - 1u);
    let odd = (first & 1u) == 1u;
    let low = trench_word(row * words + at);
    let high = trench_word(row * words + next);
    if (low | high) == 0u {
        return vec3<f32>(0.0);
    }
    let heights = (snow_trench.texels + row) * words;
    let over = trench_halves(trench_word(heights + at), trench_word(heights + next), odd) - height;
    let same = ((over + PRESS_SAME_SURFACE) & vec3<u32>(0xffffu)) <= vec3<u32>(2u * PRESS_SAME_SURFACE);
    return select(vec3<f32>(0.0), vec3<f32>(trench_halves(low, high, odd)) / 65535.0, same);
}

// The press at `position` of a surface and its slope a metre (see the top).
fn trench_press(position: vec3<f32>) -> vec3<f32> {
    let ground = position.xz;
    if snow_trench.texels == 0u || any(ground < snow_trench.bounds.xy) || any(ground > snow_trench.bounds.zw) {
        return vec3<f32>(0.0);
    }
    let at = ground / snow_trench.texel;
    let inside = at - vec2<f32>(snow_trench.origin);
    let edge = min(min(inside.x, inside.y), f32(snow_trench.texels) - max(inside.x, inside.y));
    // Nothing two texels inside the edge, so no read wraps to the far side.
    let fade = saturate((edge - 2.0) * snow_trench.texel / TRENCH_FADE);
    if fade <= 0.0 {
        return vec3<f32>(0.0);
    }
    let cell = floor(at);
    let t = at - cell - 0.5;
    let height = bitcast<u32>(i32(floor(position.y * PRESS_HEIGHT_STEPS)));
    let wrap = vec2<i32>(i32(snow_trench.texels) - 1);
    let first = vec2<u32>((vec2<i32>(cell) - 1) & wrap);
    let rows = array<vec3<f32>, 3>(
        trench_row(first.y, first.x, height),
        trench_row((first.y + 1u) & u32(wrap.y), first.x, height),
        trench_row((first.y + 2u) & u32(wrap.y), first.x, height),
    );
    // The spline's weights and their slopes, across and along.
    let across = vec3<f32>(0.5 * (0.5 - t.x) * (0.5 - t.x), 0.75 - t.x * t.x, 0.5 * (0.5 + t.x) * (0.5 + t.x));
    let along = vec3<f32>(0.5 * (0.5 - t.y) * (0.5 - t.y), 0.75 - t.y * t.y, 0.5 * (0.5 + t.y) * (0.5 + t.y));
    let across_slope = vec3<f32>(t.x - 0.5, -2.0 * t.x, t.x + 0.5);
    let along_slope = vec3<f32>(t.y - 0.5, -2.0 * t.y, t.y + 0.5);
    let sums = vec3<f32>(dot(rows[0], across), dot(rows[1], across), dot(rows[2], across));
    let slopes = vec3<f32>(dot(rows[0], across_slope), dot(rows[1], across_slope), dot(rows[2], across_slope));
    let slope = vec2<f32>(dot(slopes, along), dot(sums, along_slope)) / snow_trench.texel;
    return fade * vec3<f32>(dot(sums, along), slope);
}

// How high the rim stands at press `press` whose slope is `slope` a metre, 0 to 1: none where nothing is pressed or
// past TRENCH_RIM, and only on a wall (TRENCH_RIM_SLOPE), never on a trench's middle.
fn trench_rim(press: f32, slope: vec2<f32>) -> f32 {
    let t = saturate(press / TRENCH_RIM);
    let side = 4.0 * t * (1.0 - t);
    return side * side * saturate(length(slope) * TRENCH_RIM_SLOPE);
}

// The snow's surface over the untouched snow's at press `press` whose slope is `slope` a metre, in shares of the
// snow's depth (x), and how that changes with the press (y; the rim's gate taken as constant).
fn trench_lift(press: f32, slope: vec2<f32>) -> vec2<f32> {
    let t = saturate(press / TRENCH_RIM);
    let gate = saturate(length(slope) * TRENCH_RIM_SLOPE);
    let rising = 32.0 * t * (1.0 - t) * (1.0 - 2.0 * t) / TRENCH_RIM;
    return vec2<f32>(TRENCH_RIM_LIFT * trench_rim(press, slope) - press, TRENCH_RIM_LIFT * rising * gate - 1.0);
}

// The trench a pixel at `position`, seen along `view_dir` (toward the camera), shows where snow `snow` of a share
// `share` lies: the press there, or with relief where the sight meets the trench's floor or far wall.
fn trench_at(position: vec3<f32>, view_dir: vec3<f32>, snow: f32, share: f32) -> Trench {
    var trench: Trench;
    trench.depth = TRENCH_DEPTH * share * snow;
    var seen = trench_press(position);
    if seen.x > 0.0 && COVER_TRENCHES > 1u {
        // The ground the sight crosses while it falls through the whole snow.
        let across = -vec3<f32>(view_dir.x, 0.0, view_dir.z) * (trench.depth / max(view_dir.y, TRENCH_GRAZING));
        // One more read looks where the snow pressed here would put it; more walk the whole depth.
        let reach = select(1.0, seen.x, COVER_TRENCHES == 2u);
        let pace = reach / (f32(COVER_TRENCHES) - 1.0);
        var above = 0.0;
        var last = seen;
        for (var read = 1u; read < COVER_TRENCHES; read++) {
            let fallen = pace * f32(read);
            seen = trench_press(position + across * fallen);
            if fallen >= seen.x {
                // Met between the two reads.
                let before = last.x - above;
                seen = mix(last, seen, before / max(before + fallen - seen.x, 1e-6));
                break;
            }
            above = fallen;
            last = seen;
        }
    }
    trench.press = seen.x;
    trench.slope = seen.yz;
    return trench;
}

// How much of a trench is its floor, 0 to 1.
fn trench_floor(trench: Trench) -> f32 {
    return smoothstep(TRENCH_FLOOR.x, TRENCH_FLOOR.y, trench.press);
}

// The snow left on the ground in a trench: worn through where it's thin.
fn trench_snow(snow: f32, share: f32, trench: Trench) -> f32 {
    return snow * (1.0 - trench_floor(trench) * (1.0 - share * snow));
}

// What a trench in snow `snow` makes of the snow's albedo: its floor pressed, its rim loose.
fn trench_tint(snow: f32, trench: Trench) -> vec3<f32> {
    let floor_tint = mix(vec3<f32>(1.0), TRENCH_FLOOR_TINT, trench_floor(trench) * snow);
    return floor_tint * (1.0 + TRENCH_RIM_TINT * trench_rim(trench.press, trench.slope) * snow);
}

// What a trench leaves of the key light (x) and the sky's (y) where it was pressed into snow `snow` (the share before
// its floor wears through): its floor in snow's own shade, seeing less of the sky.
fn trench_light(snow: f32, trench: Trench) -> vec2<f32> {
    let floor = trench_floor(trench) * snow;
    return vec2<f32>(1.0 - TRENCH_FLOOR_SHADE * floor, 1.0 - TRENCH_FLOOR_SKY * floor);
}

// `normal` over a trench's walls: the ground's, leaned by the snow's slope.
fn trench_normal(normal: vec3<f32>, trench: Trench) -> vec3<f32> {
    let lean = trench_lift(trench.press, trench.slope).y * trench.depth * trench.slope;
    return normalize(normal - normal.y * vec3<f32>(lean.x, 0.0, lean.y));
}

// What a print whose shade is `shade` multiplies the ground at `position` by where snow `snow` of a share `share` lies,
// seen along `view_dir`, trodden into a trench: the darker of the print's shade and the floor's, over the floor already
// drawn (the trench read as the ground under it reads it, relief and all, and its tint and lost light as the ground
// takes them).
fn trench_print(shade: vec3<f32>, position: vec3<f32>, view_dir: vec3<f32>, snow: f32, share: f32) -> vec3<f32> {
    let trench = trench_at(position, view_dir, snow, share);
    if trench.press <= 0.0 {
        return shade;
    }
    let left = trench_snow(snow, share, trench);
    let drawn = mix(vec3<f32>(1.0), TRENCH_FLOOR_TINT, trench_floor(trench) * left) * trench_light(snow, trench).x;
    return select(min(shade / drawn, vec3<f32>(1.0)), shade, shade > vec3<f32>(1.0));
}

// The cover's patch level at `ground` (world x, z), cover.wgsl's `cover_level` to the bit (M6 V5e): with COVER_WINDOW
// the four lattice values about its cell from the window where the cell is in it, else hashed, into the same
// interpolation (`cover_mix`); without, the hash alone. Where the window lies, and whether there is one, changes
// which values are loaded and which hashed, never the level.
fn cover_window_level(ground: vec2<f32>) -> f32 {
    if !COVER_WINDOW {
        return cover_level(ground);
    }
    let p = ground / COVER_PATCH_CELL;
    let cell = floor(p);
    let corner = vec2<i32>(cell);
    let window = snow_trench.lattice;
    let side = bitcast<u32>(window.z);
    var corners: vec4<f32>;
    // The cell's place in the window, in wrapping unsigned arithmetic: past either edge is past `side`.
    let inside = bitcast<vec2<u32>>(corner) - bitcast<vec2<u32>>(window.xy);
    if all(inside < vec2<u32>(side)) {
        let slot = bitcast<vec2<u32>>(corner) & vec2<u32>(side - 1u);
        let at = bitcast<u32>(window.w) + 4u * (slot.y * side + slot.x);
        corners = bitcast<vec4<f32>>(vec4<u32>(
            trench_word(at),
            trench_word(at + 1u),
            trench_word(at + 2u),
            trench_word(at + 3u),
        ));
    } else {
        corners = cover_corners(corner);
    }
    return cover_mix(corners, p - cell);
}
