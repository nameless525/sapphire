// Foliage (M1 W6, spec §5.12 "Foliage", look pillar 7): NPR leaves, canopies, bushes and grass.
// Anime foliage reads as soft painted clumps, not noisy individual leaves: a canopy lights as one
// rounded volume with a clean terminator and a soft colored shade, its leaf cards breaking the
// silhouette, and grass and branches sway in layered wind.
//
// Meshes carry what makes that work, cooked by the pipeline (`sapphire_pipeline::bake::foliage`):
// - **volume normals:** leaf cards' normals replaced by a sphere's, clumps', a smooth hull's, or
//   straight up for grass, so the light follows the canopy's shape and blades light like the
//   ground they stand on;
// - **the foliage stream** (vertex slot 5, `sapphire_assets::mesh::VertexFoliage`): x trunk sway,
//   y branch bend and z leaf flutter weights, w the branch's phase; then the gradient coordinate
//   (0 at the root or deep in the canopy, 1 at the tip or on its surface).
//
// Materials are the foliage family (`FoliageParams` in materials.wgsl, bound as
// `foliage_materials`). The key light is the world's (`frame.sun_*`), shaded as the environment
// shader shades it (environment.wgsl), so foliage sits in the world's picture:
// - **The terminator:** N·L on the volume normal, pushed toward the deepest shadow in half-Lambert
//   space by the cast shadow and the canopy's occlusion (`occluded`), through
//   `smoothstep(-w, w, ·)`, `w` the material's width plus its growth per meter of view distance
//   (at least half a pixel's change), so far canopies soften into painted masses.
// - **Wrap and shadow tint:** the lit side falls off as wrapped Lambert; the shadow side and cast
//   shadows keep time of day's shadow tint × the material's, a soft colored shade, never black.
// - **Canopy occlusion and the color gradient:** along the gradient coordinate the albedo moves
//   from the material's root color to its tip color, and the canopy's inside darkens by its
//   canopy occlusion: inner leaves deeper and pushed into the shade, the outer ones bright.
//   Vertex AO (vertex color R) and the mask map's G occlude too.
// - **Translucency:** light through thin leaves seen against the key light,
//   `pow(saturate(dot(-L, V)), power)`, strongest on the side facing away from it and at the
//   canopy's edges (the gradient's tip), scaled by the mask map's thickness (R) and kept out of
//   cast shadow: a canopy against a low sun glows. A tier can turn it off (`FOLIAGE_TRANSLUCENCY`).
// - **Ambient light,** as the environment's (M1 W5, ambient.wgsl): the frame's hemisphere, or
//   where a probe grid lights the point its irradiance along the volume normal, read per pixel or,
//   on Mobile-Low, per vertex (`AMBIENT_PROBES_PER_VERTEX`); occluded as above, then by capsule AO
//   and GTAO (`CAPSULE_AO`, `GTAO`) through Jimenez's multi-bounce fit by the albedo. GTAO sees
//   the cards as the scene prepass cuts them, so their holes occlude nothing. **Distance
//   desaturation** of the albedo, as the environment's.
// - **Local lights** (R5's lists) light the diffuse through the same terminator and wrap.
// - **Fog** (M1 W3) covers the final color, as it does every world pass's (`fogged_pixel` in
//   frame.wgsl): distance and height fog colored by the sky's horizon.
// No specular: leaves are matte at the picture's scale.
//
// **The weather** (M6 G4, `foliage::FoliageWeather`), in the pipelines a weathered frame draws through
// (`FOLIAGE_WEATHER`), swapped in as the environment's weather twins are, so a bare dry frame draws as foliage drew
// before it: snow lies on what the volume normal turns up past cover.wgsl's threshold (a crown's top, a bush's cap,
// a meadow's blades), in its world-space patches by the frame's snow share and nowhere the shelter map covers, as
// the environment's and terrain's cover does; it takes snow's cool shade and lets no light through. With wet on (every
// tier but Mobile-Low) the frame's wetness darkens a leaf the sky reaches and deepens its colour, less than the
// environment's porous surfaces, under any snow. Impostors (M6 W16) take the same term from their atlas's surface
// normal, so a snowy crown stays snowy past the switch.
//
// **Wind** (`wind_offset`): three levels, each a material amplitude (`FoliageParams::wind`, meters
// at unit strength) × the vertex's cooked weight × the frame's wind (`WindUniforms`, the
// foliage scene group's, sampled through wind.wgsl): the trunk leans downwind and sways slowly,
// each plant in its own phase; branches swing faster in their own phases; leaves flutter fast in a
// direction that wanders across the canopy. Gusts swell and travel downwind across the world. With
// `FOLIAGE_LOCAL_AIR` on, the field's local air (turbulence and volumes, M6 Y1), sampled at the
// vertex or at the plant's root, moves the same levels again along its own horizontal direction at
// its own speed, without gusts (`wind_local_offset`), on frames that have some. Off, it compiles
// out, and foliage draws exactly as before the field. Every term is a
// continuous function of the vertex's position and cooked data; the bake gives a card's vertices
// one phase, and its branch's sway and bend where they meet (sapphire_pipeline's
// `bake::foliage`), so a card moves as one piece, swaying and bending with its branch. The tier
// picks how many levels run (`FOLIAGE_WIND_LEVELS`). Every pass displaces alike (the main pass,
// the scene prepass and the shadow casters), and the prepass's velocity takes the last frame's
// wind as well as its transform, so temporal AA reprojects swaying leaves without ghosts.
//
// **Coverage:** alpha-tested cards discard below their cutoff, their alpha scaled up with the
// map's mip level so distant canopies keep their fullness (Golus, "Anti-aliased Alpha Test",
// 2017). That is the desktop path, where temporal AA's jittered history resolves the edges, and
// the prepass and the shadow casters test alike, so every depth matches and shadows cut out.
// Each stage cuts at its one exit (docs/conventions.md). The main pass's stages decide the cut
// from the coverage before the shading, and skip the shading for 2 × 2 quads with no pixel kept
// (M6 W28f, `fs_foliage`); the prepass and the casters have nothing after the test worth skipping.
// Under MSAA (the phones) the main pass writes alpha-to-coverage instead (the tier's
// `alpha_to_coverage`, through `fs_foliage_coverage`): the coverage sharpened to a pixel,
// `(alpha - cutoff) / fwidth(alpha) + 0.5`, covers that share of the pixel's samples through the
// sample mask, a run of samples starting where a hash of the pixel and the card picks (a dither,
// so 4×'s five levels don't band and stacked edges cover different samples), so card edges
// resolve smoothly in tile memory. The mask is written rather than hardware alpha-to-coverage,
// which would also store the coverage in scene color's alpha, where 1 marks the world for
// post's character mask.

// Texture slots (`FoliageMaterial::TEXTURE_SLOTS`).
const FOLIAGE_BASE_COLOR: u32 = 0u;
const FOLIAGE_MASK: u32 = 1u;

// The trunk's swing, the branches' and the vertical bob's frequencies (the gusts' are wind.wgsl's).
const WIND_SWAY_HZ: f32 = 0.31;
const WIND_BEND_HZ: f32 = 0.83;
const WIND_BOB_HZ: f32 = 1.27;
// The trunk's lean downwind and its swing around it, as shares of its sway.
const WIND_LEAN: f32 = 0.6;
const WIND_SWING: f32 = 0.4;
// How fast the flutter's direction wanders across space, in cycles per meter.
const WIND_FLUTTER_SPREAD: vec3<f32> = vec3<f32>(1.37, 0.91, 1.13);
// Each plant's own timing from where it stands, in cycles per meter of x and z.
const WIND_PLANT_PHASE: vec2<f32> = vec2<f32>(0.0713, 0.0917);
// Alpha gained per mip level, so cards keep their coverage as the map's mips average it away.
const ALPHA_MIP_SCALE: f32 = 0.25;

// Static permutations and the tier's settings (`pipelines::SurfaceVariant`,
// `foliage::FoliageSettings`), set per pipeline. The sample count is the main pass's, which
// `fs_foliage_coverage` covers.
override PERMUTATION_ALPHA_TEST: bool = false;
override FOLIAGE_SAMPLES: u32 = 4u;
override FOLIAGE_WIND_LEVELS: u32 = 3u;
// Where the field's local air is sampled (`FoliageSettings::local_air`): 0 nowhere (compiled out),
// 1 at each vertex, 2 at the plant's root.
override FOLIAGE_LOCAL_AIR: u32 = 0u;
override FOLIAGE_TRANSLUCENCY: bool = true;
// The foliage field's pipelines (M6 G2c), its main pass's, its prepass's and its impostors': only they read a
// draw's crossfade word (`field_fade_covers`), so the entities' variants keep no discard of it.
override FOLIAGE_FIELD: bool = false;
// What foliage's vertex stages, an entity's and the field's, read of grass's interaction buffer (M6 W15b,
// `grass_trail::TrailRead`, grass_trail.wgsl): 0 nothing (compiled out), 1 the buffer, 2 the nearest bodies alone
// (Mobile-Low).
override FOLIAGE_TRAIL: u32 = 0u;
// The grass ring's edge (M6 G4b, `foliage_field::FieldSettings::grass_edge`): the field's main-pass surfaces move
// a blade in the ring's last band toward its chunk's ground colour (`field_edge`, M6 G4d), from the renderer's first
// grass on, declared by a load or set as kinds, and in every load after.
// Compiled out everywhere else: every entity's pipeline, the field's prepasses and casters, and a renderer that has
// had no grass.
override FOLIAGE_GRASS_EDGE: bool = false;
// The ambient terms beyond the hemisphere, as the environment shader's (M1 W5,
// `ambient::override_constant`): a probe grid, read per vertex on the tiers that say so, and the
// tier's capsule AO and GTAO. Pipelines without them compile to the shader as it was without
// them.
override AMBIENT_PROBES: bool = false;
override AMBIENT_PROBES_PER_VERTEX: bool = false;
override CAPSULE_AO: bool = false;
override GTAO: bool = false;
// The weather on foliage (M6 G4, `foliage::FoliageWeather::constant`), a mask: 0 none, compiled out (a bare dry
// frame's pipelines, which are the shader as it was before weather); `FOLIAGE_SNOW` where the tier draws the cover
// (`cover_surfaces`), `FOLIAGE_WET` where its foliage takes wet (every tier but Mobile-Low).
override FOLIAGE_WEATHER: u32 = 0u;
const FOLIAGE_SNOW: u32 = 1u;
const FOLIAGE_WET: u32 = 2u;

// How far a soaked leaf darkens and how much richer its colour grows: the environment's wet albedo's
// (`WET_DARKENING`, `WET_SATURATION`) for a less porous surface, since a leaf's waxy face drinks less than paving.
const FOLIAGE_WET_DARKENING: f32 = 0.3;
const FOLIAGE_WET_SATURATION: f32 = 0.2;

// The frame's light lists: a list per cluster or per instance slot (see lights.wgsl).
@group(0) @binding(2) var<storage, read> light_lists: array<u32>;
// The shelter map (M6 W6), which the weather reads (M6 G4): no snow and no wet under a roof.
@group(0) @binding(23) var shelter_map: texture_2d<u32>;
// The foliage family's blocks, by the draw record's material slot, and the wind (the foliage
// pipelines' scene group), which wind.wgsl reads.
@group(2) @binding(1) var<storage, read> foliage_materials: array<FoliageParams>;
@group(2) @binding(2) var<uniform> wind: WindUniforms;

