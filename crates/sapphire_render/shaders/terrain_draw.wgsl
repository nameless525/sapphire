// Terrain's pipelines (M6 W13a; `sapphire_render::terrain`'s module docs have the design): its patches in the
// main pass, the scene prepass and the shadow cascades, through terrain_fetch.wgsl's vertex.
//
// The look (W13b): each pixel's ground is its square's layers (`terrain_square`), each corner's base and overlay
// weighed by the blend and by the corner's distance, the slope rule's layer laid over steep ground (by the ground's
// broad slope and the pixel's own face, its edge broken by the blend's noise: M6 W21), the two that weigh most
// sampled from the layers' arrays and met at a sharp height threshold (`terrain_ground`), the
// material's colour a layer and the tint channel over them. It's lit as the environment lights the world
// (`environment.wgsl`, through frame.wgsl's and ambient.wgsl's helpers, none edited): the key light through the
// terminator, wrapped, with the frame's shadow tint and cast shadows; the ambient hemisphere or the probe grid,
// with capsule AO and GTAO where on; distance desaturation; local lights, by cluster on the clustered path and by
// quarter on the per-object path (M6 W13d); the frame's fog.
// Terrain is a rough dielectric with no highlight. Every parameter is the terrain material's (`TerrainParams`).
//
// The tier's constants (`TerrainSettings`), each compiled out where off: the noise that moves an edge (and the slope
// rule's, M6 W21), the normal maps, the slope rule's second sample (its layer seen side-on on steep ground), and the
// broader sample that breaks a layer's repeat (W13c). Mobile-Low draws none of the four, and four layers.
//
// The weather's cover (M6 V5, cover.wgsl's functions, `sapphire_render::cover_surfaces`): snow, sand and frost over
// the ground by its facing and the frame's shares, none under the shelter, with snow's cool shade and its glints,
// as the environment's surfaces take them, its patches feathered wider than theirs (M6 W21, `terrain_cover`). Only in
// the main pass's covered pipelines (`COVER_SURFACES`, `TerrainPipelines::covered`), which a frame with a cover
// draws through, so a bare frame draws as before. Bodies press trenches into its snow (M6 V8b, trench.wgsl's
// functions) on the tiers with a press (`COVER_TRENCHES`).
//
// The weather's covered wet (M6 W24), in the same pipelines, which a wet frame drew through on a tier with it
// (`TERRAIN_WET`, on no shipped tier since M6 W24b's step): under any cover, the ground darker by the frame's wetness
// where the sky reaches it, as far as the environment's porous surfaces (TERRAIN_WET_DARKENING), pale ground soaking
// most (`terrain_porosity`). A wet frame that lays no cover skips the cover's patches and shares, keeping the
// shelter's read (M6 W24b). Every tier takes the same darkening in every pipeline with no shelter read
// (`TERRAIN_WET_OPEN`), so its ground under a roof darkens too. No gloss and no puddles: terrain has no highlight.
//
// Holes: the quarters over a hole draw through an alpha-tested variant of each pipeline (`TerrainPipelines::holes`),
// discarding where the field's hole bit is set (`terrain_hole`), and every other quarter through the plain ones,
// which keep early depth: the main pass's (`TERRAIN_HOLES`), the scene prepass's and the caster's (their
// `_holes` entries, which carry the world position the test needs).

override TERRAIN_HOLES: bool = false;
override TERRAIN_NOISE: bool = true;
override TERRAIN_NORMAL_MAPS: bool = true;
override TERRAIN_SIDE: bool = true;
// The weather's cover and its glints (M6 V5): set in the covered pipelines alone.
override COVER_SURFACES: bool = false;
override COVER_GLINTS: bool = false;
// The rain's covered wet on the ground (M6 W24), read in the covered pipelines alone; on no tier since M6 W24b.
override TERRAIN_WET: bool = true;
// The rain's wet without the shelter (M6 W24, `TerrainSettings::wet_open`): every tier's, in every pipeline.
override TERRAIN_WET_OPEN: bool = false;
override TERRAIN_BROAD: bool = true;
// The slope rule reads the ground's broad slope (M6 W21, `TerrainSettings::broad_slope`), or each vertex's own normal.
override TERRAIN_BROAD_SLOPE: bool = true;
// The per-object path's local lights (M6 W13d, `terrain::override_constant::OBJECT_LIGHTS`): each quarter walks its
// own list, at the room's base plus its draw index (`TerrainUniforms::lists`). Set only in the main pass's second
// set of pipelines on a renderer that lists its lights by object (`TerrainMain::lit`), drawn only on a frame with a
// quarter a light reaches, so the clustered path's pipelines, and an unlit frame's, are the shader as it was.
override TERRAIN_OBJECT_LIGHTS: bool = false;

// How much a layer's texture height (its albedo's luminance and its bias) weighs against its share of the
// square: up to half a sample's weight, so the heights decide only near an edge.
const TERRAIN_HEIGHT_SHARE: f32 = 0.5;

// How far the blend's noise moves the slope rule's edge (M6 W21), as the ground normal's Y at the material's full
// noise (its `blend.y` of 1; the nature zone's 0.5 moves it up to about 6° either way), and its two octaves'
// lattices, as multiples of the blend noise's.
const TERRAIN_SLOPE_NOISE: f32 = 0.25;
const TERRAIN_SLOPE_NOISE_SCALE: vec2<f32> = vec2<f32>(0.5, 1.5);

// The ground normal's Y below which the slope rule's layer starts to be seen side-on, and where it's side-on
// alone.
const TERRAIN_SIDE_FROM: f32 = 0.9;
const TERRAIN_SIDE_TO: f32 = 0.6;

