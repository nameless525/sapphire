// Weather cover (M6 V5, `sapphire_render::cover_surfaces`): snow, sand and frost lying on surfaces, and the glints
// in snow and frost, as pure functions of a surface's facing, its world position and the frame's shares. One
// include, which every surface that takes cover calls: the environment's cover pipelines (`COVER_SURFACES`,
// environment.wgsl), terrain's (terrain_draw.wgsl, M6 W13) and foliage's (G4). It follows frame.wgsl (whose
// `shelter_height` it reads) and binds nothing and reads no frame: its callers pass the shares (`frame.weather.zw`
// and `frame.cover`) and the shelter map their group 0 binds (binding 23).
//
// - **Where it lies.** Each cover lies on what faces up past its threshold (COVER_SNOW_FACING,
//   COVER_SAND_FACING, COVER_FROST_FACING), coming in over the COVER_SOFT of facing below it: snow on what
//   faces up past 0.55, sand past 0.75, frost on every face but the undersides. A caller's facing is softened by
//   its normal map (`cover_up`), so a bumpy floor's tilted texels show through a light cover.
// - **How much.** Snow and sand fill the ground in patches as their shares rise: a world-space mask, the same
//   for every surface, filled from its low values up until about the share of the ground is under cover,
//   all of it at 1 (`cover_patch`). Frost is a rime over the whole face, as thick as its share. All three
//   stop where the shelter does: no snow under a roof.
// - **The look.** Painted, as the environment's highlights are: flat cover colors over the albedo, snow
//   flattening the normal map and taking a cool shade, and sparse glints in snow and frost, flat-topped points
//   that light where a facet in the snow turns the key light toward the camera (`cover_glint`). A glint is a
//   hash of its cell in world space, so it holds still under the camera and under temporal antialiasing.

// The up-facing (a normal's y) past which each cover lies: snow, sand and frost (spec §3.3's cover row).
const COVER_SNOW_FACING: f32 = 0.55;
const COVER_SAND_FACING: f32 = 0.75;
const COVER_FROST_FACING: f32 = 0.0;
// The facing below a threshold over which a cover comes in.
const COVER_SOFT: f32 = 0.05;
// How far off a surface, along its face, the shelter is read, meters: environment.wgsl's SHELTER_REACH, which the
// wet surfaces read by (`cover_surfaces`' tests hold the two equal).
const COVER_SHELTER_REACH: f32 = 0.25;
// How far a normal map's tilt speaks for the facing a cover reads: half, so a bump shows through.
const COVER_DETAIL: f32 = 0.5;
// The patch mask's cells, meters, and the width of a patch's edge in the mask's levels.
const COVER_PATCH_CELL: f32 = 1.7;
const COVER_PATCH_EDGE: f32 = 0.08;
// The covers' colors (linear), roughness and how far each flattens the normal map: snow a cool white, sand a
// warm ochre, frost a pale blue rime that lets FROST_OPACITY of itself over the surface at a full share.
const SNOW_ALBEDO: vec3<f32> = vec3<f32>(0.86, 0.9, 0.96);
const SAND_ALBEDO: vec3<f32> = vec3<f32>(0.72, 0.6, 0.42);
const FROST_ALBEDO: vec3<f32> = vec3<f32>(0.78, 0.86, 0.98);
const FROST_OPACITY: f32 = 0.55;
const SNOW_ROUGHNESS: f32 = 0.7;
const SAND_ROUGHNESS: f32 = 0.9;
const FROST_ROUGHNESS: f32 = 0.5;
const SNOW_FLATTEN: f32 = 0.75;
const SAND_FLATTEN: f32 = 0.5;
// The share of the key light snow keeps in shadow, over the frame's shadow tint: a cool blue shade.
const SNOW_SHADE: vec3<f32> = vec3<f32>(0.72, 0.8, 1.0);
// Glints: the cells of world space each may hold one, meters; the chance a cell holds one at the full glint
// strength; how far a glint's facet leans from the surface; the cosine past which a facet's half vector lights
// it, and over how much of a cosine it comes in (narrow, so a glint is flat-topped); how bright it is, times the
// key light; and the pixel footprints, meters, over which glints fade out where a pixel is wider than a cell.
const GLINT_CELL: f32 = 0.04;
const GLINT_CHANCE: f32 = 0.35;
const GLINT_LEAN: f32 = 0.35;
const GLINT_ALIGN: f32 = 0.99;
const GLINT_EDGE: f32 = 0.002;
const GLINT_INTENSITY: f32 = 4.0;
const GLINT_FADE: vec2<f32> = vec2<f32>(0.012, 0.03);
// The cosine between a unit normal and the half vector under which no cell glints (M6 V5c): a facet leans from the
// normal by at most asin(2 × GLINT_LEAN × √3 / 2), 37.3° (each of its hashes' three lanes at most half off), and
// lights only within acos(GLINT_ALIGN), 8.1°, of the half vector, so a glint needs the two within 45.4° (a cosine
// of 0.702); about a degree under that, for rounding (`cover_surfaces`' tests hold it to the constants above).
const GLINT_BOUND: f32 = 0.69;

