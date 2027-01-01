// Declarations shared by every Sapphire M0 pass. `shaders.rs` prepends this file to each
// pass's source; WESL imports replace the concatenation in M1 (spec §5.12).
//
// Bind groups (the budget behind them is in the crate docs):
//   0  frame   per-frame constants: sun, sky, time, light counts, the day/night factor,
//              ambient light, the shadow tint, the weather and the fog; the local lights (binding 1) and
//              their lists (binding 2) are declared in lights.wgsl and the passes that read
//              them, the characters (binding 3), the shadows (bindings 4–7) and the
//              character prepass's targets (bindings 8–10) below, the ambient probe grid,
//              reflection cube and occlusion (bindings 11–16) in ambient.wgsl; a layout per
//              family (`pipelines::FrameGroup`): the characters' leaves out 12, 13 and 15, the
//              world's 3, 8 and 9
//   1  view    one camera and its target, bound with a dynamic offset so the main view,
//              shadow cascades and other views (M1) share one buffer
//   2  scene   persistent scene buffers: instances, and the parameter buffer of the material
//              family the pass draws (materials.wgsl): the anime character family's is
//              `materials` below, the environment family's `environment_materials`
//              (environment.wgsl), the foliage family's `foliage_materials` with the frame's
//              wind at binding 2 (foliage.wgsl)
//   3  material one material's textures and samplers, per family (anime_character.wgsl,
//              environment.wgsl and foliage.wgsl declare their families')
//
// Conventions: right-handed world, Y up; reverse-Z depth (near = 1, infinity = 0); all
// colors linear HDR light, unclamped: passes write `Rgba16Float` scene color, which post.wgsl
// tone maps into the target.

struct FrameUniforms {
    // The world's key light (`FramePacket::sun`: the sun or the moon), for what the world shades
    // and casts by; characters take their light rigs' (`characters`). xyz: unit vector from the
    // surface toward it.
    sun_direction: vec4<f32>,
    // rgb: its color × intensity.
    sun_radiance: vec4<f32>,
    sky_zenith: vec4<f32>,
    sky_horizon: vec4<f32>,
    sky_ground: vec4<f32>,
    // x: time in seconds. The app wraps it (to an hour in the sandbox) to keep f32 precision,
    // so use it only for effects that are periodic or tolerate the jump. y: how much of the sun's light gathers into
    // caustics under water (M6 H4, `water::sun_gathers`), 0 to 1. z: the hours x has wrapped, 0 to 23, for a drift
    // over a pattern that never repeats. w: 0.
    time: vec4<f32>,
    // Local lights and their lists, and the cluster grid's depth slices (see lights.wgsl).
    lights: vec4<u32>,
    clusters: vec4<f32>,
    // 0 by day, 1 at night, from time of day: the day/night ramp blend.
    day_night: f32,
    // The scale on materials' outline LOD cutoffs (M1 C4, outline.wgsl).
    outline_distance: f32,
    // How much of the world's authored emission shows (time of day's emission key,
    // `FramePacket::emission_scale`, M1 W1's keyed emission): environment.wgsl multiplies its
    // materials' emission by it, but for the share each keeps steady. Never negative.
    emission_scale: f32,
    // 1 when this group's view reads the capsules by cluster (M5 L18, `capsule_bin` below): the
    // main view on a frame with capsules; 0 takes the first of each list (insets, bins off), at most
    // `capsules.x`.
    capsule_bins: u32,
    // Ambient light (time of day's `FramePacket::ambient`), color × intensity: rgb from the
    // sky above and from the ground below (see `ambient_light`).
    ambient_sky: vec4<f32>,
    ambient_ground: vec4<f32>,
    // rgb: the share of the world's key light kept inside its shadows (time of day's
    // `FramePacket::shadow_tint`), so the world's shadows are colored, never black. The
    // environment shader reads it; characters take their authored shade colors instead.
    shadow_tint: vec4<f32>,
    // The weather's shares (`FramePacket::weather`), each 0 to 1 and 0 on a dry frame: x how wet
    // surfaces are, y how far puddles have filled, z how much snow lies, w how much sand (M6 Y2).
    // The environment's wet surfaces read x and y (M5 L4, environment.wgsl's header), its cover
    // surfaces z and w (M6 V5, cover.wgsl).
    weather: vec4<f32>,
    // The fog over the world and the sky (M1 W3, `FramePacket::fog`; see "Fog" below).
    fog: FogUniforms,
    // x: the most of each capsule list a view without masks takes (M5 L18): the main view's lists'
    // capacity; an inset's 16, since its lists may hold 64 for the main view's masks. yzw: 0.
    capsules: vec4<u32>,
    // The frame's local fog volumes (M6 V2; see "Fog volumes" below).
    fog_volumes: FogVolumes,
    // Rain on surfaces (M6 W7, rings.wgsl and environment.wgsl's wet surfaces): x the ring layers a puddle
    // walks (`ring_events`), y a ring cell's chance of a ring each period (the rain's density times the
    // weather's rings share), z how hard walls streak (the rain's density); all 0 without rain.
    rain: vec4<f32>,
    // Where the shelter map lies (M6 W6; `shelter_height` below takes it as `shelter`): w 0 with no map.
    shelter: vec4<f32>,
    // The weather's cover past snow and sand (M6 V5, cover.wgsl and environment.wgsl's cover surfaces, which read
    // snow and sand from `weather.zw`): x how much frost rimes surfaces, 0 to 1; y the glints' strength, the
    // tier's (1 on the desktops, 0.5 on Mobile-High, 0 on Mobile-Low); zw 0.
    cover: vec4<f32>,
    // The water the main view's camera is in (M6 W4; see "Under water" below): zeros out of any.
    under_water: UnderwaterUniforms,
    // Where the caustics' pattern stands at the frame's time (M6 H4, `water::CausticFrame`, water_caustics.wgsl): its
    // bends' phases; its first and second lattices' drifts; its third's and fourth's; and its fifth's, then how far
    // along X and Z the sun's ray in water leans a metre down.
    caustics: array<vec4<f32>, 4>,
}

// The water the main view's camera is in (M6 W4, `sapphire_render::fog::GpuUnderwater`).
struct UnderwaterUniforms {
    // rgb: the water's colour, dimmed by the camera's depth; a: its extinction per meter.
    color: vec4<f32>,
    // xyz: the camera's unit forward; w: its near plane's distance in meters.
    forward: vec4<f32>,
    // x: the surface's height; y: the waterline band's half width on the near plane, meters; z: 1 where the water's
    // look lights it from above (`under_water_light`), else 0; w: 1 while the near plane may reach under the
    // surface, 0 out of the water.
    surface: vec4<f32>,
}

// The frame's fog (`sapphire_render::fog::GpuFog`).
struct FogUniforms {
    // rgb: the near layer's color; a: its extinction per meter.
    near: vec4<f32>,
    // rgb: the far layer's tint on the sky's horizon; a: its extinction per meter.
    far: vec4<f32>,
    // rgb: the height layer's color; a: its extinction per meter at its base.
    height: vec4<f32>,
    // x: where the near layer begins, meters from the camera; y: where the far one does; z: the
    // height layer's falloff per meter; w: its base height.
    shape: vec4<f32>,
    // rgb: the light scattered toward the camera around the key light; a: characters' share of
    // the fog.
    light: vec4<f32>,
}

// The most fog volumes a frame holds (`fog::FOG_VOLUME_SLOTS`): the most any tier loops over.
const FOG_VOLUME_SLOTS: u32 = 8u;

// The most lights that lift a dark volume's darkness a frame holds (M6 V3, `fog::FOG_LIFT_SLOTS`).
const FOG_LIFT_SLOTS: u32 = 4u;

// The frame's local fog volumes (`sapphire_render::fog::GpuFogVolumes`).
struct FogVolumes {
    // x: how many of `volumes` the frame has, at most the tier's `FOG_VOLUMES`; y: how many of `lifts` (M6 V3), none
    // unless a volume is dark; zw: 0.
    count: vec4<u32>,
    // Nearest the camera first.
    volumes: array<FogVolumeUniforms, FOG_VOLUME_SLOTS>,
    // The lit circles that lift a dark volume's darkness (M6 V3, `sapphire_look::fog::FogLift`): xyz the centre,
    // w the radius.
    lifts: array<vec4<f32>, FOG_LIFT_SLOTS>,
}

// One local fog volume (M6 V2, `sapphire_render::fog::GpuFogVolume`; `sapphire_look::fog::FogVolume`).
struct FogVolumeUniforms {
    // xyz: its centre; w: its extinction per meter at the centre's height.
    center: vec4<f32>,
    // xyz: its radii (an ellipsoid) or half-extents (a box); w: its edge's width in meters, 0 hard.
    extents: vec4<f32>,
    // rgb: its color; a: how fast it thins with height, per meter.
    color: vec4<f32>,
    // x, y: its yaw's cosine and sine; z: 1 for a box, 0 for an ellipsoid; w: its darkness, 0 to 1 (M6 V3).
    turn: vec4<f32>,
}

// Under temporal AA (M1 R7) every matrix into clip space carries the frame's sub-pixel jitter,
// so all passes rasterize the same jittered samples; velocity compares the unjittered ones.
struct ViewUniforms {
    view_from_world: mat4x4<f32>,
    // Jittered under temporal AA.
    clip_from_view: mat4x4<f32>,
    // Jittered under temporal AA.
    clip_from_world: mat4x4<f32>,
    // The inverse of the jittered `clip_from_world`.
    world_from_clip: mat4x4<f32>,
    // The unjittered `clip_from_world` in the last frame this view drew, for velocity.
    previous_clip_from_world: mat4x4<f32>,
    // xyz: world-space camera position.
    position: vec4<f32>,
    // xy: target size in pixels; zw: reciprocals.
    viewport: vec4<f32>,
    // `clip_from_world` without the jitter, for velocity.
    unjittered_clip_from_world: mat4x4<f32>,
    // xy: this frame's jitter in pixels (x right, y down: the image moves by it); zw: in NDC.
    // Zero without temporal AA.
    jitter: vec4<f32>,
    // x: the proximity fade's turn this frame (M1 C7; `temporal::fade_turn`): a sixteenth under
    // temporal AA, 0 without. y: 1 in a shadow cascade past the first, where the foliage field's
    // casters drop leaf flutter (M6 G3; foliage.wgsl's `caster_weights`), else 0. z: how far from the eye foliage
    // near it is gone, in metres; w: 1 over how much farther it's whole (foliage.wgsl's `near_fade`), 0 for no fade.
    dither: vec4<f32>,
    // What keeps outlines whole below render scale 1 (M4 T6; outline.wgsl's `whole_line`): x,
    // the output's height over this target's (1 at scale 1, and in every view but the main
    // one); y, the narrowest line the target's samples draw without gaps, in its pixels (1
    // single-sampled, 1/n under n× MSAA). zw hold the reciprocal output dimensions.
    lines: vec4<f32>,
    // x: the frame's fog volumes a ray through this view's pixels can reach, a bit each by its slot (M6 W28b,
    // `fog::GpuFogVolumes::seen`; see "Fog volumes" below): in the main view those its frustum doesn't leave out,
    // in every other view all of them. yzw: 0.
    fog_volumes: vec4<u32>,
    // How the environment's surfaces fade near the eye (`solid_fade`), zero in every view but the main one. x: how far
    // from the eye they're gone, in metres; y: 1 over how much farther they're whole, 0 for no fade; z: the height
    // under which a floor below the eye stays whole; w: 0.
    solids: vec4<f32>,
}

struct InstanceData {
    world_from_object: mat4x4<f32>,
    // Inverse-transpose of the upper 3×3 of `world_from_object`.
    normal_from_object: mat3x3<f32>,
    // `world_from_object` in the last frame drawn, for velocity.
    previous_world_from_object: mat4x4<f32>,
    // The instance's entry in `characters`: 0, the world's key light, unless the frame lists
    // it as a character.
    character: u32,
    // How far its character has faded (M1 C7; `CharacterFade`): 0 drawn whole. The prepasses'
    // faded pipelines read it in the vertex stage, which their fragments dither by.
    fade: f32,
    // How far its character has dissolved (M5 L11; `CharacterDrive`): 0 whole. The prepasses'
    // masked pipelines read it as they read the fade.
    dissolve: f32,
    // 1 for an instance that never fades near the eye (a zone's backdrop), 0 for every other.
    unfading: u32,
}

// A character's light rig (M1 C2), resolved on the CPU for this frame
// (`sapphire_render::CharacterLighting`).
struct CharacterRig {
    // xyz: unit vector toward the character's key light; w: the rim's scale.
    key_direction: vec4<f32>,
    // rgb: the key light's color × intensity; w: the local lights' luminance ceiling.
    key_radiance: vec4<f32>,
    // xyz: the head's center, world space, which face and hair GI normals turn toward a
    // sphere around; w: the GI's intensity.
    head: vec4<f32>,
    // The stylized GI: x camera bias, y saturation ceiling, z value ceiling, w 1 where the head
    // is known (so face and hair regions spherize around it) and 0 where not.
    gi: vec4<f32>,
    // rgb: the GI's skin tint.
    skin_tint: vec4<f32>,
}

// A character's face (M1 C3) for the frame (`sapphire_render::CharacterFace`): its head's pose,
// its expression weights, and its key light in head space, which the face permutation compares
// its face map with (anime_character.wgsl).
struct CharacterFace {
    // xyz: unit head-forward, world space.
    forward: vec4<f32>,
    // xyz: unit head-up, world space, perpendicular to forward.
    up: vec4<f32>,
    // x: blush; y: gloom (unclamped).
    expression: vec4<f32>,
    // The rig's key light in the head's basis, right = forward × up, taken on the CPU (M6 P3;
    // `character_maps::face_sdf::HeadLight`): x, y its horizontal and vertical angles as stored
    // values; z how much the horizontal channel reads the light's side alone; w 1 where the light
    // is on the head's left, so that channel reads the map mirrored, else 0.
    light: vec4<f32>,
}

// A character's shadow (M1 R4): where the environment's shadow over its face is sampled, and
// what was found there; and the other characters' shadows it receives (M5 L12).
struct CharacterShadow {
    // xyz: the head's center, world space; w: the radius of the sphere around it the face pass
    // samples (0: none, so the face is lit).
    probe: vec4<f32>,
    // x: the world key light's visibility over that sphere past environment casters, which the
    // face pass (shadows.wgsl) writes every frame shadows are on and the face permutation takes
    // as occlusion; 1 otherwise. yzw: 0.
    visibility: vec4<f32>,
    received: CharacterReceived,
}

