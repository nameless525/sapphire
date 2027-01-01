// Pass 1: environment surfaces (M1 W4, spec §5.12 "Environment"). One uber-shader for the
// world: a stylized GGX, painted rather than physical, and softer and less contrasty than the
// anime characters drawn over it, so the characters read on top (look pillar 4: soft ambient
// light and tinted shadows; world_lighting_post.md §2).
//
// Materials are the environment family (`EnvironmentParams` in materials.wgsl, bound as
// `environment_materials`). Per pixel the shader reads:
// - the base color map (albedo with painted gradients, and coverage for the alpha-tested and
//   transparent permutations);
// - the normal map, turned into world space by a frame from screen derivatives (meshes carry no
//   tangents yet), its tilt scaled by the material's normal strength;
// - the mask map: R ambient occlusion, which darkens the ambient light (its diffuse and its
//   reflection), G cavity, which darkens the ambient light and every highlight (never the key
//   light's diffuse, which would read dirty), B the specular mask, A a roughness multiplier;
// - the terminator band, a ramp across the light/shadow transition;
// - the emission map.
// The vertex color's R is ambient occlusion too, as on characters.
//
// The key light is the world's (`frame.sun_*`: the sun by day, the moon at night, as time of
// day blends them), never a character's light rig. Per pixel:
// - **The terminator.** N·L, pushed toward the deepest shadow in half-Lambert space by the cast
//   shadow (`cast_shadow`, `occluded`), passes through `smoothstep(-w, w, ·)`: 0 on the shadow
//   side, 1 on the lit side. The half-width `w` is the material's up close plus its growth per
//   meter of view distance, so far shading softens into painted masses (Blue Protocol's
//   distance-dependent shadow edges), and never less than half a pixel's change of N·L, so a
//   near-zero width is a clean two-tone step for props that should read like characters. The
//   terminator sits at N·L = 0, where cast shadows begin, so the two always meet.
// - **Wrap lighting.** The lit side falls off as wrapped Lambert, `(N·L + wrap) / (1 + wrap)`:
//   0 is Lambert's falloff, 0.3–0.5 keeps a third of the light as the surface turns away, a soft
//   painted gradient that meets the shadow side's tone at the terminator in a visible, colored
//   step instead of fading to nothing.
// - **The shadow tint.** Inside the terminator and in cast shadow the key light keeps the
//   frame's shadow tint (time of day's, `frame.shadow_tint`) times the material's, a dim
//   sky-ward color: shadows are colored, never black. The key light's diffuse is
//   `key × mix(keep, 1, lit × falloff)`, so shade and light meet without a dark seam.
// - **The terminator band.** A ramp across the transition, sampled at the terminator's value
//   (0 shadow side, 1 lit side) and blended in by the band's strength, multiplies the key
//   light's diffuse: a saturated, slightly warm band along the boundary, as anime backgrounds
//   paint it. Authored ramps end in white, so only the transition takes it.
// - **Ambient light** is the frame's sky-and-ground hemisphere (`ambient_light`, time of day's,
//   shared with the characters' GI), occluded by vertex AO, the mask's AO and its cavity. Where
//   an ambient probe grid lights the point (M1 W5, ambient.wgsl; `AMBIENT_PROBES`), the grid's
//   irradiance replaces the hemisphere, faded in over the last cell before an empty brick or the
//   grid's edge: the sky seen past the geometry around the point, relit as it changes, plus the
//   bounce of the time-of-day keys the frame blends. The tier reads it at each pixel or, on
//   Mobile-Low, at each vertex (`AMBIENT_PROBES_PER_VERTEX`, `ProbeLookup`), the triangle
//   interpolating its irradiance. Ambient occlusion then darkens it (`CAPSULE_AO`, `GTAO`): the
//   characters' bodies as capsules, and GTAO's contact-scale term, both through Jimenez's
//   multi-bounce fit by the surface's albedo; the grid's sky visibility carries occlusion beyond
//   GTAO's radius.
// - **Specular** is GGX with the roughness remapped into the material's range (WuWa keeps
//   reflective surfaces under 0.4) and each light's highlight held under the material's
//   specular clamp, a multiple of the light's radiance. Reflectance is 4% for dielectrics and
//   the albedo for metals, times the mask's specular mask, which takes the grazing reflection
//   down with it, so a masked texel is matte on every tier. The ambient hemisphere also reflects,
//   seen along the reflection vector through Karis's analytic environment BRDF, so metals and
//   glossy surfaces keep a sky-colored sheen. Where a probe grid lights the point (W5), the
//   reflection is the sky cube's prefiltered mip for the roughness where the grid's sky
//   visibility along the reflection vector sees the sky, and the grid's irradiance from that
//   direction where geometry blocks it; ambient occlusion takes it down by Lagarde's specular
//   occlusion. Per tier (`ENVIRONMENT_SPECULAR`, `EnvironmentSpecular`):
//   - full (desktop): GGX distribution, height-correlated Smith visibility, Schlick Fresnel;
//   - approximate (Mobile-High): the GGX distribution with visibility and Fresnel folded into
//     `1 / (4 · max(L·H², 0.1) · (α + 0.5))` at the reflectance (Zioma, "Optimizing PBR for
//     Mobile", SIGGRAPH 2015, as Unity's mobile pipeline ships it);
//   - off (Mobile-Low): no specular at all; metals shade as diffuse in their own color.
// - **Distance desaturation.** The albedo loses saturation (toward its own luminance) from the
//   material's start distance to its end, by its desaturation amount, eased: distant surfaces
//   read as painted color masses while the frame's light keeps its time of day hue. Emission
//   keeps its color.
// - **Emission** (color × map) adds HDR light unaffected by lighting, so it blooms. Time of day
//   decides how much of it shows (`frame.emission_scale`, M1 W1's keyed emission), but for the
//   share the material keeps steady at every hour (its block's `emission.a`): lanterns and lit
//   windows rest pale by day and glow at night under one exposure, while a sign that glows by
//   day too keeps its light.
// - **Fog** (M1 W3) covers the final color, lit and emitting, as it does every world pass's
//   (`fogged_pixel` in frame.wgsl): distance and height fog colored by the sky's horizon.
//
// Local lights (M1 R5) come from the same lists the anime character shader walks (the pixel's
// cluster on desktop, its instance's list on mobile; `light_list`). Each lights the diffuse
// through the same terminator (its edge at least a pixel's change of its own N·L) and wrapped
// falloff, without a shadow tint (local lights keep nothing in shadow), and adds its own
// highlight. Their sum isn't held under a ceiling as characters' is: the world takes light as
// it comes, and a lamp's pool may outshine its surroundings.
//
// Coordinates follow the frame's conventions (frame.wgsl): lighting is linear HDR, and Lambert
// carries no 1/π (a unit key light on a surface facing it gives its albedo), so the specular
// lobes carry the matching π.
//
// Static permutations are pipeline-overridable constants (`pipelines::SurfaceVariant`):
// alpha-tested materials discard below their cutoff (at the one exit, whole quads before the
// lighting: docs/conventions.md), transparent ones write their coverage for blending, and the
// tier picks the specular model. The environment draws no outline hulls in M1: its edges are
// the spec's screen-space edge pass (a desktop option, later); props that should read like
// characters use the anime character family.
//
// Wet surfaces (M5 L4) take the frame's weather (`frame.weather`: x wetness, y how far puddles
// have filled) before any light is computed, in three parts an author tells apart. They change the
// surface the lighting reads, never how the lighting responds to it: the terminator, its band, the
// wrap and the shadow tint shade a wet surface as a dry one, so a wet street stays painted.
// - **Darkening by porosity.** A porous surface soaks water up and goes darker and richer in color:
//   its albedo's color is pushed away from its luminance and the whole scaled down, by the same
//   share for a light surface and a dark one, by its porosity times the water on it
//   (`wet_albedo`), so a lamp's pool on wet paving still reads as lit. Porosity
//   is the material's (`EnvironmentMaterial::porosity`), or, left out, the surface's own: a rough
//   dielectric is porous, a smooth one or a metal isn't (`derived_porosity`).
// - **Gloss.** A film of water lowers the roughness toward a wet film's (less on a porous surface,
//   which drinks some of it), takes the reflectance to at least water's, and lifts the material's
//   specular clamp toward a wet ceiling, so the surface picks up its reflection (the probe's, L3)
//   and the lights' highlights as flat-topped, painted glints rather than physical ones.
// - **Puddles.** Where water stands the surface goes flat (its normal map's tilt goes) and as
//   smooth as water, mirroring its probe and the sky at a stylized reflectance above water's
//   (`PUDDLE_F0`), so it reads at the angles a camera sees the ground from. Where puddles lie is a
//   world-space mask, stable as the camera moves and the same for every material: two octaves of
//   value noise over the ground's plane, filled from its high values down until the share of the
//   ground under water is the frame's `puddles` times the material's share (`EnvironmentMaterial::puddles`) times how flat and upward-facing the surface
//   is. The edge is one pixel wide at any distance (by the mask's own screen derivative), and where
//   the mask changes faster than a pixel can show it fades to the share it fills, so far puddles
//   neither shimmer nor swim (`puddle_cover`).
// Rain on them (M6 W7, `sapphire_render::rain_surfaces`):
// - **The shelter.** The map of the highest occluder over the ground (M6 W6, `shelter_map` at the frame's
//   `shelter` place) multiplies the wetness, the puddles and with them the rings, read a little off the
//   surface along its face and filtered across its four nearest texels (`surface_exposure`): a floor under a
//   roof stays dry under full wetness, a wall under an eave too, a roof's own top doesn't.
// - **Rings** in puddles while rain falls: the ring include's (rings.wgsl, which water shares) slopes tilt
//   the puddle's normal, fading where a pixel is wider than their waves (`ring_fade`).
// - **Streaks** down walls while rain falls: wet tracks in columns along the wall with drips running down
//   them, by the wall's facing, world position and time (`wall_streak`), raising the film where they run.
// All of it is in the pipelines built for a wet frame (`WET_SURFACES`), which the renderer swaps in
// while the frame's weather is wet. A dry frame draws through pipelines built without it, the shader
// as it was before weather, and so draws exactly as before: a uniform branch alone moved some of
// Metal's pixels by up to 13 code values through fast math. Where the shelter leaves a surface no water,
// a wet pipeline keeps its dry albedo and normal as they were. Mobile-Low, with no specular, darkens
// only: no gloss, no puddles (it has no probe to reflect), no rings and no streaks; the shelter still dries
// what's under a roof.
// The weather's cover over them (M6 V5, `sapphire_render::cover_surfaces`, cover.wgsl's functions): snow on what
// faces up past 0.55, sand past 0.75 and frost on every face but the undersides, each by the frame's share, in
// world-space patches as snow and sand come in, and none under the shelter; flat cover colors, snow flattening
// the normal map and taking a cool shade, and a covered metal shedding its sheen; sparse flat-topped glints in snow
// and frost where a facet turns the key light toward the camera, on the tiers with them (`COVER_GLINTS`).
// Bodies press trenches into the snow (M6 V8b, trench.wgsl's functions) on the tiers with a press
// (`COVER_TRENCHES`).
// All of it is in the pipelines built for a frame with a cover (`COVER_SURFACES`), which the renderer swaps in while
// the frame's snow, sand or frost is above 0, so a bare frame, dry or wet, draws exactly as before.
// Ice (M6 V6, `sapphire_render::ice_surfaces`, ice.wgsl's functions): a frozen body's sheet, its cooked water mesh
// drawn through `vs_ice` (and `vs_ice_equal`, its `Equal` twin's) in the pipelines built with `ICE_SURFACES`, with
// the ice material the renderer makes from its water's. The sheet is the material's lighting over ice.wgsl's albedo: a pale glossy top in cloudy and clear
// patches over parallax layers of cracks and bubbles (`ICE_LAYERS` of them by tier), the key light's highlight held
// under the material's clamp, glints on the top at the tier's strength, and a dark underside from below. GTAO
// darkens it as any surface, since the scene prepass's depth over it is its own (`vs_ice_prepass`); on the tiers
// that list lights by instance it takes no local light (it has no instance). No other pipeline is built with it, so
// nothing else draws differently.
//
// Screen-space reflections (M6 W10, `sapphire_render::screen_reflections`) on the desktops: in the wet pipelines
// of a renderer that traces them (`SCREEN_REFLECTIONS`), the ambient reflection takes the frame's traced
// reflection over the probe's, the box-corrected probe's or the sky's, by the trace's confidence (0 for a miss or
// a ray that left the screen, faded toward the screen's edges) and by the surface's own roughness
// (`screen_reflection_over`, reflections.wgsl), so a puddle mirrors what stands in it, characters among them, and
// a film shows it where it is smooth enough. The read moves by the shading normal's tilt from the mesh's, so the
// rings and a film's normal map waver the traced reflection as they do the probe's. Everything the trace can't
// see keeps the reflection it had. The dry pipelines never read it: only a wet frame's surfaces ask (stylized
// metals read their probe, m6-plan W10).