// The foliage family's group 3 (`FoliageMaterial::TEXTURE_SLOTS`), each unbound slot a white
// 1×1 fallback.
@group(3) @binding(0) var base_color_map: texture_2d<f32>;
@group(3) @binding(1) var mask_map: texture_2d<f32>;
@group(3) @binding(8) var material_sampler: sampler;

// Vertex slot 5: the foliage stream.
struct FoliageVertex {
    // x sway, y bend, z flutter weights; w the branch's phase in cycles.
    @location(11) wind: vec4<f32>,
    // x: the gradient coordinate; y: how far it hangs below its hang point, as a share of `HANG_SPAN` (M6 G11), 0
    // where it stands; zw reserved.
    @location(12) shape: vec4<f32>,
}

struct FoliageVaryings {
    // Invariant, so the scene prepass computes the same depth.
    @builtin(position) @invariant clip_position: vec4<f32>,
    @location(0) world_position: vec3<f32>,
    @location(1) world_normal: vec3<f32>,
    @location(2) uv: vec2<f32>,
    // x: vertex AO; y: the gradient coordinate.
    @location(3) shape: vec2<f32>,
    @location(4) @interpolate(flat) material: u32,
    // The instance's slot, or a field plant's chunk's list (M6 G2d): its light list on the per-object
    // path.
    @location(5) @interpolate(flat) instance: u32,
    // The triangle's first vertex (flat interpolation takes the first): a number for its card,
    // which alpha-to-coverage's dither hashes so stacked cards cover different samples. A card's
    // two triangles may number differently; where an edge crosses its diagonal the two dither
    // apart, which covers the same share of the pixel on average.
    @location(6) @interpolate(flat) card: u32,
    // With the grid read per vertex (M1 W5): its irradiance along the vertex's volume normal (rgb)
    // and how much it speaks for the vertex (a). Zero otherwise.
    @location(7) probe: vec4<f32>,
    // A field draw's crossfade word (M6 G2c, `field_fade_covers`): 0, as every entity's, but for a
    // crossfading chunk's levels.
    @location(8) @interpolate(flat) crossfade: u32,
    // The plant's palette tint (M6 G4b, `foliage_tint`), an RGBA8 word multiplying its albedo: an entity's its
    // material's first palette's first, a field plant's its kind's palette's by its tint byte (x). And for a blade
    // in the grass ring's last band, its chunk's ground colour and how far the blade moves toward it (y,
    // `field_edge`); 0 for every other plant.
    @location(9) @interpolate(flat) tint: vec2<u32>,
}

// The deepest a hanging vertex's depth is stored, in metres (`sapphire_assets::mesh::HANG_SPAN`).
const HANG_SPAN: f32 = 8.0;

// Bending, not shearing: what `offset` moves sideways drops a little, as a point on a bending stem does as it swings
// about the root, its arm the height over it. A vertex that hangs (`hang` meters, M6 G11) swings about its hang point,
// its arm its depth below it where that's longer: a vine's hangs below its root, so height alone has it drop as far
// as it swings. A vertex that stands (`hang` 0) drops exactly as it did. `foliage::droop` mirrors it.
fn wind_droop(offset: vec3<f32>, position: vec3<f32>, origin: vec3<f32>, hang: f32) -> f32 {
    let arm = max(max(position.y - origin.y, 0.0), hang);
    let sideways = dot(offset.xz, offset.xz);
    return min(sideways / (2.0 * max(arm, 0.1)), sqrt(sideways));
}

// How far the wind `state` moves a vertex at world position `position` (before wind), of an
// instance whose origin (the plant's root) is at `origin`, with cooked `weights` (sway, bend,
// flutter, phase), hanging `hang` meters below its hang point, under a material whose response is
// `response` (sway, bend and flutter in meters at unit strength, flutter frequency).
// `foliage::wind_offset` mirrors it for tests.
fn wind_offset(
    state: WindState,
    position: vec3<f32>,
    origin: vec3<f32>,
    weights: vec4<f32>,
    hang: f32,
    response: vec4<f32>,
) -> vec3<f32> {
    let strength = state.direction.w;
    let direction = state.direction.xyz;
    let t = state.time.x;
    // Phases are taken in cycles and wrapped before they become angles, so `sin` stays precise
    // however far from the origin the plant stands.
    // Gusts: a slow swell traveling downwind, so a field ripples as fronts pass (wind.wgsl's).
    let gust = wind_gust(state, position);
    // Each plant's own timing, from where it stands.
    let plant = dot(origin.xz, WIND_PLANT_PHASE);
    let phase = weights.w;
    var offset = vec3<f32>(0.0);
    if FOLIAGE_WIND_LEVELS >= 1u {
        // The trunk: a lean downwind with a slow swing around it.
        let swing = sin(TAU * fract(wind_cycles(WIND_SWAY_HZ, t) + plant));
        offset += direction * (response.x * weights.x * (WIND_LEAN + WIND_SWING * swing));
    }
    if FOLIAGE_WIND_LEVELS >= 2u {
        // Branches: faster, each in its own phase, bobbing up and down a little.
        let branch = TAU * fract(wind_cycles(WIND_BEND_HZ, t) + phase + plant);
        let bob = TAU * fract(wind_cycles(WIND_BOB_HZ, t) + phase);
        offset += (direction * sin(branch) + vec3<f32>(0.0, 0.4 * cos(bob), 0.0)) * (response.y * weights.y);
    }
    if FOLIAGE_WIND_LEVELS >= 3u {
        // Leaves: fast and small, in a direction that wanders across the canopy and in time.
        let a = TAU * fract(wind_cycles(response.w, t) + phase + fract(dot(position, WIND_FLUTTER_SPREAD)));
        let wander = vec3<f32>(sin(a), 0.6 * sin(2.0 * a + 1.3), cos(3.0 * a + 0.4));
        offset += wander * (response.z * weights.z);
    }
    offset *= strength * gust;
    offset.y -= wind_droop(offset, position, origin, hang);
    return offset;
}

// How far the field's `local` air (wind.wgsl's `wind_local`: turbulence and volumes) moves the same
// vertex, beside `wind_offset`: the same levels along the air's own horizontal direction at its own
// speed, without gusts, drooping alike. Exactly nothing where there is none. Kept apart from
// `wind_offset`, whose operations stay as they were, so a frame without local air draws as before.
// `foliage::local_offset` mirrors it for tests.
fn wind_local_offset(
    state: WindState,
    local: vec3<f32>,
    position: vec3<f32>,
    origin: vec3<f32>,
    weights: vec4<f32>,
    hang: f32,
    response: vec4<f32>,
) -> vec3<f32> {
    let t = state.time.x;
    let plant = dot(origin.xz, WIND_PLANT_PHASE);
    let phase = weights.w;
    let push = vec3<f32>(local.x, 0.0, local.z);
    let speed = sqrt(dot(push, push));
    var offset = vec3<f32>(0.0);
    if FOLIAGE_WIND_LEVELS >= 1u {
        let swing = sin(TAU * fract(wind_cycles(WIND_SWAY_HZ, t) + plant));
        offset += push * (response.x * weights.x * (WIND_LEAN + WIND_SWING * swing));
    }
    if FOLIAGE_WIND_LEVELS >= 2u {
        let branch = TAU * fract(wind_cycles(WIND_BEND_HZ, t) + phase + plant);
        let bob = TAU * fract(wind_cycles(WIND_BOB_HZ, t) + phase);
        offset += (push * sin(branch) + vec3<f32>(0.0, 0.4 * cos(bob) * speed, 0.0)) * (response.y * weights.y);
    }
    if FOLIAGE_WIND_LEVELS >= 3u {
        let a = TAU * fract(wind_cycles(response.w, t) + phase + fract(dot(position, WIND_FLUTTER_SPREAD)));
        let wander = vec3<f32>(sin(a), 0.6 * sin(2.0 * a + 1.3), cos(3.0 * a + 0.4));
        offset += wander * (response.z * weights.z * speed);
    }
    offset.y -= wind_droop(offset, position, origin, hang);
    return offset;
}

// A vertex's world position under the wind `state` and its local air from volume `first` on
// (wind.wgsl's `wind_local`), through `world_from_object`, hanging `hang` of `HANG_SPAN` below its hang point.
// `air` names the volumes that may reach the plant (`wind_held`'s mask): a field draw's, those whose spheres
// meet its chunks (`FieldDrawBlock::air`, M6 Y1c); an entity's, every one.
fn foliage_position(
    state: WindState,
    first: u32,
    air: u32,
    world_from_object: mat4x4<f32>,
    object: vec3<f32>,
    weights: vec4<f32>,
    hang: f32,
    response: vec4<f32>,
) -> vec3<f32> {
    let world = (world_from_object * vec4<f32>(object, 1.0)).xyz;
    let origin = world_from_object[3].xyz;
    // Its depth below its hang point as the instance's scale has it, in meters.
    let depth = hang * HANG_SPAN * length(world_from_object[1].xyz);
    var moved = world + wind_offset(state, world, origin, weights, depth, response);
    // A tier that takes local air pays for it only on frames with some (a uniform branch), and only where
    // turbulence or a volume reaches the point it samples (M6 Y1c): a plant out of every volume's reach on a
    // frame without turbulence adds exactly nothing, so it skips the rest.
    if FOLIAGE_LOCAL_AIR != 0u && wind_has_local(state) {
        let at = select(world, origin, FOLIAGE_LOCAL_AIR == 2u);
        let held = wind_held(state, first, at, air);
        if state.time.z > 0.0 || held != 0u {
            let local = wind_local_of(state, first, at, held);
            moved += wind_local_offset(state, local, world, origin, weights, depth, response);
        }
    }
    return moved;
}

@vertex
fn vs_foliage(
    @builtin(vertex_index) index: u32,
    packed: PackedVertex,
    foliage: FoliageVertex,
    draw: DrawRecord,
) -> FoliageVaryings {
    let vertex = decode_vertex(packed, draw);
    let instance = instances[draw.instance];
    let response = foliage_materials[draw.material].wind;
    let swayed = foliage_position(wind.current, 0u, WIND_EVERY_VOLUME, instance.world_from_object, vertex.position, foliage.wind, foliage.shape.y, response);
    let root = instance.world_from_object[3].xyz;
    let world = foliage_trailed(swayed, root, foliage.shape.x, foliage_trail(root, false));
    var out: FoliageVaryings;
    out.clip_position = view.clip_from_world * vec4<f32>(world, 1.0);
    out.world_position = world;
    out.world_normal = instance.normal_from_object * vertex.normal;
    out.uv = vertex.uv;
    out.shape = vec2<f32>(vertex.color.r, foliage.shape.x);
    out.material = draw.material;
    out.instance = draw.instance;
    out.card = index;
    // An entity has no tint byte: its material's first palette's first tint.
    out.tint = vec2<u32>(foliage_tint(draw.material, 0u, 0u), 0u);
    if AMBIENT_PROBES && AMBIENT_PROBES_PER_VERTEX {
        let normal = safe_normalize(out.world_normal);
        let grid = grid_lookup(world, normal, safe_normalize(view.position.xyz - world));
        out.probe = vec4<f32>(grid_irradiance(grid, normal), grid.weight);
    }
    return out;
}