// The covers on one surface, each 0 to 1.
struct Cover {
    snow: f32,
    sand: f32,
    frost: f32,
}

// A lattice point's value, 0 to 1, by its cell and a salt: an integer hash, so every backend and every frame
// agrees on it.
fn cover_hash(cell: vec3<i32>, salt: u32) -> f32 {
    var h = (bitcast<u32>(cell.x) * 0x8da6b343u) ^ (bitcast<u32>(cell.y) * 0xd8163841u)
        ^ (bitcast<u32>(cell.z) * 0xcb1ab31fu) ^ (salt * 0x165667b1u);
    h = (h ^ (h >> 16u)) * 0x7feb352du;
    h = (h ^ (h >> 15u)) * 0x846ca68bu;
    h = h ^ (h >> 16u);
    return f32(h >> 8u) * (1.0 / 16777216.0);
}

// How open to the sky a surface at `position` facing `facing` (its geometric normal) is, 1 open and 0 under an
// occluder, by the shelter map `map` laid at `place` (frame.wgsl's `shelter_height` and `FrameUniforms::shelter`,
// M6 W6): read COVER_SHELTER_REACH off its face, past a roof's own top, and filtered across the map's four nearest
// texels, so a roof's edge is a soft line. 1 everywhere with no map. The environment's wet surfaces' read
// (frame.wgsl's `shelter_open`, M6 W7, whose corners take no trip through world space since M6 V5b), for every
// program that takes cover.
fn cover_exposure(map: texture_2d<u32>, place: vec4<f32>, position: vec3<f32>, facing: vec3<f32>) -> f32 {
    return shelter_open(map, place, position + facing * COVER_SHELTER_REACH);
}

// The facing a cover reads: the geometric normal's up, moved COVER_DETAIL of the way to the mapped normal's.
fn cover_up(geometric: vec3<f32>, mapped: vec3<f32>) -> f32 {
    return mix(geometric.y, mapped.y, COVER_DETAIL);
}

// How far a cover whose threshold is `threshold` lies on a face whose facing is `up`: 0 at or below
// `threshold - COVER_SOFT`, 1 at or above `threshold`.
fn cover_facing(up: f32, threshold: f32) -> f32 {
    return smoothstep(threshold - COVER_SOFT, threshold, up);
}

// The patch mask's level at a point of the ground's plane, 0 to 1: value noise over COVER_PATCH_CELL cells, the four
// lattice values about the point's cell hashed (`cover_corners`). The cover's surfaces read those values from a
// window about the camera where their tier does (trench.wgsl's `cover_window_level`, M6 V5e): the same values into
// the same interpolation (`cover_mix`), so the same level to the bit.
fn cover_level(ground: vec2<f32>) -> f32 {
    let p = ground / COVER_PATCH_CELL;
    let cell = floor(p);
    return cover_mix(cover_corners(vec2<i32>(cell)), p - cell);
}

// The patch mask's four lattice values about the cell whose first corner is `corner` (x, z): corners (x, z),
// (x + 1, z), (x, z + 1) and (x + 1, z + 1), each `(hash >> 8) / 2^24`, exact in f32 (M6 V5e:
// `cover_surfaces::lattice::corners` is the twin that fills the window).
fn cover_corners(corner: vec2<i32>) -> vec4<f32> {
    let at = vec3<i32>(corner.x, 0, corner.y);
    return vec4<f32>(
        cover_hash(at, 1u),
        cover_hash(at + vec3<i32>(1, 0, 0), 1u),
        cover_hash(at + vec3<i32>(0, 0, 1), 1u),
        cover_hash(at + vec3<i32>(1, 0, 1), 1u),
    );
}