// The specular models, by tier (`EnvironmentSpecular`).
const ENVIRONMENT_SPECULAR_OFF: u32 = 0u;
const ENVIRONMENT_SPECULAR_APPROXIMATE: u32 = 1u;
const ENVIRONMENT_SPECULAR_FULL: u32 = 2u;

const PI: f32 = 3.14159265358979;
// Dielectrics' reflectance at normal incidence (glTF's 4%).
const DIELECTRIC_F0: f32 = 0.04;
// The smoothest a surface gets, so GGX's peak stays finite (Filament's floor at full precision).
const MIN_ROUGHNESS: f32 = 0.045;

// Wet surfaces (M5 L4; see the top of this file).
// Water's reflectance at normal incidence: a film's.
const WATER_F0: f32 = 0.02;
// A puddle's, stylized: water's 2% shows a reflection only at grazing angles, where a third-person
// camera sees the ground at 30 to 60 degrees, and the reference games' puddles read as mirrors.
const PUDDLE_F0: f32 = 0.12;
// The roughness a film of water lowers a surface toward, and a puddle's.
const WET_FILM_ROUGHNESS: f32 = 0.15;
const PUDDLE_ROUGHNESS: f32 = 0.06;
// How much of the film a fully porous surface drinks, so it glosses less.
const WET_FILM_SOAKED: f32 = 0.3;
// The specular clamp a film lifts the material's toward, as a multiple of the light's radiance.
const WET_SPECULAR_CLAMP: f32 = 0.4;
// A soaked, fully porous albedo: its color `1 + WET_SATURATION` times as far from its luminance,
// then scaled by `1 - WET_DARKENING`.
const WET_SATURATION: f32 = 0.3;
const WET_DARKENING: f32 = 0.4;
// The puddle mask's two octaves' cell sizes, metres, and their weights.
const PUDDLE_CELL: f32 = 2.5;
const PUDDLE_DETAIL_CELL: f32 = 1.1;
const PUDDLE_DETAIL: f32 = 0.35;
// The upward facing (the geometric normal's y) over which puddles come in: flat ground holds them,
// a ramp holds fewer, a slope none.
const PUDDLE_FACING: vec2<f32> = vec2<f32>(0.95, 0.99);
// The pixel footprint, meters, up to which a face with no puddle to fill takes no puddle mask (M6 V5c). With nothing
// to fill, `puddle_cover`'s threshold is 1.02, above any level the mask reaches, so a puddle stands only where the
// level changes by more than 0.04 across the pixel. Its octaves change it by at most 1.5 × (0.65 / PUDDLE_CELL +
// 0.35 / PUDDLE_DETAIL_CELL) a meter along each axis, 0.87, so across a pixel by at most 2√2 × 0.87 = 2.45 times
// its footprint: under 0.04 up to 0.0163 m, and this is a quarter under it (the environment's tests hold it there).
const PUDDLE_DRY_FOOTPRINT: f32 = 0.012;
// How far off the surface, along its face, the shelter is read, meters: past a roof's own top and a wall's
// face, so neither shelters itself.
const SHELTER_REACH: f32 = 0.25;
// Wall streaks: their columns' spacing along the wall, a track's half width, the drips' spacing down it and
// their speed, meters (a second), and the upward facing (the geometric normal's |y|) over which they fade.
const STREAK_SPACING: f32 = 0.11;
const STREAK_HALF_WIDTH: f32 = 0.01;
const STREAK_DRIPS: f32 = 0.9;
const STREAK_SPEED: f32 = 0.7;
const STREAK_FACING: vec2<f32> = vec2<f32>(0.3, 0.6);
// How wet a track is between its drips.
const STREAK_TRACK: f32 = 0.45;