// The tint a plant whose tint byte is `byte` takes of palette `palette` of `material` (M6 G4b,
// `sapphire_assets::material::FoliageParams::tints`): of the palette's tints, the `byte × count / 256`th, so the
// bytes share them evenly (`tint_index`); a palette the material lacks is its first. Its RGBA8 word, linear: a
// material's one white tint unpacks to exactly 1, which multiplies nothing.
fn foliage_tint(material: u32, palette: u32, byte: u32) -> u32 {
    let table = foliage_materials[material].modes.z;
    var entry = (table >> (8u * min(palette, 3u))) & 255u;
    if (entry >> 4u) == 0u {
        entry = table & 255u;
    }
    let index = (entry & 15u) + byte * (entry >> 4u) / 256u;
    return foliage_materials[material].tints[index / 4u][index % 4u];
}

// Texture slot `slot` at `uv`, through the slot's swizzle.
fn sample_foliage(map: texture_2d<f32>, swizzles: vec4<u32>, slot: u32, uv: MaterialUv) -> vec4<f32> {
    let sampled = material_sample(map, material_sampler, uv);
    return material_swizzle(sampled, swizzles, slot);
}

// The material's color and coverage at `uv`: base color × its map, alpha scaled up with the
// map's mip level (see the top of this file).
fn foliage_base(material: u32, uv: MaterialUv) -> vec4<f32> {
    let modes = foliage_materials[material].modes;
    var base = foliage_materials[material].base_color;
    if material_has_texture(modes, FOLIAGE_BASE_COLOR) {
        base *= sample_foliage(base_color_map, foliage_materials[material].swizzles, FOLIAGE_BASE_COLOR, uv);
        // The whole texture's size, whatever top the streamer bound (M5 M5): a lowered map differs
        // only by the levels it lacks.
        let top = (modes.y >> (4u * FOLIAGE_BASE_COLOR)) & 15u;
        let size = vec2<f32>(textureDimensions(base_color_map) << vec2<u32>(top));
        let texels = max(length(uv.dx * size), length(uv.dy * size));
        base.a *= 1.0 + max(log2(max(texels, 1e-8)), 0.0) * ALPHA_MIP_SCALE;
    }
    return base;
}

// Every listed local light's diffuse: through the terminator, at least a pixel's change of the
// light's N·L wide, and wrapped, as the environment shader's; a spot that casts a shadow (M5 L16)
// takes its tile's visibility into its terminator.
fn foliage_local_lights(
    n: vec3<f32>,
    position: vec3<f32>,
    list: u32,
    wrap: f32,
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
        diffuse += light.radiance.rgb * (window * light_cone(light, l) * lit * wrapped(n_dot_l, wrap));
    }
    return diffuse;
}