// The Y of a pixel's own face's normal from which the broad slope's layer thins, and where there's none of it (M6
// W21): about 20 and 10 degrees from level (`terrain_face_share`).
const TERRAIN_FACE_STEEP: f32 = 0.94;
const TERRAIN_FACE_LEVEL: f32 = 0.985;
// The face's normal's Y under which it's a cliff whatever its broad slope (`terrain_face_steep`), all of it
// TERRAIN_FACE_CLIFF_EASE under that: about 50 and 57 degrees, or past the rule's own end where that's steeper.
const TERRAIN_FACE_CLIFF: f32 = 0.64;
const TERRAIN_FACE_CLIFF_EASE: f32 = 0.1;
// How much nearer upright than the ground's normal a pixel's face must stand to turn the slope rule's side-on sample
// its way, as the normal's Y: past a screen derivative's error, so only a ledge's face does.
const TERRAIN_FACE_MARGIN: f32 = 0.15;
// How fast a pixel's face goes from the finest samples' to the drawn triangle's as level 0 morphs (`terrain_face`):
// wholly by a quarter of the morph, before a ledge's drawn face has widened far past its samples'.
const TERRAIN_FACE_MORPH: f32 = 4.0;

// The broader sample (M6 W13c), against a layer's repeat (4 m in the nature zone), which reads as a grid across a
// meadow: the same texture again at this share of its tiling (a repeat 3.7 times as wide), turned by about 37°
// so its rows run across the first's, laid over it at this weight. A plain colour samples the same through both,
// so the blend's model holds.
const TERRAIN_BROAD_SCALE: f32 = 0.27;
const TERRAIN_BROAD_TURN: mat2x2<f32> = mat2x2<f32>(0.8, 0.6, -0.6, 0.8);
const TERRAIN_BROAD_SHARE: f32 = 0.4;
// Where the broader sample fades in, in the layer's own repeats from the eye (8 to 24 m at the nature zone's 4 m):
// none nearer than the first, so the ground at a player's feet keeps its own texture (a flagstone's seams aren't
// crossed by a second, wider set), its full share past the second, where the repeat reads as a grid.
const TERRAIN_BROAD_NEAR: f32 = 2.0;
const TERRAIN_BROAD_FAR: f32 = 6.0;

// How much darker the rain leaves ground it soaks whole (M6 W24): environment.wgsl's `WET_DARKENING`. Darker alone,
// where a wet wall goes richer too: the ground's layers are painted saturated, and richer still, turf by night lost
// its blue.
const TERRAIN_WET_DARKENING: f32 = 0.4;
// How porous the ground is (M6 W24), by its own albedo's luminance: pale ground is dry and loose, sand above all,
// and soaks whole; dark ground, soil and what grows on it, holds water already and soaks this share, which darkens
// a lawn as far as the grass standing on it (foliage.wgsl's `FOLIAGE_WET_DARKENING`). The window sits above rock's
// luminance (about 0.2 to 0.45 under its tint), so rock, which isn't porous, darkens about as far as soil, and
// only ground paler than it soaks whole.
const TERRAIN_SOAK_DARK: f32 = 0.75;
const TERRAIN_SOAK_FROM: f32 = 0.35;
const TERRAIN_SOAK_TO: f32 = 0.6;

// The ground's cover feathered (M6 W21): its patches' edges this wide in the mask's levels (cover.wgsl's
// COVER_PATCH_EDGE is 0.08), and the facing coming in over this much below each threshold (its COVER_SOFT is
// 0.05), so snow and sand on open ground thin out into it rather than ending at a line. The environment's
// surfaces and foliage keep cover.wgsl's own.
const TERRAIN_COVER_EDGE: f32 = 0.25;
const TERRAIN_COVER_SOFT: f32 = 0.15;

override AMBIENT_PROBES: bool = false;
override AMBIENT_PROBES_PER_VERTEX: bool = false;
override CAPSULE_AO: bool = false;
override GTAO: bool = false;

@group(0) @binding(2) var<storage, read> light_lists: array<u32>;
// The shelter map about the camera (M6 W6), which only the covered pipelines read (M6 V5).
@group(0) @binding(23) var shelter_map: texture_2d<u32>;

struct TerrainVaryings {
    // Invariant, so the scene prepass computes the same depth.
    @builtin(position) @invariant clip_position: vec4<f32>,
    @location(0) world_position: vec3<f32>,
    @location(1) world_normal: vec3<f32>,
    // With the grid read per vertex: its irradiance along the normal (rgb) and its weight (a).
    @location(2) probe: vec4<f32>,
    // The quarter's draw index, the main view's first quarter 0: its light list's place after the room's base on
    // the per-object path (M6 W13d).
    @location(3) @interpolate(flat) quarter: u32,
    // The Y of the ground's broad slope, which the slope rule reads (M6 W21, `terrain_slope_y`); the vertex's own
    // where the material has no rule (x). Whether the drawn surface is coarser than the finest samples' (y): 0 at
    // level 0, rising to 1 early in its morph to level 1 (TERRAIN_FACE_MORPH), and 1 above, so it crosses a level's
    // edge without a step (`terrain_face`).
    @location(4) slope: vec2<f32>,
}

@vertex
fn vs_terrain(
    @builtin(vertex_index) index: u32,
    @builtin(instance_index) quarter: u32,
    instance: TerrainPatch,
) -> TerrainVaryings {
    let vertex = terrain_vertex(index, instance);
    var out: TerrainVaryings;
    out.quarter = quarter;
    out.clip_position = view.clip_from_world * vec4<f32>(vertex.position, 1.0);
    out.world_position = vertex.position;
    out.world_normal = vertex.normal;
    let coarse = select(1.0, saturate(vertex.morph.k * TERRAIN_FACE_MORPH), instance.record.z == 0u);
    out.slope = vec2<f32>(vertex.normal.y, coarse);
    if TERRAIN_BROAD_SLOPE && terrain_draw.look.modes.z != 0u {
        out.slope.x = terrain_slope_y(instance, vertex);
    }
    if AMBIENT_PROBES && AMBIENT_PROBES_PER_VERTEX {
        let view_dir = safe_normalize(view.position.xyz - vertex.position);
        let grid = grid_lookup(vertex.position, vertex.normal, view_dir);
        out.probe = vec4<f32>(grid_irradiance(grid, vertex.normal), grid.weight);
    }
    return out;
}