// The other characters' shadows a character receives (M5 L12, `characters::GpuReceived`), which
// the shadow planner chooses: `received_visibility` in character_surface.wgsl reads them.
struct CharacterReceived {
    // Per slot: the caster's map, its index in `shadows.characters`, or its capsule, its index in
    // `shadows.capsules` with RECEIVED_CAPSULE set.
    casters: vec4<u32>,
    // Per slot: how much of that shadow the character takes, 0 (an empty slot) to 1.
    weights: vec4<f32>,
}

// The bit of a `CharacterReceived` slot that says it names a capsule.
const RECEIVED_CAPSULE: u32 = 0x80000000u;

// A character's ambient light (M1 W5): the hemisphere its stylized GI reads
// (`character_ambient_light`). Without a probe grid it is the frame's own (`ambient_light`):
// time of day's sky and ground along +Y. Where a grid lights the character, the ambient pass
// (probes.wgsl's `cs_character_ambient`) writes the grid's light around its body, kept low
// frequency: a hemisphere along the axis its light comes from.
struct CharacterAmbient {
    // rgb: the light from the hemisphere's pole, color × intensity, times `axis.w`.
    sky: vec4<f32>,
    // rgb: the light from the opposite pole, likewise.
    ground: vec4<f32>,
    // xyz: the unit axis from ground to sky (+Y for the frame's hemisphere); w: what capsule AO
    // from the other characters' bodies leaves of the ambient light (1 without them).
    axis: vec4<f32>,
    // xyz: the body's center, world space, where the ambient pass reads the grid; w: 1 with a
    // body, 0 without.
    probe: vec4<f32>,
}

// A character's proximity fade (M1 C7, `sapphire_render::CharacterInstance::opacity`).
struct CharacterFade {
    // x: how far it has faded, 1 − its opacity: 0 drawn whole (entry 0's, which instances that
    // aren't characters read), 1 gone. yzw: 0.
    amount: vec4<f32>,
}

// The character shading follow-ups (M1 C8; `characters::GpuCharacterStyle`).
struct CharacterStyle {
    // rgb: the shadow side's hue at a luminance of 1; w: its share of the shadow side's light,
    // 0 for the key light's own (`CharacterShade`).
    shade: vec4<f32>,
    // xyz: unit vector toward the camera rim's light; w: its share of the rim's gating, 0 for
    // the key light's alone (`CameraRim`).
    camera_rim: vec4<f32>,
}

// What the game drives on a character's materials (M5 L11; `sapphire_render::MaterialDrive`).
struct CharacterDrive {
    // x: how far it has dissolved, 0 whole (entry 0's), 1 gone; y: its emission's scale, 1 as
    // authored; zw: 0.
    levels: vec4<f32>,
    // rgb: the flash added over it, unlit, color × intensity; w: 1 while it flashes, else 0.
    flash: vec4<f32>,
    // The expressions' material binds (M6 A21; `characters::GpuCharacterBind`): the bound
    // materials first, then entries whose material is NO_BIND. `material_bind` in materials.wgsl
    // finds a draw's.
    binds: array<CharacterBind, 4>,
    // The weather on it (M6 W9; `characters::GpuCharacterDrive::weather`): x how wet it is, 0 to 1;
    // y how much snow dusts it, 0 to 1; z the waterline's height in world space; w 1 where it has
    // one. All 0 for a dry character (entry 0's).
    weather: vec4<f32>,
}

// One material's expression binds (M6 A21): VRM 1.0's color and texture-transform binds of the
// expressions the character's face shows, resolved on the CPU by their weights. Each color moves
// its weight of the way from the material's own toward its target.
struct CharacterBind {
    // x: the material's block index (a draw record's `material`), or NO_BIND; yzw: 0.
    material: vec4<u32>,
    // xy: the UV transform's scale; zw: its offset: uv × scale + offset.
    uv: vec4<f32>,
    // x: the base color's weight; y: the UV transform's (how much of it is the expressions'); zw: 0.
    weights: vec4<f32>,
    // The base color's target, linear RGBA.
    base: vec4<f32>,
    // rgb: the shade color's target (MToon's, absolute); a: its weight.
    shade: vec4<f32>,
    // rgb: the emission's target; a: its weight.
    emission: vec4<f32>,
    // rgb: the rim color's target (MToon's: the tint × the strength); a: its weight.
    rim: vec4<f32>,
    // rgb: the outline color's target; a: its weight.
    outline: vec4<f32>,
}

// A bind entry that binds nothing (`characters::NO_BIND`), and the entries a character holds
// (`sapphire_assets::rig::MAX_BOUND_SLOTS`).
const NO_BIND: u32 = 0xffffffffu;
const CHARACTER_BINDS: u32 = 4u;

// The reflection probe a character reflects (M5 L3; `reflections.wgsl`), chosen on the CPU by
// where it stands.
struct CharacterReflection {
    // The probe's cube, or `NO_CHARACTER_PROBE` for the sky's reflection alone.
    probe: u32,
    // How much of the cube it takes over the sky's, 0 to 1: less near the box's faces.
    weight: f32,
    _padding: vec2<u32>,
}

// One character's data for the frame. Each package's per-character data is a struct of its
// own here: the light rig (C2), the face (C3), the shadow (R4), the ambient light (W5), the
// fade (C7), the shading follow-ups' style (C8), the driven material values (M5 L11, with M6 A21's
// binds and M6 W9's weather) and the reflection probe (M5 L3).
struct CharacterData {
    rig: CharacterRig,
    face: CharacterFace,
    shadow: CharacterShadow,
    ambient: CharacterAmbient,
    fade: CharacterFade,
    style: CharacterStyle,
    drive: CharacterDrive,
    reflection: CharacterReflection,
}

@group(0) @binding(0) var<uniform> frame: FrameUniforms;
@group(1) @binding(0) var<uniform> view: ViewUniforms;
@group(2) @binding(0) var<storage, read> instances: array<InstanceData>;
// The anime character family's blocks, by the draw record's material slot.
@group(2) @binding(1) var<storage, read> materials: array<AnimeCharacterParams>;

// The cluster grid (spec §5.12 "Lighting", `sapphire_render::lights::clusters`): 16 × 9 screen
// tiles by 24 depth slices of the main view; cluster index (slice × 9 + tile y) × 16 + tile x,
// with tile y counted from the top. The local lights' clusters (lights.wgsl) and the capsules'
// (M5 L18, `capsule_bin`) share it.
const CLUSTER_TILES_X: u32 = 16u;
const CLUSTER_TILES_Y: u32 = 9u;
const CLUSTER_SLICES: u32 = 24u;
const CLUSTER_COUNT: u32 = 3456u;

// The depth slice holding view-space depth `depth` (meters in front of the camera).
fn cluster_slice(depth: f32) -> u32 {
    let start = frame.clusters.y;
    if depth < start {
        return 0u;
    }
    let slice = 1.0 + floor(log2(depth / start) * frame.clusters.z);
    return u32(min(slice, f32(CLUSTER_SLICES - 1u)));
}
// The frame's characters, by `InstanceData::character`: entry 0 is the world's key light with
// unstyled GI, for instances that aren't characters.
@group(0) @binding(3) var<storage, read> characters: array<CharacterData>;

// The character prepass (M1 C5, prepass.wgsl; the `character_prepass` module): the listed
// characters' own depth (reverse-Z, 0 where none is) and IDs (`character_id`), single-sampled at
// the scene's size, which the anime character shader reads for its rim, the bangs' shadow on
// faces, eyes through the bangs and the eyes' layers. The IDs' R is the nearest surface's, G the
// nearest surface's but for hair (M1 C6): where G is a character's eye, its eye would show but
// for its bangs, the eye depth mask. Drawn apart, the pass that writes them binds no group 0; where
// the scene prepass draws the characters first (M6 F4), a triangle unpacks them from its
// `character values` (prepass.wgsl), a layout of its own that binds only that, at binding 24:
// reserved for it, so this file's numbering never takes it (lib.rs, "Binding budget").
@group(0) @binding(8) var character_depth: texture_depth_2d;
@group(0) @binding(9) var character_ids: texture_2d<u32>;
// Nearest, clamped to the edge: gathers of both.
@group(0) @binding(10) var character_sampler: sampler;

// A character ID's layout (`character_prepass::ID_ENTRY_BITS`): the character's entry in the low
// bits, 0 for none, and its part (`CHARACTER_SURFACE_*`) above them.
const CHARACTER_ID_ENTRY_BITS: u32 = 14u;
const CHARACTER_ID_ENTRY_MASK: u32 = 16383u;

// The character prepass's ID for part `part` of the character in entry `entry`
// (`character_prepass::encode_id`).
fn character_id(entry: u32, part: u32) -> u32 {
    return (entry & CHARACTER_ID_ENTRY_MASK) | (part << CHARACTER_ID_ENTRY_BITS);
}

// The reverse-Z depth of a point `distance` meters in front of the main view's camera, through
// its projection (any jitter moves x and y alone).
fn depth_at_distance(distance: f32) -> f32 {
    let p = view.clip_from_view;
    return (p[2][2] * -distance + p[3][2]) / (p[2][3] * -distance + p[3][3]);
}

// The distance in front of the camera of a point at reverse-Z depth `depth`: the inverse of
// `depth_at_distance`, and very large at 0, the cleared depth.
fn distance_at_depth(depth: f32) -> f32 {
    let p = view.clip_from_view;
    let denominator = depth * p[2][3] - p[2][2];
    return (depth * p[3][3] - p[3][2]) / select(-1e-30, denominator, abs(denominator) > 1e-30);
}

// How far in front of the main view's camera `position` (world space) is.
fn view_distance(position: vec3<f32>) -> f32 {
    return -(view.view_from_world * vec4<f32>(position, 1.0)).z;
}

// ---------------------------------------------------------------------------------------------
// The proximity fade (M1 C7; the `characters` module has the design): a fading character covers
// a share of its pixels, 1 − its fade, picked by a screen-space dither that every pass drawing it
// shares, so its surfaces, outlines, eyes through hair and its depth, IDs and velocity in the
// prepasses all keep the same pixels. The pattern is a 4 × 4 ordered dither (`fade_order`), its
// thresholds turned per character (so two fading characters keep different pixels) and per frame
// under temporal AA by sixteenths over a 16-frame cycle (`view.dither`), so every pixel takes
// each of the sixteen thresholds once a cycle and the history averages the pattern into an even
// blend; without temporal AA it holds still.
// Under MSAA a pixel covers a run of its samples instead: as many as its share, the dither
// rounding between levels.

// The thresholds' turn per character entry: the golden ratio's fraction.
const FADE_ENTRY_STEP: f32 = 0.618034;

// The fade's dither order: 0 to 15, each once in every 4 × 4 block, a row per component, 4 bits
// a cell with x = 0 in the lowest. Any three consecutive values (cyclically, as the turns take
// them) lie in three different rows and columns, so every 3 × 3 block of pixels holds one of
// them, which a Bayer matrix's don't: wherever at least 3 of the 16 thresholds keep the character
// and 3 show what lies behind it, temporal AA's 3 × 3 neighborhood sees both, and its clip keeps
// the history's blend rather than pulling it to this frame's color. Of such orders, it is the
// most even a search found (a Gaussian energy over every run of consecutive values, on the
// tiled plane: within 2% of Bayer's).
const FADE_ORDER = vec4<u32>(0xE4A1u, 0xB8F5u, 0x307Du, 0x6C29u);

// The fade's dither order at `pixel` (`FADE_ORDER`).
fn fade_order(pixel: vec2<u32>) -> u32 {
    let row = FADE_ORDER[pixel.y & 3u];
    return (row >> ((pixel.x & 3u) * 4u)) & 15u;
}

// The fade's threshold at framebuffer position `pixel` for character entry `character`, in
// [0, 1): sixteen evenly spaced values in every 4 × 4 block, turned by the entry and this frame's
// turn (zero without temporal AA).
fn fade_threshold(pixel: vec2<f32>, character: u32) -> f32 {
    let order = f32(fade_order(vec2<u32>(floor(pixel))));
    let turn = view.dither.x + fract(f32(character) * FADE_ENTRY_STEP);
    return fract((order + 0.5) / 16.0 + turn);
}

// How many of a pixel's `samples` a character faded by `fade` covers there, at `threshold`: its
// share of them, rounded by the threshold, so all of them at no fade and none fully faded. With
// one sample, the pixel is covered where the threshold is at least the fade.
fn fade_coverage(fade: f32, threshold: f32, samples: u32) -> u32 {
    let count = f32(samples);
    return u32(clamp(floor((1.0 - fade) * count + threshold), 0.0, count));
}

// The sample mask of `covered` of `samples` (at most 8): a run of them, wrapping, starting where
// the threshold says, so neighboring pixels cover different samples.
fn fade_sample_mask(covered: u32, threshold: f32, samples: u32) -> u32 {
    let all = (1u << samples) - 1u;
    let run = (1u << covered) - 1u;
    let start = min(u32(fract(threshold * 4.0) * f32(samples)), samples - 1u);
    return ((run << start) | (run >> (samples - start))) & all;
}

// Whether the proximity fade's dither leaves the pixel at `pixel` out of character `character`
// faded by `fade`: none of the main pass's `samples` there covered. Every pass that cuts a fading
// character out asks this with the main pass's sample count (each program's `FADE_SAMPLES`), so
// a single-sampled prepass keeps the pixels where the main pass covers any sample and the passes
// agree on the character's pixels.
fn faded_out(fade: f32, pixel: vec2<f32>, character: u32, samples: u32) -> bool {
    return fade_coverage(fade, fade_threshold(pixel, character), samples) == 0u;
}

// How much of the pixel at framebuffer position `at` what fades near the eye leaves out, 0 (none) to 1, by its depth
// over `range`, a view's lanes (`DepthFade`): every pass draws it at that depth, so they all cut the same pixels. No
// fade is exactly 0.
fn depth_fade(at: vec4<f32>, range: vec2<f32>) -> f32 {
    let depth = view.clip_from_view[3][2] / max(at.z, 1e-6);
    let whole = smoothstep(0.0, 1.0, saturate((depth - range.x) * range.y));
    return select(0.0, 1.0 - whole, range.y > 0.0);
}

// The upward facing (the face's normal's y) past which a surface is a floor to `solid_fade`.
const SOLID_FLOOR_FACING: f32 = 0.7;

// The metres over the height floors stay whole at (`view.solids`) in which one comes to fade like anything else: whom
// the view follows may fall past that height in a frame, and the floor mustn't go with it in one.
const SOLID_FLOOR_EASE: f32 = 0.5;