// The ambient light reaching the foliage point `in` with volume normal `n`, seen along `v`, for
// `albedo` (M1 W5; see the top of this file): the hemisphere or the probe grid's irradiance, then
// capsule AO and GTAO, each skipped without its constant.
fn foliage_ambient(in: FoliageVaryings, n: vec3<f32>, v: vec3<f32>, albedo: vec3<f32>) -> vec3<f32> {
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

// The weather on a foliage point (M6 G4): its albedo under it, and how much snow lies there, 0 to 1.
struct FoliageWeather {
    albedo: vec3<f32>,
    snow: f32,
}

// The weather on a foliage point at `position` whose volume normal is `n`, of `albedo` (see the top of this file):
// with wet on, the leaf darkened and richer by the frame's wetness where the sky reaches it; then, with snow on, snow
// over it, cover.wgsl's on what the volume normal turns up, by the frame's snow share, past the shelter map. `shown`
// says whether the pixel's colour is written: a pixel its draw cuts, in a 2 × 2 quad that keeps another, still runs
// this for its quad's derivatives, but its colour goes nowhere. `patched` is `foliage_patched`'s, which the caller
// asks at its entry point's top level: the snow's patch level is taken only where it holds. Called by all four
// pixels of a quad together (`FOLIAGE_WEATHER` is a pipeline constant, the shares uniform, the callers' cut per quad),
// for the patch mask's derivative.
fn foliage_weather(albedo: vec3<f32>, n: vec3<f32>, position: vec3<f32>, shown: bool, patched: bool) -> FoliageWeather {
    // What lies nowhere isn't worked out (M6 G4c, as the cover's V5b): the snow's patches only at a snow share over
    // 0, each on the frame's uniform shares.
    let wet = (FOLIAGE_WEATHER & FOLIAGE_WET) != 0u && saturate(frame.weather.x) > 0.0;
    let snowing = (FOLIAGE_WEATHER & FOLIAGE_SNOW) != 0u && saturate(frame.weather.z) > 0.0;
    // The snow out in the open, before the shelter (cover.wgsl's `open_cover` for snow alone). Its patches' level
    // only for a quad facing up far enough to hold one (`patched`, M6 G4e, the environment's V5c gate): at or under
    // that floor snow's facing is 0, so the snow is 0 whatever the level, and a level of 0 in its place draws the
    // same to the bit. Undersides, trunks and a crown's sides take none.
    var open_snow = 0.0;
    if snowing {
        let share = saturate(frame.weather.z);
        let mask = cover_patch_level(position.xz, patched);
        open_snow = cover_patch(mask.x, mask.y, share) * cover_facing(n.y, COVER_SNOW_FACING);
    }
    // The shelter only where wet or open snow lies on a shown pixel (M6 G4c, G4e): anywhere else it multiplies a 0,
    // or a colour no one sees, so 1 in its place draws the same to the bit.
    var exposure = 1.0;
    if shown && (wet || open_snow > 0.0) {
        exposure = cover_exposure(shelter_map, frame.shelter, position, n);
    }
    var weather: FoliageWeather;
    weather.albedo = albedo;
    if (FOLIAGE_WEATHER & FOLIAGE_WET) != 0u {
        let soak = saturate(frame.weather.x) * exposure;
        let luminance = dot(albedo, LUMINANCE);
        let richer = max(mix(vec3<f32>(luminance), albedo, 1.0 + FOLIAGE_WET_SATURATION * soak), vec3<f32>(0.0));
        weather.albedo = richer * (1.0 - FOLIAGE_WET_DARKENING * soak);
    }
    weather.snow = 0.0;
    if snowing {
        // The open snow past the shelter, multiplied in the order the cover always took (`cover_sheltered`).
        weather.snow = open_snow * exposure;
        // Snow's line of `cover_albedo` alone: leaves take no sand or frost, and mixing those in at 0 would be
        // more work for the same colour.
        weather.albedo = mix(weather.albedo, SNOW_ALBEDO, weather.snow);
    }
    return weather;
}

// Whether any pixel of this 2 × 2 quad has a volume normal `n` facing up far enough to hold snow's patches (M6 G4e):
// `quad_any` (frame.wgsl) past cover.wgsl's `cover_patch_floor` for snow, V5c's gate on the environment, which
// `foliage_weather` reads through `cover_patch_level`. A derivative-based quad test, so a caller asks it at its entry
// point's top level, never inside a branch (an Apple GPU pays for it there); false in pipelines without snow.
fn foliage_patched(n: vec3<f32>) -> bool {
    var patched = false;
    if (FOLIAGE_WEATHER & FOLIAGE_SNOW) != 0u {
        patched = quad_any(n.y > cover_patch_floor(vec3<f32>(1.0, 0.0, 0.0), COVER_SOFT));
    }
    return patched;
}

// The key light's share a shaded side keeps under `weather`'s snow: the cover's cool shade, `cover_shade`'s.
fn foliage_weather_shade(keep: vec3<f32>, weather: FoliageWeather) -> vec3<f32> {
    return cover_shade(keep, Cover(weather.snow, 0.0, 0.0));
}

// A foliage pixel's texture coordinate and its derivatives, which its coverage and its shading read.
fn foliage_uv(in: FoliageVaryings) -> MaterialUv {
    return MaterialUv(in.uv, dpdx(in.uv), dpdy(in.uv));
}

// Shades `in` (see the top of this file), at `uv` (`foliage_uv`) with its material's color and coverage `base`
// (`foliage_base`): its lit, fogged color. The main pass's entry points take its coverage first, and call this
// only for 2 × 2 quads with a pixel they keep (M6 W28f), so its derivatives stay well defined; `shown` says whether
// this pixel's colour is written, and `patched` is `foliage_patched`'s on its volume normal, asked at the caller's top
// level (`foliage_weather`).
fn shade_foliage(in: FoliageVaryings, uv: MaterialUv, base: vec4<f32>, shown: bool, patched: bool) -> vec3<f32> {
    let material = in.material;
    let modes = foliage_materials[material].modes;
    let swizzles = foliage_materials[material].swizzles;
    let position_dx = dpdx(in.world_position);
    let position_dy = dpdy(in.world_position);
    let shading = foliage_materials[material].shading;
    var mask = vec4<f32>(1.0);
    if material_has_texture(modes, FOLIAGE_MASK) {
        mask = sample_foliage(mask_map, swizzles, FOLIAGE_MASK, uv);
    }
    let n = safe_normalize(in.world_normal);
    let to_camera = view.position.xyz - in.world_position;
    let distance = length(to_camera);
    let v = to_camera / max(distance, 1e-6);

    // The gradient: the root's color to the tip's, and the canopy's inside occluded.
    let gradient = in.shape.y;
    let root = foliage_materials[material].gradient_root;
    let tip = foliage_materials[material].gradient_tip.rgb;
    let canopy = mix(1.0 - root.w, 1.0, gradient);
    let occlusion = in.shape.x * mask.g * canopy;
    let stylization = foliage_materials[material].distance;
    var tinted = (base.rgb * mix(root.rgb, tip, gradient)) * unpack4x8unorm(in.tint.x).rgb;
    // The grass ring's edge (M6 G4b): a blade in its last band toward the ground's colour (stored as its square
    // root, for the darks' precision).
    if FOLIAGE_GRASS_EDGE {
        let edge = unpack4x8unorm(in.tint.y);
        tinted = mix(tinted, edge.rgb * edge.rgb, edge.a);
    }
    var albedo = mix(tinted, vec3<f32>(dot(tinted, LUMINANCE)), stylization.z * distance_amount(distance, stylization));
    var keep = frame.shadow_tint.rgb * foliage_materials[material].shadow_tint.rgb;
    var thickness = mask.r * mix(0.35, 1.0, gradient);
    // The weather (M6 G4): only in the pipelines a weathered frame draws through.
    if FOLIAGE_WEATHER != 0u {
        let weather = foliage_weather(albedo, n, in.world_position, shown, patched);
        albedo = weather.albedo;
        keep = foliage_weather_shade(keep, weather);
        thickness *= 1.0 - weather.snow;
    }

    // The key light through the environment's terminator, cast shadow and occlusion entering it.
    let l = frame.sun_direction.xyz;
    let n_dot_l = dot(n, l);
    let shadow = shadow_visibility(in.world_position, n);
    let x = occluded(n_dot_l, shadow * occlusion);
    let width = shading.z + shading.w * distance;
    let lit = light_step(0.0, max(width, 0.5 * fwidth(x)), x);
    let key = frame.sun_radiance.rgb * mix(keep, vec3<f32>(1.0), lit * wrapped(n_dot_l, shading.y));
    var color = albedo * (key + foliage_ambient(in, n, v, albedo) * occlusion);
    if FOLIAGE_TRANSLUCENCY {
        // Light through thin leaves seen against the key light: strongest facing away from it and
        // at the canopy's edges, never through a cast shadow.
        let translucency = foliage_materials[material].translucency;
        let through = pow(saturate(dot(-l, v)), max(translucency.a, 1e-3));
        let away = saturate(0.5 - 0.5 * n_dot_l);
        color += frame.sun_radiance.rgb * translucency.rgb * (through * away * thickness * shadow);
    }
    // A uniform branch: frames without local lights skip them. The normal's derivatives are taken
    // either way, in uniform control flow.
    let normal_dx = dpdx(n);
    let normal_dy = dpdy(n);
    if frame.lights.y != LIGHT_LISTS_NONE {
        let list = light_list(in.clip_position, in.instance);
        let local = foliage_local_lights(
            n,
            in.world_position,
            list,
            shading.y,
            width,
            normal_dx,
            normal_dy,
            position_dx,
            position_dy,
        );
        color += albedo * local * occlusion;
    }
    // The surface's final color, with the frame's fog over it (M1 W3, `fogged_pixel` in frame.wgsl,
    // which every world pass shares): the one place it is produced.
    return fogged_pixel(color, in.world_position, 1.0);
}

// A pixel's rank in a 4 × 4 ordered dither (Bayer's), 0 to 15: `foliage_field`'s tests mirror it.
fn field_fade_rank(pixel: vec2<u32>) -> u32 {
    let ranks = array<u32, 16>(0u, 8u, 2u, 10u, 12u, 4u, 14u, 6u, 3u, 11u, 1u, 9u, 15u, 7u, 13u, 5u);
    return ranks[(pixel.y % 4u) * 4u + pixel.x % 4u];
}

// Whether a field draw with crossfade word `crossfade` covers `pixel` (M6 G2c,
// `foliage_field::fade_words`): a steady draw (0) every pixel; a crossfading chunk's incoming level the
// ranks below its step (bits 0 to 7), and its outgoing level (bit 8 set) the rest, so the two cover each
// pixel once. Only the field's pipelines read the word (`FOLIAGE_FIELD`), and only their alpha-tested
// variants can discard, so the opaque variants keep their hidden-surface removal.
fn field_fade_covers(crossfade: u32, pixel: vec2<u32>) -> bool {
    let outgoing = (crossfade & 0x100u) != 0u;
    return !FOLIAGE_FIELD || crossfade == 0u || ((field_fade_rank(pixel) < (crossfade & 0xffu)) != outgoing);
}

// Opaque foliage, and alpha-tested foliage without MSAA: cuts below the cutoff, and where a field draw's
// crossfade leaves the pixel to its other level. Scene color's alpha is 1, the world's.
//
// The cut is decided from the coverage alone, before the shading (M6 W28f): a 2 × 2 quad with no pixel kept leaves
// here whole (`quad_any`, frame.wgsl), so a cut-out card's texel, which the main pass's own depth (`MainDepth::Own`)
// can't reject, pays for its coverage's two texel reads and not the light, shadow and fog. Every other pixel cut
// leaves at the one exit (docs/conventions.md). A kept quad shades as before, all four pixels, so the shading's derivatives stay
// well defined; the diagnostic filter lets the validator accept control flow it can't prove uniform, but which is
// uniform per quad (as `fs_foliage_impostor`'s and the character's `through_hair`).
@diagnostic(off, derivative_uniformity)
@fragment
fn fs_foliage(in: FoliageVaryings) -> @location(0) vec4<f32> {
    let uv = foliage_uv(in);
    let base = foliage_base(in.material, uv);
    let pixel = vec2<u32>(in.clip_position.xy);
    let kept = base.a >= foliage_materials[in.material].shading.x && field_fade_covers(in.crossfade, pixel);
    if PERMUTATION_ALPHA_TEST {
        if !quad_any(kept) {
            discard;
        }
    }
    // The snow's patch gate, at the top level (`foliage_patched`).
    let patched = foliage_patched(safe_normalize(in.world_normal));
    // A counted run's pixels carry their grid lookup's path in alpha (M6 E3, `measure.wgsl`).
    var color = vec4<f32>(shade_foliage(in, uv, base, kept || !PERMUTATION_ALPHA_TEST, patched), 1.0);
    if MEASURE_PROBE_PATHS {
        color.a = 1.0 + f32(probe_lookup_path);
    } else if MEASURE_SHADOW_PATHS {
        // Or their cascade lookups' path, 8 and up (M6 S3, `measure.wgsl`).
        color.a = 8.0 + f32(shadow_lookup_path);
    }
    if PERMUTATION_ALPHA_TEST && !kept {
        discard;
    }
    return color;
}

struct FoliageCoverage {
    @location(0) color: vec4<f32>,
    @builtin(sample_mask) mask: u32,
}

// A hash of a pixel and a card (lowbias32, Wellons): where a partly covered pixel's samples
// start.
fn coverage_hash(pixel: vec2<u32>, card: u32) -> u32 {
    var h = (pixel.x * 0x8da6b343u) ^ (pixel.y * 0xd8163841u) ^ (card * 0xcb1ab31fu);
    h ^= h >> 16u;
    h *= 0x7feb352du;
    h ^= h >> 15u;
    h *= 0x846ca68bu;
    h ^= h >> 16u;
    return h;
}

// Alpha-to-coverage's sample mask: `coverage × samples` of a pixel's `samples` (rounded), a run
// that starts at a sample the pixel and the card pick (`coverage_hash`). An ordered run (always
// the first samples) would band at 4×, which has five levels, and two half-covering edges
// stacked in a pixel would cover the same half, so a canopy's edges would read see-through; a
// rotated run dithers the levels across pixels and lets stacked cards cover different samples.
fn coverage_mask(coverage: f32, samples: u32, pixel: vec2<u32>, card: u32) -> u32 {
    let covered = min(u32(round(saturate(coverage) * f32(samples))), samples);
    let all = select((1u << samples) - 1u, 0xffffffffu, samples >= 32u);
    let run = select((1u << covered) - 1u, 0xffffffffu, covered >= 32u);
    let start = coverage_hash(pixel, card) % max(samples, 1u);
    // `run` rotated by `start` within the pixel's samples; shifts stay under 32.
    let wrapped = select(run >> ((samples - start) % 32u), 0u, start == 0u);
    return ((run << start) | wrapped) & all;
}

// Alpha-tested foliage under MSAA (the tier's `alpha_to_coverage`): alpha-to-coverage through the
// sample mask (`coverage_mask`), so a card's edge covers the share of the pixel it covers and
// resolves smoothly. A field draw's crossfade cuts whole pixels, as without MSAA, at its one exit.
//
// The mask is decided from the coverage alone, before the shading (M6 W28f, as `fs_foliage`): a 2 × 2 quad that
// covers no sample and keeps no pixel (`quad_any`) writes nothing whatever its color, so it skips the shading and
// writes its mask of 0. It doesn't leave by a discard, so the entities' variants keep none; a kept quad shades as
// before.
@diagnostic(off, derivative_uniformity)
@fragment
fn fs_foliage_coverage(in: FoliageVaryings) -> FoliageCoverage {
    let uv = foliage_uv(in);
    let base = foliage_base(in.material, uv);
    let pixel = vec2<u32>(in.clip_position.xy);
    // The coverage sharpened to a pixel: 0.5 at the cutoff, ramping over one pixel's change.
    let cutoff = foliage_materials[in.material].shading.x;
    let coverage = saturate((base.a - cutoff) / max(fwidth(base.a), 1e-4) + 0.5);
    var out: FoliageCoverage;
    out.mask = coverage_mask(coverage, FOLIAGE_SAMPLES, pixel, in.card);
    let kept = field_fade_covers(in.crossfade, pixel);
    let shades = quad_any(out.mask != 0u && kept);
    // The snow's patch gate, at the top level (`foliage_patched`).
    let patched = foliage_patched(safe_normalize(in.world_normal));
    out.color = vec4<f32>(0.0, 0.0, 0.0, 1.0);
    if !PERMUTATION_ALPHA_TEST || shades {
        // A pixel of an alpha-tested quad that covers no sample, or that a crossfade cuts, writes nothing.
        let shown = !PERMUTATION_ALPHA_TEST || (out.mask != 0u && kept);
        out.color = vec4<f32>(shade_foliage(in, uv, base, shown, patched), 1.0);
    }
    // Only a field draw's crossfade cuts here, so the entities' variants keep no discard.
    if PERMUTATION_ALPHA_TEST && FOLIAGE_FIELD && !kept {
        discard;
    }
    return out;
}

// The scene prepass's varyings for foliage: the scene's, and what the alpha test reads.
struct FoliagePrepassVaryings {
    @builtin(position) @invariant clip_position: vec4<f32>,
    @location(0) world_normal: vec3<f32>,
    @location(1) current: vec4<f32>,
    @location(2) previous: vec4<f32>,
    @location(3) uv: vec2<f32>,
    @location(4) @interpolate(flat) material: u32,
    // A field draw's crossfade word, as the main pass's (`FoliageVaryings::crossfade`).
    @location(5) @interpolate(flat) crossfade: u32,
}

// The scene prepass (prepass.wgsl's, for foliage): depth, normals and velocity, the wind included
// in both this frame's position and the last drawn one's.
@vertex
fn vs_foliage_prepass(
    packed: PackedVertex,
    @location(10) previous_position: vec4<f32>,
    foliage: FoliageVertex,
    draw: DrawRecord,
) -> FoliagePrepassVaryings {
    let vertex = decode_vertex(packed, draw);
    let instance = instances[draw.instance];
    let response = foliage_materials[draw.material].wind;
    let swayed = foliage_position(wind.current, 0u, WIND_EVERY_VOLUME, instance.world_from_object, vertex.position, foliage.wind, foliage.shape.y, response);
    let root = instance.world_from_object[3].xyz;
    let world = foliage_trailed(swayed, root, foliage.shape.x, foliage_trail(root, false));
    var out: FoliagePrepassVaryings;
    out.clip_position = view.clip_from_world * vec4<f32>(world, 1.0);
    if SCENE_PREPASS_VELOCITY {
        let previous_object = object_position(previous_position, draw);
        let previous_swayed = foliage_position(
            wind.previous,
            MAX_WIND_VOLUMES,
            WIND_EVERY_VOLUME,
            instance.previous_world_from_object,
            previous_object,
            foliage.wind,
            foliage.shape.y,
            response,
        );
        let previous_root = instance.previous_world_from_object[3].xyz;
        let previous_push = foliage_trail(previous_root, true);
        let previous = foliage_trailed(previous_swayed, previous_root, foliage.shape.x, previous_push);
        out.current = view.unjittered_clip_from_world * vec4<f32>(world, 1.0);
        out.previous = view.previous_clip_from_world * vec4<f32>(previous, 1.0);
    }
    out.world_normal = instance.normal_from_object * vertex.normal;
    out.uv = vertex.uv;
    out.material = draw.material;
    return out;
}

// Whether a card's pixel is covered, as the main pass tests it without MSAA. Opaque foliage
// covers every pixel and reads no map (a pipeline constant, so the branch is uniform and its
// derivatives are taken in uniform control flow).
fn foliage_covered(material: u32, uv: vec2<f32>) -> bool {
    var covered = true;
    if PERMUTATION_ALPHA_TEST {
        let base = foliage_base(material, MaterialUv(uv, dpdx(uv), dpdy(uv)));
        covered = base.a >= foliage_materials[material].shading.x;
    }
    return covered;
}

@fragment
fn fs_foliage_prepass(in: FoliagePrepassVaryings) -> ScenePrepassTargets {
    let covered = foliage_covered(in.material, in.uv);
    let targets = scene_prepass_targets(ScenePrepassVaryings(in.clip_position, in.world_normal, in.current, in.previous));
    // The main pass's cut: below the cutoff, or the pixel a field draw's crossfade leaves to its other level.
    let kept = covered && field_fade_covers(in.crossfade, vec2<u32>(in.clip_position.xy));
    if PERMUTATION_ALPHA_TEST && !kept {
        discard;
    }
    return targets;
}

struct FoliageCasterVaryings {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) @interpolate(flat) material: u32,
}