// Static permutation bits and the tier's specular model (`pipelines::SurfaceVariant`,
// `environment::EnvironmentSpecular`), set per pipeline.
override PERMUTATION_ALPHA_TEST: bool = false;
override PERMUTATION_TRANSPARENT: bool = false;
override ENVIRONMENT_SPECULAR: u32 = 2u;
// Wet surfaces (M5 L4, `environment::WET_CONSTANT`): set in the pipelines a wet frame draws through.
override WET_SURFACES: bool = false;
// The weather's cover (M6 V5, `cover_surfaces::COVER_CONSTANT`): set in the pipelines a frame with snow, sand or
// frost draws through; and its glints, in those of a tier with them (`cover_surfaces::GLINTS_CONSTANT`).
override COVER_SURFACES: bool = false;
override COVER_GLINTS: bool = false;
// Ice (M6 V6, `ice_surfaces::ICE_CONSTANT`): set in the ice's pipelines alone, which draw a frozen body's sheet
// through `vs_ice`; and how many parallax layers lie under its top, by tier (`ice_surfaces::LAYERS_CONSTANT`).
override ICE_SURFACES: bool = false;
override ICE_LAYERS: u32 = 0u;
// The ambient terms beyond the hemisphere (M1 W5, `ambient::override_constant`): a probe grid,
// set while the renderer has one, read per vertex rather than per pixel on the tiers that say so
// (`ProbeLookup`), and the tier's capsule AO and GTAO. Pipelines without them compile to the
// shader as it was before them.
override AMBIENT_PROBES: bool = false;
override AMBIENT_PROBES_PER_VERTEX: bool = false;
override CAPSULE_AO: bool = false;
override GTAO: bool = false;
// Screen-space reflections (M6 W10, `screen_reflections::override_constant::READ`): set in the wet pipelines of
// a renderer that traces them.
override SCREEN_REFLECTIONS: bool = false;

// The frame's light lists: a list per cluster or per instance slot (see lights.wgsl).
@group(0) @binding(2) var<storage, read> light_lists: array<u32>;
// The shelter map about the camera (M6 W6, `rain_surfaces::SHELTER_BINDING`; frame.wgsl's `shelter_height`),
// which only the wet surfaces read: the renderer's 1 x 1 open map while none is laid.
@group(0) @binding(23) var shelter_map: texture_2d<u32>;
// The environment family's blocks, by the draw record's material slot (the scene group of the
// environment pipelines; frame.wgsl's `materials` is the anime character family's).
@group(2) @binding(1) var<storage, read> environment_materials: array<EnvironmentParams>;

// The environment family's group 3 (`EnvironmentMaterial::TEXTURE_SLOTS`): slot `i` at binding
// `i`, each unbound one a white 1×1 fallback.
@group(3) @binding(0) var base_color_map: texture_2d<f32>;
@group(3) @binding(1) var normal_map: texture_2d<f32>;
@group(3) @binding(2) var mask_map: texture_2d<f32>;
@group(3) @binding(3) var terminator_band_map: texture_2d<f32>;
@group(3) @binding(4) var emission_map: texture_2d<f32>;
@group(3) @binding(8) var material_sampler: sampler;
@group(3) @binding(9) var ramp_sampler: sampler;

struct EnvironmentVaryings {
    // Invariant, so the scene prepass (prepass.wgsl) computes the same depth.
    @builtin(position) @invariant clip_position: vec4<f32>,
    @location(0) world_position: vec3<f32>,
    @location(1) world_normal: vec3<f32>,
    // The material textures' coordinates.
    @location(2) uv: vec2<f32>,
    // The vertex color's ambient occlusion.
    @location(3) occlusion: f32,
    @location(4) @interpolate(flat) material: u32,
    // The instance's slot: its light list on the per-object path. With `INSTANCE_UNFADING` over it in the alpha-tested
    // pipelines, for an instance that never fades near the eye.
    @location(5) @interpolate(flat) instance: u32,
    // With the grid read per vertex: its irradiance along the vertex's normal (rgb) and how much
    // it speaks for the vertex (a). Zero otherwise.
    @location(6) probe: vec4<f32>,
}

// The bit over an instance's slot that says it never fades near the eye: a slot is far below it.
const INSTANCE_UNFADING: u32 = 0x80000000u;

@vertex
fn vs_environment(packed: PackedVertex, draw: DrawRecord) -> EnvironmentVaryings {
    let vertex = decode_vertex(packed, draw);
    let instance = instances[draw.instance];
    let world_position = instance.world_from_object * vec4<f32>(vertex.position, 1.0);
    var out: EnvironmentVaryings;
    out.clip_position = view.clip_from_world * world_position;
    out.world_position = world_position.xyz;
    out.world_normal = instance.normal_from_object * vertex.normal;
    out.uv = vertex.uv;
    out.occlusion = vertex.color.r;
    out.material = draw.material;
    out.instance = draw.instance;
    if PERMUTATION_ALPHA_TEST {
        out.instance |= select(0u, INSTANCE_UNFADING, instance.unfading != 0u);
    }
    if AMBIENT_PROBES && AMBIENT_PROBES_PER_VERTEX {
        let normal = safe_normalize(out.world_normal);
        let view_dir = safe_normalize(view.position.xyz - out.world_position);
        let grid = grid_lookup(out.world_position, normal, view_dir);
        out.probe = vec4<f32>(grid_irradiance(grid, normal), grid.weight);
    }
    return out;
}

// A frozen body's sheet (M6 V6, the ice's pipelines alone): its cooked water mesh, in world space already and facing
// up, a vertex a position and its UV; `instance_index` is the slot of the ice material the renderer made from the
// body's water material, which the draw passes as its first instance. It has no instance of its own.
struct IceVertex {
    @location(0) position: vec3<f32>,
    @location(1) uv: vec2<f32>,
}

@vertex
fn vs_ice(vertex: IceVertex, @builtin(instance_index) material: u32) -> EnvironmentVaryings {
    return ice_varyings(vertex, material);
}

// The same, for the `Equal` twin (M6 F5) a main pass that loads the scene prepass's depth draws the ice through.
@vertex
fn vs_ice_equal(vertex: IceVertex, @builtin(instance_index) material: u32) -> EnvironmentVaryings {
    return ice_varyings(vertex, material);
}

fn ice_varyings(vertex: IceVertex, material: u32) -> EnvironmentVaryings {
    var out: EnvironmentVaryings;
    out.clip_position = view.clip_from_world * vec4<f32>(vertex.position, 1.0);
    out.world_position = vertex.position;
    out.world_normal = vec3<f32>(0.0, 1.0, 0.0);
    out.uv = vertex.uv;
    out.occlusion = 1.0;
    out.material = material;
    out.instance = 0u;
    if AMBIENT_PROBES && AMBIENT_PROBES_PER_VERTEX {
        let view_dir = safe_normalize(view.position.xyz - out.world_position);
        let grid = grid_lookup(out.world_position, out.world_normal, view_dir);
        out.probe = vec4<f32>(grid_irradiance(grid, out.world_normal), grid.weight);
    }
    return out;
}

// The ice's scene prepass (M6 V6), its last draw: its depth, computed as `vs_ice` computes it, an up normal, the
// camera's motion over a sheet that doesn't move and an outline mask of 0, so temporal AA, depth of field and GTAO
// read the ice, not the bed under it.
@vertex
fn vs_ice_prepass(@location(0) position: vec3<f32>) -> ScenePrepassVaryings {
    var out: ScenePrepassVaryings;
    out.clip_position = view.clip_from_world * vec4<f32>(position, 1.0);
    out.world_normal = vec3<f32>(0.0, 1.0, 0.0);
    if SCENE_PREPASS_VELOCITY {
        out.current = view.unjittered_clip_from_world * vec4<f32>(position, 1.0);
        out.previous = view.previous_clip_from_world * vec4<f32>(position, 1.0);
    }
    return out;
}

@fragment
fn fs_ice_prepass(in: ScenePrepassVaryings) -> ScenePrepassTargets {
    return scene_prepass_targets(in);
}

// The environment's alpha-tested surfaces in the scene prepass (M6 Z3; `pipelines::Piece::EnvironmentPrepass`):
// the scene prepass's targets where the main pass keeps the pixel, cut by `fs_environment`'s alpha test, so what
// reads the prepass's depth sees through their holes: the water and the fog cards where they refract and test that
// depth, temporal AA, GTAO, the froxels and the beams. Before it they drew through the plain scene prepass, uncut.
// A pipeline of its own on the family's layout (its blocks and its base color map), built at warm-up where a load
// declares such a material and else on its first use.
struct EnvironmentPrepassVaryings {
    @builtin(position) @invariant clip_position: vec4<f32>,
    @location(0) world_normal: vec3<f32>,
    @location(1) current: vec4<f32>,
    @location(2) previous: vec4<f32>,
    @location(3) uv: vec2<f32>,
    @location(4) @interpolate(flat) material: u32,
    @location(5) world_position: vec3<f32>,
    @location(6) @interpolate(flat) unfading: u32,
}

// Whether the cut prepass asks for traced reflections as the plain one does (prepass.wgsl's `REFLECTION_ASK`, the same
// constant): set on a renderer that traces them.
override REFLECTION_ASK: bool = false;