// The ambient light reaching the terrain at `in` with normal `n`, seen along `v`, for `albedo`: the hemisphere
// or the probe grid's irradiance, then capsule AO and GTAO, each skipped without its constant.
fn terrain_ambient(in: TerrainVaryings, n: vec3<f32>, v: vec3<f32>, albedo: vec3<f32>) -> vec3<f32> {
    var irradiance = ambient_light(n);
    if AMBIENT_PROBES {
        var probed = in.probe;
        if !AMBIENT_PROBES_PER_VERTEX {
            let grid = grid_lookup(in.world_position, n, v);
            probed = vec4<f32>(grid_irradiance(grid, n), grid.weight);
        }
        irradiance = mix(irradiance, probed.rgb, probed.a);
    }
    if CAPSULE_AO || GTAO {
        var visibility = 1.0;
        if CAPSULE_AO {
            visibility *= capsule_occlusion(in.world_position, n);
        }
        if GTAO {
            let view_depth = -(view.view_from_world * vec4<f32>(in.world_position, 1.0)).z;
            visibility *= gtao_visibility(in.clip_position.xy, view_depth);
        }
        irradiance *= multibounce(visibility, albedo);
    }
    return irradiance;
}

// Every local light of list `list`, the pixel's cluster's or its quarter's: diffuse through the terminator and the
// wrapped falloff, as the environment lights its surfaces. Terrain has no instance slot, so on the per-object path
// each quarter the main view draws has a list of its own in the list buffer's room (M6 W13d), which
// `TERRAIN_OBJECT_LIGHTS` reads.
fn terrain_local_lights(
    n: vec3<f32>,
    position: vec3<f32>,
    list: u32,
    width: f32,
    normal_dx: vec3<f32>,
    normal_dy: vec3<f32>,
    position_dx: vec3<f32>,
    position_dy: vec3<f32>,
) -> vec3<f32> {
    let base = list * frame.lights.z;
    let count = min(light_lists[base], frame.lights.w);
    var diffuse = vec3<f32>(0.0);
    for (var i = 0u; i < count; i++) {
        let index = (light_lists[base + 1u + i / 2u] >> ((i & 1u) * 16u)) & 0xffffu;
        if index >= frame.lights.x {
            continue;
        }
        let light = lights[index];
        let to_light = light.position.xyz - position;
        let distance_squared = dot(to_light, to_light);
        let window = light_window(distance_squared, light.radiance.w);
        if window <= 0.0 {
            continue;
        }
        let distance = max(sqrt(distance_squared), 1e-4);
        let l = to_light / distance;
        let n_dot_l = dot(n, l);
        let dx = dot(normal_dx, l) + (n_dot_l * dot(l, position_dx) - dot(n, position_dx)) / distance;
        let dy = dot(normal_dy, l) + (n_dot_l * dot(l, position_dy) - dot(n, position_dy)) / distance;
        var lit = light_step(0.0, max(width, 0.5 * (abs(dx) + abs(dy))), n_dot_l);
        if SPOT_SHADOWS {
            if light.cone.z > 0.0 {
                lit *= spot_visibility(u32(light.cone.z) - 1u, position, n, l, distance);
            }
        }
        diffuse += light.radiance.rgb * (window * light_cone(light, l) * lit * wrapped(n_dot_l, terrain_draw.look.light.x));
    }
    return diffuse;
}

// A lattice point's value for the blend's noise, 0 to 1: an integer hash, so every backend agrees on it.
fn terrain_hash(cell: vec2<i32>) -> f32 {
    var h = (bitcast<u32>(cell.x) * 0x8da6b343u) ^ (bitcast<u32>(cell.y) * 0xd8163841u);
    h = (h ^ (h >> 16u)) * 0x7feb352du;
    h = (h ^ (h >> 15u)) * 0x846ca68bu;
    h = h ^ (h >> 16u);
    return f32(h >> 8u) * (1.0 / 16777216.0);
}

// Value noise over the plane, 0 to 1, smooth across lattice cells of side 1.
fn terrain_noise(p: vec2<f32>) -> f32 {
    let cell = floor(p);
    let t = p - cell;
    let corner = vec2<i32>(cell);
    let u = t * t * (3.0 - 2.0 * t);
    let low = mix(terrain_hash(corner), terrain_hash(corner + vec2<i32>(1, 0)), u.x);
    let high = mix(terrain_hash(corner + vec2<i32>(0, 1)), terrain_hash(corner + vec2<i32>(1, 1)), u.x);
    return mix(low, high, u.y);
}

// The slot a control map's layer `layer` draws as: held below the table's layers, then through the tier's slots.
fn terrain_drawn(layer: u32) -> u32 {
    return terrain_slot(min(layer, max(terrain_draw.cells.y, 1u) - 1u));
}

// The normal of the face a pixel of `square` lies on, upward: its triangle's own, where the interpolated normal bends
// toward its corners' ground. A cliff one sample wide has level ground at some corners. Where the finest samples draw
// as they are it's their square's (`terrain_square_face`), which no fold blurs: a quad on one takes its derivatives
// across both faces, and reads a ridge between two cliffs as level. As the surface coarsens (`coarse`, 0 to 1,
// `TerrainVaryings::slope`'s y) it's the drawn triangle's, from the pixel's span `position_dx` and `position_dy`: a
// coarser level draws a ledge wider than the samples have it, and its square's face would leave ground up the drawn
// cliff. No texel is read for either. The drawn triangle's is worked out only where it weighs (M6 W21b): not at all
// at level 0 short of its morph (`coarse` 0, most of the ground's pixels up close), where its share is 0 and the mix
// leaves the square's exactly; a branch on a varying that's the same over the whole of a level's patch but the
// morph's band. The square's is always worked out: skipping it where the share is 1 wouldn't be exact, since a
// varying's 1 may arrive a bit short of it.
fn terrain_face(square: TerrainSquare, coarse: f32, position_dx: vec3<f32>, position_dy: vec3<f32>) -> vec3<f32> {
    var drawn = vec3<f32>(0.0, 1.0, 0.0);
    var share = 0.0;
    if coarse > 0.0 {
        // Each made a unit first: a close pixel spans under a millimetre, whose cross product is too short to
        // measure.
        let across = cross(safe_normalize(position_dx), safe_normalize(position_dy));
        drawn = safe_normalize(select(across, -across, across.y < 0.0));
        // A span that measures no face (no ground stands upright) leaves the square's.
        share = select(coarse, 0.0, drawn.y <= 0.0);
    }
    return normalize(mix(terrain_square_face(square), drawn, share));
}