// A field plant's caster wind weights (M6 G3): past the first cascade (the view's `dither.y` is 1
// there) leaf flutter is dropped, a motion finer than those maps' texels, while sway and bend stay,
// so a crown's shadow still moves with it. The first cascade, the spot tiles and the character maps
// keep all three, exactly (`z × 1`); an entity's caster (`vs_foliage_caster`, the few plants near
// the camera) keeps them everywhere.
fn caster_weights(weights: vec4<f32>) -> vec4<f32> {
    return vec4<f32>(weights.xy, weights.z * (1.0 - view.dither.y), weights.w);
}

// The shadow casters (shadows.wgsl's, for foliage): through the shadow view bound at the map's
// offset, with the wind, so leaves' shadows sway with them.
@vertex
fn vs_foliage_caster(
    @location(0) position: vec4<f32>,
    @location(3) uv: vec2<f32>,
    foliage: FoliageVertex,
    draw: DrawRecord,
) -> FoliageCasterVaryings {
    let instance = instances[draw.instance];
    let response = foliage_materials[draw.material].wind;
    let object = object_position(position, draw);
    let swayed = foliage_position(wind.current, 0u, WIND_EVERY_VOLUME, instance.world_from_object, object, foliage.wind, foliage.shape.y, response);
    let root = instance.world_from_object[3].xyz;
    let world = foliage_trailed(swayed, root, foliage.shape.x, foliage_trail(root, false));
    var out: FoliageCasterVaryings;
    out.clip_position = view.clip_from_world * vec4<f32>(world, 1.0);
    out.uv = draw.uv_transform.xy + draw.uv_transform.zw * uv;
    out.material = draw.material;
    return out;
}

// Alpha-tested casters cut out: a card casts its leaves' shape, not its quad.
@fragment
fn fs_foliage_caster(in: FoliageCasterVaryings) {
    if !foliage_covered(in.material, in.uv) {
        discard;
    }
}

// The foliage field (M6 G2a, `sapphire_render::foliage_field`): a zone's scattered plants, 16 bytes
// each, drawn as one instanced draw a view, kind, level and submesh. A draw's plants are the runs
// of the field's instances its visible chunks hold, and `instance_index` counts across them from
// 0, so no draw needs a first instance or a base vertex: each vertex finds its plant by a binary
// search over the draw's runs (`field_plant`). The draw's record (its material and the mesh's
// dequantization) is a uniform block at a dynamic offset, since an instance-stepped record would
// step with the plants. A plant's transform is built from its packed yaw and scale; from there each
// entry is its entity twin's above, line for line, so a plant drawn here and the same mesh drawn as
// an entity at the same transform shade alike. Plants stand still: last frame's transform is this
// one's, and only the wind moves them. The main pass's fragment stages are the entities' own.

// A field draw's record: `foliage_field::FieldDrawBlock`, 80 bytes.
struct FieldDraw {
    position_offset: vec3<f32>,
    material: u32,
    position_scale: vec3<f32>,
    // The draw's first run in `field_runs`, and how many it has.
    first_run: u32,
    uv_transform: vec4<f32>,
    run_count: u32,
    // A grass kind's ring radius in metres, 0 for any other draw (`FieldDrawBlock::ring`, M6 W15a),
    // and how far inside its edge the blades start to shrink (`foliage_field::GRASS_FADE`).
    ring: f32,
    fade: f32,
    // 0, or a crossfading chunk's level's crossfade word (`field_fade_covers`).
    crossfade: u32,
    // Its kind's palette (M6 G4b, `foliage_tint`).
    palette: u32,
    // The terrain's coarsest grid a metre of distance for the main view's mesh draws of a kind whose impostors
    // draw, 0 for any other draw (`FieldDrawBlock::sink_grid`, M6 W16d): its runs' ramp shares sink its last mesh
    // level toward its cards (`field_placed`).
    sink_grid: f32,
    // Its runs' table (M6 W28e, `FieldDrawBlock::buckets`): the first of its words in `field_runs`, four a run's
    // `vec4`, one a bucket of `FIELD_BUCKET` plants; `FIELD_NO_TABLE` where the draw halves all its runs.
    buckets: u32,
    // The wind volumes that may reach its plants (`FieldDrawBlock::air`, M6 Y1c): bits 0 to 7 this frame's,
    // 8 to 15 the last drawn frame's, as `foliage_position`'s mask reads them (`& 0xffu` and `>> 8u`: a byte
    // a frame, which MAX_WIND_VOLUMES fits, asserted beside `foliage::WindPush`).
    air: u32,
}

// A run table's bucket of a draw's plants (`foliage_field::BUCKET`), as a shift, and a draw without a table.
const FIELD_BUCKET_SHIFT: u32 = 6u;
const FIELD_NO_TABLE: u32 = 0xffffffffu;

// The share of a grass plant standing at `root` (M6 W15a): 1 short of the ring's last band, falling
// to 0 at its edge by the root's distance from the eye across the ground, so the blades shrink into
// the ground, taking its colour as they go (`field_edge`, M6 G4b), and the ring's edge, and its chunks'
// squares, never read as a line. Every draw that isn't grass, and every blade short of the band, stands
// whole, its vertices exact.
fn field_grass_share(root: vec3<f32>) -> f32 {
    if field_draw.ring <= 0.0 {
        return 1.0;
    }
    let distance = length(root.xz - view.position.xz);
    return clamp((field_draw.ring - distance) / field_draw.fade, 0.0, 1.0);
}

// `world`, a grass plant's vertex with the wind's offset in it, shrunk toward its `root` by `share`
// (`field_grass_share`): after the wind, so a plant at 0 is its root alone, whatever the air does,
// and its sway shrinks with it. A whole plant's vertex is left exact.
fn field_grass_shrink(world: vec3<f32>, root: vec3<f32>, share: f32) -> vec3<f32> {
    if share >= 1.0 {
        return world;
    }
    return root + (world - root) * share;
}

// The push of grass's interaction buffer on a plant rooted at `root` (M6 W15b, grass_trail.wgsl), an entity's or
// the field's: this frame's, or with `previous` last frame's, at last frame's origin, for the prepass's velocity;
// on the buffer's first frame (`trail.counts.w`) there is no last frame's, and the push is this frame's, so it
// moves nothing. Nothing without `FOLIAGE_TRAIL`; on Mobile-Low (2) the nearest bodies' pushes alone, which have
// no last frame.
fn foliage_trail(root: vec3<f32>, previous: bool) -> vec4<f32> {
    var push = vec4<f32>(0.0);
    if FOLIAGE_TRAIL == 1u {
        if previous && trail.counts.w == 0u {
            push = trail_read(grass_trail_previous, trail.origin.zw, root.xz);
        } else {
            push = trail_read(grass_trail, trail.origin.xy, root.xz);
        }
    } else if FOLIAGE_TRAIL == 2u {
        push = trail_written(root.xz);
    }
    return push;
}

// `world`, a plant's vertex after the wind, moved by the trail's `push` (`trail_moved`) by its gradient
// coordinate `weight` (before the field's ring shrinks it); exact without `FOLIAGE_TRAIL`.
fn foliage_trailed(world: vec3<f32>, root: vec3<f32>, weight: f32, push: vec4<f32>) -> vec3<f32> {
    if FOLIAGE_TRAIL == 0u {
        return world;
    }
    return trail_moved(world, root, weight, push);
}

// A plant: its root in world space, and its yaw (bits 0 to 7, `yaw · 2π / 256` about +Y), scale (8
// to 15, `0.5 · 4^(byte / 255)`), tint (16 to 23) and an impostor tree's sink (24 to 31, `impostor_sink`;
// `sapphire_zone::foliage::ScatterInstance`).
struct FieldPlant {
    position: vec3<f32>,
    packed: u32,
}

@group(2) @binding(3) var<uniform> field_draw: FieldDraw;
// Each run: x its first plant in `field_plants`, y how many of the draw's plants come before it, z
// the light list its plants take on the per-object path (M6 G2d; 0 on the clustered path, which
// finds a pixel's lights by its cluster).
@group(2) @binding(4) var<storage, read> field_runs: array<vec4<u32>>;
@group(2) @binding(5) var<storage, read> field_plants: array<FieldPlant>;

// A field plant's palette tint (M6 G4b): its kind's palette's, by its tint byte (`packed`'s bits 16 to 23).
fn field_tint(plant: FieldPlant) -> u32 {
    return foliage_tint(field_draw.material, field_draw.palette, (plant.packed >> 16u) & 255u);
}

// A blade's move toward the ground (M6 G4b), `FoliageVaryings::tint`'s y: for a plant of the grass ring in its last
// band (`share` below 1, `field_grass_share`), its chunk's ground colour as its run holds it (M6 G4d: the run's last
// word, `foliage_field::ground_word`, the colour's square root in RGB and 255 in A, taken on the CPU once a chunk),
// with 1 − `share` in A, so a blade is the ground's colour where it shrinks to nothing at the ring's edge; 0 for every
// other plant, a run with no ground (A 0: over no terrain), and wherever `FOLIAGE_GRASS_EDGE` compiles it out.
fn field_edge(run: vec4<u32>, share: f32) -> u32 {
    if !FOLIAGE_GRASS_EDGE || share >= 1.0 || (run.w >> 24u) == 0u {
        return 0u;
    }
    return (run.w & 0xffffffu) | (pack4x8unorm(vec4<f32>(0.0, 0.0, 0.0, 1.0 - share)) & 0xff000000u);
}

// The draw's record, as an entity's draw record holds it (its instance unused).
fn field_record() -> DrawRecord {
    return DrawRecord(0u, field_draw.material, field_draw.position_offset, field_draw.position_scale, field_draw.uv_transform);
}

// The run holding the draw's `index`th plant: the last starting at or before it, found by halving the
// draw's runs; or (M6 W28e) only those its table names for the plant's bucket, from the run holding the bucket's
// first plant to the one holding its last (`foliage_field::bucket_word`), which hold the same run, so the plant
// and every position built from it are the same. Each bucket's word is the two runs' places among the draw's, 16
// bits each.
fn field_run(index: u32) -> vec4<u32> {
    var low = field_draw.first_run;
    var high = field_draw.first_run + max(field_draw.run_count, 1u);
    if field_draw.buckets != FIELD_NO_TABLE {
        let bucket = index >> FIELD_BUCKET_SHIFT;
        let word = field_runs[field_draw.buckets + (bucket >> 2u)][bucket & 3u];
        low = field_draw.first_run + (word & 0xffffu);
        high = field_draw.first_run + (word >> 16u) + 1u;
    }
    // 32 halvings cover any count of runs a u32 holds.
    for (var step = 0u; step < 32u; step++) {
        if high - low <= 1u {
            break;
        }
        let middle = low + (high - low) / 2u;
        if field_runs[middle].y <= index {
            low = middle;
        } else {
            high = middle;
        }
    }
    return field_runs[low];
}

// The draw's `index`th plant, in `run`, the run holding it.
fn field_plant_in(run: vec4<u32>, index: u32) -> FieldPlant {
    return field_plants[run.x + index - run.y];
}

// The draw's `index`th plant.
fn field_plant(index: u32) -> FieldPlant {
    return field_plant_in(field_run(index), index);
}