// The point seen at framebuffer position `at`, from the eye and along the view's axes.
fn from_eye(at: vec4<f32>) -> vec3<f32> {
    let depth = view.clip_from_view[3][2] / max(at.z, 1e-6);
    let ndc = vec2<f32>(2.0, -2.0) * at.xy * view.viewport.zw + vec2<f32>(-1.0, 1.0);
    let scale = vec2<f32>(view.clip_from_view[0][0], view.clip_from_view[1][1]);
    return vec3<f32>((ndc + view.clip_from_view[2].xy) / scale, -1.0) * depth;
}

// How much of the pixel there a surface of the environment leaves out, as `depth_fade` says it: none of a floor, a face
// that looks up, lies below the eye and no higher than the view says floors stay whole at. By the face and not the
// vertices' normals, which round edges off; and by the depth and not the world position, whose steps some hundred
// metres from the origin are as long as a pixel's here.
fn solid_fade(at: vec4<f32>) -> f32 {
    let point = from_eye(at);
    let across = cross(dpdx(point), dpdy(point));
    // The side the eye sees.
    let face = select(-across, across, dot(across, point) < 0.0);
    let up = view.view_from_world[1].xyz;
    let height = dot(point, up);
    let floor_below = height < 0.0 && dot(face, up) > SOLID_FLOOR_FACING * length(face);
    let over = saturate((view.position.y + height - view.solids.z) / SOLID_FLOOR_EASE);
    return depth_fade(at, view.solids.xy) * select(1.0, over, floor_below);
}

// The main pass's samples a pixel, as the view's narrowest line says them (`view.lines`).
fn view_samples() -> u32 {
    return u32(round(1.0 / view.lines.y));
}

// Whether what fades near the eye by `fade` covers none of those samples at `pixel`, so every pass leaves it out
// (`faded_out`). It is all one pattern, whatever it's of, so a post before a wall opens the same holes in both.
fn near_faded_out(fade: f32, pixel: vec2<f32>) -> bool {
    return fade > 0.0 && faded_out(fade, pixel, 0u, view_samples());
}

// Whether the scene prepass has a velocity target (`pipelines::override_constant::VELOCITY`): only
// temporal AA reads one. Without it the vertex stages leave the last frame's positions and the wind
// alone, and `current` and `previous` as zeros that no fragment reads.
override SCENE_PREPASS_VELOCITY: bool = true;

// What the scene prepass's vertex stages pass on (prepass.wgsl, and the outline hull's in
// outline.wgsl).
struct ScenePrepassVaryings {
    @builtin(position) @invariant clip_position: vec4<f32>,
    @location(0) world_normal: vec3<f32>,
    // Unjittered clip positions now and when last drawn, divided per pixel so velocity is
    // perspective-correct.
    @location(1) current: vec4<f32>,
    @location(2) previous: vec4<f32>,
}

// The scene prepass's color targets.
// The scene prepass's outline mask (`pipelines::outline_mask`): 1 where an outline hull is the
// nearest surface (M1 C4). A fading character's surfaces write 0.25 and its hulls 0.75 (M1 C7),
// which temporal AA's responsive mask reads to let the proximity fade's dither accumulate into a
// blend; GTAO leaves every hull out (above 0.5) and the character's surfaces through the
// character prepass.
const OUTLINE_MASK_LINE: f32 = 1.0;
const OUTLINE_MASK_FADING: f32 = 0.25;
const OUTLINE_MASK_FADING_LINE: f32 = 0.75;

struct ScenePrepassTargets {
    // World-space unit normal, octahedral (`oct_encode`).
    @location(0) normal: vec2<f32>,
    // Motion since the last drawn frame in texture coordinates (x right, y down): the pixel was
    // at `uv - velocity`.
    @location(1) velocity: vec2<f32>,
    // x: the outline mask. Every nearest surface replaces the previous mask, including opaque
    // surfaces drawn after a fading surface in another format or two-sided variant. y: the
    // reflection ask (M6 W10, `screen_reflections`): 0 for none, else the roughness the surface may
    // reach. Character materials and wet world surfaces ask. Only a renderer that traces
    // reflections keeps it (`Rg8Unorm`; elsewhere the target is `R8Unorm`).
    @location(2) outline: vec2<f32>,
}

// The scene prepass's targets for a pixel of a surface or hull.
fn scene_prepass_targets(in: ScenePrepassVaryings) -> ScenePrepassTargets {
    var out: ScenePrepassTargets;
    out.outline = vec2<f32>(0.0);
    out.normal = oct_encode(safe_normalize(in.world_normal));
    if SCENE_PREPASS_VELOCITY {
        let current = in.current.xy / in.current.w;
        let previous = in.previous.xy / max(in.previous.w, 1e-6);
        // NDC is y up, texture coordinates y down, and both span 2 NDC units per texture.
        let motion = (current - previous) * vec2<f32>(0.5, -0.5);
        out.velocity = select(vec2<f32>(2.0), clamp(motion, vec2<f32>(-2.0), vec2<f32>(2.0)), in.previous.w > 1e-6);
    }
    return out;
}

// The upward facing (the normal's y) from which a wet frame's surfaces ask in the scene prepass (M6 W10):
// environment.wgsl's `PUDDLE_FACING.x`, where puddles begin to stand.
const REFLECTION_ASK_FACING: f32 = 0.95;
// The roughness a wet frame asks at: environment.wgsl's `PUDDLE_ROUGHNESS` where puddles stand,
// else its `WET_FILM_ROUGHNESS`.
const REFLECTION_ASK_PUDDLE: f32 = 0.06;
const REFLECTION_ASK_FILM: f32 = 0.15;

// The reflection ask of a surface facing `normal` (M6 W10): on a wet frame (the weather's wetness or
// puddles, as `Weather::is_wet`), a surface facing up asks at the roughness its film or puddle may
// bring it to; on a dry frame nothing asks. The surfaces that read the trace fade it by their own
// roughness, so a surface that stays dry (sheltered, or of a family that doesn't wet) only costs its
// march.
fn reflection_ask(normal: vec3<f32>) -> f32 {
    let wet = frame.weather.x > 0.0 || frame.weather.y > 0.0;
    let roughness = select(REFLECTION_ASK_FILM, REFLECTION_ASK_PUDDLE, frame.weather.y > 0.0);
    return select(0.0, roughness, wet && normal.y >= REFLECTION_ASK_FACING);
}

// A mesh vertex as stored: the packed streams of `sapphire_assets::mesh::VertexStreams`, in
// vertex buffer slots 1–3 (`pipelines::{POSITION_*, SHADING, SURFACE}_ATTRIBUTES`), each bound
// at the mesh's first vertex because indices are mesh-relative. `decode_vertex` unpacks it.
struct PackedVertex {
    // Slot 1. Quantized meshes: xyz unorm16 across the mesh's bounds, w zero. f32 meshes and
    // skinned or morphed instances (their skinning outputs, `skinning.wgsl`): xyz as they are,
    // w = 1 from the vertex fetch.
    @location(0) position: vec4<f32>,
    // Slot 2: octahedral snorm16 × 2 each. The normal is in object space. The outline normal,
    // averaged over every vertex sharing a position (outlines extrude along it), is in the
    // normal's tangent frame (`outline_from_tangent_space`, M1 C4).
    @location(1) normal: vec2<f32>,
    @location(2) outline_normal: vec2<f32>,
    // Slot 3: unorm16 × 2 across the mesh's UV bounds, then the vertex color's character data
    // (linear: r ambient occlusion, g outline-width scale, b outline Z-offset scale) and, in a,
    // the vertex flags byte as unorm8 (`sapphire_assets::mesh::VertexFlags`).
    @location(3) uv: vec2<f32>,
    @location(4) color: vec4<f32>,
}

// Vertex buffer slot 0 (`pipelines::DRAW_ATTRIBUTES`), stepped per instance: the draw record.
// Draws select records with `first_instance` where supported, otherwise by binding the
// buffer at the first record and starting at instance 0. Shaders never read `instance_index`.
struct DrawRecord {
    @location(5) instance: u32,
    @location(6) material: u32,
    // The mesh's dequantization: object position = offset + scale × stored position, and
    // uv = uv_transform.xy + uv_transform.zw × stored uv.
    @location(7) position_offset: vec3<f32>,
    @location(8) position_scale: vec3<f32>,
    @location(9) uv_transform: vec4<f32>,
}

// The vertex flags' material ID field (`VertexFlags::MATERIAL_ID_MASK`).
const VERTEX_MATERIAL_ID_MASK: u32 = 7u;

// A mesh vertex, decoded to object space.
struct MeshVertex {
    position: vec3<f32>,
    normal: vec3<f32>,
    outline_normal: vec3<f32>,
    uv: vec2<f32>,
    // r: ambient occlusion; g: outline-width scale; b: outline Z-offset scale.
    color: vec3<f32>,
    // `VertexFlags` bits.
    flags: u32,
}

fn decode_vertex(packed: PackedVertex, draw: DrawRecord) -> MeshVertex {
    var vertex: MeshVertex;
    vertex.position = object_position(packed.position, draw);
    vertex.normal = oct_decode(packed.normal);
    vertex.outline_normal = outline_from_tangent_space(vertex.normal, oct_decode(packed.outline_normal));
    vertex.uv = draw.uv_transform.xy + draw.uv_transform.zw * packed.uv;
    vertex.color = packed.color.rgb;
    // Unorm8 n arrives as n / 255, which rounds back exactly.
    vertex.flags = u32(round(packed.color.a * 255.0));
    return vertex;
}

// A slot 1 position in object space. Every pass decodes positions through this, so passes that
// mark their clip position invariant compute the same depth for the same vertex.
fn object_position(position: vec4<f32>, draw: DrawRecord) -> vec3<f32> {
    return draw.position_offset + draw.position_scale * position.xyz;
}

// Normalizes, mapping a zero vector to zero instead of NaN.
fn safe_normalize(v: vec3<f32>) -> vec3<f32> {
    let length_squared = dot(v, v);
    return select(vec3<f32>(0.0), v * inverseSqrt(length_squared), length_squared > 1e-12);
}

fn safe_normalize2(v: vec2<f32>) -> vec2<f32> {
    let length_squared = dot(v, v);
    return select(vec2<f32>(0.0), v * inverseSqrt(length_squared), length_squared > 1e-12);
}

// The sky gradient in direction `dir`.
fn sky_color(dir: vec3<f32>) -> vec3<f32> {
    let y = dir.y;
    // A wide pale band above the horizon that deepens toward the zenith.
    let above = mix(frame.sky_horizon.rgb, frame.sky_zenith.rgb, sqrt(saturate(y)));
    // Below the horizon, a quick fade to the ground color.
    let below = mix(frame.sky_horizon.rgb, frame.sky_ground.rgb, saturate(-y * 5.0));
    return select(below, above, y >= 0.0);
}

// The frame's ambient light reaching a surface whose unit normal is `n`: the irradiance of a
// hemisphere of sky light above and ground light below, a blend by how far the surface faces up.
fn ambient_light(n: vec3<f32>) -> vec3<f32> {
    return mix(frame.ambient_ground.rgb, frame.ambient_sky.rgb, 0.5 + 0.5 * n.y);
}

// A character's ambient light (`CharacterAmbient`) reaching a surface whose unit normal is `n`:
// exactly `ambient_light(n)` for the frame's own hemisphere.
fn character_ambient_light(ambient: CharacterAmbient, n: vec3<f32>) -> vec3<f32> {
    return mix(ambient.ground.rgb, ambient.sky.rgb, 0.5 + 0.5 * dot(n, ambient.axis.xyz));
}

// ---------------------------------------------------------------------------------------------
// Fog (M1 W3, `sapphire_render::fog`, whose docs have the design): two distance layers and an
// exponential height layer, mixed by their optical depths along the view ray, the far one
// colored by the sky's horizon, with the key light scattered forward through them. Every world
// pass applies it at its final color (`fogged_pixel`), the sky as at infinite distance (`fogged_sky`),
// so distant geometry melts into the sky without a seam. `Fog::ray` is the same function on the
// CPU; keep the two in step.

// The distance layers fill the air up to this many meters above the camera (`fog::CEILING`).
const FOG_CEILING: f32 = 30.0;
// The sky's distance (`fog::SKY_DISTANCE`).
const FOG_SKY_DISTANCE: f32 = 1.0e6;
// The largest exponent the height layer takes (`fog::MAX_EXPONENT`), so its depth stays finite.
const FOG_MAX_EXPONENT: f32 = 30.0;
// The sky's horizon in the layers' mix, as an optical depth, where they are thin.
const FOG_HORIZON_WEIGHT: f32 = 1.0e-3;
// Below this, the height layer's (1 − e^(−x)) / x is its series.
const FOG_SERIES_BELOW: f32 = 1.0e-3;
// The optical depth, at the densities around the camera, of the stretch of a ray the layers'
// colors mix over (`fog::MIX_DEPTH`), and the least density it is measured by.
const FOG_MIX_DEPTH: f32 = 4.0;
const FOG_MIN_DENSITY: f32 = 1.0e-12;

// The fog over a view ray.
struct FogRay {
    // The share of the light behind that reaches the camera.
    transmittance: f32,
    // The fog's light: its layers' colors mixed by their optical depths (the sky's horizon where
    // they are thin).
    light: vec3<f32>,
    // The key light scattered toward the camera along the ray.
    sun: vec3<f32>,
}

// Fog volumes (M6 V2, `sapphire_render::fog`'s "Fog volumes"): how many of the frame's the pipeline loops over
// (`fog::override_constant::VOLUMES`, the tier's count). 0, which every pipeline is built with until the
// renderer first draws volumes, compiles them out: the shader is as it was without them.
override FOG_VOLUMES: u32 = 0u;
// Whether a volume thins with height (`fog::override_constant::VOLUME_FALLOFF`): off on Mobile-Low, whose
// volumes are each one density throughout.
override FOG_VOLUME_FALLOFF: bool = true;
// Whether the pipeline draws the water's fog under a surface (M6 W4, `fog::override_constant::UNDER_WATER`): off,
// which every pipeline is built with until a load declares water or the camera first goes under, compiles it out,
// so a frame out of the water is as it was without it (Metal reassociates across a uniform branch).
override FOG_UNDER_WATER: bool = false;
// A ray's direction component under this, in a volume's frame, is this in the box's slab test
// (`sapphire_look::fog::volume`'s `LEAST_COMPONENT`).
const FOG_VOLUME_LEAST_COMPONENT: f32 = 1e-30;
// Whether a ray skips the fog volumes it can't reach (M6 W28b, `fog::override_constant::VOLUME_SKIP`): those its
// view can't see (`view.fog_volumes`) and those it passes wide of (`fog_volume_reached`). Each would add a path of
// exactly 0, so the sums are the same. Off only in the arm that prices the skip (`--fog-volume-skip off`), which
// walks every volume as before it.
override FOG_VOLUME_SKIP: bool = true;
// Every fog volume a frame has, by its bit: what a ray that may leave the view takes (`fog_ray`).
const FOG_EVERY_VOLUME: u32 = 0xffffffffu;
// How far past a fog volume a ray must pass to skip it (M6 W28b, `fog::REACH_RADIUS`, `fog::REACH_DISTANCE` and
// `fog::REACH_SCALED`), far past any rounding of the shape's own test (`fog_volume_span`). A box: within its
// half-diagonal squared times the first, plus the distance squared from the eye to its centre times the second. An
// ellipsoid, in its own frame, where it is the unit sphere: within the first, plus the eye's distance squared there
// times the third, retaining the conservative bound used before projecting onto the ray.
const FOG_VOLUME_REACH_RADIUS: f32 = 1.015625;
const FOG_VOLUME_REACH_DISTANCE: f32 = 0.0009765625;
const FOG_VOLUME_REACH_SCALED: f32 = 0.0000152587890625;