// The patch mask's level from the four lattice values about a cell (`cover_corners`' order) at `t` across it, 0 to 1
// each way: a smooth step of each, then across and along.
fn cover_mix(corners: vec4<f32>, t: vec2<f32>) -> f32 {
    let u = t * t * (3.0 - 2.0 * t);
    let low = mix(corners.x, corners.y, u.x);
    let high = mix(corners.z, corners.w, u.x);
    return mix(low, high, u.y);
}

// How much of a patch of a cover at share `share` lies where the mask's level is `level`: none at 0, all of the
// ground at 1, filled from the mask's low values up across an edge COVER_PATCH_EDGE wide, fading to the share
// where the level changes faster than a pixel can show (`width`, its change across the pixel).
fn cover_patch(level: f32, width: f32, share: f32) -> f32 {
    let fill = share * (1.0 + 2.0 * COVER_PATCH_EDGE) - COVER_PATCH_EDGE;
    let edge = saturate((fill - level) / COVER_PATCH_EDGE + 0.5);
    return mix(edge, share, saturate(width * 8.0 - 1.0));
}

// The covers on a surface facing `up` (`cover_up`) at a point whose patch level is `level` changing by `width`
// across the pixel, under `shares` (snow, sand, frost) and `exposure` open to the sky (1 open, 0 under a roof).
// Snow lies over sand.
fn surface_cover(shares: vec3<f32>, up: f32, level: f32, width: f32, exposure: f32) -> Cover {
    return cover_sheltered(open_cover(shares, up, level, width), exposure);
}

// The covers `surface_cover` lays out in the open, before the shelter and before snow lies over sand: what a caller
// reads the shelter for only where one is above 0 (`cover_any`, M6 V5c), since `cover_sheltered` takes every other
// pixel to the same 0 whatever the shelter says. A cover whose share is 0 lies nowhere, so it's skipped on its
// uniform share (M6 V5b): the same 0 it would have come to.
fn open_cover(shares: vec3<f32>, up: f32, level: f32, width: f32) -> Cover {
    var cover: Cover;
    if shares.x > 0.0 {
        cover.snow = cover_patch(level, width, shares.x) * cover_facing(up, COVER_SNOW_FACING);
    }
    if shares.y > 0.0 {
        cover.sand = cover_patch(level, width, shares.y) * cover_facing(up, COVER_SAND_FACING);
    }
    if shares.z > 0.0 {
        cover.frost = shares.z * cover_facing(up, COVER_FROST_FACING);
    }
    return cover;
}

// Whether any cover lies on a pixel out in the open (`open_cover`): where none does, it reads no shelter.
fn cover_any(open: Cover) -> bool {
    return open.snow > 0.0 || open.sand > 0.0 || open.frost > 0.0;
}

// The covers `open` leaves `exposure` open to the sky (1 open, 0 under a roof), snow over sand: each multiplied in
// the order `surface_cover` always took, so the same value to the bit.
fn cover_sheltered(open: Cover, exposure: f32) -> Cover {
    var cover: Cover;
    cover.snow = open.snow * exposure;
    cover.sand = open.sand * exposure;
    cover.sand *= 1.0 - cover.snow;
    cover.frost = open.frost * exposure;
    return cover;
}

// How far below a patch cover's lowest threshold, past its soft width, a face still takes the patches' level: a
// margin over rounding, so the facing gate below never skips a pixel a patch reaches.
const COVER_GATE_MARGIN: f32 = 0.01;

// The facing past which a frame's patches can lie on a surface whose covers come in over `soft` (M6 V5c): snow's
// threshold where it falls, else sand's, less `soft` and COVER_GATE_MARGIN. On a face at or below it every patch's
// facing is 0, and so its cover, whatever the mask's level: a caller asks `quad_any` (frame.wgsl) at its entry
// point's top level whether any pixel of the quad is past it, and takes the level only then (`cover_patch_level`),
// so walls and undersides take none.
fn cover_patch_floor(shares: vec3<f32>, soft: f32) -> f32 {
    return select(COVER_SAND_FACING, COVER_SNOW_FACING, shares.x > 0.0) - soft - COVER_GATE_MARGIN;
}