// How much of the broad slope's layer a pixel on `face` takes (M6 W21): none where the face is level, so the ground
// above and below a cliff, inside the broad slope's reach, keeps its own layer up to the cliff's edge.
fn terrain_face_share(face: vec3<f32>) -> f32 {
    return 1.0 - smoothstep(TERRAIN_FACE_STEEP, TERRAIN_FACE_LEVEL, face.y);
}

// The slope rule's share over a pixel on `face`, from the broad slope's `steep`: `terrain_face_share` of it, and all
// of a face that's a cliff by itself. A drop under 4 m reads as a hillside over the reach, so its foot's corners,
// level ground that only one side rises from, would draw the painted layer up it in a tooth; past 50 degrees no
// hillside's facet stands, so this brings no sawtooth back.
fn terrain_face_steep(steep: f32, face: vec3<f32>) -> f32 {
    let start = min(TERRAIN_FACE_CLIFF, terrain_draw.look.slope.y);
    let cliff = 1.0 - smoothstep(start - TERRAIN_FACE_CLIFF_EASE, start, face.y);
    return max(steep * terrain_face_share(face), cliff);
}

// How steep the slope rule finds ground whose broad slope's Y is `n_y`, 0 to 1 (all of it past the rule's end),
// at world `xz`: with the blend's noise, the rule's edge moved by up to TERRAIN_SLOPE_NOISE × the material's noise
// either way, in two octaves, so rock comes in over a hillside in tongues, not along a contour line (M6 W21).
fn terrain_steep(n_y: f32, xz: vec2<f32>) -> f32 {
    let look = terrain_draw.look;
    var y = n_y;
    if TERRAIN_NOISE {
        let p = xz * look.blend.z;
        let wander = 0.67 * terrain_noise(p * TERRAIN_SLOPE_NOISE_SCALE.x + vec2<f32>(-31.7, 5.3))
            + 0.33 * terrain_noise(p * TERRAIN_SLOPE_NOISE_SCALE.y + vec2<f32>(11.9, 43.1));
        y += look.blend.y * TERRAIN_SLOPE_NOISE * (wander - 0.5);
    }
    return 1.0 - smoothstep(look.slope.y, look.slope.x, y);
}

// How much of the ground at `at` (in its square, 0 to 1) each slot weighs, before the heights: each corner's base
// and overlay by the corner's bilinear weight and the overlay's blend, then the slope rule's layer over `steep` of
// the ground (`terrain_steep`). The weights add up to 1.
fn terrain_weights(square: TerrainSquare, at: vec2<f32>, steep: f32) -> array<f32, 8> {
    var weights: array<f32, 8>;
    let corner = array<f32, 4>((1.0 - at.x) * (1.0 - at.y), at.x * (1.0 - at.y), (1.0 - at.x) * at.y, at.x * at.y);
    for (var k = 0u; k < 4u; k++) {
        let control = square.corners[k].y;
        let blend = f32((control >> TERRAIN_BLEND_SHIFT) & 0xffu) / 255.0;
        let base = terrain_drawn(control & TERRAIN_LAYER_MASK);
        let overlay = terrain_drawn((control >> TERRAIN_OVERLAY_SHIFT) & TERRAIN_LAYER_MASK);
        weights[base] += corner[k] * (1.0 - blend);
        weights[overlay] += corner[k] * blend;
    }
    let slope = terrain_draw.look.modes.z;
    if slope != 0u {
        for (var layer = 0u; layer < 8u; layer++) {
            weights[layer] *= 1.0 - steep;
        }
        weights[terrain_drawn(slope - 1u)] += steep;
    }
    return weights;
}

// On a tier holding fewer layers than the table (Mobile-Low), what slots `a` and `b`'s colours are multiplied by at
// the square's `at`: the stand-in colours (`TerrainDraw::stand_in`) of the layers drawn through each, by their
// weights as `terrain_weights` gives them, so a forest floor drawn as the meadow keeps its own colour (line 47's
// review). The layers a slot draws as themselves are white. Both slots in one pass over the corners, each corner
// decoded once (line 47's re-review), each slot's sums as if alone.
fn terrain_stand_ins(square: TerrainSquare, at: vec2<f32>, steep: f32, a: u32, b: u32) -> array<vec3<f32>, 2> {
    var sum = array<vec3<f32>, 2>(vec3<f32>(0.0), vec3<f32>(0.0));
    var weight = array<f32, 2>(0.0, 0.0);
    let slots = array<u32, 2>(a, b);
    let corner = array<f32, 4>((1.0 - at.x) * (1.0 - at.y), at.x * (1.0 - at.y), (1.0 - at.x) * at.y, at.x * at.y);
    // As `terrain_drawn` reads them: a layer past the table's as its last.
    let last = max(terrain_draw.cells.y, 1u) - 1u;
    for (var k = 0u; k < 4u; k++) {
        let control = square.corners[k].y;
        let blend = f32((control >> TERRAIN_BLEND_SHIFT) & 0xffu) / 255.0;
        let base = min(control & TERRAIN_LAYER_MASK, last);
        let overlay = min((control >> TERRAIN_OVERLAY_SHIFT) & TERRAIN_LAYER_MASK, last);
        let base_slot = terrain_slot(base);
        let overlay_slot = terrain_slot(overlay);
        let base_colour = terrain_draw.stand_in[base].rgb;
        let overlay_colour = terrain_draw.stand_in[overlay].rgb;
        for (var s = 0u; s < 2u; s++) {
            let base_weight = select(0.0, corner[k] * (1.0 - blend), base_slot == slots[s]);
            let overlay_weight = select(0.0, corner[k] * blend, overlay_slot == slots[s]);
            sum[s] += base_weight * base_colour + overlay_weight * overlay_colour;
            weight[s] += base_weight + overlay_weight;
        }
    }
    let slope = terrain_draw.look.modes.z;
    var out: array<vec3<f32>, 2>;
    for (var s = 0u; s < 2u; s++) {
        if slope != 0u {
            sum[s] *= 1.0 - steep;
            weight[s] *= 1.0 - steep;
            if terrain_drawn(slope - 1u) == slots[s] {
                sum[s] += steep * terrain_draw.stand_in[min(slope - 1u, last)].rgb;
                weight[s] += steep;
            }
        }
        out[s] = select(vec3<f32>(1.0), sum[s] / weight[s], weight[s] > 0.0);
    }
    return out;
}