// Whether the frame has fog: some layer has a density, or it has a fog volume. A uniform branch on it
// keeps frames without fog exactly as they were.
fn fog_on() -> bool {
    var on = frame.fog.near.a + frame.fog.far.a + frame.fog.height.a > 0.0;
    if FOG_VOLUMES > 0u {
        on = on || frame.fog_volumes.count.x > 0u;
    }
    if FOG_UNDER_WATER {
        on = on || under_water_on();
    }
    return on;
}

// Under water (M6 W4, `sapphire_render::fog`'s "Under water"): while the main view's near plane may reach under a
// water body's surface, the water under that surface's plane is a medium in front of the air's fog. A ray takes it
// only where it leaves the near plane under the surface, until it rises out through the plane, so a camera
// straddling the surface splits the frame along the near plane's own waterline, and a band along that line covers
// the step. Compiled in only with `FOG_UNDER_WATER`, and then a uniform branch.

// How dark the waterline's band is, a share of the water's light (`fog::WATERLINE_SHADE`).
const WATERLINE_SHADE: f32 = 0.35;

// Whether the frame draws the water's fog.
fn under_water_on() -> bool {
    return FOG_UNDER_WATER && frame.under_water.surface.w > 0.0;
}

// How much of the key light on level ground the water scatters, and how much lighter it is looking straight up than
// level, as much darker straight down (`fog::UNDER_WATER_KEY`, `UNDER_WATER_RISE`; M6 H8a).
const UNDER_WATER_KEY: f32 = 1.4;
const UNDER_WATER_RISE: f32 = 0.6;

// The water's own light along the unit vector `dir` with the camera in it (M6 H8a): its colour lit by what comes down
// into it, the sky and the key light, so a dive is bright by day and dark at night and under a storm, lighter towards
// the surface. Never by the ambient light from below, the ground's, which leaves open water near black at noon.
fn under_water_light(dir: vec3<f32>) -> vec3<f32> {
    if frame.under_water.surface.z <= 0.5 {
        // Without the water's look, by the light from below, as before it.
        return frame.under_water.color.rgb * ambient_light(vec3<f32>(0.0, -1.0, 0.0));
    }
    // The sun's alone, by day, as much as it gathers into caustics (`frame.time.y`): the moon's light leaves the night
    // dark, and a storm's sea a storm's.
    let key = frame.sun_radiance.rgb * (UNDER_WATER_KEY * saturate(frame.sun_direction.y) * frame.time.y);
    let down = ambient_light(vec3<f32>(0.0, 1.0, 0.0)) + key;
    return frame.under_water.color.rgb * down * (1.0 + UNDER_WATER_RISE * dir.y);
}

// `ray`, the air's fog over the ray from `eye` along the unit vector `dir` to what lies `distance` meters along
// it, with the water's in front of it (`GpuUnderwater::over` on the CPU): the light behind the water's stretch
// of the ray, through it, the water's own light where it isn't clear, and the waterline's band over both.
fn under_water_over(ray: FogRay, eye: vec3<f32>, dir: vec3<f32>, distance: f32) -> FogRay {
    var result = ray;
    if under_water_on() {
        let water = frame.under_water;
        let surface = water.surface.x;
        // Where the ray leaves the near plane, and how far over the surface it is there.
        let start = water.forward.w / max(dot(dir, water.forward.xyz), 1e-4);
        let entry = eye.y + dir.y * start - surface;
        var leave = distance;
        if dir.y > 0.0 {
            leave = min(distance, (surface - eye.y) / dir.y);
        }
        let length = select(0.0, max(leave - start, 0.0), entry < 0.0);
        let through = exp(-water.color.a * length);
        let band = 1.0 - smoothstep(0.0, water.surface.y, abs(entry));
        let light = under_water_light(dir);
        let behind = (ray.light + ray.sun) * (1.0 - ray.transmittance);
        let kept = ray.transmittance * through * (1.0 - band);
        let fogged = (behind * through + light * (1.0 - through)) * (1.0 - band) + light * WATERLINE_SHADE * band;
        result = FogRay(kept, fogged / max(1.0 - kept, 1e-6), vec3<f32>(0.0));
    }
    return result;
}

// A ray's path through a fog volume: where it enters and leaves, meters along it, and its optical depth over them.
struct FogVolumePath {
    enter: f32,
    leave: f32,
    depth: f32,
}

// A ray in a fog volume's own frame, where the volume is the unit sphere or cube: where it starts and its step a
// meter along it, and where along it, meters, it crosses the shape's surface (the two equal where it misses).
struct FogVolumeSpan {
    origin: vec3<f32>,
    step: vec3<f32>,
    span: vec2<f32>,
}

// The ray from `eye` along the unit vector `dir` in `volume`'s own frame, where it is the unit sphere or cube: where
// the eye stands and the ray's step a meter along it (M6 W28b). Worked out once a volume a ray and read by both the
// reach test (`fog_volume_reached`) and the span, so the two see the same floats however a compiler fuses the
// turn's products.
struct FogVolumeFrame {
    origin: vec3<f32>,
    step: vec3<f32>,
}

fn fog_volume_frame(volume: FogVolumeUniforms, eye: vec3<f32>, dir: vec3<f32>) -> FogVolumeFrame {
    let c = volume.turn.x;
    let s = volume.turn.y;
    let extents = volume.extents.xyz;
    let offset = eye - volume.center.xyz;
    let origin = vec3<f32>(c * offset.x - s * offset.z, offset.y, s * offset.x + c * offset.z) / extents;
    let step = vec3<f32>(c * dir.x - s * dir.z, dir.y, s * dir.x + c * dir.z) / extents;
    return FogVolumeFrame(origin, step);
}

// `volume`'s span of the ray from `eye` along the unit vector `dir` (M6 Z3): the one intersection every walk
// through the fog volumes takes, `fog_volume_path`'s and the beams' (`beams.wgsl`'s `beam_volumes`).
fn fog_volume_span(volume: FogVolumeUniforms, eye: vec3<f32>, dir: vec3<f32>) -> FogVolumeSpan {
    return fog_volume_span_in(volume, fog_volume_frame(volume, eye, dir));
}

// `fog_volume_span` of the ray `local` in `volume`'s frame (`fog_volume_frame`).
fn fog_volume_span_in(volume: FogVolumeUniforms, local: FogVolumeFrame) -> FogVolumeSpan {
    let origin = local.origin;
    let step = local.step;
    var span = vec2<f32>(0.0);
    if volume.turn.z > 0.5 {
        let least = vec3<f32>(FOG_VOLUME_LEAST_COMPONENT);
        let safe = select(step, least, abs(step) < least);
        let low = (vec3<f32>(-1.0) - origin) / safe;
        let high = (vec3<f32>(1.0) - origin) / safe;
        let near = min(low, high);
        let far = max(low, high);
        span = vec2<f32>(max(max(near.x, near.y), near.z), min(min(far.x, far.y), far.z));
    } else {
        let a = dot(step, step);
        // Project first to keep the unit radius even far from the eye.
        let denominator = select(1.0, a, a > 0.0);
        let nearest = -dot(origin, step) / denominator;
        let residual = origin + step * nearest;
        let room = 1.0 - dot(residual, residual);
        let half = sqrt(max(room, 0.0) / denominator);
        span = select(vec2<f32>(0.0), vec2<f32>(nearest - half, nearest + half), room > 0.0 && a > 0.0);
    }
    return FogVolumeSpan(origin, step, span);
}

// `volume`'s softness at `at`, a point in its own frame: its edge's share of its density by how many meters deep
// the point lies, a box's least distance to a face, an ellipsoid's depth in the unit sphere times its least
// extent (never more than its distance to the surface).
fn fog_volume_soft(volume: FogVolumeUniforms, at: vec3<f32>) -> f32 {
    let extents = volume.extents.xyz;
    var inset = (1.0 - length(at)) * min(min(extents.x, extents.y), extents.z);
    if volume.turn.z > 0.5 {
        let room = (vec3<f32>(1.0) - abs(at)) * extents;
        inset = min(min(room.x, room.y), room.z);
    }
    let edge = volume.extents.w;
    return select(1.0, saturate(inset / edge), edge > 0.0);
}

// `volume`'s path over the ray from `eye` along `dir` through its `ray` (`fog_volume_span`) to `distance` meters
// along it: where it enters and leaves, and its optical depth, its density thinning with height as the height
// layer's does over the path, softened by how deep the path's middle lies. Its depth is 0 where the ray misses
// it.
fn fog_volume_over(
    volume: FogVolumeUniforms,
    ray: FogVolumeSpan,
    eye: vec3<f32>,
    dir: vec3<f32>,
    distance: f32,
) -> FogVolumePath {
    let enter = max(ray.span.x, 0.0);
    let leave = min(ray.span.y, distance);
    let path = leave - enter;
    let soft = fog_volume_soft(volume, ray.origin + ray.step * (0.5 * (enter + leave)));
    var thinned = path;
    if FOG_VOLUME_FALLOFF {
        let falloff = volume.color.a;
        let entry = eye.y + dir.y * enter - volume.center.y;
        let start = exp(min(-falloff * entry, FOG_MAX_EXPONENT));
        let x = falloff * dir.y * path;
        var ratio = 1.0 - 0.5 * x;
        if abs(x) >= FOG_SERIES_BELOW {
            ratio = (1.0 - exp(min(-x, FOG_MAX_EXPONENT))) / x;
        }
        thinned = start * path * ratio;
    }
    return FogVolumePath(enter, leave, select(0.0, volume.center.w * soft * thinned, leave > enter));
}

// `volume`'s path over the ray from `eye` along the unit vector `dir` to what lies `distance` meters along it
// (`FogVolume::path` on the CPU): found through its shape in its own frame (`fog_volume_span`), its density
// thinning with height and its edge softened by how deep the path's middle lies (`fog_volume_over`).
fn fog_volume_path(volume: FogVolumeUniforms, eye: vec3<f32>, dir: vec3<f32>, distance: f32) -> FogVolumePath {
    return fog_volume_path_in(volume, fog_volume_frame(volume, eye, dir), eye, dir, distance);
}

// `fog_volume_path` of the ray already in `volume`'s frame as `local` (`fog_volume_frame`, M6 W28b).
fn fog_volume_path_in(
    volume: FogVolumeUniforms,
    local: FogVolumeFrame,
    eye: vec3<f32>,
    dir: vec3<f32>,
    distance: f32,
) -> FogVolumePath {
    return fog_volume_over(volume, fog_volume_span_in(volume, local), eye, dir, distance);
}

// Whether the ray from `eye` along the unit vector `dir` to what lies `distance` meters along it may reach `volume`
// (M6 W28b, `fog::reaches` on the CPU): whether its nearest point to the centre lies within the volume grown past
// any rounding of its shape's own test (`FOG_VOLUME_REACH_*`). A box: the sphere about it, by its half-diagonal. An
// ellipsoid: in its own frame, the ray `local` the span takes too (`fog_volume_frame`), where it is the unit sphere;
// the nearest point here is clipped to the ray's length. One it can't reach takes a path of exactly 0 through it
// (`fog_volume_over`'s `select`), so skipping it changes nothing.
fn fog_volume_reached(
    volume: FogVolumeUniforms,
    local: FogVolumeFrame,
    eye: vec3<f32>,
    dir: vec3<f32>,
    distance: f32,
) -> bool {
    let offset = volume.center.xyz - eye;
    // From the centre to the nearest point of the ray.
    let apart = offset - dir * clamp(dot(offset, dir), 0.0, distance);
    let extents = volume.extents.xyz;
    let boxed = dot(apart, apart)
        <= dot(extents, extents) * FOG_VOLUME_REACH_RADIUS + dot(offset, offset) * FOG_VOLUME_REACH_DISTANCE;
    let origin = local.origin;
    let step = local.step;
    let along = clamp(-dot(origin, step) / max(dot(step, step), FOG_VOLUME_LEAST_COMPONENT), 0.0, distance);
    let nearest = origin + step * along;
    let round = dot(nearest, nearest) <= FOG_VOLUME_REACH_RADIUS + dot(origin, origin) * FOG_VOLUME_REACH_SCALED;
    return select(round, boxed, volume.turn.z > 0.5);
}

// The shortest path a lifted share is measured over, meters (`sapphire_look::fog::volume`'s `MIN_PATH`).
const FOG_MIN_PATH: f32 = 1e-6;

// The share of a dark volume's scattered light its darkness takes out over the ray's path from `enter` to `leave`
// (`FogVolume::unlit` on the CPU): its darkness less the share the frame's lifts lift, each by
// ∫ (1 − d²/r²) over its chord through the path (`FogLift::along`), summed and held to the path's length.
fn fog_unlit(darkness: f32, eye: vec3<f32>, dir: vec3<f32>, enter: f32, leave: f32) -> f32 {
    var lifted = 0.0;
    let count = min(frame.fog_volumes.count.y, FOG_LIFT_SLOTS);
    for (var j = 0u; j < count; j += 1u) {
        let lift = frame.fog_volumes.lifts[j];
        let r2 = lift.w * lift.w;
        let offset = eye - lift.xyz;
        // The ray's nearest approach to the centre, and its distance squared there.
        let nearest = -dot(offset, dir);
        let residual = offset + dir * nearest;
        let across = dot(residual, residual);
        let room = r2 - across;
        if room > 0.0 {
            let half = sqrt(room);
            let low = max(enter - nearest, -half);
            let high = min(leave - nearest, half);
            if high > low {
                lifted += (high - low) * (1.0 - across / r2) - (high * high * high - low * low * low) / (3.0 * r2);
            }
        }
    }
    return darkness * (1.0 - saturate(lifted / max(leave - enter, FOG_MIN_PATH)));
}

