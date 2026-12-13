// Ice (M6 V6, `sapphire_render::ice_surfaces`): a frozen body's sheet, drawn through the environment's ice pipelines
// (`ICE_SURFACES`, environment.wgsl) over the body's cooked water mesh with the ice material the renderer makes from
// its water's. Pure functions of the point on the sheet, the view and the ice's tint; it follows cover.wgsl, whose
// hash and glints it shares, and binds nothing and reads no frame.
//
// - **The top.** A pale, glossy sheet: the tint taken ICE_TOP_PALE of the way to ICE_WHITE where the ice is
//   cloudy, and toward a deep cyan where it's clear (M6 W21), in broad world-space patches (`ice_clarity`).
//   Flat, so its gloss mirrors the probe and the sky, and the key light's highlight is the material's, held under
//   its specular clamp.
// - **Depth under it.** Up to three parallax layers (`ICE_LAYERS`: 3, 3, 2 and 1 by tier) at ICE_DEPTHS under the
//   top, each read where the view's ray, bent into the ice, meets it: the first holds cracks (the edges of a
//   jittered cellular pattern), the others bubbles (small discs on jittered cells, larger deeper). Generated, no
//   texture. A deeper layer shows less and takes more of the tint, as light through ice does, and clear ice shows
//   its layers more than cloudy; each fades to its mean where a pixel is wider than its features, so far ice
//   neither shimmers nor swims.
// - **Glints.** cover.wgsl's flat-topped glints on the top in the key light, at the tier's strength, on the snow's
//   own cells: sparks near the shore, fading where a pixel is wider than a cell, as the snow's do. (Cells four
//   times larger caught the light across the pond but drew square tiles near it.)
// - **From below** the sheet is dark: the tint, deep, with no layers.

// The white the top goes toward where it's cloudy, and how far.
const ICE_WHITE: vec3<f32> = vec3<f32>(0.88, 0.94, 1.0);
const ICE_TOP_PALE: f32 = 0.6;
// What clear ice keeps of its tint, seen down into it, and how far the clearest patch goes toward that. Its depth
// is a deep cyan (M6 W21): the tint taken ICE_DEEP_SHARE of the way to ICE_DEEP, linear, before it darkens.
const ICE_DEPTH_TINT: f32 = 0.45;
const ICE_CLEAR: f32 = 0.85;
const ICE_DEEP: vec3<f32> = vec3<f32>(0.02, 0.36, 0.5);
const ICE_DEEP_SHARE: f32 = 0.6;
// The clarity patches' cells, metres, and the levels of their noise over which ice goes from cloudy to clear.
const ICE_CLARITY_CELL: f32 = 7.0;
const ICE_CLARITY_LEVELS: vec2<f32> = vec2<f32>(0.4, 0.75);
// Ice's index of refraction's inverse, which bends the view's ray into the sheet.
const ICE_ETA: f32 = 0.763;
// The layers' depths under the top, metres.
const ICE_DEPTHS: vec3<f32> = vec3<f32>(0.03, 0.11, 0.26);
// How much of each layer shows at its strongest, and how much of the tint its inclusions take.
const ICE_SHOWN: vec3<f32> = vec3<f32>(0.85, 0.6, 0.45);
const ICE_TINTED: vec3<f32> = vec3<f32>(0.1, 0.3, 0.5);
// Cracks: their cells, metres, a crack's half width and its mean cover where a pixel is wider than a cell. A crack
// thinner than a pixel fades by the square root of its share of it, not the share (M6 W21), so the cracks read
// from mid distance, as white lines in the cyan, before they settle to their mean.
const ICE_CRACK_CELL: f32 = 1.6;
const ICE_CRACK_HALF_WIDTH: f32 = 0.01;
const ICE_CRACK_MEAN: f32 = 0.05;
// The share of the cells' edges that crack, by a hash both cells on an edge agree on: the rest stay whole, so the
// cracks end where they meet and never close into a net of tiles.
const ICE_CRACK_KEPT: f32 = 0.55;
// How far the cells' lookup bends, in cells, over a noise ICE_CRACK_BEND_CELL metres across: the cracks run curved
// and the cells come in many sizes, not a lattice's one.
const ICE_CRACK_BEND: f32 = 0.7;
const ICE_CRACK_BEND_CELL: f32 = 4.5;
// Bubbles: the second and third layers' cells, metres, the chance a cell holds one, its radius's least and its
// spread as shares of the cell, and the mean cover where a pixel is wider than a cell.
const ICE_BUBBLE_CELLS: vec2<f32> = vec2<f32>(0.07, 0.15);
const ICE_BUBBLE_CHANCE: f32 = 0.45;
const ICE_BUBBLE_RADIUS: vec2<f32> = vec2<f32>(0.1, 0.14);
const ICE_BUBBLE_MEAN: f32 = 0.04;
// What the underside keeps of the tint.
const ICE_UNDERSIDE: f32 = 0.25;