@vertex
fn vs_environment_prepass(
    @location(0) position: vec4<f32>,
    @location(1) normal: vec2<f32>,
    @location(3) uv: vec2<f32>,
    @location(10) previous_position: vec4<f32>,
    draw: DrawRecord,
) -> EnvironmentPrepassVaryings {
    let instance = instances[draw.instance];
    let world_position = instance.world_from_object * vec4<f32>(object_position(position, draw), 1.0);
    var out: EnvironmentPrepassVaryings;
    out.clip_position = view.clip_from_world * world_position;
    if SCENE_PREPASS_VELOCITY {
        let previous_world =
            instance.previous_world_from_object * vec4<f32>(object_position(previous_position, draw), 1.0);
        out.current = view.unjittered_clip_from_world * world_position;
        out.previous = view.previous_clip_from_world * previous_world;
    }
    out.world_normal = instance.normal_from_object * oct_decode(normal);
    out.uv = draw.uv_transform.xy + draw.uv_transform.zw * uv;
    out.material = draw.material;
    out.world_position = world_position.xyz;
    out.unfading = instance.unfading;
    return out;
}

// The targets where `fs_environment` keeps the pixel: the base color's alpha × its map's at the cutoff, read as the
// main pass reads them, and the near fade leaves it in. One exit.
@fragment
fn fs_environment_prepass(in: EnvironmentPrepassVaryings) -> ScenePrepassTargets {
    let material = in.material;
    let modes = environment_materials[material].modes;
    let uv = MaterialUv(in.uv, dpdx(in.uv), dpdy(in.uv));
    let swizzles = environment_materials[material].swizzles;
    var alpha = environment_materials[material].base_color.a;
    if material_has_texture(modes, ENVIRONMENT_BASE_COLOR) {
        alpha *= sample_material(base_color_map, swizzles, ENVIRONMENT_BASE_COLOR, uv).a;
    }
    let surface = ScenePrepassVaryings(in.clip_position, in.world_normal, in.current, in.previous);
    var targets = scene_prepass_targets(surface);
    if REFLECTION_ASK {
        targets.outline.y = reflection_ask(safe_normalize(in.world_normal));
    }
    let fade = solid_fade(in.clip_position, in.world_position, dpdx(in.world_position), dpdy(in.world_position));
    let faded = in.unfading == 0u && near_faded_out(fade, in.clip_position.xy);
    if faded || alpha < environment_materials[material].shaping.z {
        discard;
    }
    return targets;
}

// Everything the lighting stages need about one shaded point.
struct EnvironmentSurface {
    // What diffuse light multiplies: the albedo, less what metals reflect instead.
    diffuse: vec3<f32>,
    // Reflectance at normal incidence, times the specular mask.
    f0: vec3<f32>,
    normal: vec3<f32>,
    // Unit vector toward the camera.
    view_dir: vec3<f32>,
    // Perceptual roughness, remapped into the material's range.
    roughness: f32,
    // What the ambient light keeps: vertex AO × the mask's AO.
    occlusion: f32,
    // The mask's cavity, which the ambient light and every highlight keep.
    cavity: f32,
    // The lit side's wrapped falloff.
    wrap: f32,
    // The terminator's half-width at the point's distance, in N·L.
    terminator: f32,
    // The most specular light per light, as a multiple of its radiance.
    specular_clamp: f32,
}

// Texture slot `slot` at `uv`, through the slot's swizzle (`swizzles` from the block).
fn sample_material(map: texture_2d<f32>, swizzles: vec4<u32>, slot: u32, uv: MaterialUv) -> vec4<f32> {
    let sampled = material_sample(map, material_sampler, uv);
    return material_swizzle(sampled, swizzles, slot);
}

// The world key light (the sun or the moon) reaching the point past cast shadows: 1 lit, 0
// shadowed, in between in a penumbra. It scales the terminator's input as ambient occlusion
// scales the characters' light split (`occluded`), so a cast shadow pushes the point onto the
// shadow side of the same terminator: the same remap, its width growing with distance, the same
// tinted keep, and no specular highlight. Shadows (R4, frame.wgsl's `shadow_visibility`): the
// environment receives every caster in the key light's cascades, which hold the environment's,
// and every character's own shadow (its map on desktop, its capsule on phones), sampled at the
// varyings' world position, offset along `world_normal` against acne. 1 with shadows off.
fn cast_shadow(in: EnvironmentVaryings) -> f32 {
    return shadow_visibility(in.world_position, safe_normalize(in.world_normal));
}

// GGX's normal distribution for `alpha2` (roughness⁴).
fn ggx_distribution(n_dot_h: f32, alpha2: f32) -> f32 {
    let d = n_dot_h * n_dot_h * (alpha2 - 1.0) + 1.0;
    return alpha2 / (PI * d * d);
}

// Height-correlated Smith-GGX visibility, the masking term over 4 N·L N·V (Heitz 2014, as
// Filament writes it).
fn smith_ggx_visibility(n_dot_v: f32, n_dot_l: f32, alpha2: f32) -> f32 {
    let view = n_dot_l * sqrt(n_dot_v * n_dot_v * (1.0 - alpha2) + alpha2);
    let light = n_dot_v * sqrt(n_dot_l * n_dot_l * (1.0 - alpha2) + alpha2);
    return 0.5 / max(view + light, 1e-6);
}

// The reflectance at grazing angles: 1, except where the specular mask takes the reflectance
// below about 2% (no real material reflects less), which it then takes down with it, so a masked
// texel reflects nothing at any angle on every tier (Filament's specular occlusion from f0).
fn grazing_reflectance(f0: vec3<f32>) -> f32 {
    return saturate(dot(f0, vec3<f32>(50.0 * 0.33)));
}

fn fresnel_schlick(f0: vec3<f32>, l_dot_h: f32) -> vec3<f32> {
    let f = pow(1.0 - l_dot_h, 5.0);
    return f0 + (vec3<f32>(grazing_reflectance(f0)) - f0) * f;
}

// The specular light a light toward the unit vector `l` reflects toward the camera, per unit of
// its radiance, held under the material's clamp: the tier's GGX (see the top of this file) × π
// × N·L. Zero with specular off.
fn specular(surface: EnvironmentSurface, l: vec3<f32>, n_dot_l: f32) -> vec3<f32> {
    if ENVIRONMENT_SPECULAR == ENVIRONMENT_SPECULAR_OFF {
        return vec3<f32>(0.0);
    }
    let h = safe_normalize(l + surface.view_dir);
    let n_dot_h = saturate(dot(surface.normal, h));
    let l_dot_h = saturate(dot(l, h));
    let alpha = surface.roughness * surface.roughness;
    let alpha2 = alpha * alpha;
    var reflected: vec3<f32>;
    if ENVIRONMENT_SPECULAR == ENVIRONMENT_SPECULAR_FULL {
        let n_dot_v = max(dot(surface.normal, surface.view_dir), 1e-4);
        let visibility = smith_ggx_visibility(n_dot_v, saturate(n_dot_l), alpha2);
        let fresnel = fresnel_schlick(surface.f0, l_dot_h);
        reflected = PI * ggx_distribution(n_dot_h, alpha2) * visibility * fresnel;
    } else {
        let folded = 1.0 / (4.0 * max(l_dot_h * l_dot_h, 0.1) * (alpha + 0.5));
        reflected = surface.f0 * (PI * ggx_distribution(n_dot_h, alpha2) * folded);
    }
    return min(reflected * saturate(n_dot_l), vec3<f32>(surface.specular_clamp)) * surface.cavity;
}

// What the ambient light at a point is made of beyond the frame's hemisphere (M1 W5), read once
// per pixel: the probe grid there, and what ambient occlusion leaves of the light.
struct EnvironmentAmbient {
    grid: GridSample,
    // Capsule AO × GTAO's visibility.
    visibility: f32,
}