// The share of the fog an instance's surfaces take: characters' (`characters` entries other than
// 0, as post's character mask has it), or the world's whole.
fn fog_share(character: u32) -> f32 {
    return select(1.0, frame.fog.light.a, character != 0u);
}

// The layers' optical depths (near, far, height) over the first `length` meters of a ray rising
// `rise` per meter from `height` meters over the height layer's base, `start` the height layer's
// density at the eye over its density at its base. Below its base the height layer holds its
// base's density (M6 H6b): a coast under the base lies in the fog the base has, not in one
// growing without end, so a ray's height depth is its stretch above the base in closed form plus
// its stretch below at the base's density.
fn fog_depths(rise: f32, length: f32, start: f32, height: f32) -> vec3<f32> {
    // The distance layers end where the ray has risen FOG_CEILING above the eye.
    var reach = length;
    // Below this rise, the ceiling is beyond any renderable ray. Guard the division itself.
    if rise >= 0x1p-122f {
        reach = min(length, FOG_CEILING / rise);
    }
    let near = frame.fog.near.a * max(reach - frame.fog.shape.x, 0.0);
    let far = frame.fog.far.a * max(reach - frame.fog.shape.y, 0.0);
    // The ray's stretches above and below the base: all above unless it starts below or falls
    // through it.
    var above = length;
    var below = 0.0;
    var first = start;
    if height < 0.0 {
        below = length;
        if rise > 0.0 {
            below = min(-height / rise, length);
        }
        above = length - below;
        first = 1.0;
    } else if rise < 0.0 && height < -rise * length {
        above = height / -rise;
        below = length - above;
    }
    // The height layer above: density × ∫ exp(−k (h0 + rise·t)) dt over the stretch, which is
    // density × exp(−k h0) × above × (1 − exp(−x)) / x with x = k · rise · above.
    let x = frame.fog.shape.z * rise * above;
    var ratio = 1.0 - 0.5 * x;
    if abs(x) >= FOG_SERIES_BELOW {
        ratio = (1.0 - exp(min(-x, FOG_MAX_EXPONENT))) / x;
    }
    return vec3<f32>(near, far, frame.fog.height.a * first * above * ratio + frame.fog.height.a * below);
}

// The fog over the ray from `eye` along the unit vector `dir` to what lies `distance` meters
// along it, `share` of it: for a ray that may leave the view (a vertex's, an outline hull's), every
// fog volume of the frame's.
fn fog_ray(eye: vec3<f32>, dir: vec3<f32>, distance: f32, share: f32) -> FogRay {
    return fog_ray_over(eye, dir, distance, share, FOG_EVERY_VOLUME);
}

// `fog_ray` for a ray through one of the view's own pixels, to a point on it (M6 W28b): only the fog
// volumes the view can see (`view.fog_volumes`), since no such ray reaches the others.
fn fog_pixel_ray(eye: vec3<f32>, dir: vec3<f32>, distance: f32, share: f32) -> FogRay {
    return fog_ray_over(eye, dir, distance, share, view.fog_volumes.x);
}

// `fog_ray`, taking only the frame's fog volumes whose bits `volumes` has, by their slots (M6 W28b):
// the others add exactly nothing to the ray, which is why it may skip them.
fn fog_ray_over(eye: vec3<f32>, dir: vec3<f32>, distance: f32, share: f32, volumes: u32) -> FogRay {
    if share == 0.0 {
        if FOG_UNDER_WATER {
            return under_water_over(FogRay(1.0, vec3<f32>(0.0), vec3<f32>(0.0)), eye, dir, distance);
        }
        return FogRay(1.0, vec3<f32>(0.0), vec3<f32>(0.0));
    }
    let rise = dir.y;
    // The eye's height over the height layer's base, and the layer's density there, held at the
    // base's below it (M6 H6b).
    let height = eye.y - frame.fog.shape.w;
    let start = exp(min(-frame.fog.shape.z * max(height, 0.0), FOG_MAX_EXPONENT));
    let depths = fog_depths(rise, distance, start, height);
    let total = depths.x + depths.y + depths.z;
    // The colors mix over the stretch of the ray the camera sees: FOG_MIX_DEPTH at the densities
    // around it, so the sky and distant geometry agree along the horizon.
    let around = frame.fog.near.a + frame.fog.far.a + frame.fog.height.a * start;
    let stretch = FOG_MIX_DEPTH / max(around, FOG_MIN_DENSITY);
    // Shorter rays (all of them in light fog) mix over their whole length: no second walk.
    var mixed = depths;
    if distance > stretch {
        mixed = fog_depths(rise, stretch, start, height);
    }
    let horizon = frame.sky_horizon.rgb;
    var ray: FogRay;
    ray.transmittance = exp(-share * total);
    ray.light = (frame.fog.near.rgb * mixed.x + frame.fog.far.rgb * horizon * mixed.y
        + frame.fog.height.rgb * mixed.z + horizon * FOG_HORIZON_WEIGHT)
        / (mixed.x + mixed.y + mixed.z + FOG_HORIZON_WEIGHT);
    // A forward lobe toward the key light, cos⁸.
    let c = saturate(dot(dir, frame.sun_direction.xyz));
    let c2 = c * c;
    let c4 = c2 * c2;
    ray.sun = frame.fog.light.rgb * (c4 * c4);
    // The frame's fog volumes add their depths to the layers' and mix their colors into the light by them. The
    // layers' sums are written again here rather than shared with the lines above, which stay as they were
    // without volumes (Metal reassociates across a change of either, `render-core`'s shader rules).
    // A frame with none takes the ray as it was, by a uniform branch on the frame's count, inside the constant's.
    // One whose volumes the ray skips every one of still takes this branch, adding nothing (M6 W28b).
    if FOG_VOLUMES > 0u {
        let count = min(frame.fog_volumes.count.x, FOG_VOLUMES);
        if count > 0u {
            var depth = 0.0;
            var lit = vec3<f32>(0.0);
            // The depth darkness takes the light from (M6 V3): a dark volume's colour is taken back out of the
            // light by its unlit share, on a uniform branch, so a frame with no dark volume adds as it did.
            var dark = 0.0;
            for (var i = 0u; i < count; i += 1u) {
                // A volume the ray can't reach adds a path of exactly 0 (M6 W28b): skipped where `volumes` leaves
                // it out, a uniform branch, and where the ray passes wide of it. No early exit (WARP's compiler).
                if !FOG_VOLUME_SKIP || (volumes & (1u << i)) != 0u {
                    var volume = frame.fog_volumes.volumes[i];
                    // The ray in the volume's frame, once, for the reach test and the span alike.
                    let local = fog_volume_frame(volume, eye, dir);
                    if !FOG_VOLUME_SKIP || fog_volume_reached(volume, local, eye, dir, distance) {
                        let path = fog_volume_path_in(volume, local, eye, dir, distance);
                        let along = path.depth;
                        depth += along;
                        lit += volume.color.rgb * along;
                        if volume.turn.w > 0.0 {
                            let unlit = fog_unlit(volume.turn.w, eye, dir, path.enter, path.leave);
                            lit -= volume.color.rgb * (along * unlit);
                            dark += along * unlit;
                        }
                    }
                }
            }
            let layers = frame.fog.near.rgb * mixed.x + frame.fog.far.rgb * horizon * mixed.y
                + frame.fog.height.rgb * mixed.z + horizon * FOG_HORIZON_WEIGHT;
            let weight = mixed.x + mixed.y + mixed.z + FOG_HORIZON_WEIGHT;
            ray.transmittance = exp(-share * (total + depth));
            ray.light = (layers + lit) / (weight + depth);
            // The key light's lobe dims by the share of the ray's depth darkness takes.
            if dark > 0.0 {
                ray.sun *= 1.0 - dark / (total + depth);
            }
        }
    }

    if FOG_UNDER_WATER {
        return under_water_over(ray, eye, dir, distance);
    }
    return ray;
}

// `color` seen through `ray`'s fog.
fn apply_fog(color: vec3<f32>, ray: FogRay) -> vec3<f32> {
    return color * ray.transmittance + (ray.light + ray.sun) * (1.0 - ray.transmittance);
}

// A world surface's final color at `position` with the frame's fog over it, `share` of it (1 for
// the world, `fog_share` for an instance's). A uniform branch: without fog, `color` exactly.
// One exit (WARP's compiler, see the outline shader). For a fragment whose `position` lies on its
// own pixel's ray (`fog_pixel_ray`); a vertex's, or a point drawn elsewhere on screen, takes
// `fogged_anywhere`.
fn fogged_pixel(color: vec3<f32>, position: vec3<f32>, share: f32) -> vec3<f32> {
    var result = color;
    if fog_on() {
        let offset = position - view.position.xyz;
        let distance = length(offset);
        let dir = offset / max(distance, 1e-6);
        result = apply_fog(color, fog_pixel_ray(view.position.xyz, dir, distance, share));
    }
    return result;
}

// `fogged_pixel` for a `position` that may lie off the view, or on a pixel's ray other than the one drawn (M6 W28b): a
// vertex's, or an outline hull's surface point, which the hull draws pushed across the screen. Every fog volume.
fn fogged_anywhere(color: vec3<f32>, position: vec3<f32>, share: f32) -> vec3<f32> {
    var result = color;
    if fog_on() {
        let offset = position - view.position.xyz;
        let distance = length(offset);
        let dir = offset / max(distance, 1e-6);
        result = apply_fog(color, fog_ray(view.position.xyz, dir, distance, share));
    }
    return result;
}

// The sky's color in the unit direction `dir` with the frame's fog over it, as at infinite
// distance: a pixel's (`fog_pixel_ray`).
fn fogged_sky(color: vec3<f32>, dir: vec3<f32>) -> vec3<f32> {
    var result = color;
    if fog_on() {
        result = apply_fog(color, fog_pixel_ray(view.position.xyz, dir, FOG_SKY_DISTANCE, 1.0));
    }
    return result;
}

// Rec. 709 luminance of linear RGB.
const LUMINANCE: vec3<f32> = vec3<f32>(0.2126, 0.7152, 0.0722);
// The narrowest light split, in N·L: far below a pixel's change on any curved surface.
const MIN_SPLIT_WIDTH: f32 = 1e-5;

// A light split: 0 below `edge - width`, 1 above `edge + width`. The width never reaches 0,
// where smoothstep's edges would meet and its result is undefined (a flat surface with no
// softness, whose N·L doesn't change across a pixel).
fn light_step(edge: f32, width: f32, x: f32) -> f32 {
    let w = max(width, MIN_SPLIT_WIDTH);
    return smoothstep(edge - w, edge + w, x);
}

// N·L scaled by `occlusion` in half-Lambert space: unchanged at 1, pushed toward -1 (the
// deepest shadow) as it falls. Exactly N·L when nothing occludes. Cast shadows and ambient
// occlusion enter light splits through it, so a shadowed point moves into the shadow side's
// tones instead of darkening them.
fn occluded(n_dot_l: f32, occlusion: f32) -> f32 {
    return n_dot_l + (occlusion - 1.0) * (n_dot_l + 1.0);
}

// The world's light model: the environment shader's (M1 W4), which foliage shares (M1 W6).

// The lit side's falloff toward a light at `n_dot_l`: Lambert's wrapped by `wrap`, 0 at
// N·L = -wrap and 1 facing the light.
fn wrapped(n_dot_l: f32, wrap: f32) -> f32 {
    return saturate((n_dot_l + wrap) / (1.0 + wrap));
}

// How far distance stylization has gone at `distance` meters: 0 up to the start (`x`), easing to
// 1 at the end (`y`).
fn distance_amount(distance: f32, stylization: vec4<f32>) -> f32 {
    let t = saturate((distance - stylization.x) / max(stylization.y - stylization.x, 1e-3));
    return t * t * (3.0 - 2.0 * t);
}

// The normal map's tangent-space normal in world space, by a tangent frame built from the
// screen derivatives of the position and UV (Schüler, "Normal Mapping Without Precomputed
// Tangents", 2013), since meshes carry no tangents yet. `sampled` is the map's X and Y in [0, 1];
// maps are OpenGL-style, as glTF's are: +Y toward decreasing v.
fn mapped_normal(
    normal: vec3<f32>,
    position_dx: vec3<f32>,
    position_dy: vec3<f32>,
    uv: MaterialUv,
    sampled: vec2<f32>,
) -> vec3<f32> {
    let dy_perp = cross(position_dy, normal);
    let dx_perp = cross(normal, position_dx);
    // These solve for the gradients of u and v along the surface, times the determinant of the
    // screen-space frame, whose sign flips with the screen's y axis (down in WebGPU) and the
    // facing; `orientation` takes it back out, so they point along increasing u and v.
    let orientation = select(1.0, -1.0, dot(position_dx, dy_perp) < 0.0);
    let tangent = (dy_perp * uv.dx.x + dx_perp * uv.dy.x) * orientation;
    let bitangent = (dy_perp * uv.dx.y + dx_perp * uv.dy.y) * orientation;
    let scale = inverseSqrt(max(max(dot(tangent, tangent), dot(bitangent, bitangent)), 1e-30));
    let xy = sampled * 2.0 - 1.0;
    let z = sqrt(saturate(1.0 - dot(xy, xy)));
    return safe_normalize((tangent * xy.x - bitangent * xy.y) * scale + normal * z);
}

// Whether `passes` holds for any pixel of this pixel's 2 × 2 quad: the same answer in all four,
// from the pass/fail value's fine derivatives, which give its neighbors' in the quad. Taken in
// uniform control flow; a branch on it is uniform per quad, so derivatives inside it stay well
// defined (the sky skips its cloud layers that way). A fragment stage that cuts pixels out discards
// the quads it cuts whole early on it and every other pixel it cuts at its one exit
// (docs/conventions.md): Apple's Metal compiler has miscompiled a per-pixel `discard` taken
// earlier.
fn quad_any(passes: bool) -> bool {
    let value = select(0.0, 1.0, passes);
    let across = dpdxFine(value);
    let down = dpdyFine(value);
    return value + abs(across) + abs(down) + abs(dpdyFine(across)) > 0.0;
}