// The patch mask's level at `ground` and its change across the pixel (`fwidth`), taken where `patched` (the caller's
// `quad_any` past `cover_patch_floor`, so uniform per 2 × 2 quad, M6 V5c), else 0 and 0, which lay no patch on a face
// at or below the floor. WGSL's uniformity analysis can't prove that branch uniform: the filter lets the level's
// `fwidth` through, as it stays well defined. The level is `cover_level`'s, its lattice read from the window where the
// tier does (trench.wgsl's `cover_window_level`, M6 V5e), so every program that takes the cover includes trench.wgsl.
@diagnostic(off, derivative_uniformity)
fn cover_patch_level(ground: vec2<f32>, patched: bool) -> vec2<f32> {
    var mask = vec2<f32>(0.0);
    if patched {
        let level = cover_window_level(ground);
        mask = vec2<f32>(level, fwidth(level));
    }
    return mask;
}

// Whether a frame whose shares are `shares` (snow, sand, frost) lays any cover, and whether any in patches (snow or
// sand), whose mask's level only then needs taking (M6 V5b): each on the frame's uniform shares, so a caller may
// branch on it and still take the level's screen derivative inside.
fn cover_lies(shares: vec3<f32>) -> bool {
    return any(shares > vec3<f32>(0.0));
}

fn cover_patches(shares: vec3<f32>) -> bool {
    return shares.x > 0.0 || shares.y > 0.0;
}

// The ground's cover feathered (M6 W21): its patches' edges this wide in the mask's levels (cover.wgsl's
// COVER_PATCH_EDGE is 0.08), and the facing coming in over this much below each threshold (its COVER_SOFT is
// 0.05), so snow and sand on open ground thin out into it rather than ending at a line. The environment's
// surfaces and foliage keep cover.wgsl's own.
const TERRAIN_COVER_EDGE: f32 = 0.25;
const TERRAIN_COVER_SOFT: f32 = 0.15;

// How far a cover whose threshold is `threshold` lies on ground facing `up`: cover.wgsl's `cover_facing`, softer
// (TERRAIN_COVER_SOFT).
fn terrain_cover_facing(up: f32, threshold: f32) -> f32 {
    return smoothstep(threshold - TERRAIN_COVER_SOFT, threshold, up);
}

// How much of a patch of a cover at share `share` lies where the mask's level is `level`, changing by `width`
// across the pixel: cover.wgsl's `cover_patch`, its edge TERRAIN_COVER_EDGE wide, so none at a share of 0 and all
// of the ground at 1 still.
fn terrain_cover_patch(level: f32, width: f32, share: f32) -> f32 {
    let fill = share * (1.0 + 2.0 * TERRAIN_COVER_EDGE) - TERRAIN_COVER_EDGE;
    let edge = saturate((fill - level) / TERRAIN_COVER_EDGE + 0.5);
    return mix(edge, share, saturate(width * 8.0 - 1.0));
}

// The covers on the ground out in the open (M6 W21): cover.wgsl's `open_cover`, feathered (`terrain_cover_facing`,
// `terrain_cover_patch`), each cover with a share of 0 skipped on its uniform share as there (M6 V5b); the shelter
// goes over them in `cover_sheltered`.
fn terrain_cover(shares: vec3<f32>, up: f32, level: f32, width: f32) -> Cover {
    var cover: Cover;
    if shares.x > 0.0 {
        cover.snow = terrain_cover_patch(level, width, shares.x) * terrain_cover_facing(up, COVER_SNOW_FACING);
    }
    if shares.y > 0.0 {
        cover.sand = terrain_cover_patch(level, width, shares.y) * terrain_cover_facing(up, COVER_SAND_FACING);
    }
    if shares.z > 0.0 {
        cover.frost = shares.z * terrain_cover_facing(up, COVER_FROST_FACING);
    }
    return cover;
}