// A point of the sheet as the lighting reads it: its albedo and its normal.
struct IceSurface {
    albedo: vec3<f32>,
    normal: vec3<f32>,
}

// Value noise over the plane at `cell` metres, 0 to 1, by `salt`.
fn ice_noise(ground: vec2<f32>, cell: f32, salt: u32) -> f32 {
    let p = ground / cell;
    let low = floor(p);
    let t = p - low;
    let corner = vec3<i32>(i32(low.x), 0, i32(low.y));
    let u = t * t * (3.0 - 2.0 * t);
    let near = mix(cover_hash(corner, salt), cover_hash(corner + vec3<i32>(1, 0, 0), salt), u.x);
    let far = mix(cover_hash(corner + vec3<i32>(0, 0, 1), salt), cover_hash(corner + vec3<i32>(1, 0, 1), salt), u.x);
    return mix(near, far, u.y);
}

// How clear the ice is at a point of its plane, 0 (cloudy, pale) to 1 (clear, showing its depth).
fn ice_clarity(ground: vec2<f32>) -> f32 {
    return smoothstep(ICE_CLARITY_LEVELS.x, ICE_CLARITY_LEVELS.y, ice_noise(ground, ICE_CLARITY_CELL, 11u));
}

// How far across the plane the view's ray, bent into the ice, moves for each metre it goes down: zero straight
// down, at most about 1.2 along the sheet. `view_dir` is toward the camera, above the sheet.
fn ice_parallax(view_dir: vec3<f32>) -> vec2<f32> {
    let bent = refract(-view_dir, vec3<f32>(0.0, 1.0, 0.0), ICE_ETA);
    return bent.xz / max(-bent.y, 0.3);
}

// The crack cells' hash (M6 Z3): PCG's step and output permutation, in u32 arithmetic alone, on a cell's integer
// coordinates, a value made a float only at its end. Line 47's WARP drew one regular net of equally faint lines over
// every edge where Metal and lavapipe drew broken lines of varying brightness; the cause isn't known, and this hash
// is the fix under test (`ice::the_cracks_vary_and_leave_some_edges_dark` on WARP). Its CPU twin is
// `sapphire_render::ice_surfaces::crack_cell`, held to these constants.
const ICE_PCG_MULTIPLIER: u32 = 747796405u;
const ICE_PCG_INCREMENT: u32 = 2891336453u;
const ICE_PCG_OUTPUT: u32 = 277803737u;

fn ice_pcg(value: u32) -> u32 {
    let state = value * ICE_PCG_MULTIPLIER + ICE_PCG_INCREMENT;
    let word = ((state >> ((state >> 28u) + 4u)) ^ state) * ICE_PCG_OUTPUT;
    return (word >> 22u) ^ word;
}

// A crack cell's hash, from its integer coordinates on the sheet.
fn ice_crack_cell(cell: vec2<i32>) -> u32 {
    return ice_pcg(bitcast<u32>(cell.x) ^ ice_pcg(bitcast<u32>(cell.y)));
}

// One value for the edge between two cells, which both give alike (their hashes' XOR, hashed again), 0 to 1.
fn ice_crack_pair(a: u32, b: u32) -> f32 {
    return f32(ice_pcg(a ^ b) >> 8u) * (1.0 / 16777216.0);
}