// ---------------------------------------------------------------------------------------------
// Shadows (M1 R4, `sapphire_render::shadows`): the world key light's cascades, which hold
// environment casters alone, and each character's own shadow, a tile of the character atlas
// (desktop) or its capsule. Receivers call one of three functions:
// - `shadow_visibility()`: environment surfaces, which take the cascades and every character's
//   own shadow;
// - `cascade_visibility()`: character surfaces, which take the cascades, and the few other
//   characters' shadows the shadow planner chose for them (M5 L12, `received_visibility` in
//   character_surface.wgsl, through `character_map_lookup` and `capsule_lookup`), never their own,
//   so a character never shadows itself;
// - `cascade_visibility_once()`: outline hulls' lines (M6 P2), which take the cascades alone in
//   one 2 × 2 compare read, with no tent, no character's map and no capsule.
// Each returns the key light's visibility, 1 lit and 0 shadowed, the first two a smooth field (a
// tent filter) for the receiver's light split or terminator to threshold into a clean edge, the
// third the hardware's 2 × 2 filter, as a line a few pixels wide needs. Shadows are
// colored, never black: the receivers tint them (environment.wgsl keeps `frame.shadow_tint`
// there; characters go into their authored shade tones).
// Everything is a branch on `SHADOWS`, a pipeline constant, so pipelines without shadows compile
// to what they were before.

struct ShadowCascade {
    // xy: the square's center in light space; z: texture coordinates per meter; w: one texel in
    // meters.
    area: vec4<f32>,
    // xy: reverse-Z depth of light-space z, z × x + y; z: texels across; w: 0.
    depth: vec4<f32>,
}

struct CharacterShadowMap {
    // As ShadowCascade's.
    area: vec4<f32>,
    // xy: as ShadowCascade's; z: the light-space z where its reach ends; w: 1 / the length it
    // fades out over before that.
    depth: vec4<f32>,
    // xy: the tile's corner in the atlas's texture coordinates; zw: its size in them.
    tile: vec4<f32>,
}

struct ShadowCapsule {
    // xyz: the body's base; w: its radius.
    base: vec4<f32>,
    // xyz: its top.
    top: vec4<f32>,
}

// One spot light's tile (M5 L16), at its tile's index, which the light's record names
// (`LocalLight::cone.z`).
struct SpotShadow {
    // World space to the tile's clip space: the light's perspective, reverse-Z.
    clip_from_world: mat4x4<f32>,
    // xy: the tile's corner in the layer's texture coordinates; z: its size in them; w: its texels
    // across.
    tile: vec4<f32>,
    // x: one texel's width per meter from the light; y: the layer it is in; z: its shadow's weight.
    lens: vec4<f32>,
}

const MAX_SHADOW_CASCADES: u32 = 4u;
const MAX_CHARACTER_SHADOW_MAPS: u32 = 8u;
const MAX_SHADOW_CAPSULES: u32 = 64u;
// The capsules' entries: the 64 that cast, then a tail of one a character map that only received
// slots read (M6 P1: a map caster read by its capsule past the cap, at 64 + its map).
const SHADOW_CAPSULE_ENTRIES: u32 = 72u;
const MAX_SPOT_SHADOWS: u32 = 4u;

struct ShadowUniforms {
    // Light space's axes in the world: x, y, and z toward the key light as shadows are cast.
    light_x: vec4<f32>,
    light_y: vec4<f32>,
    light_z: vec4<f32>,
    // x: cascades; y: character maps; z: capsules; w: character entries (the face pass's).
    counts: vec4<u32>,
    // xyz: the main camera's position; w: how far the cascades reach from it.
    camera: vec4<f32>,
    // xy: one texel of the character atlas in its texture coordinates; z: a tile's texels across.
    atlas: vec4<f32>,
    cascades: array<ShadowCascade, MAX_SHADOW_CASCADES>,
    characters: array<CharacterShadowMap, MAX_CHARACTER_SHADOW_MAPS>,
    capsules: array<ShadowCapsule, SHADOW_CAPSULE_ENTRIES>,
    spots: array<SpotShadow, MAX_SPOT_SHADOWS>,
    // The storm deck's shadow (M6 V12, `cloud_shadow` below): xy where the deck's noise lies over the
    // world's origin, in tiles (0 to 1: its drift and its base's shift along the key light); z the
    // deck's cover; w how much of the key light its thickest parts take, 0 with no deck.
    clouds: vec4<f32>,
    // The deck's body baked about the camera (M6 Y4b, `cloud_body_baked` below), where the tier reads it so: xy the
    // window's first texel on the lattice, z 1 where it holds the body (0: none, and the receivers hash), w 0.
    deck_window: vec4<u32>,
    // Its texels, two to a word as unorm16 (the even one low), texel (x, y) of the lattice in slot
    // (x % CLOUD_MAP_SIDE, y % CLOUD_MAP_SIDE), slots row by row.
    deck_body: array<vec4<u32>, CLOUD_MAP_WORDS>,
    // The deck's lattice values (M6 Y4c, `cloud_value_table` below), four a vector: the 16 corners of its lattice of
    // 4 first, then the 64 of its lattice of 8, each row by row, the hash's value `f32(hash >> 8) / 2^24` (exact in
    // `f32`). Written once as the buffer is made, never by a frame.
    deck_lattice: array<vec4<f32>, CLOUD_LATTICE_WORDS>,
}

@group(0) @binding(4) var<uniform> shadows: ShadowUniforms;
// The cascades, layers of one reverse-Z depth array (1 toward the light, 0 cleared), then the spot
// layer's 2 × 2 tiles where spots cast (M5 L16).
@group(0) @binding(5) var shadow_cascades: texture_depth_2d_array;
// The characters' maps, tiles of one atlas.
@group(0) @binding(6) var character_shadows: texture_depth_2d;
// Linear, comparing with greater-equal: a receiver at or nearer the light than the nearest
// caster is lit.
@group(0) @binding(7) var shadow_sampler: sampler_comparison;

// Shadows are on (`shadows::override_constant`).
override SHADOWS: bool = false;
// The tent filter's width in texels: 5 on desktop, 3 on phones (`ShadowFilter`).
override SHADOW_TENT: u32 = 5u;
// Characters may draw shadow maps of their own (`ShadowSettings::character_shadow`, the desktop tiers'). Off
// (the phones', whose characters all cast capsules), no receiver has a map to read, and the lookups are left out:
// they never ran there, but a phone's GPU pays for a program's length whether it runs or not (an Adreno 640's main
// pass took 9% longer with them).
override CHARACTER_SHADOW_MAPS: bool = true;
// Spot lights may cast shadows (M5 L16): the local lights' loops look up the tiles of those that
// do. Off, they compile as they were before spot shadows.
override SPOT_SHADOWS: bool = false;
// The classified receiver (M6 S3, `ShadowSettings::classify`): a lookup reads its cascade's bounds,
// the nearest and the farthest caster under its whole footprint (`cascade_bounds`), before any tap,
// and its taps read the map only where its reference passes some and fails others; elsewhere each
// tap takes the value they would all have read, summed with the tent's weights as the tent sums
// them, so it reads what the tent reads to the bit on Metal, the only device where that is proven
// (lavapipe drew 167 pixels apart by up to 45 codes, cause not found: `shadows` module docs). Off,
// the lookup compiles as it was before.
override SHADOW_CLASSIFY: bool = false;
// The sun's shadow receiving, measured (M6 S3, `measure::ShadowSwitches`, a dev sandbox's alone):
// receivers read 1 while every map still draws and binds (the cascades', the characters' maps and
// capsules, environment and character receivers alike), or the cascades in one hardware-filtered
// tap (`cascade_visibility_once`) in place of the tent and the blend.
override MEASURE_NO_SHADOW_RECEIVING: bool = false;
override MEASURE_ONE_SHADOW_TAP: bool = false;
// The counter of cascade lookups by path (M6 S3, a dev sandbox's `--measure-shadow-paths`): each
// lookup leaves its path here, the costliest of the pixel's, and the environment's and foliage's
// opaque pixels write it into scene colour's alpha, where `measure.wgsl` counts it (1 classified
// lit, 2 classified shadowed, 3 filtered by the tent; 0 no lookup: past the cascades' reach).
override MEASURE_SHADOW_PATHS: bool = false;
var<private> shadow_lookup_path: u32;

// Receivers' bias (`shadows` module docs): the point moves off the surface along its normal by
// SHADOW_NORMAL_OFFSET texels, plus half the tent's width × sin θ where the light grazes it, then
// toward the light by SHADOW_DEPTH_BIAS texels.
const SHADOW_NORMAL_OFFSET: f32 = 0.5;
const SHADOW_DEPTH_BIAS: f32 = 0.25;
// Texels a lookup's center keeps from its map's edge, so the filter stays inside: half the tent
// and the bilinear footprint, with room to spare.
const SHADOW_EDGE_TEXELS: f32 = 3.5;
// The outer share of a cascade, by its half-width, that blends into the next.
const SHADOW_CASCADE_BLEND: f32 = 0.1;
// Shadows fade out from this share of their distance to all of it.
const SHADOW_FADE_START: f32 = 0.9;
// A capsule's shadow edge: soft by this share of its radius at contact, widening by this much
// per meter away from it (a 1.7° light), and gone this far from it.
const CAPSULE_SOFTNESS: f32 = 0.35;
const CAPSULE_SPREAD: f32 = 0.03;
const CAPSULE_REACH: f32 = 8.0;

// `p` in light space.
fn light_space(p: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(dot(p, shadows.light_x.xyz), dot(p, shadows.light_y.xyz), dot(p, shadows.light_z.xyz));
}

// The tent filter's taps (Castaño 2013's optimized PCF) around texel coordinate `texel` (texel
// centers at .5): up to three per axis, each a bilinear compare tap at `base + offset`, weighted.
// Lookups divide by the weights' sum as they add them, so a point every tap lights is 1 in exact
// arithmetic (under fast math it can read an ulp under 1, M6 S3) and one every tap shadows exactly 0.
struct ShadowTent {
    base: vec2<f32>,
    u: vec3<f32>,
    v: vec3<f32>,
    weight_u: vec3<f32>,
    weight_v: vec3<f32>,
    taps: u32,
}

fn shadow_tent(texel: vec2<f32>) -> ShadowTent {
    let center = floor(texel + 0.5);
    let s = texel + 0.5 - center;
    var tent: ShadowTent;
    tent.base = center - 0.5;
    if SHADOW_TENT == 3u {
        tent.taps = 2u;
        tent.weight_u = vec3<f32>(3.0 - 2.0 * s.x, 1.0 + 2.0 * s.x, 0.0);
        tent.weight_v = vec3<f32>(3.0 - 2.0 * s.y, 1.0 + 2.0 * s.y, 0.0);
        tent.u = vec3<f32>((2.0 - s.x) / tent.weight_u.x - 1.0, s.x / tent.weight_u.y + 1.0, 0.0);
        tent.v = vec3<f32>((2.0 - s.y) / tent.weight_v.x - 1.0, s.y / tent.weight_v.y + 1.0, 0.0);
    } else {
        tent.taps = 3u;
        tent.weight_u = vec3<f32>(4.0 - 3.0 * s.x, 7.0, 1.0 + 3.0 * s.x);
        tent.weight_v = vec3<f32>(4.0 - 3.0 * s.y, 7.0, 1.0 + 3.0 * s.y);
        tent.u = vec3<f32>((3.0 - 2.0 * s.x) / tent.weight_u.x - 2.0, (3.0 + s.x) / 7.0, s.x / tent.weight_u.z + 2.0);
        tent.v = vec3<f32>((3.0 - 2.0 * s.y) / tent.weight_v.x - 2.0, (3.0 + s.y) / 7.0, s.y / tent.weight_v.z + 2.0);
    }
    return tent;
}

// How far a lookup moves off its surface, in texels: SHADOW_NORMAL_OFFSET plus half the tent where
// the light grazes the surface. `slope` is sin θ of the light's angle to the normal.
fn shadow_offset_texels(slope: f32) -> f32 {
    return SHADOW_NORMAL_OFFSET + 0.5 * f32(SHADOW_TENT) * slope;
}

// Cascade `index`'s filtered visibility at light-space point `p` on a surface with light-space
// normal `n` (`slope`: sin θ to the light), and where the lookup lies: x the visibility, y its
// distance from the square's center as a share of the reach the filter allows (above 1: outside).
fn cascade_lookup(index: u32, p: vec3<f32>, n: vec3<f32>, slope: f32) -> vec2<f32> {
    let cascade = shadows.cascades[index];
    let texel = cascade.area.w;
    let at = p + n * (texel * shadow_offset_texels(slope));
    // Texture v runs down; light space's y up.
    let uv = vec2<f32>(0.5, 0.5) + (at.xy - cascade.area.xy) * cascade.area.z * vec2<f32>(1.0, -1.0);
    let size = cascade.depth.z;
    let reach = 0.5 - SHADOW_EDGE_TEXELS / size;
    let edge = max(abs(uv.x - 0.5), abs(uv.y - 0.5)) / reach;
    if edge > 1.0 {
        return vec2<f32>(1.0, edge);
    }
    let depth = saturate((at.z + texel * SHADOW_DEPTH_BIAS) * cascade.depth.x + cascade.depth.y);
    if !SHADOW_CLASSIFY {
        let tent = shadow_tent(uv * size);
        var sum = 0.0;
        var weights = 0.0;
        for (var j = 0u; j < tent.taps; j++) {
            for (var i = 0u; i < tent.taps; i++) {
                let coords = (tent.base + vec2<f32>(tent.u[i], tent.v[j])) / size;
                let lit = textureSampleCompareLevel(shadow_cascades, shadow_sampler, coords, index, depth);
                let weight = tent.weight_u[i] * tent.weight_v[j];
                sum += weight * lit;
                weights += weight;
            }
        }
        if MEASURE_SHADOW_PATHS {
            shadow_lookup_path = 3u;
        }
        return vec2<f32>(sum / weights, edge);
    }
    // Classified (M6 S3): the taps read only where the casters under its footprint part around the
    // reference; elsewhere every tap takes the one value they would all have read. The weights are
    // summed as the tent sums them either way, so a lookup whose taps all pass reads what the tent
    // reads, to the bit on Metal where it was proved (a tent of agreeing taps can land an ulp off 1
    // under fast math, which a hard 1 would move). Off Metal it isn't proven: lavapipe differs from
    // the tent, cause not found (`shadows` module docs). One exit, no read behind an early return
    // (WARP's compiler, render notes).
    let bounds = cascade_bounds(index, uv * size, size);
    let filtered = depth < bounds.x && depth >= bounds.y;
    let agreed = select(0.0, 1.0, depth >= bounds.x);
    let tent = shadow_tent(uv * size);
    var sum = 0.0;
    var weights = 0.0;
    for (var j = 0u; j < tent.taps; j++) {
        for (var i = 0u; i < tent.taps; i++) {
            var lit = agreed;
            if filtered {
                let coords = (tent.base + vec2<f32>(tent.u[i], tent.v[j])) / size;
                lit = textureSampleCompareLevel(shadow_cascades, shadow_sampler, coords, index, depth);
            }
            let weight = tent.weight_u[i] * tent.weight_v[j];
            sum += weight * lit;
            weights += weight;
        }
    }
    if MEASURE_SHADOW_PATHS {
        let path = select(select(2u, 1u, agreed == 1.0), 3u, filtered);
        shadow_lookup_path = max(shadow_lookup_path, path);
    }
    return vec2<f32>(sum / weights, edge);
}