// The footprint takes its ground's own patch and slope feathering. Mode is packed by GpuVfxStamp.
fn stamp_snow(mode: f32, share: f32, up: f32, level: f32, width: f32, exposure: f32) -> f32 {
    let shares = vec3<f32>(share, 0.0, 0.0);
    if mode == 2.0 {
        return cover_sheltered(terrain_cover(shares, up, level, width), exposure).snow;
    }
    if mode == 1.0 {
        return surface_cover(shares, up, level, width, exposure).snow;
    }
    return 0.0;
}

// An albedo under `cover`: sand, then frost's rime, then snow over it.
fn cover_albedo(albedo: vec3<f32>, cover: Cover) -> vec3<f32> {
    var covered = mix(albedo, SAND_ALBEDO, cover.sand);
    covered = mix(covered, FROST_ALBEDO, cover.frost * FROST_OPACITY);
    return mix(covered, SNOW_ALBEDO, cover.snow);
}

// A perceptual roughness under `cover`.
fn cover_roughness(roughness: f32, cover: Cover) -> f32 {
    var covered = mix(roughness, SAND_ROUGHNESS, cover.sand);
    covered = mix(covered, FROST_ROUGHNESS, cover.frost * FROST_OPACITY);
    return mix(covered, SNOW_ROUGHNESS, cover.snow);
}

// How far `cover` hides what lies under it, 0 to 1: what takes a covered metal's sheen and a normal map's tilt.
fn cover_hides(cover: Cover) -> f32 {
    return max(max(cover.snow, cover.sand), cover.frost * FROST_OPACITY);
}

// A normal under `cover`: the normal map's tilt flattened toward the geometric normal.
fn cover_normal(mapped: vec3<f32>, geometric: vec3<f32>, cover: Cover) -> vec3<f32> {
    let flatten = max(cover.snow * SNOW_FLATTEN, cover.sand * SAND_FLATTEN);
    return normalize(mix(mapped, geometric, flatten));
}

// The share of the key light a covered surface keeps in shadow, over its own `keep`: snow's cool shade.
fn cover_shade(keep: vec3<f32>, cover: Cover) -> vec3<f32> {
    return mix(keep, keep * SNOW_SHADE, cover.snow);
}

// A glint at `position` on a surface of normal `normal`, seen along `view_dir` (toward the camera) in a key light
// toward `light_dir`, 0 to 1 and flat-topped: a cell of GLINT_CELL holds one with the chance `strength` ×
// GLINT_CHANCE, a facet leaning from the surface by a hash of the cell, lit where its half vector lines up.
// `footprint` is the pixel's width in meters: glints fade where a pixel is wider than a cell. The caller scales it
// by how much snow and frost glint there.
fn cover_glint(
    position: vec3<f32>,
    normal: vec3<f32>,
    view_dir: vec3<f32>,
    light_dir: vec3<f32>,
    footprint: f32,
    strength: f32,
) -> f32 {
    let fade = 1.0 - smoothstep(GLINT_FADE.x, GLINT_FADE.y, footprint);
    if fade <= 0.0 || strength <= 0.0 {
        return 0.0;
    }
    // No facet can turn a half vector this far off the surface's normal toward the camera (M6 V5c), so it glints
    // nowhere, whatever its cell holds: a bound smooth on screen, which whole SIMD groups skip together, where the
    // cells' hash scatters the work to nearly every group. A normal of 0 (`safe_normalize`'s) is left to the cells.
    let sum = view_dir + light_dir;
    if dot(sum, sum) <= 1e-12 {
        return 0.0;
    }
    let half_vector = normalize(sum);
    if dot(normal, half_vector) < GLINT_BOUND && dot(normal, normal) > 0.5 {
        return 0.0;
    }
    let cell = vec3<i32>(floor(position / GLINT_CELL));
    if cover_hash(cell, 2u) >= GLINT_CHANCE * strength {
        return 0.0;
    }
    let lean = vec3<f32>(cover_hash(cell, 3u), cover_hash(cell, 4u), cover_hash(cell, 5u)) - 0.5;
    let facet = normalize(normal + 2.0 * GLINT_LEAN * lean);
    let align = dot(facet, half_vector);
    return smoothstep(GLINT_ALIGN, GLINT_ALIGN + GLINT_EDGE, align) * fade;
}