// The cracks at a point of the first layer, 0 to 1: the edges between a jittered cellular pattern's cells, looked
// up through a bend so they run curved and the cells vary in size, ICE_CRACK_KEPT of the edges cracked by a hash
// of the two cells either side, each as bright as that hash says, a line ICE_CRACK_HALF_WIDTH either side, thinned
// to its share of a wider pixel (`footprint`, metres), and its mean past a cell. A cell's point and the edge's value
// come from `ice_crack_cell`'s integer hash.
fn ice_cracks(ground: vec2<f32>, footprint: f32) -> f32 {
    let bend = vec2<f32>(
        ice_noise(ground, ICE_CRACK_BEND_CELL, 24u),
        ice_noise(ground + vec2<f32>(37.0, 11.0), ICE_CRACK_BEND_CELL, 25u),
    );
    let p = ground / ICE_CRACK_CELL + (bend - 0.5) * (2.0 * ICE_CRACK_BEND);
    let home = floor(p);
    var nearest = 8.0;
    var second = 8.0;
    var nearest_hash = 0u;
    var second_hash = 0u;
    for (var dz = -1; dz <= 1; dz++) {
        for (var dx = -1; dx <= 1; dx++) {
            let cell = vec2<i32>(i32(home.x) + dx, i32(home.y) + dz);
            let hash = ice_crack_cell(cell);
            // The point's jitter in the cell: the hash's low and high 16 bits.
            let jitter = vec2<f32>(f32(hash & 0xffffu), f32(hash >> 16u)) * (1.0 / 65536.0);
            let point = vec2<f32>(cell) + jitter;
            let d = distance(p, point);
            if d < nearest {
                second = nearest;
                second_hash = nearest_hash;
                nearest = d;
                nearest_hash = hash;
            } else if d < second {
                second = d;
                second_hash = hash;
            }
        }
    }
    // Half the gap between the two nearest is about the distance to the edge between them, in cells.
    let edge = 0.5 * (second - nearest) * ICE_CRACK_CELL;
    // One value along the whole edge, which both its cells give alike: whether it cracks, and how brightly.
    let pair = ice_crack_pair(nearest_hash, second_hash);
    let strength = select(0.0, mix(0.35, 1.0, pair / ICE_CRACK_KEPT), pair < ICE_CRACK_KEPT);
    let blur = max(ICE_CRACK_HALF_WIDTH, footprint);
    let line = saturate(1.0 - edge / blur) * sqrt(ICE_CRACK_HALF_WIDTH / blur) * strength;
    return mix(line, ICE_CRACK_MEAN * ICE_CRACK_KEPT, smoothstep(0.25, 1.0, footprint / ICE_CRACK_CELL));
}

// The bubbles at a point of a layer whose cells are `cell` metres, 0 to 1: a disc in about half the cells, inside
// its own cell, its rim brighter than its middle, softened across a pixel `footprint` wide and at its mean past
// a cell.
fn ice_bubbles(ground: vec2<f32>, cell: f32, footprint: f32, salt: u32) -> f32 {
    let p = ground / cell;
    let home = floor(p);
    let lattice = vec3<i32>(i32(home.x), 0, i32(home.y));
    let radius = ICE_BUBBLE_RADIUS.x + ICE_BUBBLE_RADIUS.y * cover_hash(lattice, salt + 2u);
    let jitter = vec2<f32>(cover_hash(lattice, salt), cover_hash(lattice, salt + 1u));
    let middle = home + radius + jitter * (1.0 - 2.0 * radius);
    let d = distance(p, middle) * cell;
    let r = radius * cell;
    let disc = saturate((r - d) / max(footprint, 1e-4) + 0.5) * mix(0.55, 1.0, saturate(d / r));
    let held = select(0.0, disc, cover_hash(lattice, salt + 3u) < ICE_BUBBLE_CHANCE);
    return mix(held, ICE_BUBBLE_MEAN, smoothstep(r, cell, footprint));
}