// The ambient light reflected toward the camera: the hemisphere, or where a probe grid lights
// the point (read per pixel) the sky's prefiltered reflection past the geometry the grid sees
// (see the top of this file), and where a reflection probe reaches the point its cube in place of
// either (M5 L3, `reflections.wgsl`, read at `position`, world space), through Karis's analytic
// fit of the split-sum environment BRDF ("Physically Based Shading on Mobile", 2014). Zero with
// specular off.
// With `SCREEN_REFLECTIONS`, the frame's trace at the pixel `pixel` (frame coordinates), moved by the shading
// normal's tilt from the mesh's `geometric`, takes the place of either by its confidence and the surface's
// roughness (M6 W10).
fn ambient_specular(
    surface: EnvironmentSurface,
    sources: EnvironmentAmbient,
    position: vec3<f32>,
    pixel: vec2<f32>,
    geometric: vec3<f32>,
) -> vec3<f32> {
    if ENVIRONMENT_SPECULAR == ENVIRONMENT_SPECULAR_OFF {
        return vec3<f32>(0.0);
    }
    let n_dot_v = saturate(dot(surface.normal, surface.view_dir));
    let c0 = vec4<f32>(-1.0, -0.0275, -0.572, 0.022);
    let c1 = vec4<f32>(1.0, 0.0425, 1.04, -0.04);
    let r = surface.roughness * c0 + c1;
    let a004 = min(r.x * r.x, exp2(-9.28 * n_dot_v)) * r.x + r.y;
    let scale_bias = vec2<f32>(-1.04, 1.04) * a004 + r.zw;
    let reflected = reflect(-surface.view_dir, surface.normal);
    // The fit's bias dips just under 0 for rough surfaces that reflect nothing.
    let brdf = max(surface.f0 * scale_bias.x + scale_bias.y * grazing_reflectance(surface.f0), vec3<f32>(0.0));
    var light = ambient_light(reflected);
    if AMBIENT_PROBES && !AMBIENT_PROBES_PER_VERTEX {
        let mip = surface.roughness * ambient.atlas_texel.w;
        let sky = textureSampleLevel(reflection_cube, ambient_sampler, reflected, mip).rgb;
        let open = grid_sky_visibility(sources.grid, reflected);
        let probed = mix(grid_irradiance(sources.grid, reflected), sky, open);
        light = mix(light, probed, sources.grid.weight);
    }
    if REFLECTION_PROBES != 0u {
        light = environment_reflection(position, reflected, surface.roughness, light);
    }
    if SCREEN_REFLECTIONS {
        light = screen_reflection_over(light, pixel, surface.normal, geometric, surface.roughness);
    }
    var specular_light = light * brdf * surface.occlusion * surface.cavity;
    if CAPSULE_AO || GTAO {
        specular_light *= specular_occlusion(n_dot_v, sources.visibility, surface.roughness);
    }
    return specular_light;
}

// The ambient light's sources at the point (`EnvironmentAmbient`): the grid where
// `AMBIENT_PROBES` reads it per pixel, capsule AO and GTAO where on, each skipped without its
// constant.
fn environment_ambient(in: EnvironmentVaryings, surface: EnvironmentSurface) -> EnvironmentAmbient {
    var sources: EnvironmentAmbient;
    sources.visibility = 1.0;
    if AMBIENT_PROBES && !AMBIENT_PROBES_PER_VERTEX {
        sources.grid = grid_lookup(in.world_position, surface.normal, surface.view_dir);
    }
    if CAPSULE_AO {
        sources.visibility *= capsule_occlusion(in.world_position, surface.normal);
    }
    // Transparent surfaces write no prepass depth, so GTAO measured what lies behind them; they
    // take capsule AO alone.
    if GTAO && !PERMUTATION_TRANSPARENT {
        let view_depth = -(view.view_from_world * vec4<f32>(in.world_position, 1.0)).z;
        sources.visibility *= gtao_visibility(in.clip_position.xy, view_depth);
    }
    return sources;
}

// Screen-space derivatives of the shading point, taken once per pixel in uniform control flow:
// the local-light loop runs a different number of times per pixel, where `fwidth` is undefined.
struct EnvironmentDerivatives {
    normal_dx: vec3<f32>,
    normal_dy: vec3<f32>,
    position_dx: vec3<f32>,
    position_dy: vec3<f32>,
}

// Every listed local light: the diffuse through the terminator and the wrapped falloff, and the
// highlight (see the top of this file). A spot that casts a shadow (M5 L16) takes its tile's
// visibility into its terminator, by the surface's geometric normal `geometric` (any length).
fn local_lighting(
    surface: EnvironmentSurface,
    list: u32,
    position: vec3<f32>,
    geometric: vec3<f32>,
    derivatives: EnvironmentDerivatives,
) -> vec3<f32> {
    let base = list * frame.lights.z;
    // Guards keep a list from reading past what was written this frame.
    let count = min(light_lists[base], frame.lights.w);
    var diffuse = vec3<f32>(0.0);
    var specular_light = vec3<f32>(0.0);
    for (var i = 0u; i < count; i++) {
        let index = (light_lists[base + 1u + i / 2u] >> ((i & 1u) * 16u)) & 0xffffu;
        if index >= frame.lights.x {
            continue;
        }
        var light = lights[index];
        let to_light = light.position.xyz - position;
        let distance_squared = dot(to_light, to_light);
        let window = light_window(distance_squared, light.radiance.w);
        if window <= 0.0 {
            continue;
        }
        let distance = max(sqrt(distance_squared), 1e-4);
        let l = to_light / distance;
        let radiance = light.radiance.rgb * (window * light_cone(light, l));
        let n_dot_l = dot(surface.normal, l);
        // The exact first-order change of N·L across the pixel, d(N·L) = dN·L + N·dL, where
        // dL = ((L·dP) L − dP) / distance, so the edge is at least a pixel wide.
        let dx = dot(derivatives.normal_dx, l)
            + (n_dot_l * dot(l, derivatives.position_dx) - dot(surface.normal, derivatives.position_dx)) / distance;
        let dy = dot(derivatives.normal_dy, l)
            + (n_dot_l * dot(l, derivatives.position_dy) - dot(surface.normal, derivatives.position_dy)) / distance;
        var lit = light_step(0.0, max(surface.terminator, 0.5 * (abs(dx) + abs(dy))), n_dot_l);
        if SPOT_SHADOWS {
            if light.cone.z > 0.0 {
                lit *= spot_visibility(u32(light.cone.z) - 1u, position, safe_normalize(geometric), l, distance);
            }
        }
        diffuse += radiance * (lit * wrapped(n_dot_l, surface.wrap));
        specular_light += radiance * specular(surface, l, n_dot_l) * lit;
    }
    return surface.diffuse * diffuse + specular_light;
}

// What the weather does to one surface (M5 L4; see the top of this file).
struct WetSurface {
    // How much water lies on it: the frame's wetness, and all of it in a puddle or a streak.
    film: f32,
    // How far it darkens: its porosity × the film.
    soak: f32,
    // How much of a puddle stands here, 0 to 1.
    puddle: f32,
    // How far the film glosses it: the frame's wetness and its streaks, past the shelter (M6 W7).
    gloss: f32,
    // How open to the sky it is (M6 W7, `surface_exposure`), which the cover reads too (M6 V5b).
    exposure: f32,
    // How porous it is, the soak's share of the film.
    porosity: f32,
    // The share of the ground the puddle mask fills here: the frame's puddles, the material's share and the facing.
    fill: f32,
    // Whether its puddle can be over 0 (M6 V5c): open to the sky, with a puddle to fill or a footprint past
    // PUDDLE_DRY_FOOTPRINT. Where it can't, `puddle_cover` comes to 0 to the bit, so the mask isn't taken.
    pools: bool,
}

// How open to the sky a surface at `position` facing `facing` (its geometric normal) is (M6 W7): 1 open, 0
// under an occluder, read SHELTER_REACH off its face (frame.wgsl's `shelter_open`).
fn surface_exposure(position: vec3<f32>, facing: vec3<f32>) -> f32 {
    return shelter_open(shelter_map, frame.shelter, position + facing * SHELTER_REACH);
}

// How much water runs down a wall at `position` facing `facing` (its geometric normal) at `time` (M6 W7): wet
// tracks in columns along the wall, each with drips running down it, about a column in two left dry, 0 to 1.
// A pixel `footprint` meters wide keeps a track's share of itself, so far walls neither shimmer nor stripe.
fn wall_streak(position: vec3<f32>, facing: vec3<f32>, footprint: f32, time: f32) -> f32 {
    let wall = 1.0 - smoothstep(STREAK_FACING.x, STREAK_FACING.y, abs(facing.y));
    let u = dot(position.xz, wall_way(facing.xz)) / STREAK_SPACING;
    let column = floor(u);
    let salt = vec2<i32>(i32(column), 0x5f3);
    let kept = puddle_hash(salt);
    let centre = 0.2 + 0.6 * puddle_hash(salt + vec2<i32>(0, 1));
    let half_width = STREAK_HALF_WIDTH * (0.6 + 0.8 * puddle_hash(salt + vec2<i32>(0, 2)));
    let blur = max(half_width, footprint);
    let across = abs(u - column - centre) * STREAK_SPACING;
    let track = saturate(1.0 - across / blur) * (half_width / blur);
    // Drips run down the track: each one's head bright, its tail fading up the wall behind it.
    // Each track's drips pass a point a whole number of times an hour, so the shaders' clock wraps unseen.
    let speed = STREAK_SPEED * (0.7 + 0.6 * puddle_hash(salt + vec2<i32>(0, 3)));
    let rate = round(3600.0 * speed / STREAK_DRIPS) / 3600.0;
    let drip = fract(position.y / STREAK_DRIPS + time * rate + 13.0 * puddle_hash(salt + vec2<i32>(0, 4)));
    let running = STREAK_TRACK + (1.0 - STREAK_TRACK) * (1.0 - drip) * (1.0 - drip) * (1.0 - drip);
    return select(0.0, wall * track * running, kept < 0.5);
}