// A plant's object-to-world transform: its scale, then its yaw about +Y, then its root
// (`foliage_field::FieldInstance::world_from_object`).
fn field_world_from_object(plant: FieldPlant) -> mat4x4<f32> {
    let yaw = f32(plant.packed & 255u) * (TAU / 256.0);
    let scale = 0.5 * exp2(2.0 * f32((plant.packed >> 8u) & 255u) / 255.0);
    let c = cos(yaw);
    let s = sin(yaw);
    return mat4x4<f32>(
        vec4<f32>(c * scale, 0.0, -s * scale, 0.0),
        vec4<f32>(0.0, scale, 0.0, 0.0),
        vec4<f32>(s * scale, 0.0, c * scale, 0.0),
        vec4<f32>(plant.position, 1.0),
    );
}

// Its normals' transform, the inverse transpose of its upper 3×3: its rotation over its scale.
fn field_normal_from_object(world_from_object: mat4x4<f32>) -> mat3x3<f32> {
    let inverse = 1.0 / world_from_object[1].y;
    let squared = inverse * inverse;
    return mat3x3<f32>(
        world_from_object[0].xyz * squared,
        world_from_object[1].xyz * squared,
        world_from_object[2].xyz * squared,
    );
}

// A field plant's transform as the main view draws it (M6 W16d): a kind whose impostors draw sinks its last mesh
// level toward its cards, by its sink at its distance times its run's ramp share (`FieldLists::sink_ramp`: 0 at the
// switch to that level, all of it at the impostors' return distance), so neither switch moves a tree. Casters
// stand on their roots.
fn field_placed(run: vec4<u32>, plant: FieldPlant) -> mat4x4<f32> {
    var world_from_object = field_world_from_object(plant);
    if field_draw.sink_grid > 0.0 {
        let along = distance(plant.position.xz, view.position.xz);
        world_from_object[3].y -= impostor_sink(plant.packed >> 24u, along, field_draw.sink_grid) * bitcast<f32>(run.w);
    }
    return world_from_object;
}

// `vs_foliage` for a field plant.
@vertex
fn vs_foliage_field(
    @builtin(vertex_index) index: u32,
    @builtin(instance_index) plant_index: u32,
    packed: PackedVertex,
    foliage: FoliageVertex,
) -> FoliageVaryings {
    let draw = field_record();
    let vertex = decode_vertex(packed, draw);
    let run = field_run(plant_index);
    let plant = field_plant_in(run, plant_index);
    let world_from_object = field_placed(run, plant);
    let root = world_from_object[3].xyz;
    let response = foliage_materials[draw.material].wind;
    let swayed = foliage_position(wind.current, 0u, field_draw.air & 0xffu, world_from_object, vertex.position, foliage.wind, foliage.shape.y, response);
    let trailed = foliage_trailed(swayed, root, foliage.shape.x, foliage_trail(root, false));
    let share = field_grass_share(root);
    let world = field_grass_shrink(trailed, root, share);
    var out: FoliageVaryings;
    out.clip_position = view.clip_from_world * vec4<f32>(world, 1.0);
    out.world_position = world;
    out.world_normal = field_normal_from_object(world_from_object) * vertex.normal;
    out.uv = vertex.uv;
    out.shape = vec2<f32>(vertex.color.r, foliage.shape.x);
    out.material = draw.material;
    // Its chunk's light list, where an entity's slot names its own (M6 G2d).
    out.instance = run.z;
    out.card = index;
    out.crossfade = field_draw.crossfade;
    out.tint = vec2<u32>(field_tint(plant), field_edge(run, share));
    if AMBIENT_PROBES && AMBIENT_PROBES_PER_VERTEX {
        let normal = safe_normalize(out.world_normal);
        let grid = grid_lookup(world, normal, safe_normalize(view.position.xyz - world));
        out.probe = vec4<f32>(grid_irradiance(grid, normal), grid.weight);
    }
    return out;
}

// `vs_foliage_prepass` for a field plant, which stands where it stood last frame; its fragment stage
// is `fs_foliage_prepass`.
@vertex
fn vs_foliage_field_prepass(
    @builtin(instance_index) plant_index: u32,
    packed: PackedVertex,
    @location(10) previous_position: vec4<f32>,
    foliage: FoliageVertex,
) -> FoliagePrepassVaryings {
    let draw = field_record();
    let vertex = decode_vertex(packed, draw);
    let run = field_run(plant_index);
    let world_from_object = field_placed(run, field_plant_in(run, plant_index));
    let root = world_from_object[3].xyz;
    let share = field_grass_share(root);
    let response = foliage_materials[draw.material].wind;
    let swayed = foliage_position(wind.current, 0u, field_draw.air & 0xffu, world_from_object, vertex.position, foliage.wind, foliage.shape.y, response);
    let trailed = foliage_trailed(swayed, root, foliage.shape.x, foliage_trail(root, false));
    let world = field_grass_shrink(trailed, root, share);
    var out: FoliagePrepassVaryings;
    out.clip_position = view.clip_from_world * vec4<f32>(world, 1.0);
    if SCENE_PREPASS_VELOCITY {
        // Last frame's position shrinks by this frame's share, toward the same root.
        let previous_object = object_position(previous_position, draw);
        let previous_swayed = foliage_position(
            wind.previous,
            MAX_WIND_VOLUMES,
            field_draw.air >> 8u,
            world_from_object,
            previous_object,
            foliage.wind,
            foliage.shape.y,
            response,
        );
        let previous_trailed = foliage_trailed(previous_swayed, root, foliage.shape.x, foliage_trail(root, true));
        let previous = field_grass_shrink(previous_trailed, root, share);
        out.current = view.unjittered_clip_from_world * vec4<f32>(world, 1.0);
        out.previous = view.previous_clip_from_world * vec4<f32>(previous, 1.0);
    }
    out.world_normal = field_normal_from_object(world_from_object) * vertex.normal;
    out.uv = vertex.uv;
    out.material = draw.material;
    out.crossfade = field_draw.crossfade;
    return out;
}

// `vs_foliage_caster` for a field plant; its fragment stage is `fs_foliage_caster`.
@vertex
fn vs_foliage_field_caster(
    @builtin(instance_index) plant_index: u32,
    @location(0) position: vec4<f32>,
    @location(3) uv: vec2<f32>,
    foliage: FoliageVertex,
) -> FoliageCasterVaryings {
    let draw = field_record();
    let world_from_object = field_world_from_object(field_plant(plant_index));
    let response = foliage_materials[draw.material].wind;
    let object = object_position(position, draw);
    let weights = caster_weights(foliage.wind);
    let swayed = foliage_position(wind.current, 0u, field_draw.air & 0xffu, world_from_object, object, weights, foliage.shape.y, response);
    // Bushes cast where they're pushed to (blades cast nothing).
    let root = world_from_object[3].xyz;
    let world = foliage_trailed(swayed, root, foliage.shape.x, foliage_trail(root, false));
    var out: FoliageCasterVaryings;
    out.clip_position = view.clip_from_world * vec4<f32>(world, 1.0);
    out.uv = draw.uv_transform.xy + draw.uv_transform.zw * uv;
    out.material = draw.material;
    return out;
}

// ---------------------------------------------------------------------------------------------------------------
// Tree impostors (M6 W16, `foliage_field`'s "Impostors"): a far tree drawn as one camera-facing card through the
// field, from its kind's atlas of 12 × 12 hemi-octahedral views of its LOD0 (`sapphire_pipeline`'s
// `bake::foliage::impostor`). The card is the square of the sphere around the mesh's bounds (the draw block's
// frame), turned to the eye about its centre; the fragment stage reads the four views nearest the eye's
// direction, each where the card's point falls in that view, and blends them by their nearness and coverage.
// It lights as `shade_foliage` does, with the atlas's volume normal and occlusion: the key light through the
// terminator and cast shadow, the ambient and the fog, so a far crown follows the hour and keeps the two-tone
// edge. No local lights (impostors are far) and no casting (the kind's coarsest level casts). The card sways
// with the trunk alone. Its group 3 is the atlas: the albedo with coverage in the material group's colour
// slot, the surface (octahedral normal, occlusion, depth) in its mask slot, and a trilinear sampler in its
// sampler slot, held to the last level whose view's cell is 8 texels or more (M6 W16d,
// `FieldImpostor::held_level`), down to which the bake filters each cell alone and keeps its coverage. Each card
// sinks by its ground's error at its distance (`impostor_sink`). It draws in the scene prepass too (M6 W28a), cut as
// the main pass cuts it, so the prepass's depth holds far trees and the main pass may test `Equal` against it.

const IMPOSTOR_VIEWS: f32 = 12.0;
// A card's corners, two triangles counter-clockwise from the eye.
const IMPOSTOR_CORNERS: array<vec2<f32>, 6> = array<vec2<f32>, 6>(
    vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, -1.0), vec2<f32>(1.0, 1.0),
    vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, 1.0), vec2<f32>(-1.0, 1.0),
);
// Coverage under this is cut out: the atlas's coverage is 0 or 1 at its base, filtered between, and each level's
// scaled so as many of a view's texels pass this as at its base (the bake's `COVERAGE_CUTOFF`, M6 W16d).
const IMPOSTOR_CUTOFF: f32 = 0.5;

struct ImpostorVaryings {
    // Invariant, so the scene prepass computes the same depth (M6 W28a, `vs_foliage_impostor_prepass`).
    @builtin(position) @invariant clip_position: vec4<f32>,
    // The card's point in world space.
    @location(0) world_position: vec3<f32>,
    // The card's point about the frame's centre, in the plant's object axes (its yaw undone), over the frame's
    // radius.
    @location(1) card: vec3<f32>,
    // The four views' weights (`ImpostorViews`), per card, as the eye's direction is the card centre's.
    @location(2) @interpolate(flat) weights: vec4<f32>,
    // The plant's yaw's cosine and sine, the frame's radius in metres and a view's share of the atlas's side.
    @location(3) @interpolate(flat) yaw: vec4<f32>,
    @location(4) @interpolate(flat) material: u32,
    // Its draw's crossfade word (M6 G2c, `field_fade_covers`): a fade from the tree's last level to its
    // impostor, or back.
    @location(5) @interpolate(flat) crossfade: u32,
    // The plant's palette tint (M6 G4b, `field_tint`), as its last level takes it: the atlas bakes untinted.
    @location(6) @interpolate(flat) tint: vec3<f32>,
    // The first of the four views' cells (`ImpostorViews`).
    @location(7) @interpolate(flat) cell: vec2<f32>,
    // The four views' screen axes (`impostor_frame`), each axis's x, y and z across the views in `ImpostorViews`'
    // order: per card, so the vertex stage works them out and a pixel only projects its point onto them (M6 W16f).
    // The right axes' y, always 0, is kept as data, as the old code's was, so the projections keep their old shape; the
    // Metal captures hold the bits.
    @location(8) @interpolate(flat) right_x: vec4<f32>,
    @location(9) @interpolate(flat) right_y: vec4<f32>,
    @location(10) @interpolate(flat) right_z: vec4<f32>,
    @location(11) @interpolate(flat) up_x: vec4<f32>,
    @location(12) @interpolate(flat) up_y: vec4<f32>,
    @location(13) @interpolate(flat) up_z: vec4<f32>,
}

// A view's screen axes, right (level) and up, looking along `-direction`
// (`bake::foliage::impostor::view_basis`). The vertex stage works out each view's (`impostor_frame`).
fn impostor_right(direction: vec3<f32>) -> vec3<f32> {
    let level = length(direction.xz);
    let right = vec3<f32>(direction.z, 0.0, -direction.x) / max(level, 1e-4);
    return select(right, vec3<f32>(1.0, 0.0, 0.0), level < 1e-4);
}