// What the first `layers` layers under a point of the sheet hold, each 0 to 1: the cracks, then the bubbles. The
// point is `position`, seen along `view_dir` (toward the camera) by a pixel `footprint` metres wide.
fn ice_inclusions(position: vec3<f32>, view_dir: vec3<f32>, footprint: f32, layers: u32) -> vec3<f32> {
    let along = ice_parallax(view_dir);
    var found = vec3<f32>(0.0);
    found.x = ice_cracks(position.xz + along * ICE_DEPTHS.x, footprint);
    if layers >= 2u {
        found.y = ice_bubbles(position.xz + along * ICE_DEPTHS.y, ICE_BUBBLE_CELLS.x, footprint, 31u);
    }
    if layers >= 3u {
        found.z = ice_bubbles(position.xz + along * ICE_DEPTHS.z, ICE_BUBBLE_CELLS.y, footprint, 41u);
    }
    return found;
}

// The sheet at `position`, facing `up` (its geometric normal, straight up), seen along `view_dir` (toward the
// camera) by a pixel `footprint` metres wide, with its material's `tint` and `layers` parallax layers: from above,
// the top over its layers; from below, the dark underside, facing down.
fn ice_surface(tint: vec3<f32>, position: vec3<f32>, up: vec3<f32>, view_dir: vec3<f32>, footprint: f32, layers: u32)
    -> IceSurface {
    // One exit (WARP's compiler fails on an early return under a per-pixel condition).
    var ice: IceSurface;
    if dot(up, view_dir) > 0.0 {
        let clarity = ice_clarity(position.xz);
        let cloudy = mix(tint, ICE_WHITE, ICE_TOP_PALE);
        let deep = mix(tint, ICE_DEEP, ICE_DEEP_SHARE) * ICE_DEPTH_TINT;
        var albedo = mix(cloudy, deep, clarity * ICE_CLEAR);
        let found = ice_inclusions(position, view_dir, footprint, layers) * ICE_SHOWN * mix(0.6, 1.0, clarity);
        albedo = mix(albedo, mix(ICE_WHITE, tint, ICE_TINTED.x), found.x);
        albedo = mix(albedo, mix(ICE_WHITE, tint, ICE_TINTED.y), found.y);
        albedo = mix(albedo, mix(ICE_WHITE, tint, ICE_TINTED.z), found.z);
        ice.albedo = albedo;
        ice.normal = up;
    } else {
        ice.albedo = tint * ICE_UNDERSIDE;
        ice.normal = -up;
    }
    return ice;
}

// A glint on the sheet's top at `position`, as cover.wgsl's are (`cover_glint`); none from below.
fn ice_glint(
    position: vec3<f32>,
    up: vec3<f32>,
    view_dir: vec3<f32>,
    light_dir: vec3<f32>,
    footprint: f32,
    strength: f32,
) -> f32 {
    let above = select(0.0, 1.0, dot(up, view_dir) > 0.0);
    return above * cover_glint(position, up, view_dir, light_dir, footprint, strength);
}

// The rim (M6 H8a): the frosted band along the bank, where ice freezes to the shore and the snow blows onto it.
// How far out it reaches, metres, at its least and its most, the size of what breaks its edge, metres; its colour,
// the snow's; and how rough it is.
const ICE_RIM: vec2<f32> = vec2<f32>(0.45, 1.1);
const ICE_RIM_CELL: f32 = 0.7;
const ICE_RIM_PALE: vec3<f32> = vec3<f32>(0.86, 0.91, 0.98);
const ICE_RIM_ROUGHNESS: f32 = 0.85;

// How much of the rim covers a point of the sheet `shore` metres from its bank, 0 to 1: whole at the bank, fading out
// over an edge the noise draws in and out.
fn ice_rim(ground: vec2<f32>, shore: f32) -> f32 {
    let reach = mix(ICE_RIM.x, ICE_RIM.y, ice_noise(ground, ICE_RIM_CELL, 51u));
    return 1.0 - smoothstep(0.25 * reach, reach, shore);
}