// The way along a wall whose normal lies along `across` over the ground, to the nearest eighth of a turn: a wall that
// curves keeps one way over each eighth, and one standing between two has its columns up to 9% wider. A curved wall's
// own way turns with it, which would sweep the columns past by its distance from the world's origin: hundreds a metre
// round a pillar far out, and none at all at the origin.
fn wall_way(across: vec2<f32>) -> vec2<f32> {
    let way = vec2<f32>(-across.y, across.x);
    let size = abs(way);
    // Past this tangent the way is a diagonal: between a sixteenth of a turn's (0.414) and two metres across in five
    // (0.4), which walls are built at, where a normal's rounding would mix two ways' columns over one flat wall.
    let kept = step(vec2<f32>(0.407 * max(size.x, size.y)), size);
    return safe_normalize2(sign(way) * kept);
}

// A surface's porosity where its material leaves it out: rough dielectrics are porous (paving,
// plaster, wood, cloth), smooth ones (glazed tile, lacquer) and metals aren't. `roughness` is the
// perceptual roughness the pixel has before any water.
fn derived_porosity(roughness: f32, metallic: f32) -> f32 {
    return (1.0 - metallic) * smoothstep(0.6, 0.9, roughness);
}

// A lattice point's value for the puddle mask, 0 to 1: an integer hash, so every backend and every
// frame agrees on it.
fn puddle_hash(cell: vec2<i32>) -> f32 {
    var h = (bitcast<u32>(cell.x) * 0x8da6b343u) ^ (bitcast<u32>(cell.y) * 0xd8163841u);
    h = (h ^ (h >> 16u)) * 0x7feb352du;
    h = (h ^ (h >> 15u)) * 0x846ca68bu;
    h = h ^ (h >> 16u);
    return f32(h >> 8u) * (1.0 / 16777216.0);
}

// Value noise over the plane, 0 to 1, smooth across lattice cells of side 1.
fn puddle_noise(p: vec2<f32>) -> f32 {
    let cell = floor(p);
    let t = p - cell;
    let corner = vec2<i32>(cell);
    let u = t * t * (3.0 - 2.0 * t);
    let low = mix(puddle_hash(corner), puddle_hash(corner + vec2<i32>(1, 0)), u.x);
    let high = mix(puddle_hash(corner + vec2<i32>(0, 1)), puddle_hash(corner + vec2<i32>(1, 1)), u.x);
    return mix(low, high, u.y);
}

// The puddle mask's level at a point of the ground's plane: puddles fill from its high values down.
fn puddle_level(ground: vec2<f32>) -> f32 {
    let broad = puddle_noise(ground / PUDDLE_CELL);
    let detail = puddle_noise(ground / PUDDLE_DETAIL_CELL + vec2<f32>(17.3, -9.1));
    return mix(broad, detail, PUDDLE_DETAIL);
}

// How much of a puddle stands at a point whose mask level is `level`, `fill` of the ground its mask
// reaches filled: 1 inside, 0 outside, across a one-pixel edge (`width`, the level's change across
// the pixel), fading to `fill` where the level changes too fast for a pixel to show its shapes.
fn puddle_cover(level: f32, width: f32, fill: f32) -> f32 {
    // The level a share `fill` of the mask lies above: a fit of the mask's own distribution, odd
    // about the middle, past either end at 0 and 1 so neither leaves a speck.
    let u = 1.0 - 2.0 * fill;
    let u4 = u * u * u * u;
    let threshold = 0.5 + u * (0.22 + 0.3 * u4 * u4);
    let edge = saturate((level - threshold) / max(width, 1e-5) + 0.5);
    return mix(edge, fill, saturate(width * 4.0 - 1.0));
}

// The weather at a surface (`WetSurface`) before its puddle: its porosity (the material's, or the surface's own at
// `roughness`), the puddle it can hold where specular can show one, its streaks while rain falls, all past the shelter
// (M6 W7); `footprint` is the pixel's width in meters. The puddle, the film and the soak follow in `wet_puddled`,
// once the entry point has asked whether any pixel of the quad pools (M6 V5c).
fn wet_surface(in: EnvironmentVaryings, material: u32, roughness: f32, footprint: f32) -> WetSurface {
    let weather = frame.weather;
    let modes = environment_materials[material].modes.x;
    var porosity = derived_porosity(roughness, environment_materials[material].surface.y);
    if (modes & ENVIRONMENT_FLAG_POROSITY) != 0u {
        porosity = environment_materials[material].shadow_tint.w;
    }
    let geometric = safe_normalize(in.world_normal);
    let exposure = surface_exposure(in.world_position, geometric);
    var wet: WetSurface;
    wet.exposure = exposure;
    wet.porosity = porosity;
    wet.puddle = 0.0;
    if ENVIRONMENT_SPECULAR != ENVIRONMENT_SPECULAR_OFF {
        var share = 1.0;
        if (modes & ENVIRONMENT_FLAG_PUDDLES) != 0u {
            share = environment_materials[material].distance.w;
        }
        let facing = smoothstep(PUDDLE_FACING.x, PUDDLE_FACING.y, geometric.y);
        wet.fill = weather.y * share * facing;
        wet.pools = exposure > 0.0 && (wet.fill > 0.0 || footprint > PUDDLE_DRY_FOOTPRINT);
    }
    wet.gloss = weather.x * exposure;
    // Streaks on walls alone, coming in with the wetness rather than at once as the rain starts.
    if frame.rain.z > 0.0 && abs(geometric.y) < STREAK_FACING.y {
        let streak = wall_streak(in.world_position, geometric, footprint, frame.time.x);
        wet.gloss = max(wet.gloss, streak * frame.rain.z * saturate(4.0 * weather.x) * exposure);
    }
    return wet;
}

// `wet` with its puddle at `ground`, taken where `pooled` (the entry point's `quad_any` of `WetSurface::pools`, so
// uniform per 2 × 2 quad, M6 V5c), and the film and soak over it. WGSL's uniformity analysis can't prove that
// branch uniform: the filter lets the mask's `fwidth` through, as it stays well defined.
@diagnostic(off, derivative_uniformity)
fn wet_puddled(wet: WetSurface, ground: vec2<f32>, pooled: bool) -> WetSurface {
    var puddled = wet;
    if pooled {
        let level = puddle_level(ground);
        puddled.puddle = puddle_cover(level, fwidth(level), wet.fill) * wet.exposure;
    }
    puddled.film = max(puddled.gloss, puddled.puddle);
    puddled.soak = puddled.porosity * puddled.film;
    return puddled;
}

// A wet albedo: darker and richer in color by how far it soaks (`WetSurface::soak`).
fn wet_albedo(albedo: vec3<f32>, soak: f32) -> vec3<f32> {
    let luminance = dot(albedo, vec3<f32>(0.2126, 0.7152, 0.0722));
    let richer = max(mix(vec3<f32>(luminance), albedo, 1.0 + WET_SATURATION * soak), vec3<f32>(0.0));
    return richer * (1.0 - WET_DARKENING * soak);
}

@fragment
fn fs_environment(in: EnvironmentVaryings) -> @location(0) vec4<f32> {
    return shade_environment(in);
}

// How much of the pixel the near fade leaves out of an alpha-tested surface, or of an opaque one drawn through its
// pipeline near the eye (`pipelines::SurfaceVariant::NEAR`): none of an instance that never fades.
fn environment_fade(in: EnvironmentVaryings) -> f32 {
    let fade = solid_fade(in.clip_position, in.world_position, dpdx(in.world_position), dpdy(in.world_position));
    return select(0.0, fade, (in.instance & INSTANCE_UNFADING) == 0u);
}

struct EnvironmentCovered {
    @location(0) color: vec4<f32>,
    @builtin(sample_mask) mask: u32,
}

// The alpha-tested surfaces under MSAA: one near the eye covers a share of each pixel's samples, as leaves do.
@fragment
fn fs_environment_covered(in: EnvironmentVaryings) -> EnvironmentCovered {
    let fade = environment_fade(in);
    var out: EnvironmentCovered;
    out.mask = 0xffffffffu;
    if fade > 0.0 {
        let threshold = fade_threshold(in.clip_position.xy, 0u);
        let samples = view_samples();
        out.mask = fade_sample_mask(fade_coverage(fade, threshold, samples), threshold, samples);
    }
    out.color = shade_environment(in);
    return out;
}