// A slot's albedo at world `xz` (its texture's colour, through the arrays' swizzle), its sample's footprint the
// pixel's `dx` and `dy` in metres.
fn terrain_albedo(slot: u32, uv: vec2<f32>, dx: vec2<f32>, dy: vec2<f32>) -> vec3<f32> {
    let swizzles = vec4<u32>(terrain_draw.cells.w, 0u, 0u, 0u);
    let sampled = textureSampleGrad(terrain_albedo_maps, terrain_sampler, uv, slot, dx, dy);
    return material_swizzle(sampled, swizzles, 0u).rgb;
}

// A layer's albedo at world `xz` through its `tiling` (repeats a metre), the pixel spanning `dx` and `dy` in
// metres and `distance` metres from the eye: its texture's, and with the broader sample, that over it at up to
// `TERRAIN_BROAD_SHARE`, faded in from `TERRAIN_BROAD_NEAR` to `TERRAIN_BROAD_FAR` repeats away. Both samples are
// taken at every distance, so the control flow stays the override's alone: only the weight fades.
fn terrain_layer_albedo(
    slot: u32,
    xz: vec2<f32>,
    tiling: f32,
    dx: vec2<f32>,
    dy: vec2<f32>,
    distance: f32,
) -> vec3<f32> {
    let fine = terrain_albedo(slot, xz * tiling, dx * tiling, dy * tiling);
    if !TERRAIN_BROAD {
        return fine;
    }
    let broad = tiling * TERRAIN_BROAD_SCALE;
    let turned = TERRAIN_BROAD_TURN;
    let wide = terrain_albedo(slot, turned * (xz * broad), turned * (dx * broad), turned * (dy * broad));
    let share = TERRAIN_BROAD_SHARE * smoothstep(TERRAIN_BROAD_NEAR, TERRAIN_BROAD_FAR, distance * tiling);
    return mix(fine, wide, share);
}

// A slot's normal map's tilt at `uv`, X and Y from −1 to 1.
fn terrain_tilt(slot: u32, uv: vec2<f32>, dx: vec2<f32>, dy: vec2<f32>) -> vec2<f32> {
    let swizzles = vec4<u32>(terrain_draw.cells.w, 0u, 0u, 0u);
    let sampled = textureSampleGrad(terrain_normal_maps, terrain_sampler, uv, slot, dx, dy);
    return material_swizzle(sampled, swizzles, 1u).xy * 2.0 - 1.0;
}

// How much of the rain the ground of `albedo` soaks up, 0 to 1 (see TERRAIN_SOAK_DARK).
fn terrain_porosity(albedo: vec3<f32>) -> f32 {
    return mix(TERRAIN_SOAK_DARK, 1.0, smoothstep(TERRAIN_SOAK_FROM, TERRAIN_SOAK_TO, dot(albedo, LUMINANCE)));
}

// The ground's look at a pixel: its albedo (colour and tint in) and its normal.
struct TerrainGround {
    albedo: vec3<f32>,
    normal: vec3<f32>,
}