// Texels a square of the cascades' bounds spans across (`shadows::BOUND_SQUARE`, M6 S3).
const SHADOW_BOUND_SQUARE: u32 = 8u;

// Cascade `index`'s bounds about `texel` (a lookup's texel coordinate, as `shadow_tent` takes it):
// x the nearest caster's depth (reverse-Z: the greatest), y the farthest's, over every texel within
// 4 of the tent's center either way. That holds every texel a tap reads on either filter (5 × 5's
// reach 3 texels below the center and 2 above, 3 × 3's 2 and 1, with a texel to spare for the
// filter's rounding), and lies within the 2 × 2 squares from the one 4 texels below the center. The
// bounds layer (the cascade array's last, `depth.w` names it) holds per square the extremes over it
// and its neighbours across, down and both (`shadows.wgsl`'s `fs_cascade_bounds`): each cascade a
// column of squares across, its nearest in the top half and its farthest below.
fn cascade_bounds(index: u32, texel: vec2<f32>, size: f32) -> vec2<f32> {
    let squares = u32(size) / SHADOW_BOUND_SQUARE;
    let first = floor((floor(texel + 0.5) - 4.0) / f32(SHADOW_BOUND_SQUARE));
    let square = vec2<u32>(clamp(first, vec2<f32>(0.0), vec2<f32>(f32(squares - 1u))));
    let layer = u32(shadows.cascades[index].depth.w);
    let column = index * squares + square.x;
    let nearest = textureLoad(shadow_cascades, vec2<u32>(column, square.y), layer, 0);
    let farthest = textureLoad(shadow_cascades, vec2<u32>(column, square.y + squares), layer, 0);
    return vec2<f32>(nearest, farthest);
}

// The key light's visibility at `position` past the cascades' casters, which are environment
// casters alone, and under the storm deck's shadow (M6 V12, `cloud_shadow`) wherever it falls, past
// the cascades' reach too: what character surfaces receive (anime_character.wgsl's `cast_shadow`),
// and part of what environment surfaces do. `normal` is the surface's geometric normal, unit length.
fn cascade_visibility(position: vec3<f32>, normal: vec3<f32>) -> f32 {
    if !SHADOWS || MEASURE_NO_SHADOW_RECEIVING {
        return 1.0;
    }
    if MEASURE_ONE_SHADOW_TAP {
        return cascade_visibility_once(position, normal);
    }
    return cascades_cast(position, normal) * cloud_shadow(position);
}

// The key light's visibility at `position` past the cascades' casters alone, 1 past their reach:
// `cascade_visibility` without the storm deck, which the face pass takes once a head (shadows.wgsl).
fn cascades_cast(position: vec3<f32>, normal: vec3<f32>) -> f32 {
    if !SHADOWS {
        return 1.0;
    }
    let count = min(shadows.counts.x, MAX_SHADOW_CASCADES);
    let reach = shadows.camera.w;
    let fade = smoothstep(reach * SHADOW_FADE_START, reach, distance(position, shadows.camera.xyz));
    if count == 0u || fade >= 1.0 {
        return 1.0;
    }
    let n_dot_l = dot(normal, shadows.light_z.xyz);
    let slope = sqrt(saturate(1.0 - n_dot_l * n_dot_l));
    let p = light_space(position);
    let n = light_space(normal);
    // The first cascade that holds the point, whose outer tenth blends into the next. The lookup is written once, as
    // the capsules' are below: each copy lengthens every receiver's program, and an Adreno 640 pays for that (the
    // town at Mobile-Low, GPU at 427 MHz: a main pass of 37.5 ms with the copies, 36.4 without).
    var visibility = 1.0;
    var blend = 0.0;
    for (var index = 0u; index < count; index++) {
        let lookup = cascade_lookup(index, p, n, slope);
        let holds = lookup.y <= 1.0;
        if blend > 0.0 {
            visibility = select(visibility, mix(visibility, lookup.x, blend), holds);
            break;
        }
        if holds {
            visibility = lookup.x;
            blend = smoothstep(1.0 - SHADOW_CASCADE_BLEND, 1.0, lookup.y);
            if blend <= 0.0 {
                break;
            }
        }
    }
    return mix(visibility, 1.0, fade);
}

// `cascade_visibility` in one read (M6 P2), for an outline hull's line (outline.wgsl): the first
// cascade that holds the point, at `cascade_lookup`'s normal offset and depth bias, read once through
// the comparison sampler's 2 × 2 filter, with no tent and no blend into the next cascade. A dark line
// 1 to 5 pixels wide shows no penumbra, so its shadow needs the edge's place and not its softness. The
// cascade is found without a read and the one read is taken whichever holds the point, then weighed
// out where none does: no read behind a per-pixel branch and no early return (WARP's compiler,
// outline.wgsl). Under the storm deck's shadow as `cascade_visibility` is. `normal` is the surface's
// geometric normal, unit length. It is also what `cascade_visibility` reads under
// `MEASURE_ONE_SHADOW_TAP`, and reads 1 under `MEASURE_NO_SHADOW_RECEIVING` (M6 S3's arms).
fn cascade_visibility_once(position: vec3<f32>, normal: vec3<f32>) -> f32 {
    var visibility = 1.0;
    if SHADOWS && !MEASURE_NO_SHADOW_RECEIVING {
        let count = min(shadows.counts.x, MAX_SHADOW_CASCADES);
        let reach = shadows.camera.w;
        let fade = smoothstep(reach * SHADOW_FADE_START, reach, distance(position, shadows.camera.xyz));
        let n_dot_l = dot(normal, shadows.light_z.xyz);
        let slope = sqrt(saturate(1.0 - n_dot_l * n_dot_l));
        let p = light_space(position);
        let n = light_space(normal);
        var held = false;
        var layer = 0u;
        var uv = vec2<f32>(0.5, 0.5);
        var depth = 0.0;
        for (var index = 0u; index < count; index++) {
            let cascade = shadows.cascades[index];
            let texel = cascade.area.w;
            let at = p + n * (texel * shadow_offset_texels(slope));
            let at_uv = vec2<f32>(0.5, 0.5) + (at.xy - cascade.area.xy) * cascade.area.z * vec2<f32>(1.0, -1.0);
            let edge = max(abs(at_uv.x - 0.5), abs(at_uv.y - 0.5)) / (0.5 - SHADOW_EDGE_TEXELS / cascade.depth.z);
            if !held && edge <= 1.0 {
                held = true;
                layer = index;
                uv = at_uv;
                depth = saturate((at.z + texel * SHADOW_DEPTH_BIAS) * cascade.depth.x + cascade.depth.y);
            }
        }
        let lit = textureSampleCompareLevel(shadow_cascades, shadow_sampler, uv, layer, depth);
        visibility = select(1.0, mix(lit, 1.0, fade), held);
    }
    return visibility * cloud_shadow(position);
}

// Character map `index`'s filtered visibility at light-space `p` on a surface with light-space
// normal `n` (`slope`: sin θ to the light): 1 outside its tile and past its reach.
fn character_map_lookup(index: u32, p: vec3<f32>, n: vec3<f32>, slope: f32) -> f32 {
    let map = shadows.characters[index];
    let size = shadows.atlas.z;
    let texel = map.area.w;
    let at = p + n * (texel * shadow_offset_texels(slope));
    let uv = vec2<f32>(0.5, 0.5) + (at.xy - map.area.xy) * map.area.z * vec2<f32>(1.0, -1.0);
    // Its reach ends `depth.z` away from the light, fading out before.
    let fade = saturate((at.z - map.depth.z) * map.depth.w);
    var visibility = 1.0;
    if all(uv >= vec2<f32>(0.0)) && all(uv <= vec2<f32>(1.0)) && fade > 0.0 {
        // Kept inside the tile, whose padding the character never reaches: the filter never reads
        // another character's tile.
        let inside = clamp(uv, vec2<f32>(SHADOW_EDGE_TEXELS / size), vec2<f32>(1.0 - SHADOW_EDGE_TEXELS / size));
        let atlas_uv = map.tile.xy + inside * map.tile.zw;
        let depth = saturate((at.z + texel * SHADOW_DEPTH_BIAS) * map.depth.x + map.depth.y);
        let tent = shadow_tent(atlas_uv / shadows.atlas.xy);
        var sum = 0.0;
        var weights = 0.0;
        for (var j = 0u; j < tent.taps; j++) {
            for (var i = 0u; i < tent.taps; i++) {
                let coords = (tent.base + vec2<f32>(tent.u[i], tent.v[j])) * shadows.atlas.xy;
                let lit = textureSampleCompareLevel(character_shadows, shadow_sampler, coords, depth);
                let weight = tent.weight_u[i] * tent.weight_v[j];
                sum += weight * lit;
                weights += weight;
            }
        }
        visibility = mix(1.0, sum / weights, fade);
    }
    return visibility;
}

// Spot tile `tile`'s filtered visibility (M5 L16) at `position` on a surface with geometric normal
// `normal` (unit), lit along the unit `to_light` from `distance` away: 1 outside the tile, and
// taken by the spot's weight, which falls to 0 before it gives its tile up. The same bias as the
// cascades', by the tile's texel where the point is; the filter's center is kept inside the tile,
// so it never reads a neighbour.
fn spot_visibility(tile: u32, position: vec3<f32>, normal: vec3<f32>, to_light: vec3<f32>, distance: f32) -> f32 {
    let spot = shadows.spots[min(tile, MAX_SPOT_SHADOWS - 1u)];
    let texel = spot.lens.x * distance;
    let n_dot_l = dot(normal, to_light);
    let slope = sqrt(saturate(1.0 - n_dot_l * n_dot_l));
    let at = position + normal * (texel * shadow_offset_texels(slope)) + to_light * (texel * SHADOW_DEPTH_BIAS);
    let clip = spot.clip_from_world * vec4<f32>(at, 1.0);
    if clip.w <= 0.0 {
        return 1.0;
    }
    let ndc = clip.xyz / clip.w;
    // Texture v runs down; clip y up.
    let uv = vec2<f32>(0.5 + 0.5 * ndc.x, 0.5 - 0.5 * ndc.y);
    if any(uv < vec2<f32>(0.0)) || any(uv > vec2<f32>(1.0)) {
        return 1.0;
    }
    let size = spot.tile.w;
    let inside = clamp(uv, vec2<f32>(SHADOW_EDGE_TEXELS / size), vec2<f32>(1.0 - SHADOW_EDGE_TEXELS / size));
    let layer_size = size / spot.tile.z;
    let tent = shadow_tent((spot.tile.xy + inside * spot.tile.z) * layer_size);
    let layer = u32(spot.lens.y);
    let depth = saturate(ndc.z);
    var sum = 0.0;
    var weights = 0.0;
    for (var j = 0u; j < tent.taps; j++) {
        for (var i = 0u; i < tent.taps; i++) {
            let coords = (tent.base + vec2<f32>(tent.u[i], tent.v[j])) / layer_size;
            let lit = textureSampleCompareLevel(shadow_cascades, shadow_sampler, coords, layer, depth);
            let weight = tent.weight_u[i] * tent.weight_v[j];
            sum += weight * lit;
            weights += weight;
        }
    }
    return mix(1.0, sum / weights, spot.lens.z);
}

// The key light's visibility at light-space `p` past the characters' own maps (desktop).
fn character_map_visibility(p: vec3<f32>, n: vec3<f32>, slope: f32) -> f32 {
    var visibility = 1.0;
    let count = min(shadows.counts.y, MAX_CHARACTER_SHADOW_MAPS);
    for (var index = 0u; index < count; index++) {
        visibility *= character_map_lookup(index, p, n, slope);
    }
    return visibility;
}

// Capsule `index`'s visibility at `position`: where the light's ray from the point passes closest
// to the capsule's axis, its shadow, soft by the radius and the distance (the light's angle), and
// gone past its reach.
fn capsule_lookup(index: u32, position: vec3<f32>) -> f32 {
    let l = shadows.light_z.xyz;
    let capsule = shadows.capsules[index];
    let a = capsule.base.xyz;
    let radius = capsule.base.w;
    let axis = capsule.top.xyz - a;
    let w = position - a;
    // The closest approach of the ray position + t·l (t ≥ 0) and the segment a + u·axis.
    let e = dot(axis, axis);
    let along = dot(l, axis);
    let c = dot(l, w);
    let f = dot(axis, w);
    let denominator = e - along * along;
    var u = select(0.0, (f - c * along) / denominator, denominator > 1e-8);
    u = saturate(u);
    let t = max(u * along - c, 0.0);
    u = select(0.0, saturate((f + t * along) / e), e > 1e-8);
    let d = length(w + t * l - u * axis);
    let soft = radius * CAPSULE_SOFTNESS + t * CAPSULE_SPREAD;
    let occlusion = 1.0 - smoothstep(radius - soft, radius + soft, d);
    let fade = 1.0 - smoothstep(0.75 * CAPSULE_REACH, CAPSULE_REACH, t);
    return select(1.0 - occlusion * fade, 1.0, t <= 0.0);
}

// The key light's visibility at `position` past the characters' capsules: with the capsules by
// cluster, those its cluster's mask holds, in index order; otherwise every one, up to the view's
// `frame.capsules.x`. A capsule a mask leaves out is exactly 1 at the point, so both multiply the
// same factors in the same order.
fn capsule_visibility(position: vec3<f32>) -> f32 {
    var visibility = 1.0;
    var bits = capsules_listed(position, shadows.counts.z).xy;
    // Up to a bit each, and out once none is left: counting them first (`countOneBits`) makes an Adreno 640's main
    // pass a fifth longer (the town at Mobile-Low, GPU at 427 MHz: 36.4 ms for 30.0).
    for (var taken = 0u; taken < 32u * CAPSULE_BIN_WORDS; taken++) {
        if (bits.x | bits.y) == 0u {
            break;
        }
        // The lowest capsule left, taken off its word by an `if`: an Adreno 640 keeps a bit that a `select` takes off.
        var index: u32;
        if bits.x != 0u {
            index = firstTrailingBit(bits.x);
            bits.x &= bits.x - 1u;
        } else {
            index = 32u + firstTrailingBit(bits.y);
            bits.y &= bits.y - 1u;
        }
        visibility *= capsule_lookup(index, position);
    }
    return visibility;
}