// The direction the hemi-octahedral point `p` in [-1, 1]² decodes to, +Y up.
fn impostor_direction(p: vec2<f32>) -> vec3<f32> {
    let x = (p.x + p.y) * 0.5;
    let z = (p.x - p.y) * 0.5;
    return normalize(vec3<f32>(x, 1.0 - abs(x) - abs(z), z));
}

// `direction` (at or above the horizon) as a hemi-octahedral point in [-1, 1]².
fn impostor_encode(direction: vec3<f32>) -> vec2<f32> {
    let q = direction / (abs(direction.x) + abs(direction.y) + abs(direction.z));
    return vec2<f32>(q.x + q.z, q.x - q.z);
}

// `n` from its octahedral packing in [0, 1]², folded over its -Z half.
fn impostor_normal(packed: vec2<f32>) -> vec3<f32> {
    let p = packed * 2.0 - 1.0;
    var n = vec3<f32>(p, 1.0 - abs(p.x) - abs(p.y));
    if n.z < 0.0 {
        let folded = (1.0 - abs(n.yx)) * select(vec2<f32>(-1.0), vec2<f32>(1.0), n.xy >= vec2<f32>(0.0));
        n = vec3<f32>(folded, n.z);
    }
    return normalize(n);
}

// `v` in world axes turned into the plant's object axes, its yaw `(cos, sin)` undone
// (`field_world_from_object`'s rotation, transposed).
fn impostor_unturn(v: vec3<f32>, yaw: vec2<f32>) -> vec3<f32> {
    return vec3<f32>(yaw.x * v.x - yaw.y * v.z, v.y, yaw.y * v.x + yaw.x * v.z);
}

// How far a tree's card sinks into the drawn ground (M6 W16d, `foliage_field::impostor_sink`, which a test holds to
// the cook's `sapphire_zone::foliage::sink`): its instance's sink byte `byte` (the worst error of the coarse levels'
// ground under its root in bits 0 to 4, `16 · (c / 31)²` metres, and the grid it reaches it by, `2^(k + 1)` metres,
// in 5 to 7), read at the coarsest grid the terrain draws `distance` metres from the eye across the ground,
// `grid_per_metre` a metre of distance (0 where the zone has no terrain): an impostor draw block's
// `position_scale.z`, a mesh draw's `sink_grid`.
fn impostor_sink(byte: u32, distance: f32, grid_per_metre: f32) -> f32 {
    let step = f32(byte & 31u) / 31.0;
    let knee = f32(2u << (byte >> 5u));
    return 16.0 * step * step * min(grid_per_metre * distance / knee, 1.0);
}

// The four views of the atlas around the eye's direction `eye_direction` (in the plant's object axes), at or above the
// horizon: the cells `cell`, `cell + (1, 0)`, `cell + (0, 1)` and `cell + (1, 1)`, and their weights by nearness.
struct ImpostorViews {
    cell: vec2<f32>,
    weights: vec4<f32>,
}

fn impostor_views(eye_direction: vec3<f32>) -> ImpostorViews {
    let eye = normalize(vec3<f32>(eye_direction.x, max(eye_direction.y, 0.0), eye_direction.z));
    let at = (impostor_encode(eye) * 0.5 + 0.5) * IMPOSTOR_VIEWS - 0.5;
    let base = clamp(floor(at), vec2<f32>(0.0), vec2<f32>(IMPOSTOR_VIEWS - 2.0));
    let f = clamp(at - base, vec2<f32>(0.0), vec2<f32>(1.0));
    var views: ImpostorViews;
    views.cell = base;
    views.weights = vec4<f32>((1.0 - f.x) * (1.0 - f.y), f.x * (1.0 - f.y), (1.0 - f.x) * f.y, f.x * f.y);
    return views;
}

// A view's screen axes, right and up: those of the direction at the centre of its cell `cell`.
struct ImpostorFrame {
    right: vec3<f32>,
    up: vec3<f32>,
}

fn impostor_frame(cell: vec2<f32>) -> ImpostorFrame {
    let direction = impostor_direction((cell + 0.5) / IMPOSTOR_VIEWS * 2.0 - 1.0);
    var frame: ImpostorFrame;
    frame.right = impostor_right(direction);
    frame.up = cross(direction, frame.right);
    return frame;
}

// Where a card's corner stands before the wind (M6 W28a): what the main pass's and the scene prepass's vertex stages
// share, by the same expressions, so that the two place it bit for bit alike (`impostor_swayed`) and the main pass
// can test `Equal` against the depth the prepass drew.
struct ImpostorCorner {
    // The corner, before the wind.
    world: vec3<f32>,
    // The plant's root, sunk with the card.
    origin: vec3<f32>,
    // The corner about the card's centre, of the card's half side 1, in world axes.
    across: vec3<f32>,
    // From the card's centre to the eye.
    to_eye: vec3<f32>,
    // The plant's yaw's cosine and sine.
    yaw: vec2<f32>,
    // The frame's radius in the mesh's metres, and the plant's scale.
    radius: f32,
    scale: f32,
}

fn impostor_corner(index: u32, plant: FieldPlant) -> ImpostorCorner {
    let world_from_object = field_world_from_object(plant);
    let scale = world_from_object[1].y;
    let radius = field_draw.position_scale.x;
    // Down by its ground's error at its distance, never up: the card and its sway with it.
    let root = world_from_object[3].xyz;
    let sunk = impostor_sink(plant.packed >> 24u, distance(root.xz, view.position.xz), field_draw.position_scale.z);
    let sink = vec3<f32>(0.0, sunk, 0.0);
    let centre = (world_from_object * vec4<f32>(field_draw.position_offset, 1.0)).xyz - sink;
    var corner: ImpostorCorner;
    corner.origin = root - sink;
    corner.to_eye = safe_normalize(view.position.xyz - centre);
    let right = impostor_right(corner.to_eye);
    let up = cross(corner.to_eye, right);
    let at = IMPOSTOR_CORNERS[index];
    corner.across = right * at.x + up * at.y;
    corner.world = centre + corner.across * (radius * scale);
    corner.yaw = vec2<f32>(world_from_object[0].x, world_from_object[2].x) / scale;
    corner.radius = radius;
    corner.scale = scale;
    return corner;
}

// The corner in the wind `state`: the trunk's sway alone, its weight the corner's height over the card's, squared, as
// the bake's.
fn impostor_swayed(corner: ImpostorCorner, state: WindState) -> vec3<f32> {
    let height = saturate((corner.world.y - corner.origin.y) / max(2.0 * corner.radius * corner.scale, 1e-4));
    let response = foliage_materials[field_draw.material].wind;
    return corner.world + wind_offset(state, corner.world, corner.origin, vec4<f32>(height * height, 0.0, 0.0, 0.0), 0.0, response);
}

// The card's four views (`ImpostorViews`) and their screen axes (`impostor_frame`), each axis's x, y and z across the
// views in `ImpostorViews`' order: the eye's direction is the card centre's, the same at every corner, so they are the
// card's (M6 W16f), worked out in the vertex stages and passed on flat.
struct ImpostorCard {
    weights: vec4<f32>,
    cell: vec2<f32>,
    right_x: vec4<f32>,
    right_y: vec4<f32>,
    right_z: vec4<f32>,
    up_x: vec4<f32>,
    up_y: vec4<f32>,
    up_z: vec4<f32>,
}

fn impostor_card(corner: ImpostorCorner) -> ImpostorCard {
    let views = impostor_views(impostor_unturn(corner.to_eye, corner.yaw));
    let f00 = impostor_frame(views.cell);
    let f10 = impostor_frame(views.cell + vec2<f32>(1.0, 0.0));
    let f01 = impostor_frame(views.cell + vec2<f32>(0.0, 1.0));
    let f11 = impostor_frame(views.cell + vec2<f32>(1.0, 1.0));
    var card: ImpostorCard;
    card.weights = views.weights;
    card.cell = views.cell;
    card.right_x = vec4<f32>(f00.right.x, f10.right.x, f01.right.x, f11.right.x);
    card.right_y = vec4<f32>(f00.right.y, f10.right.y, f01.right.y, f11.right.y);
    card.right_z = vec4<f32>(f00.right.z, f10.right.z, f01.right.z, f11.right.z);
    card.up_x = vec4<f32>(f00.up.x, f10.up.x, f01.up.x, f11.up.x);
    card.up_y = vec4<f32>(f00.up.y, f10.up.y, f01.up.y, f11.up.y);
    card.up_z = vec4<f32>(f00.up.z, f10.up.z, f01.up.z, f11.up.z);
    return card;
}

@vertex
fn vs_foliage_impostor(
    @builtin(vertex_index) index: u32,
    @builtin(instance_index) plant_index: u32,
) -> ImpostorVaryings {
    let plant = field_plant(plant_index);
    let corner = impostor_corner(index, plant);
    let world = impostor_swayed(corner, wind.current);
    var out: ImpostorVaryings;
    out.clip_position = view.clip_from_world * vec4<f32>(world, 1.0);
    out.world_position = world;
    out.card = impostor_unturn(corner.across, corner.yaw);
    out.yaw = vec4<f32>(corner.yaw, corner.radius * corner.scale, field_draw.position_scale.y);
    out.material = field_draw.material;
    out.crossfade = field_draw.crossfade;
    out.tint = unpack4x8unorm(field_tint(plant)).rgb;
    let card = impostor_card(corner);
    out.weights = card.weights;
    out.cell = card.cell;
    out.right_x = card.right_x;
    out.right_y = card.right_y;
    out.right_z = card.right_z;
    out.up_x = card.up_x;
    out.up_y = card.up_y;
    out.up_z = card.up_z;
    return out;
}

// Where the card's point `card` falls in one view `cell` of the atlas, whose screen axes are `right` and `up`
// (`impostor_frame`), as a texture coordinate. `inside` reaches the cell's edge, so at the sampler's held level (a
// cell 10.6 texels on every atlas) a bilinear tap there reads half a texel of the neighbouring view (M6 W16d): left
// so, since each view frames the mesh's bounding sphere, whose disc meets the cell's side at its middle alone, so the
// ring a tap reaches holds next to no coverage.
fn impostor_uv(cell: vec2<f32>, card: vec3<f32>, right: vec3<f32>, up: vec3<f32>, share: f32) -> vec2<f32> {
    let inside = saturate(vec2<f32>(dot(card, right), -dot(card, up)) * 0.5 + 0.5);
    return (cell + inside) * share;
}

// A card's pixel's coverage (M6 W16e): the four views' albedo where its point `point` falls in each, `share` a view's
// share of the atlas's side, weighted by the views' nearness. The main pass and the scene prepass read it alike
// (M6 W28a), so the prepass keeps exactly the pixels the main pass keeps.
struct ImpostorCoverage {
    uv00: vec2<f32>,
    uv10: vec2<f32>,
    uv01: vec2<f32>,
    uv11: vec2<f32>,
    a00: vec4<f32>,
    a10: vec4<f32>,
    a01: vec4<f32>,
    a11: vec4<f32>,
    covered: vec4<f32>,
    coverage: f32,
}