// The ground at world `position`, whose geometric normal is `n`, whose broad slope and coarseness are `slope`
// (`TerrainVaryings::slope`) and whose pixel spans `position_dx` and `position_dy` (see the top of this file).
fn terrain_ground(
    position: vec3<f32>,
    n: vec3<f32>,
    slope: vec2<f32>,
    position_dx: vec3<f32>,
    position_dy: vec3<f32>,
) -> TerrainGround {
    let look = terrain_draw.look;
    let xz = position.xz;
    let square = terrain_square(xz);
    // The square the layers are weighed in: the pixel's own, or with the noise the square of the point it moves to,
    // `blend.y` times a shift of ±0.5 in metres (M6 Z3). Moved before the square is picked, the squares either side
    // of an edge weigh the same point, so the weights don't step at the sample lines, and the wander is the same in
    // metres at either cook's spacing. The face and the tint stay the pixel's own square's.
    var blend = square;
    if TERRAIN_NOISE {
        let p = xz * look.blend.z;
        let shift = vec2<f32>(terrain_noise(p), terrain_noise(p + vec2<f32>(17.3, -9.1))) - 0.5;
        blend = terrain_square(xz + look.blend.y * shift);
    }
    let at = blend.at;
    let face = terrain_face(square, slope.y, position_dx, position_dy);
    var steep = 0.0;
    if look.modes.z != 0u {
        if TERRAIN_BROAD_SLOPE {
            // A face within TERRAIN_FACE_LEVEL of level takes none of the rule's layer whatever the broad slope says
            // (`terrain_face_steep`'s share and cliff both 0 there), so most of open ground skips the rule's noise
            // (M6 W21b).
            if face.y < TERRAIN_FACE_LEVEL {
                steep = terrain_face_steep(terrain_steep(slope.x, xz), face);
            }
        } else {
            steep = terrain_steep(slope.x, xz);
        }
    }
    let weights = terrain_weights(blend, at, steep);
    // The two slots that weigh most: the second weighs nothing where one layer is the whole of the ground.
    var a = 0u;
    var b = 0u;
    var weight_a = -1.0;
    var weight_b = -1.0;
    for (var slot = 0u; slot < 8u; slot++) {
        let weight = weights[slot];
        if weight > weight_a {
            b = a;
            weight_b = weight_a;
            a = slot;
            weight_a = weight;
        } else if weight > weight_b {
            b = slot;
            weight_b = weight;
        }
    }
    let tiling = vec2<f32>(terrain_tiling(a), terrain_tiling(b));
    let distance = length(view.position.xyz - position);
    var albedo_a = terrain_layer_albedo(a, xz, tiling.x, position_dx.xz, position_dy.xz, distance);
    var albedo_b = terrain_layer_albedo(b, xz, tiling.y, position_dx.xz, position_dy.xz, distance);
    // A tier drawing some layers through their stand-ins (Mobile-Low) draws them in their own colours; on the
    // rest, which hold every layer, nothing changes.
    if terrain_draw.cells.z < terrain_draw.cells.y {
        let stand_ins = terrain_stand_ins(blend, at, steep, a, b);
        albedo_a *= stand_ins[0];
        albedo_b *= stand_ins[1];
    }
    // The slope rule's second sample: its layer seen side-on, along whichever of X and Z the ground faces more,
    // over steep ground, so its texture doesn't stretch down a cliff.
    var side_albedo = vec3<f32>(0.0);
    var side = 0.0;
    var side_slot = 8u;
    if TERRAIN_SIDE && look.modes.z != 0u {
        side_slot = terrain_drawn(look.modes.z - 1u);
        // Low edge first: Metal leaves a reversed `smoothstep` undefined.
        side = 1.0 - smoothstep(TERRAIN_SIDE_TO, TERRAIN_SIDE_FROM, n.y);
        var facing = n;
        if TERRAIN_BROAD_SLOPE {
            // A ledge's face is upright though the normals at its corners aren't (M6 W21).
            let upright = 1.0 - smoothstep(TERRAIN_SIDE_TO, TERRAIN_SIDE_FROM, face.y + TERRAIN_FACE_MARGIN);
            facing = select(n, face, upright > side);
            side = max(side, upright);
        }
        let along_x = abs(facing.x) > abs(facing.z);
        let uv = select(position.xy, position.zy, along_x) * terrain_tiling(side_slot);
        let dx = select(position_dx.xy, position_dx.zy, along_x) * terrain_tiling(side_slot);
        let dy = select(position_dy.xy, position_dy.zy, along_x) * terrain_tiling(side_slot);
        side_albedo = terrain_albedo(side_slot, vec2<f32>(uv.x, -uv.y), vec2<f32>(dx.x, -dx.y), vec2<f32>(dy.x, -dy.y));
    }
    let seen_a = mix(albedo_a, side_albedo, select(0.0, side, a == side_slot));
    let seen_b = mix(albedo_b, side_albedo, select(0.0, side, b == side_slot));
    // The heights: the layer standing highest within the sharpness wins, so an edge reads painted.
    let height_a = weight_a + TERRAIN_HEIGHT_SHARE * (dot(seen_a, LUMINANCE) + look.layers[a].w);
    let height_b = select(-1e4, weight_b + TERRAIN_HEIGHT_SHARE * (dot(seen_b, LUMINANCE) + look.layers[b].w), weight_b > 0.0);
    let threshold = max(height_a, height_b) - look.blend.x;
    let share_a = max(height_a - threshold, 0.0);
    let share_b = max(height_b - threshold, 0.0);
    let total = max(share_a + share_b, 1e-6);
    let blended = (seen_a * look.layers[a].rgb * share_a + seen_b * look.layers[b].rgb * share_b) / total;
    // The tint channel, across the square's corners as the heights are.
    let tints = array<vec3<f32>, 4>(
        terrain_tint(square.corners[0]),
        terrain_tint(square.corners[1]),
        terrain_tint(square.corners[2]),
        terrain_tint(square.corners[3]),
    );
    let tint = mix(mix(tints[0], tints[1], square.at.x), mix(tints[2], tints[3], square.at.x), square.at.y);
    var out: TerrainGround;
    out.albedo = blended * tint;
    out.normal = n;
    if TERRAIN_NORMAL_MAPS {
        let tilt_a = terrain_tilt(a, xz * tiling.x, position_dx.xz * tiling.x, position_dy.xz * tiling.x);
        let tilt_b = terrain_tilt(b, xz * tiling.y, position_dx.xz * tiling.y, position_dy.xz * tiling.y);
        let tilt = look.blend.w * (tilt_a * share_a + tilt_b * share_b) / total;
        // Mapped over the ground's plane, X along +X and the map's Y along −Z, as frame.wgsl's `mapped_normal`
        // reads a map's Y against its V.
        out.normal = safe_normalize(n + vec3<f32>(tilt.x, 0.0, -tilt.y));
    }
    return out;
}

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