fn shade_environment(in: EnvironmentVaryings) -> vec4<f32> {
    let material = in.material;
    let modes = environment_materials[material].modes;
    let swizzles = environment_materials[material].swizzles;
    // Derivatives first, in uniform control flow: material slots are sampled on branches the
    // block decides, with explicit gradients, and the normal map's frame needs the position's.
    let uv = MaterialUv(in.uv, dpdx(in.uv), dpdy(in.uv));
    let position_dx = dpdx(in.world_position);
    let position_dy = dpdy(in.world_position);

    var base = environment_materials[material].base_color;
    if material_has_texture(modes, ENVIRONMENT_BASE_COLOR) {
        base *= sample_material(base_color_map, swizzles, ENVIRONMENT_BASE_COLOR, uv);
    }
    let surface_params = environment_materials[material].surface;
    let shaping = environment_materials[material].shaping;
    // The alpha test's cut, on the base color's alpha, which nothing below changes. The weather's wet and cover
    // take nothing in a 2 × 2 quad it cuts whole (M6 V5c), which leaves at the alpha test below whatever they'd
    // have laid on it; the cut itself stays after every derivative. What the near fade leaves out goes with it.
    var kept = true;
    if PERMUTATION_ALPHA_TEST {
        let fade = environment_fade(in);
        kept = base.a >= shaping.z && !near_faded_out(fade, in.clip_position.xy);
    }
    var weathered = true;
    if PERMUTATION_ALPHA_TEST && (WET_SURFACES || COVER_SURFACES) {
        weathered = quad_any(kept);
    }
    var surface: EnvironmentSurface;
    surface.normal = safe_normalize(in.world_normal);
    if material_has_texture(modes, ENVIRONMENT_NORMAL) {
        let sampled = sample_material(normal_map, swizzles, ENVIRONMENT_NORMAL, uv).xy;
        let tilted = 0.5 + (sampled - 0.5) * surface_params.z;
        surface.normal = mapped_normal(surface.normal, position_dx, position_dy, uv, tilted);
    }
    var mask = vec4<f32>(1.0);
    if material_has_texture(modes, ENVIRONMENT_MASK) {
        mask = sample_material(mask_map, swizzles, ENVIRONMENT_MASK, uv);
    }
    let to_camera = view.position.xyz - in.world_position;
    let distance = length(to_camera);
    surface.view_dir = to_camera / max(distance, 1e-6);
    surface.roughness =
        max(mix(shaping.x, shaping.y, saturate(surface_params.x * mask.a)), MIN_ROUGHNESS);
    surface.occlusion = in.occlusion * mask.r;
    surface.cavity = mask.g;
    surface.wrap = shaping.w;
    let terminator = environment_materials[material].terminator;
    surface.terminator = terminator.x + terminator.y * distance;
    surface.specular_clamp = surface_params.w;
    // The weather (M5 L4): only in the pipelines a wet frame draws through.
    let wet_frame = WET_SURFACES;
    var wet: WetSurface;
    if wet_frame && weathered {
        let footprint = max(length(position_dx), length(position_dy));
        wet = wet_surface(in, material, surface.roughness, footprint);
    }
    // Whether the quad takes the puddle mask (M6 V5c), asked here in uniform control flow (`quad_any`, frame.wgsl):
    // a quad the alpha test cuts whole has no weather, so none of its pixels pools.
    var pooled = false;
    if WET_SURFACES {
        pooled = quad_any(wet.pools);
    }
    if wet_frame && weathered {
        let footprint = max(length(position_dx), length(position_dy));
        wet = wet_puddled(wet, in.world_position.xz, pooled);
        // Where the shelter leaves it no water (M6 W7), the surface keeps its dry albedo and normal.
        if wet.film > 0.0 {
            base = vec4<f32>(wet_albedo(base.rgb, wet.soak), base.a);
            // A puddle is flat whatever the normal map says, and the rain rings it.
            surface.normal = safe_normalize(mix(surface.normal, safe_normalize(in.world_normal), wet.puddle));
            // Where the pixel is wider than the rings' waves they're faded out, and not walked.
            let ripples = ring_fade(footprint);
            if wet.puddle > 0.0 && ripples > 0.0 && rain_ring_layers() > 0u {
                var slope = vec2<f32>(0.0);
                for (var ring = 0u; ring < rain_ring_layers(); ring++) {
                    slope += ring_slope(ring, in.world_position.xz, frame.time.x);
                }
                slope *= wet.puddle * ripples;
                surface.normal = safe_normalize(surface.normal - vec3<f32>(slope.x, 0.0, slope.y));
            }
        }
        // The film glosses, the puddle more.
        let film_gloss = wet.gloss * (1.0 - WET_FILM_SOAKED * wet.soak);
        surface.roughness = mix(surface.roughness, min(surface.roughness, WET_FILM_ROUGHNESS), film_gloss);
        surface.roughness = max(mix(surface.roughness, PUDDLE_ROUGHNESS, wet.puddle), MIN_ROUGHNESS);
        surface.specular_clamp = mix(surface.specular_clamp, max(surface.specular_clamp, WET_SPECULAR_CLAMP), wet.film);
    }
    // The weather's cover (M6 V5): only in the pipelines a frame with snow, sand or frost draws through, over the
    // water if both lie. Its patches' level is taken where snow or sand lies, on the frame's uniform shares (M6 V5b),
    // and only for a quad of this surface's kept by the alpha test with a pixel facing up far enough to hold a patch
    // (M6 V5c): on walls and undersides every patch is 0 whatever its level. The quad is asked here, in uniform
    // control flow (`quad_any`, frame.wgsl), on the facing the cover reads, the normal as the wet left it.
    let cover_frame = COVER_SURFACES;
    let shares = vec3<f32>(frame.weather.z, frame.weather.w, frame.cover.x);
    var cover_up_facing = 0.0;
    var patched = false;
    if COVER_SURFACES {
        cover_up_facing = cover_up(safe_normalize(in.world_normal), surface.normal);
        let patch_floor = cover_patch_floor(shares, COVER_SOFT);
        patched = quad_any(weathered && cover_patches(shares) && cover_up_facing > patch_floor);
    }
    var cover: Cover;
    var covered = 0.0;
    var trench: Trench;
    // The snow the trench was pressed into, before its floor wears through: what the floor's shade scales by.
    var trenched = 0.0;
    if cover_frame && weathered {
        let geometric = safe_normalize(in.world_normal);
        let patch_level = cover_patch_level(in.world_position.xz, patched);
        // The shelter only where a cover lies in the open (M6 V5c); a wet frame's surface has read it already, the
        // same read to the bit (M6 V5b).
        let open = open_cover(shares, cover_up_facing, patch_level.x, patch_level.y);
        if cover_any(open) {
            var exposure: f32;
            if wet_frame {
                exposure = wet.exposure;
            } else {
                exposure = cover_exposure(shelter_map, frame.shelter, in.world_position, geometric);
            }
            cover = cover_sheltered(open, exposure);
        }
        // Trenches in deep snow (M6 V8b).
        if COVER_TRENCHES > 0u && cover.snow > 0.0 {
            trench = trench_at(in.world_position, surface.view_dir, cover.snow, shares.x);
            trenched = cover.snow;
            cover.snow = trench_snow(cover.snow, shares.x, trench);
        }
        covered = cover_hides(cover);
        // Where nothing lies, the surface keeps its albedo, normal and roughness as they were.
        if covered > 0.0 {
            base = vec4<f32>(cover_albedo(base.rgb, cover), base.a);
            surface.normal = cover_normal(surface.normal, geometric, cover);
            surface.roughness = max(cover_roughness(surface.roughness, cover), MIN_ROUGHNESS);
        }
        if COVER_TRENCHES > 0u && trench.press > 0.0 {
            base = vec4<f32>(base.rgb * trench_tint(cover.snow, trench), base.a);
            surface.normal = trench_normal(surface.normal, trench);
        }
    }
    // Ice (M6 V6): only in the ice pipelines, whose material's albedo is the ice's tint. The sheet's albedo and its
    // normal, up from above and down from below.
    let ice_frame = ICE_SURFACES;
    if ice_frame {
        let footprint = max(length(position_dx), length(position_dy));
        let up = safe_normalize(in.world_normal);
        let ice = ice_surface(base.rgb, in.world_position, up, surface.view_dir, footprint, ICE_LAYERS);
        base = vec4<f32>(ice.albedo, base.a);
        surface.normal = ice.normal;
        // Its frosted rim along the bank (M6 H8a), by the body's own shore, which the renderer binds in the emission's
        // slot with its place in the block's emission: x and z of its corner, its width; 0 wide for none.
        let place = environment_materials[material].emission.xyz;
        if place.z > 0.0 && dot(up, surface.view_dir) > 0.0 {
            let size = vec2<f32>(textureDimensions(emission_map));
            let at = (in.world_position.xz - place.xy) / (place.z * vec2<f32>(1.0, size.y / size.x));
            let shore = textureSampleLevel(emission_map, ramp_sampler, at, 0.0).g;
            let rim = ice_rim(in.world_position.xz, shore);
            base = vec4<f32>(mix(base.rgb, ICE_RIM_PALE, rim), base.a);
            surface.roughness = mix(surface.roughness, ICE_RIM_ROUGHNESS, rim);
        }
    }

    // Distance desaturation, on the albedo alone: the frame's light keeps its hue.
    let stylization = environment_materials[material].distance;
    let desaturation = stylization.z * distance_amount(distance, stylization);
    let albedo = mix(base.rgb, vec3<f32>(dot(base.rgb, LUMINANCE)), desaturation);
    if ENVIRONMENT_SPECULAR == ENVIRONMENT_SPECULAR_OFF {
        // Metals shade as diffuse in their own color.
        surface.diffuse = albedo;
        surface.f0 = vec3<f32>(0.0);
    } else {
        let metallic = surface_params.y;
        surface.diffuse = albedo * (1.0 - metallic);
        surface.f0 = mix(vec3<f32>(DIELECTRIC_F0), albedo, metallic) * mask.b;
        if wet_frame {
            // Water reflects at least its own share wherever it lies, the specular mask's matte
            // texels too, and a puddle as a puddle does, whatever lies under it.
            surface.f0 = max(surface.f0, vec3<f32>(WATER_F0 * wet.film));
            surface.f0 = mix(surface.f0, vec3<f32>(PUDDLE_F0), wet.puddle);
        }
        if cover_frame {
            // A cover is a dielectric: a covered metal sheds its sheen (M6 V5).
            surface.diffuse = mix(surface.diffuse, albedo, covered);
            surface.f0 = mix(surface.f0, vec3<f32>(DIELECTRIC_F0), covered);
        }
    }

    // The key light: the world's, through the terminator, with its shadow tint.
    let key_direction = frame.sun_direction.xyz;
    let key_radiance = frame.sun_radiance.rgb;
    let n_dot_l = dot(surface.normal, key_direction);
    let x = occluded(n_dot_l, cast_shadow(in));
    var lit = light_step(0.0, max(surface.terminator, 0.5 * fwidth(x)), x);
    // A trench's floor (M6 V8b) in snow's own shade, seeing less of the sky.
    var sky = 1.0;
    if COVER_TRENCHES > 0u && trench.press > 0.0 {
        let trench_kept = trench_light(trenched, trench);
        lit *= trench_kept.x;
        sky = trench_kept.y;
    }
    // Taken here for the local lights: after the alpha test below, a discarded pixel's
    // neighbours could no longer rely on them.
    var derivatives: EnvironmentDerivatives;
    if frame.lights.y != LIGHT_LISTS_NONE {
        derivatives.normal_dx = dpdx(surface.normal);
        derivatives.normal_dy = dpdy(surface.normal);
        derivatives.position_dx = position_dx;
        derivatives.position_dy = position_dy;
    }
    // The alpha test: 2 × 2 quads it cuts whole leave here, before the lighting; any other pixel
    // it cuts, at the one exit below (`quad_any` in frame.wgsl).
    if PERMUTATION_ALPHA_TEST {
        if !quad_any(kept) {
            discard;
        }
    }

    var band = vec3<f32>(1.0);
    if material_has_texture(modes, ENVIRONMENT_TERMINATOR_BAND) {
        // One row, read at the terminator's value through the clamped ramp sampler.
        let sampled = textureSampleLevel(terminator_band_map, ramp_sampler, vec2<f32>(lit, 0.5), 0.0);
        let ramp = material_swizzle(sampled, swizzles, ENVIRONMENT_TERMINATOR_BAND).rgb;
        band = mix(vec3<f32>(1.0), ramp, terminator.z);
    }
    let keep = frame.shadow_tint.rgb * environment_materials[material].shadow_tint.rgb;
    let key_light = key_radiance * mix(keep, vec3<f32>(1.0), lit * wrapped(n_dot_l, surface.wrap)) * band;
    // The ambient light: the hemisphere, or the probe grid's, and its occlusion (M1 W5).
    let sources = environment_ambient(in, surface);
    var irradiance = ambient_light(surface.normal);
    if AMBIENT_PROBES {
        var probed = vec4<f32>(grid_irradiance(sources.grid, surface.normal), sources.grid.weight);
        if AMBIENT_PROBES_PER_VERTEX {
            probed = in.probe;
        }
        irradiance = mix(irradiance, probed.rgb, probed.a);
    }
    var ambient_diffuse = irradiance * (surface.occlusion * surface.cavity * sky);
    if CAPSULE_AO || GTAO {
        ambient_diffuse *= multibounce(sources.visibility, surface.diffuse);
    }
    var color = surface.diffuse * (key_light + ambient_diffuse)
        + key_radiance * specular(surface, key_direction, n_dot_l) * lit
        + ambient_specular(surface, sources, in.world_position, in.clip_position.xy, safe_normalize(in.world_normal));
    // A uniform branch: frames without local lights skip them; and ice where lights are listed by instance (M6 V6),
    // since it has none.
    if frame.lights.y != LIGHT_LISTS_NONE && !(ice_frame && frame.lights.y == LIGHT_LISTS_OBJECTS) {
        let list = light_list(in.clip_position, in.instance & ~INSTANCE_UNFADING);
        color += local_lighting(surface, list, in.world_position, in.world_normal, derivatives);
    }
    // The cover's shade and glints (M6 V5): snow keeps a cooler share of the key light in shadow than the surface
    // under it (the key light's shadow side again, with the cover's keep for the surface's), and snow and frost
    // glint in the key light where it reaches them.
    if cover_frame && covered > 0.0 {
        let shadowed = 1.0 - lit * wrapped(n_dot_l, surface.wrap);
        color += surface.diffuse * key_radiance * (cover_shade(keep, cover) - keep) * (shadowed * band);
        if COVER_GLINTS {
            let footprint = max(length(position_dx), length(position_dy));
            let geometric = safe_normalize(in.world_normal);
            let glint = cover_glint(
                in.world_position,
                geometric,
                surface.view_dir,
                key_direction,
                footprint,
                frame.cover.y,
            );
            color += key_radiance
                * (GLINT_INTENSITY * glint * lit * saturate(cover.snow + cover.frost) * (1.0 - trench_floor(trench)));
        }
    }
    // The ice's glints on its top in the key light (M6 V6), on the tiers with them.
    if ice_frame && COVER_GLINTS {
        let footprint = max(length(position_dx), length(position_dy));
        let up = safe_normalize(in.world_normal);
        let glint = ice_glint(in.world_position, up, surface.view_dir, key_direction, footprint, frame.cover.y);
        color += key_radiance * (GLINT_INTENSITY * glint * lit);
    }
    let emission_params = environment_materials[material].emission;
    var emission = emission_params.rgb * mix(frame.emission_scale, 1.0, emission_params.a);
    if ICE_SURFACES {
        // The shore's place, not a glow (above).
        emission = vec3<f32>(0.0);
    }
    if material_has_texture(modes, ENVIRONMENT_EMISSION) {
        emission *= sample_material(emission_map, swizzles, ENVIRONMENT_EMISSION, uv).rgb;
    }
    // The surface's final color, lit and emitting, with the frame's fog over it (M1 W3, `fogged_pixel`
    // in frame.wgsl, which every world pass shares): the one place it is produced. Opaque passes
    // keep alpha 1; transparent ones blend by their coverage.
    let final_color = fogged_pixel(color + emission, in.world_position, 1.0);
    if !kept {
        discard;
    }
    // A counted run's opaque pixels carry their grid lookup's path in alpha (M6 E3, `measure.wgsl`).
    if MEASURE_PROBE_PATHS && !PERMUTATION_TRANSPARENT {
        return vec4<f32>(final_color, 1.0 + f32(probe_lookup_path));
    }
    // Or their cascade lookups' path, 8 and up (M6 S3, `measure.wgsl`).
    if MEASURE_SHADOW_PATHS && !PERMUTATION_TRANSPARENT {
        return vec4<f32>(final_color, 8.0 + f32(shadow_lookup_path));
    }
    return vec4<f32>(final_color, select(1.0, base.a, PERMUTATION_TRANSPARENT));
}