fn impostor_coverage(point: vec3<f32>, card: ImpostorCard, share: f32) -> ImpostorCoverage {
    let base = card.cell;
    let right00 = vec3<f32>(card.right_x.x, card.right_y.x, card.right_z.x);
    let right10 = vec3<f32>(card.right_x.y, card.right_y.y, card.right_z.y);
    let right01 = vec3<f32>(card.right_x.z, card.right_y.z, card.right_z.z);
    let right11 = vec3<f32>(card.right_x.w, card.right_y.w, card.right_z.w);
    let up00 = vec3<f32>(card.up_x.x, card.up_y.x, card.up_z.x);
    let up10 = vec3<f32>(card.up_x.y, card.up_y.y, card.up_z.y);
    let up01 = vec3<f32>(card.up_x.z, card.up_y.z, card.up_z.z);
    let up11 = vec3<f32>(card.up_x.w, card.up_y.w, card.up_z.w);
    var out: ImpostorCoverage;
    out.uv00 = impostor_uv(base, point, right00, up00, share);
    out.uv10 = impostor_uv(base + vec2<f32>(1.0, 0.0), point, right10, up10, share);
    out.uv01 = impostor_uv(base + vec2<f32>(0.0, 1.0), point, right01, up01, share);
    out.uv11 = impostor_uv(base + vec2<f32>(1.0, 1.0), point, right11, up11, share);
    out.a00 = textureSample(base_color_map, material_sampler, out.uv00);
    out.a10 = textureSample(base_color_map, material_sampler, out.uv10);
    out.a01 = textureSample(base_color_map, material_sampler, out.uv01);
    out.a11 = textureSample(base_color_map, material_sampler, out.uv11);
    out.covered = card.weights * vec4<f32>(out.a00.a, out.a10.a, out.a01.a, out.a11.a);
    out.coverage = out.covered.x + out.covered.y + out.covered.z + out.covered.w;
    return out;
}

// What the four views' surfaces say at a covered pixel: each view's share of its coverage, their blended surface
// (octahedral normal, occlusion, depth) and their normal in world axes, the plant's yaw `(cos, sin)` turned back in.
// Their samples take derivatives: only in a quad that keeps a pixel (`quad_any`).
struct ImpostorSurface {
    share: vec4<f32>,
    surface: vec4<f32>,
    normal: vec3<f32>,
}

fn impostor_surface(coverage: ImpostorCoverage, yaw: vec2<f32>) -> ImpostorSurface {
    let s00 = textureSample(mask_map, material_sampler, coverage.uv00);
    let s10 = textureSample(mask_map, material_sampler, coverage.uv10);
    let s01 = textureSample(mask_map, material_sampler, coverage.uv01);
    let s11 = textureSample(mask_map, material_sampler, coverage.uv11);
    var out: ImpostorSurface;
    let share = coverage.covered / max(coverage.coverage, 1e-4);
    out.share = share;
    out.surface = share.x * s00 + share.y * s10 + share.z * s01 + share.w * s11;
    let object_normal = share.x * impostor_normal(s00.xy) + share.y * impostor_normal(s10.xy)
        + share.z * impostor_normal(s01.xy) + share.w * impostor_normal(s11.xy);
    let o = safe_normalize(object_normal);
    out.normal = vec3<f32>(yaw.x * o.x + yaw.y * o.z, o.y, yaw.x * o.z - yaw.y * o.x);
    return out;
}

// The card's pixel: its coverage from the four views' albedo, then, for a 2 × 2 quad with a pixel it keeps, their
// surfaces and the shading (M6 W16e). The bounding sphere's square leaves most of a card uncovered (its corners,
// beside the trunk, between the crown's lobes), and those quads now read four texels each, not eight, and shade
// nothing; a kept pixel's shading is the same. The views, their weights and their frames are the card's, from the
// vertex stage (M6 W16f), so every pixel only projects its point onto each view's axes. The branch is uniform per
// quad (`quad_any`, frame.wgsl), which WGSL's uniformity analysis can't prove: the filter lets the surfaces' samples
// and the light split's `fwidth` through, as their derivatives stay well defined. Every pixel it cuts leaves at the
// one exit. Testing `Equal` against the scene prepass's depth (M6 W28a), which the prepass's twin cut alike, a pixel
// another surface hides fails its depth test before it shades.
@diagnostic(off, derivative_uniformity)
@fragment
fn fs_foliage_impostor(in: ImpostorVaryings) -> @location(0) vec4<f32> {
    let card = ImpostorCard(in.weights, in.cell, in.right_x, in.right_y, in.right_z, in.up_x, in.up_y, in.up_z);
    let coverage = impostor_coverage(in.card, card, in.yaw.w);
    // Cut where the atlas covers nothing, and where a crossfade leaves the pixel to the tree's last level, at
    // its one exit.
    let kept = coverage.coverage >= IMPOSTOR_CUTOFF && field_fade_covers(in.crossfade, vec2<u32>(in.clip_position.xy));
    var shaded = vec3<f32>(0.0);
    if quad_any(kept) {
        let views = impostor_surface(coverage, in.yaw.xy);
        let share = views.share;
        let baked = share.x * coverage.a00.rgb + share.y * coverage.a10.rgb + share.z * coverage.a01.rgb
            + share.w * coverage.a11.rgb;
        let rgb = baked * in.tint;
        let surface = views.surface;
        let n = views.normal;
        let occlusion = surface.z;

        // Where the view's hit lies: off the card toward the eye by its depth, which the shadow and fog read.
        let to_card = view.position.xyz - in.world_position;
        let position = in.world_position + safe_normalize(to_card) * ((surface.w - 0.5) * 2.0 * in.yaw.z);
        let to_camera = view.position.xyz - position;
        let distance = length(to_camera);
        let v = to_camera / max(distance, 1e-6);

        // `shade_foliage`'s light split, from the atlas's albedo, normal and occlusion.
        let material = in.material;
        let shading = foliage_materials[material].shading;
        let stylization = foliage_materials[material].distance;
        var albedo = mix(rgb, vec3<f32>(dot(rgb, LUMINANCE)), stylization.z * distance_amount(distance, stylization));
        var keep = frame.shadow_tint.rgb * foliage_materials[material].shadow_tint.rgb;
        var thickness = 0.6;
        // The weather (M6 G4), from the atlas's surface normal, as `shade_foliage` takes it.
        if FOLIAGE_WEATHER != 0u {
            // The snow's patch gate on the atlas's normal, which only a kept quad reads: so asked inside the cut's
            // `quad_any(kept)`, the one quad test here not at the top level.
            let weather = foliage_weather(albedo, n, position, kept, foliage_patched(n));
            albedo = weather.albedo;
            keep = foliage_weather_shade(keep, weather);
            thickness *= 1.0 - weather.snow;
        }
        let l = frame.sun_direction.xyz;
        let n_dot_l = dot(n, l);
        let shadow = shadow_visibility(position, n);
        let x = occluded(n_dot_l, shadow * occlusion);
        let width = shading.z + shading.w * distance;
        let lit = light_step(0.0, max(width, 0.5 * fwidth(x)), x);
        let key = frame.sun_radiance.rgb * mix(keep, vec3<f32>(1.0), lit * wrapped(n_dot_l, shading.y));
        var point: FoliageVaryings;
        point.clip_position = in.clip_position;
        point.world_position = position;
        point.probe = vec4<f32>(0.0);
        var color = albedo * (key + foliage_ambient(point, n, v, albedo) * occlusion);
        if FOLIAGE_TRANSLUCENCY {
            let translucency = foliage_materials[material].translucency;
            let through = pow(saturate(dot(-l, v)), max(translucency.a, 1e-3));
            let away = saturate(0.5 - 0.5 * n_dot_l);
            color += frame.sun_radiance.rgb * translucency.rgb * (through * away * thickness * shadow);
        }
        shaded = fogged_pixel(color, position, 1.0);
    }
    if !kept {
        discard;
    }
    return vec4<f32>(shaded, 1.0);
}

// The scene prepass's varyings for an impostor (M6 W28a): the scene's, and what its cut reads, as the main pass's
// (`ImpostorVaryings`).
struct ImpostorPrepassVaryings {
    @builtin(position) @invariant clip_position: vec4<f32>,
    @location(0) card: vec3<f32>,
    @location(1) current: vec4<f32>,
    @location(2) previous: vec4<f32>,
    @location(3) @interpolate(flat) weights: vec4<f32>,
    // The plant's yaw's cosine and sine, and a view's share of the atlas's side in w.
    @location(4) @interpolate(flat) yaw: vec4<f32>,
    @location(5) @interpolate(flat) crossfade: u32,
    @location(6) @interpolate(flat) cell: vec2<f32>,
    @location(7) @interpolate(flat) right_x: vec4<f32>,
    @location(8) @interpolate(flat) right_y: vec4<f32>,
    @location(9) @interpolate(flat) right_z: vec4<f32>,
    @location(10) @interpolate(flat) up_x: vec4<f32>,
    @location(11) @interpolate(flat) up_y: vec4<f32>,
    @location(12) @interpolate(flat) up_z: vec4<f32>,
}

// `vs_foliage_impostor` for the scene prepass (M6 W28a): the same card, by the same expressions, so its depth is the
// main pass's bit for bit; its velocity from the last frame's wind on this frame's card (the card turns to the eye, so
// the camera's motion carries its turn).
@vertex
fn vs_foliage_impostor_prepass(
    @builtin(vertex_index) index: u32,
    @builtin(instance_index) plant_index: u32,
) -> ImpostorPrepassVaryings {
    let plant = field_plant(plant_index);
    let corner = impostor_corner(index, plant);
    let world = impostor_swayed(corner, wind.current);
    var out: ImpostorPrepassVaryings;
    out.clip_position = view.clip_from_world * vec4<f32>(world, 1.0);
    if SCENE_PREPASS_VELOCITY {
        let previous = impostor_swayed(corner, wind.previous);
        out.current = view.unjittered_clip_from_world * vec4<f32>(world, 1.0);
        out.previous = view.previous_clip_from_world * vec4<f32>(previous, 1.0);
    }
    out.card = impostor_unturn(corner.across, corner.yaw);
    out.yaw = vec4<f32>(corner.yaw, 0.0, field_draw.position_scale.y);
    out.crossfade = field_draw.crossfade;
    let card = impostor_card(corner);
    out.weights = card.weights;
    out.cell = card.cell;
    out.right_x = card.right_x;
    out.right_y = card.right_y;
    out.right_z = card.right_z;
    out.up_x = card.up_x;
    out.up_y = card.up_y;
    out.up_z = card.up_z;
    return out;
}

// An impostor's pixel in the scene prepass (M6 W28a): cut where the main pass cuts it (`impostor_coverage`, the same
// test), its normal the atlas's that the main pass lights with, worked out only in a quad that keeps a pixel, as
// there. So temporal AA, GTAO, the reflections' trace and the rain see far trees, and the main pass can test `Equal`.
@diagnostic(off, derivative_uniformity)
@fragment
fn fs_foliage_impostor_prepass(in: ImpostorPrepassVaryings) -> ScenePrepassTargets {
    let card = ImpostorCard(in.weights, in.cell, in.right_x, in.right_y, in.right_z, in.up_x, in.up_y, in.up_z);
    let coverage = impostor_coverage(in.card, card, in.yaw.w);
    let kept = coverage.coverage >= IMPOSTOR_CUTOFF && field_fade_covers(in.crossfade, vec2<u32>(in.clip_position.xy));
    var normal = vec3<f32>(0.0, 1.0, 0.0);
    if quad_any(kept) {
        normal = impostor_surface(coverage, in.yaw.xy).normal;
    }
    let targets = scene_prepass_targets(ScenePrepassVaryings(in.clip_position, normal, in.current, in.previous));
    if !kept {
        discard;
    }
    return targets;
}