@fragment
fn fs_terrain(in: TerrainVaryings) -> @location(0) vec4<f32> {
    // Derivatives first, in uniform control flow.
    let geometric = safe_normalize(in.world_normal);
    let position_dx = dpdx(in.world_position);
    let position_dy = dpdy(in.world_position);
    let normal_dx = dpdx(geometric);
    let normal_dy = dpdy(geometric);
    let to_camera = view.position.xyz - in.world_position;
    let distance = length(to_camera);
    let v = to_camera / max(distance, 1e-6);
    let look = terrain_draw.look;
    var ground = terrain_ground(in.world_position, geometric, in.slope, position_dx, position_dy);
    // The rain's wet with no shelter read (M6 W24, every tier's): ground under a roof darkens too.
    if TERRAIN_WET_OPEN {
        ground.albedo *= 1.0 - TERRAIN_WET_DARKENING * terrain_porosity(ground.albedo) * saturate(frame.weather.x);
    }
    // The weather's cover (M6 V5): only in the covered pipelines. Its patches' level is taken where snow or sand
    // lies, on the frame's uniform shares (M6 V5b), a frost alone laying none, and only for a quad with a pixel
    // facing up far enough to hold a patch (M6 V5c): elsewhere every patch is 0 whatever its level. The quad is
    // asked here, in uniform control flow (`quad_any`, frame.wgsl).
    let cover_frame = COVER_SURFACES;
    let shares = vec3<f32>(frame.weather.z, frame.weather.w, frame.cover.x);
    var cover_up_facing = 0.0;
    var patched = false;
    if COVER_SURFACES {
        cover_up_facing = cover_up(geometric, ground.normal);
        let patch_floor = cover_patch_floor(shares, TERRAIN_COVER_SOFT);
        patched = quad_any(cover_patches(shares) && cover_up_facing > patch_floor);
    }
    var cover: Cover;
    var covered = 0.0;
    var trench: Trench;
    // The snow the trench was pressed into, before its floor wears through: what the floor's shade scales by.
    var trenched = 0.0;
    if cover_frame {
        // The shelter, read for the covered wet on every pixel; else only where a cover lies in the open (M6 V5c).
        var exposure = 1.0;
        if TERRAIN_WET {
            exposure = cover_exposure(shelter_map, frame.shelter, in.world_position, geometric);
            // The rain's wet under any cover (M6 W24).
            let soak = terrain_porosity(ground.albedo) * saturate(frame.weather.x) * exposure;
            ground.albedo *= 1.0 - TERRAIN_WET_DARKENING * soak;
        }
        // A frame that lays no cover (a wet frame alone, M6 W24) skips the cover's work, which would lay nothing
        // (M6 W24b), on the frame's uniform shares; the wet above keeps the shelter.
        if cover_lies(shares) {
            let patch_level = cover_patch_level(in.world_position.xz, patched);
            let open = terrain_cover(shares, cover_up_facing, patch_level.x, patch_level.y);
            if cover_any(open) {
                if !TERRAIN_WET {
                    exposure = cover_exposure(shelter_map, frame.shelter, in.world_position, geometric);
                }
                cover = cover_sheltered(open, exposure);
            }
            // Trenches in deep snow (M6 V8b).
            if COVER_TRENCHES > 0u && cover.snow > 0.0 {
                trench = trench_at(in.world_position, v, cover.snow, shares.x);
                trenched = cover.snow;
                cover.snow = trench_snow(cover.snow, shares.x, trench);
            }
            covered = cover_hides(cover);
            if covered > 0.0 {
                ground.albedo = cover_albedo(ground.albedo, cover);
                ground.normal = cover_normal(ground.normal, geometric, cover);
            }
            if COVER_TRENCHES > 0u && trench.press > 0.0 {
                ground.albedo *= trench_tint(cover.snow, trench);
                ground.normal = trench_normal(ground.normal, trench);
            }
        }
    }
    let n = ground.normal;
    let base = ground.albedo;
    let albedo = mix(base, vec3<f32>(dot(base, LUMINANCE)), look.distance.z * distance_amount(distance, look.distance));

    // The key light through the environment's terminator, its cast shadow entering it.
    let l = frame.sun_direction.xyz;
    let n_dot_l = dot(n, l);
    let x = occluded(n_dot_l, shadow_visibility(in.world_position, geometric));
    let width = look.light.y + look.light.z * distance;
    var lit = light_step(0.0, max(width, 0.5 * fwidth(x)), x);
    // A trench's floor (M6 V8b) in snow's own shade, seeing less of the sky.
    var sky = 1.0;
    if COVER_TRENCHES > 0u && trench.press > 0.0 {
        let kept = trench_light(trenched, trench);
        lit *= kept.x;
        sky = kept.y;
    }
    let key = frame.sun_radiance.rgb * mix(frame.shadow_tint.rgb, vec3<f32>(1.0), lit * wrapped(n_dot_l, look.light.x));
    var color = albedo * (key + terrain_ambient(in, n, v, albedo) * sky);
    // A uniform branch: frames without clustered lights skip them.
    if frame.lights.y == LIGHT_LISTS_CLUSTERS {
        let list = light_list(in.clip_position, 0u);
        color += albedo
            * terrain_local_lights(n, in.world_position, list, width, normal_dx, normal_dy, position_dx, position_dy);
    }
    // On the per-object path (M6 W13d): the quarter's own list, where the room held one. A quarter that no light
    // reaches has an empty list, whose walk runs no step.
    if TERRAIN_OBJECT_LIGHTS && in.quarter < terrain_draw.terrain.lists.y {
        let list = terrain_draw.terrain.lists.x + in.quarter;
        color += albedo
            * terrain_local_lights(n, in.world_position, list, width, normal_dx, normal_dy, position_dx, position_dy);
    }
    // The cover's shade and glints (M6 V5), as the environment's: snow's cooler share of the key light in shadow,
    // and snow and frost glinting in the key light where it reaches them.
    if cover_frame && covered > 0.0 {
        let shadowed = 1.0 - lit * wrapped(n_dot_l, look.light.x);
        color += albedo * frame.sun_radiance.rgb * (cover_shade(frame.shadow_tint.rgb, cover) - frame.shadow_tint.rgb) * shadowed;
        if COVER_GLINTS {
            let footprint = max(length(position_dx), length(position_dy));
            let glint = cover_glint(in.world_position, geometric, v, l, footprint, frame.cover.y);
            color += frame.sun_radiance.rgb
                * (GLINT_INTENSITY * glint * lit * saturate(cover.snow + cover.frost) * (1.0 - trench_floor(trench)));
        }
    }
    // The ground's final colour, with the frame's fog over it, as every world pass's.
    let output = vec4<f32>(fogged_pixel(color, in.world_position, 1.0), 1.0);
    if TERRAIN_HOLES && terrain_hole(in.world_position.xz) {
        discard;
    }
    return output;
}