// ---------------------------------------------------------------------------------------------
// Capsules by cluster (M5 L18, `sapphire_render::lights::capsule_bins`): per cluster of the main
// view, a mask per list of the capsules that can change any point inside it, built by the CPU
// each frame on every tier. A texel a cluster (tile x across, tile y + 9 × slice down): r and g
// the shadows' (`shadows.capsules`), b and a capsule AO's (`ambient.capsules`), bit i capsule i.
// Read only while `frame.capsule_bins` is 1.
@group(0) @binding(22) var capsule_bins: texture_2d<u32>;

// Words of one list's mask: 64 capsules.
const CAPSULE_BIN_WORDS: u32 = 2u;

// The masks of the cluster world `position` lies in, through this pass's view: the same cluster
// for the jittered main view and the debug views' unjittered replay, which the CPU's bounds pad
// for.
fn capsule_bin(position: vec3<f32>) -> vec4<u32> {
    let clip = view.clip_from_world * vec4<f32>(position, 1.0);
    let ndc = clip.xy / clip.w;
    let tiles = vec2<f32>(f32(CLUSTER_TILES_X), f32(CLUSTER_TILES_Y));
    // Tile rows count down from the top, NDC y up.
    let at = vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5) * tiles;
    let tile = vec2<u32>(clamp(at, vec2<f32>(0.0), tiles - 1.0));
    let slice = cluster_slice(clip.w);
    return textureLoad(capsule_bins, vec2<u32>(tile.x, slice * CLUSTER_TILES_Y + tile.y), 0);
}

// The capsules to look up at world `position`, a bit each: xy the shadows', zw capsule AO's. With the capsules by
// cluster, its cluster's masks; otherwise the first `count` of either list, up to the view's `frame.capsules.x`. Both
// lists' loops walk these bits, so each lookup is written once (`cascades_cast`).
fn capsules_listed(position: vec3<f32>, count: u32) -> vec4<u32> {
    if frame.capsule_bins != 0u {
        return capsule_bin(position);
    }
    let first = min(count, min(frame.capsules.x, 32u * CAPSULE_BIN_WORDS));
    let low = extractBits(0xffffffffu, 0u, min(first, 32u));
    let high = extractBits(0xffffffffu, 0u, max(first, 32u) - 32u);
    return vec4<u32>(low, high, low, high);
}

// The key light's visibility at `position` on an environment surface whose geometric normal is
// `normal` (unit): past the cascades' casters and every character's own shadow, and under the storm
// deck's (through `cascade_visibility`).
fn shadow_visibility(position: vec3<f32>, normal: vec3<f32>) -> f32 {
    return past_characters(cascade_visibility(position, normal), position, normal);
}

// `visibility`, the key light's at `position` past the cascades' casters, past every character's own shadow too.
fn past_characters(visibility: f32, position: vec3<f32>, normal: vec3<f32>) -> f32 {
    if !SHADOWS || MEASURE_NO_SHADOW_RECEIVING {
        return visibility;
    }
    var past = visibility;
    let n_dot_l = dot(normal, shadows.light_z.xyz);
    let slope = sqrt(saturate(1.0 - n_dot_l * n_dot_l));
    if CHARACTER_SHADOW_MAPS {
        if shadows.counts.y > 0u {
            past *= character_map_visibility(light_space(position), light_space(normal), slope);
        }
    }
    if shadows.counts.z > 0u {
        past *= capsule_visibility(position);
    }
    return past;
}

// --- Cloud shadows (M6 V12)
//
// The storm deck's shadow on the world: the deck's body, its constants, `CLOUD_SHADOWS` and `deck_shadow`
// are clouds.wgsl's, which every program built with this file includes after it (the one copy, which light
// shafts' mask reads too, M6 V16).

// The key light kept at world `position` under the storm deck: 1 where the tier takes no cloud shadows
// or the frame has no deck. A branch on a uniform, so no pixel moves without a storm; what it costs there
// is unmeasured until the `cloud-shadows-clear` probe runs.
fn cloud_shadow(position: vec3<f32>) -> f32 {
    var light = 1.0;
    if CLOUD_SHADOWS && shadows.clouds.w > 0.0 {
        if CLOUD_DECK_MAP {
            let at = deck_place(position, shadows.light_z.xyz, shadows.clouds);
            light = deck_light(cloud_body_baked(at), shadows.clouds);
        } else if CLOUD_DECK_TABLE {
            let at = deck_place(position, shadows.light_z.xyz, shadows.clouds);
            light = deck_light(cloud_stretch(cloud_sum_table(at)), shadows.clouds);
        } else {
            light = deck_shadow(position, shadows.light_z.xyz, shadows.clouds);
        }
    }
    return light;
}

// The receivers read the deck's body from the window baked about the camera (M6 Y4b, `ShadowSettings::deck`;
// `sapphire_render::shadows::clouds`'s "Baked"): four of its texels a pixel in place of hashing eight lattice
// points. Off, `cloud_shadow` hashes and draws as it did.
override CLOUD_DECK_MAP: bool = false;
// The window's lattice, texels across a tile of the deck's noise (`clouds::MAP_LATTICE`, 4.7 m each), its side in
// them (`clouds::MAP_SIDE`, 300 m) and its words of four (`clouds::MAP_WORDS`, two texels a `u32`).
const CLOUD_MAP_LATTICE: u32 = 512u;
const CLOUD_MAP_SIDE: u32 = 64u;
const CLOUD_MAP_WORDS: u32 = 512u;

// The deck's body at `at` (0 to 1 across the tile): read between the window's four texels about it, whose middles
// hold the body's sum, then stretched as `cloud_body` stretches the hashed sum; hashed where the four aren't all in
// the window, or with no window. One exit (WARP's compiler).
fn cloud_body_baked(at: vec2<f32>) -> f32 {
    let p = at * f32(CLOUD_MAP_LATTICE) - 0.5;
    let corner = floor(p);
    let t = p - corner;
    let cell = vec2<u32>(vec2<i32>(corner) + i32(CLOUD_MAP_LATTICE)) % CLOUD_MAP_LATTICE;
    let inside = (cell + CLOUD_MAP_LATTICE - shadows.deck_window.xy) % CLOUD_MAP_LATTICE;
    var body: f32;
    if shadows.deck_window.z != 0u && all(inside < vec2<u32>(CLOUD_MAP_SIDE - 1u)) {
        let low = cell % CLOUD_MAP_SIDE;
        let high = (cell + 1u) % CLOUD_MAP_SIDE;
        let bottom = mix(cloud_map_texel(low), cloud_map_texel(vec2<u32>(high.x, low.y)), t.x);
        let top = mix(cloud_map_texel(vec2<u32>(low.x, high.y)), cloud_map_texel(high), t.x);
        body = cloud_stretch(mix(bottom, top, t.y));
    } else {
        body = cloud_body(at);
    }
    return body;
}

// The baked window's texel in `slot`, 0 to 1.
fn cloud_map_texel(slot: vec2<u32>) -> f32 {
    let index = slot.y * CLOUD_MAP_SIDE + slot.x;
    let words = shadows.deck_body[index / 8u];
    return unpack2x16unorm(words[(index / 2u) % 4u])[index % 2u];
}

// The receivers read the deck's lattice values from their table (M6 Y4c, `ShadowSettings::deck`;
// `sapphire_render::shadows::clouds`'s "Table"): eight loads a pixel in place of eight hashes, into the same
// arithmetic, so the body is the hashed one bit for bit. Off, `cloud_shadow` hashes and draws as it did.
override CLOUD_DECK_TABLE: bool = false;
// The table's vectors of four (`clouds::LATTICE_WORDS`): 16 + 64 values.
const CLOUD_LATTICE_WORDS: u32 = 20u;

// `cloud_sum` with its lattice values read from the table.
fn cloud_sum_table(at: vec2<f32>) -> f32 {
    return cloud_octaves(cloud_value_table(at, 4u, 0u), cloud_value_table(at, 8u, 16u));
}

// `cloud_value` on the lattice of `period` whose values start at the table's entry `first`.
fn cloud_value_table(at: vec2<f32>, period: u32, first: u32) -> f32 {
    let cell = cloud_cell(at, period);
    let bottom = first + cell.y.x * period;
    let top = first + cell.y.y * period;
    let c00 = cloud_lattice(bottom + cell.x.x);
    let c10 = cloud_lattice(bottom + cell.x.y);
    let c01 = cloud_lattice(top + cell.x.x);
    let c11 = cloud_lattice(top + cell.x.y);
    return cloud_mix(c00, c10, c01, c11, cell.s);
}

// The table's lattice value at `index`.
fn cloud_lattice(index: u32) -> f32 {
    let four = shadows.deck_lattice[index / 4u];
    return four[index % 4u];
}

// The shelter's exposure (M6 W6; `sapphire_render::precipitation`, whose docs have the design): the
// heights of the highest static occluder over the ground, cooked per cell and published about the
// camera as one `R16Uint` map, `shelter` its place: xy the world's x and z at its first texel's
// corner, z texels per meter, w texels a side (0: no map, everywhere open). A texel holds
// `SHELTER_ZERO + height × SHELTER_UNITS_PER_METER`, rounded up, and 0 where nothing stands. Every reader
// of the exposure (falling weather, rain on surfaces and water, wet characters, foliage's and the cover's
// snow) goes through these, binding the map and its place as it likes.
const SHELTER_ZERO: f32 = 32768.0;
const SHELTER_UNITS_PER_METER: f32 = 32.0;
// What an open texel reads as: below anything a zone holds.
const SHELTER_OPEN: f32 = -1.0e30;

// The occluder's top over the world's `xz`, in meters: SHELTER_OPEN where nothing stands, or off the map.
fn shelter_height(map: texture_2d<u32>, shelter: vec4<f32>, xz: vec2<f32>) -> f32 {
    let at = floor((xz - shelter.xy) * shelter.z);
    let size = shelter.w;
    var height = SHELTER_OPEN;
    if all(at >= vec2<f32>(0.0)) && all(at < vec2<f32>(size)) {
        let units = textureLoad(map, vec2<u32>(at), 0).r;
        height = select(SHELTER_OPEN, (f32(units) - SHELTER_ZERO) / SHELTER_UNITS_PER_METER, units != 0u);
    }
    return height;
}

// The filter below takes its four texels in one gather (M6 V5d, `sapphire_render::precipitation`'s `ShelterRead`):
// on by default, so every pipeline that reads the shelter gathers unless built with it off, which only the arm that
// prices the gather does (`--shelter-read loads`): four loads, as before V5d.
override SHELTER_GATHER: bool = true;

// How open to the sky the point `probe` is, 1 open to 0 under an occluder, filtered across the map's four
// texels nearest it so a roof's edge is a soft line rather than the map's steps: 1 everywhere with no map. The
// rain's surfaces read it a little off a surface (M6 W7: the environment's along its face, water's above it), and
// the cover off its face (cover.wgsl's `cover_exposure`). Each corner's texel is the filter's lowest texel plus its
// step (M6 V5b), where the reads once found each again from its centre in the world through `shelter_height`: the
// same texels, comparisons and weights, so the same value to the bit, at about half the arithmetic. Since M6 V5d
// one gather takes the four (`SHELTER_GATHER`): the frame group's nearest sampler at the corner the four share,
// `(low + 1) / size`, half a texel from either edge of the footprint, so the hardware picks the same 2 × 2 the loads
// read; a texel off the map, which the gather reads clamped to the map's edge, is masked open as the loads leave
// it unread, so the value is the loads' to the bit. Every reader binds the world's frame group, which holds both.
fn shelter_open(map: texture_2d<u32>, shelter: vec4<f32>, probe: vec3<f32>) -> f32 {
    if shelter.w == 0.0 {
        return 1.0;
    }
    let texel = (probe.xz - shelter.xy) * shelter.z - 0.5;
    let low = floor(texel);
    let high = low + 1.0;
    let t = texel - low;
    // Which of the filter's two columns and two rows lie on the map: off it, a texel stands open.
    let lows = low >= vec2<f32>(0.0) & low < vec2<f32>(shelter.w);
    let highs = high >= vec2<f32>(0.0) & high < vec2<f32>(shelter.w);
    var open: vec4<f32>;
    if SHELTER_GATHER {
        // w the lowest texel, z the next along x, x the next along z, y the highest.
        let units = textureGather(0, map, character_sampler, high / shelter.w);
        open = vec4<f32>(
            shelter_units_open(units.w, lows.x && lows.y, probe.y),
            shelter_units_open(units.z, highs.x && lows.y, probe.y),
            shelter_units_open(units.x, lows.x && highs.y, probe.y),
            shelter_units_open(units.y, highs.x && highs.y, probe.y),
        );
    } else {
        open = vec4<f32>(
            shelter_texel_open(map, low, lows.x && lows.y, probe.y),
            shelter_texel_open(map, vec2<f32>(high.x, low.y), highs.x && lows.y, probe.y),
            shelter_texel_open(map, vec2<f32>(low.x, high.y), lows.x && highs.y, probe.y),
            shelter_texel_open(map, high, highs.x && highs.y, probe.y),
        );
    }
    return mix(mix(open.x, open.y, t.x), mix(open.z, open.w, t.x), t.y);
}

// `shelter_texel_open` for a texel's gathered `units`: open off the map, where `on` is false.
fn shelter_units_open(units: u32, on: bool, y: f32) -> f32 {
    let height = select(SHELTER_OPEN, (f32(units) - SHELTER_ZERO) / SHELTER_UNITS_PER_METER, on && units != 0u);
    return select(1.0, 0.0, y < height);
}

// Whether a point at height `y` stands open over the shelter map's texel `at`, 1 or 0, where `on` says the texel lies
// on the map: `shelter_height`'s read, from the texel itself.
fn shelter_texel_open(map: texture_2d<u32>, at: vec2<f32>, on: bool, y: f32) -> f32 {
    var height = SHELTER_OPEN;
    if on {
        let units = textureLoad(map, vec2<u32>(at), 0).r;
        height = select(SHELTER_OPEN, (f32(units) - SHELTER_ZERO) / SHELTER_UNITS_PER_METER, units != 0u);
    }
    return select(1.0, 0.0, y < height);
}

// Whether `position` is under the open sky (1) or below an occluder (0), along a fall of `slant`
// meters across for each meter down: one step back up the slant to the occluder's height, so rain
// driven under an eave on its lee side reaches the wall. `slant` 0 asks straight up.
fn shelter_exposure(map: texture_2d<u32>, shelter: vec4<f32>, position: vec3<f32>, slant: vec2<f32>) -> f32 {
    let above = shelter_height(map, shelter, position.xz);
    let back = position.xz - slant * max(above - position.y, 0.0);
    return select(1.0, 0.0, position.y < shelter_height(map, shelter, back));
}