// What the material debug views read of terrain (`debug_view`'s `Replay::Values`, M6 W13b), `debug_view.wgsl`'s
// `DEBUG_DRAWN_TERRAIN` in x: the layer weighing most in the control map's painting (y), before the slope rule and
// by the layer table's index (not its texture's slot), as a footstep reads its layer
// (`sapphire_zone::terrain::GroundLayers`: each corner's base and overlay by its bilinear weight and blend, no
// noise, ties to the least index); the ground's slope in degrees from level (z); and the slope rule's share of the
// ground there, by its broad slope and its face and without the noise (M6 W21), 0 without a rule (w). Every debug view's replay
// draws terrain through it, keeping the fragments the main pass keeps; only the values replay keeps what it writes.
const TERRAIN_DEBUG_DRAWN: f32 = 3.0;

@fragment
fn fs_terrain_debug(in: TerrainVaryings) -> @location(0) vec4<f32> {
    // Derivatives first, in uniform control flow.
    let position_dx = dpdx(in.world_position);
    let position_dy = dpdy(in.world_position);
    let n = safe_normalize(in.world_normal);
    let square = terrain_square(in.world_position.xz);
    // The painting alone, by layer.
    let at = square.at;
    let corner = array<f32, 4>((1.0 - at.x) * (1.0 - at.y), at.x * (1.0 - at.y), (1.0 - at.x) * at.y, at.x * at.y);
    let last = max(terrain_draw.cells.y, 1u) - 1u;
    var weights: array<f32, 8>;
    for (var k = 0u; k < 4u; k++) {
        let control = square.corners[k].y;
        let blend = f32((control >> TERRAIN_BLEND_SHIFT) & 0xffu) / 255.0;
        weights[min(control & TERRAIN_LAYER_MASK, last)] += corner[k] * (1.0 - blend);
        weights[min((control >> TERRAIN_OVERLAY_SHIFT) & TERRAIN_LAYER_MASK, last)] += corner[k] * blend;
    }
    var layer = 0u;
    for (var slot = 1u; slot < 8u; slot++) {
        if weights[slot] > weights[layer] {
            layer = slot;
        }
    }
    var steep = 0.0;
    if terrain_draw.look.modes.z != 0u {
        let rule = terrain_draw.look.slope;
        steep = 1.0 - smoothstep(rule.y, rule.x, in.slope.x);
        if TERRAIN_BROAD_SLOPE {
            let face = terrain_face(square, in.slope.y, position_dx, position_dy);
            steep = terrain_face_steep(steep, face);
        }
    }
    let output = vec4<f32>(TERRAIN_DEBUG_DRAWN, f32(layer), degrees(acos(clamp(n.y, -1.0, 1.0))), steep);
    if TERRAIN_HOLES && terrain_hole(in.world_position.xz) {
        discard;
    }
    return output;
}

// The scene prepass (frame.wgsl's targets): depth, normals and velocity. Terrain doesn't move, so its last
// drawn position is where it stands now, seen through the last frame's camera.
fn terrain_prepass_varyings(vertex: TerrainVertex) -> ScenePrepassVaryings {
    var out: ScenePrepassVaryings;
    out.clip_position = view.clip_from_world * vec4<f32>(vertex.position, 1.0);
    out.world_normal = vertex.normal;
    if SCENE_PREPASS_VELOCITY {
        out.current = view.unjittered_clip_from_world * vec4<f32>(vertex.position, 1.0);
        out.previous = view.previous_clip_from_world * vec4<f32>(vertex.position, 1.0);
    }
    return out;
}

@vertex
fn vs_terrain_prepass(@builtin(vertex_index) index: u32, instance: TerrainPatch) -> ScenePrepassVaryings {
    return terrain_prepass_varyings(terrain_vertex(index, instance));
}

@fragment
fn fs_terrain_prepass(in: ScenePrepassVaryings) -> ScenePrepassTargets {
    return scene_prepass_targets(in);
}

// The scene prepass's alpha-tested variant: its varyings and the world position, which the hole test reads.
struct TerrainHolePrepassVaryings {
    @builtin(position) @invariant clip_position: vec4<f32>,
    @location(0) world_normal: vec3<f32>,
    @location(1) current: vec4<f32>,
    @location(2) previous: vec4<f32>,
    @location(3) world_xz: vec2<f32>,
}

@vertex
fn vs_terrain_prepass_holes(@builtin(vertex_index) index: u32, instance: TerrainPatch) -> TerrainHolePrepassVaryings {
    let vertex = terrain_vertex(index, instance);
    let plain = terrain_prepass_varyings(vertex);
    var out: TerrainHolePrepassVaryings;
    out.clip_position = plain.clip_position;
    out.world_normal = plain.world_normal;
    out.current = plain.current;
    out.previous = plain.previous;
    out.world_xz = vertex.position.xz;
    return out;
}

@fragment
fn fs_terrain_prepass_holes(in: TerrainHolePrepassVaryings) -> ScenePrepassTargets {
    var plain: ScenePrepassVaryings;
    plain.clip_position = in.clip_position;
    plain.world_normal = in.world_normal;
    plain.current = in.current;
    plain.previous = in.previous;
    let output = scene_prepass_targets(plain);
    if terrain_hole(in.world_xz) {
        discard;
    }
    return output;
}

// The shadow casters: through the shadow view bound at the cascade's offset, positions only, each cascade's own
// patches (`TerrainFrame::prepare_casts`: coarse levels in the far cascades).
@vertex
fn vs_terrain_caster(@builtin(vertex_index) index: u32, instance: TerrainPatch) -> @builtin(position) vec4<f32> {
    return view.clip_from_world * vec4<f32>(terrain_vertex(index, instance).position, 1.0);
}

// The casters' alpha-tested variant: the world position too, for the hole test.
struct TerrainHoleCasterVaryings {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) world_xz: vec2<f32>,
}

@vertex
fn vs_terrain_caster_holes(@builtin(vertex_index) index: u32, instance: TerrainPatch) -> TerrainHoleCasterVaryings {
    let position = terrain_vertex(index, instance).position;
    var out: TerrainHoleCasterVaryings;
    out.clip_position = view.clip_from_world * vec4<f32>(position, 1.0);
    out.world_xz = position.xz;
    return out;
}

@fragment
fn fs_terrain_caster_holes(in: TerrainHoleCasterVaryings) {
    if terrain_hole(in.world_xz) {
        discard;
    }
}
