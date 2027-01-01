// The prepasses (M1 R2, spec §5.12): passes over the frame's opaque meshes that draw nothing
// visible, for later passes to read.
//
// - Character prepass (`vs_character_prepass`, `fs_character_prepass`; M1 C5): the opaque and
//   alpha-tested anime character surfaces of the instances the frame lists as characters, static
//   or skinned, into a depth target and an ID target of their own (the `character_prepass`
//   module): each pixel's character entry and part (`character_id`, frame.wgsl), twice. Hair
//   draws last through a pipeline that writes the first alone, so the second keeps the nearest
//   surface that isn't hair: the eye depth mask (M1 C6). The anime character shader's
//   depth-offset rim, the bangs' shadow on faces, eyes through the bangs and the eyes' layers
//   read them, on every tier, and temporal AA's responsive mask reads the depth. Its layout has
//   no group 0, which binds both targets; the ID is the vertex stage's, from the instance and the
//   material block.
// - Scene prepass (`vs_scene_prepass`, `fs_scene_prepass`): every opaque instance, into depth,
//   world normals and velocity, for TAA (R7, outlines M1 P1), GTAO and screen-space
//   edges. Characters move by their skinned positions, this frame's and the last drawn one's
//   (vertex slot 4); static meshes by their instance's transform since it was last drawn; both
//   by the camera's. The outline hulls follow the surfaces into the same targets
//   (`vs_outline_prepass` in outline.wgsl, M1 C4), with their line's velocity (M1 P1).
//
// Both compute the clip position exactly as the main pass's vertex stages do (`object_position`,
// then the instance transform, then the view), and mark it invariant, so a prepass's depth is
// the main pass's for the same geometry.
//
// Under temporal AA (M1 R7) the view's projection is jittered; velocity compares unjittered clip
// positions, so geometry that holds still has exactly zero velocity whatever the jitter.
//
// Masked prepasses (`*_masked`, M1 C7): the alpha-tested anime character variants draw into both
// through pipelines of their own, whose fragments keep the pixels the main pass keeps: the
// alpha test (the base color's alpha × its map's against the material's cutoff, for materials
// that alpha-test) and the proximity fade's dither (frame.wgsl's `faded_out`; under MSAA the
// pixels where the main pass covers any sample), whose opaque draws the draw list moves to those
// variants while a character fades. Alpha-tested hair has a masked twin of hair's pipeline,
// which writes the nearest surface's ID alone and draws last with it. So the rim and the bangs'
// shadow, eyes
// through hair, the eye layers, temporal AA's responsive mask and reprojection, and GTAO see a
// character where it is drawn, and what lies behind it through its cutouts and holes, as foliage
// is cut out of the scene prepass (M1 W6). Opaque surfaces keep the plain pipelines, which read
// no texture and never discard. The masked ones bind the anime character family's group 3 (its
// base color map) and read the surface stream's UVs; the fade and the character's entry come
// from the instance.
//
// They keep a dissolving character's pixels and a see-through region's as the main pass does
// too (M5 L11; `see_through_fade` and `dissolve_noise` in materials.wgsl): the dissolve from the
// instance, as the fade, and the region from the control map or the vertex's material ID.
//
// Two-sided surfaces (M1 C8): two-sided anime character variants draw into both through copies
// of the plain or masked pipelines that cull nothing, built with the first such variant. The
// scene prepass's write a back face's normal flipped (`PERMUTATION_TWO_SIDED`), the side the
// main pass shades. Their outline hulls are every variant's.
//
// Masked casters (`*_shadow_caster_masked`, M5 L12): the alpha-tested anime character variants
// cast into the shadow maps through a pipeline of their own, which cuts as the masked prepasses do
// but for the proximity fade. Its layout is the masked character prepass's, with the shared
// casters' raster bias.

// `ScenePrepassVaryings` and `ScenePrepassTargets` are frame.wgsl's: the outline hull's prepass
// (outline.wgsl, M1 C4) writes the same targets.

struct CharacterPrepassVaryings {
    @builtin(position) @invariant clip_position: vec4<f32>,
    @location(0) @interpolate(flat) id: u32,
}

@vertex
fn vs_character_prepass(@location(0) position: vec4<f32>, draw: DrawRecord) -> CharacterPrepassVaryings {
    let instance = instances[draw.instance];
    let world_position = instance.world_from_object * vec4<f32>(object_position(position, draw), 1.0);
    var out: CharacterPrepassVaryings;
    out.clip_position = view.clip_from_world * world_position;
    out.id = character_id(instance.character, materials[draw.material].modes.z);
    return out;
}

// R the nearest surface's ID, G the nearest non-hair surface's: hair's pipeline writes R alone.
@fragment
fn fs_character_prepass(in: CharacterPrepassVaryings) -> @location(0) vec2<u32> {
    return vec2<u32>(in.id);
}

@vertex
fn vs_scene_prepass(
    @location(0) position: vec4<f32>,
    @location(1) normal: vec2<f32>,
    // Slot 4: where the vertex was when last drawn, in slot 1's format. Static meshes bind
    // their own positions again.
    @location(10) previous_position: vec4<f32>,
    draw: DrawRecord,
) -> CharacterScenePrepassVaryings {
    let instance = instances[draw.instance];
    let world_position = instance.world_from_object * vec4<f32>(object_position(position, draw), 1.0);
    var out: CharacterScenePrepassVaryings;
    out.clip_position = view.clip_from_world * world_position;
    if SCENE_PREPASS_VELOCITY {
        let previous_world =
            instance.previous_world_from_object * vec4<f32>(object_position(previous_position, draw), 1.0);
        out.current = view.unjittered_clip_from_world * world_position;
        out.previous = view.previous_clip_from_world * previous_world;
    }
    out.world_normal = instance.normal_from_object * oct_decode(normal);
    // An anime character surface asks by its material, the world's by the per-pixel wetness test. The
    // two-sided pipelines draw nothing but the first, nor does the one-sided one with the passes apart, where
    // it draws the listed characters' own. The other draws the world's, and always the parts of a listed
    // character that are of another family, whose material isn't in this table.
    let own = PERMUTATION_TWO_SIDED || (CHARACTERS_APART && instance.character != 0u);
    out.id = u32(own);
    if REFLECTION_ASK && own {
        out.ask = character_reflection_ask(draw.material);
    }
    return out;
}

// Two-sided anime character surfaces (M1 C8): their pipelines cull nothing, and back faces
// write the flipped normal, the side the main pass shades (`facing` in anime_character.wgsl).
override PERMUTATION_TWO_SIDED: bool = false;

// The normal of the side the camera sees: one-sided pipelines cull back faces.
fn facing_normal(normal: vec3<f32>, front: bool) -> vec3<f32> {
    return select(normal, -normal, PERMUTATION_TWO_SIDED && !front);
}

// Whether the scene prepasses and the character section ask for traced reflections (M6 W10,
// `screen_reflections::override_constant::ASK`): set on a renderer that traces them, which keeps the
// ask in the outline mask's G (`reflection_ask` in frame.wgsl; the environment's cut prepass has its own).
override REFLECTION_ASK: bool = false;
// Whether the pipeline draws the anime characters' one-sided surfaces and nothing else, the listed ones' among
// them, as the scene prepass has one where the character prepass is a pass of its own
// (`RenderSettings::measure_separate_prepasses`).
override CHARACTERS_APART: bool = false;
// The metallic from which a character's region reflects (anime_character.wgsl's `REFLECTS`), and
// the roughness past which a surface takes none of the trace (reflections.wgsl's
// `SCREEN_REFLECTION_ROUGHNESS.y`).
const REFLECTION_ASK_METALLIC: f32 = 0.9;
const REFLECTION_ASK_ROUGHEST: f32 = 0.35;
// The least ask the mask holds above 0 (one step of `Rg8Unorm`).
const REFLECTION_ASK_LEAST: f32 = 0.003921569;

// A character material's reflection ask (M6 W10), wet or dry: the least roughness of its regions
// whose reflection add (`CHARACTER_FLAG_REFLECTION`) reflects at their own metallic under the
// roughness the read takes, else 0. By the material, not the pixel: the section reads neither the
// vertex's region nor the layer mask's metallic, so the rest of a metal's material asks too and only
// costs its march, and the reflection add's own gate keeps the trace to the metal.
fn character_reflection_ask(material: u32) -> f32 {
    let modes = materials[material].modes;
    var least = 2.0;
    if (modes.x & CHARACTER_FLAG_REFLECTION) != 0u {
        let regions = min(max(modes.y, 1u), 8u);
        for (var region = 0u; region < regions; region++) {
            let reflects = materials[material].layer_regions[region].surface;
            if reflects.x > REFLECTION_ASK_METALLIC && reflects.y < REFLECTION_ASK_ROUGHEST {
                least = min(least, reflects.y);
            }
        }
    }
    return select(0.0, max(least, REFLECTION_ASK_LEAST), least <= 1.0);
}

@fragment
fn fs_scene_prepass(in: CharacterScenePrepassVaryings, @builtin(front_facing) front: bool) -> ScenePrepassTargets {
    let normal = facing_normal(in.world_normal, front);
    var targets = scene_prepass_targets(ScenePrepassVaryings(in.clip_position, normal, in.current, in.previous));
    if REFLECTION_ASK {
        targets.outline.y = select(reflection_ask(safe_normalize(normal)), in.ask, in.id != 0u);
    }
    return targets;
}

// The environment's opaque surfaces near the eye (`pipelines::SurfaceVariant::NEAR`): what the scene prepass draws,
// without the pixels `solid_fade` leaves out. A main pass testing `Equal` against this depth then draws them through
// their opaque pipeline, cut alike.
struct NearScenePrepassVaryings {
    @builtin(position) @invariant clip_position: vec4<f32>,
    @location(0) world_normal: vec3<f32>,
    @location(1) current: vec4<f32>,
    @location(2) previous: vec4<f32>,
    @location(3) world_position: vec3<f32>,
}

@vertex
fn vs_near_scene_prepass(
    @location(0) position: vec4<f32>,
    @location(1) normal: vec2<f32>,
    @location(10) previous_position: vec4<f32>,
    draw: DrawRecord,
) -> NearScenePrepassVaryings {
    let instance = instances[draw.instance];
    let world_position = instance.world_from_object * vec4<f32>(object_position(position, draw), 1.0);
    var out: NearScenePrepassVaryings;
    out.clip_position = view.clip_from_world * world_position;
    if SCENE_PREPASS_VELOCITY {
        let previous_world =
            instance.previous_world_from_object * vec4<f32>(object_position(previous_position, draw), 1.0);
        out.current = view.unjittered_clip_from_world * world_position;
        out.previous = view.previous_clip_from_world * previous_world;
    }
    out.world_normal = instance.normal_from_object * oct_decode(normal);
    out.world_position = world_position.xyz;
    return out;
}

@fragment
fn fs_near_scene_prepass(in: NearScenePrepassVaryings) -> ScenePrepassTargets {
    let fade = solid_fade(in.clip_position, in.world_position, dpdx(in.world_position), dpdy(in.world_position));
    let surface = ScenePrepassVaryings(in.clip_position, in.world_normal, in.current, in.previous);
    var targets = scene_prepass_targets(surface);
    if REFLECTION_ASK {
        targets.outline.y = reflection_ask(safe_normalize(in.world_normal));
    }
    if near_faded_out(fade, in.clip_position.xy) {
        discard;
    }
    return targets;
}

// The vertex's material ID from the surface stream's vertex color, whose alpha holds the vertex
// flags as unorm8 (`decode_vertex` in frame.wgsl).
fn vertex_material_id(color: vec4<f32>) -> u32 {
    return u32(round(color.a * 255.0)) & VERTEX_MATERIAL_ID_MASK;
}

// The main pass's samples a pixel, for the masked prepasses' dither (M1 C7; `faded_out` in
// frame.wgsl): set under MSAA, so they keep the pixels where the main pass covers any sample of
// a fading character; 1 otherwise.
override FADE_SAMPLES: u32 = 1u;

// The anime character family's group 3, as anime_character.wgsl binds it
// (`AnimeCharacterMaterial::TEXTURE_SLOTS`): the masked prepasses read the base color map, and
// the control map's material IDs for see-through regions (M5 L11).
@group(3) @binding(0) var base_color_map: texture_2d<f32>;
@group(3) @binding(1) var control_map: texture_2d<f32>;
@group(3) @binding(8) var material_sampler: sampler;
@group(3) @binding(10) var material_id_sampler: sampler;

// The control map's material IDs, k stored as k / (levels - 1) (anime_character.wgsl's
// `MATERIAL_ID_LEVELS`).
const PREPASS_MATERIAL_ID_LEVELS: f32 = 8.0;

// The region a pixel of `material` at `uv` shades with, as the main pass picks it: the control
// map's material ID, unfiltered (`control_material_id` in anime_character.wgsl), or the vertex's
// `vertex_region` without one, clamped to the material's regions.
fn masked_region(material: u32, uv: vec2<f32>, vertex_region: u32) -> u32 {
    let modes = materials[material].modes;
    var region = vertex_region;
    if material_has_texture(modes, CHARACTER_CONTROL) {
        let sampled = textureSampleLevel(control_map, material_id_sampler, uv, 0.0);
        let level = material_swizzle(sampled, materials[material].swizzles, CHARACTER_CONTROL).a;
        region = u32(round(saturate(level) * (PREPASS_MATERIAL_ID_LEVELS - 1.0)));
    }
    return min(region, max(modes.y, 1u) - 1u);
}

// What a masked prepass needs to cut a pixel as the main pass does, besides its position.
struct MaskedCut {
    material: u32,
    // The surface's coordinates, with their screen derivatives.
    uv: MaterialUv,
    // The character's entry, how far it has faded and dissolved, and the vertex's material ID.
    character: u32,
    fade: f32,
    dissolve: f32,
    vertex_region: u32,
}

// How far the dither leaves out the pixel of `cut` (`see_through_fade`).
fn masked_fade(cut: MaskedCut) -> f32 {
    var fade = cut.fade;
    if (materials[cut.material].modes.x & CHARACTER_FLAG_SEE_THROUGH) != 0u {
        fade = see_through_fade(cut.material, masked_region(cut.material, cut.uv.uv, cut.vertex_region), fade);
    }
    return fade;
}

// Whether a masked prepass keeps the pixel at `pixel` of an anime character surface, `cut`:
// not cut by its alpha test, nor by the dissolve, nor left out by its dither at `fade`
// (`masked_fade`). The alpha test reads the surface's own coordinates, as the main pass's does:
// an eye's parallax moves its color alone (`iris_parallax` in anime_character.wgsl, review
// RS-004).
fn masked_keeps(cut: MaskedCut, pixel: vec2<f32>, fade: f32) -> bool {
    let material = cut.material;
    let uv = cut.uv;
    let modes = materials[material].modes;
    var alpha = materials[material].base_color.a;
    if material_has_texture(modes, CHARACTER_BASE_COLOR) {
        let sampled = material_sample(base_color_map, material_sampler, uv);
        alpha *= material_swizzle(sampled, materials[material].swizzles, CHARACTER_BASE_COLOR).a;
    }
    let tested = (modes.x & CHARACTER_FLAG_ALPHA_TEST) != 0u;
    let alpha_cut = tested && alpha < materials[material].split.w;
    let dissolved = cut.dissolve > 0.0 && !dissolve_keeps(dissolve_noise(material, uv.uv), cut.dissolve);
    return !alpha_cut && !dissolved && !faded_out(fade, pixel, cut.character, FADE_SAMPLES);
}

// An alpha-tested or fading character in the character prepass: its ID, and what the cut needs.
struct MaskedCharacterPrepassVaryings {
    @builtin(position) @invariant clip_position: vec4<f32>,
    @location(0) @interpolate(flat) id: u32,
    @location(1) @interpolate(flat) material: u32,
    @location(2) @interpolate(flat) fade: f32,
    @location(3) uv: vec2<f32>,
    // M5 L11: how far the character has dissolved, and the vertex's material ID.
    @location(4) @interpolate(flat) dissolve: f32,
    @location(5) @interpolate(flat) vertex_region: u32,
}

@vertex
fn vs_character_prepass_masked(
    @location(0) position: vec4<f32>,
    // Slot 3: the surface stream's UVs, and the vertex color, whose alpha holds the vertex flags.
    @location(3) uv: vec2<f32>,
    @location(4) color: vec4<f32>,
    draw: DrawRecord,
) -> MaskedCharacterPrepassVaryings {
    let instance = instances[draw.instance];
    let world_position = instance.world_from_object * vec4<f32>(object_position(position, draw), 1.0);
    var out: MaskedCharacterPrepassVaryings;
    out.clip_position = view.clip_from_world * world_position;
    out.id = character_id(instance.character, materials[draw.material].modes.z);
    out.material = draw.material;
    out.fade = instance.fade;
    out.uv = draw.uv_transform.xy + draw.uv_transform.zw * uv;
    out.dissolve = instance.dissolve;
    out.vertex_region = vertex_material_id(color);
    return out;
}

// The IDs where the main pass keeps the pixel, as `fs_character_prepass` writes them: alpha-tested
// hair's pipeline writes R alone too (M1 C6).
@fragment
fn fs_character_prepass_masked(in: MaskedCharacterPrepassVaryings) -> @location(0) vec2<u32> {
    let uv = MaterialUv(in.uv, dpdx(in.uv), dpdy(in.uv));
    let entry = in.id & CHARACTER_ID_ENTRY_MASK;
    let cut = MaskedCut(in.material, uv, entry, in.fade, in.dissolve, in.vertex_region);
    if !masked_keeps(cut, in.clip_position.xy, masked_fade(cut)) {
        discard;
    }
    return vec2<u32>(in.id);
}

// An alpha-tested or fading character in the scene prepass: `ScenePrepassVaryings`, and what the
// cut needs.
struct MaskedScenePrepassVaryings {
    @builtin(position) @invariant clip_position: vec4<f32>,
    @location(0) world_normal: vec3<f32>,
    @location(1) current: vec4<f32>,
    @location(2) previous: vec4<f32>,
    @location(3) uv: vec2<f32>,
    @location(4) @interpolate(flat) material: u32,
    @location(5) @interpolate(flat) fade: f32,
    @location(6) @interpolate(flat) character: u32,
    // M5 L11: how far the character has dissolved, and the vertex's material ID.
    @location(7) @interpolate(flat) dissolve: f32,
    @location(8) @interpolate(flat) vertex_region: u32,
}

@vertex
fn vs_scene_prepass_masked(
    @location(0) position: vec4<f32>,
    @location(1) normal: vec2<f32>,
    @location(3) uv: vec2<f32>,
    @location(4) color: vec4<f32>,
    @location(10) previous_position: vec4<f32>,
    draw: DrawRecord,
) -> MaskedScenePrepassVaryings {
    let instance = instances[draw.instance];
    let world_position = instance.world_from_object * vec4<f32>(object_position(position, draw), 1.0);
    var out: MaskedScenePrepassVaryings;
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
    out.fade = instance.fade;
    out.character = instance.character;
    out.dissolve = instance.dissolve;
    out.vertex_region = vertex_material_id(color);
    return out;
}

// `ScenePrepassTargets` and the outline mask, which a fading character's surfaces mark (M1 C7):
// the masked pipeline writes it, its alpha-tested surfaces 0, as the target is cleared.
struct MaskedScenePrepassTargets {
    @location(0) normal: vec2<f32>,
    @location(1) velocity: vec2<f32>,
    // The outline mask and the character material's reflection ask.
    @location(2) outline: vec2<f32>,
}

// The targets where the main pass keeps the pixel.
@fragment
fn fs_scene_prepass_masked(
    in: MaskedScenePrepassVaryings,
    @builtin(front_facing) front: bool,
) -> MaskedScenePrepassTargets {
    let uv = MaterialUv(in.uv, dpdx(in.uv), dpdy(in.uv));
    let normal = facing_normal(in.world_normal, front);
    let targets = scene_prepass_targets(ScenePrepassVaryings(in.clip_position, normal, in.current, in.previous));
    let cut = MaskedCut(in.material, uv, in.character, in.fade, in.dissolve, in.vertex_region);
    let fade = masked_fade(cut);
    // A see-through region marks the mask as a fading character does (M5 L11).
    let outline = select(0.0, OUTLINE_MASK_FADING, fade > 0.0);
    if !masked_keeps(cut, in.clip_position.xy, fade) {
        discard;
    }
    // Every surface here is an anime character one, on a listed character or a prop.
    var ask = 0.0;
    if REFLECTION_ASK {
        ask = character_reflection_ask(in.material);
    }
    return MaskedScenePrepassTargets(targets.normal, targets.velocity, vec2<f32>(outline, ask));
}

// The character prepass inside the scene prepass (M6 F4; `*_character_scene_prepass*`): on a renderer
// whose scene prepass runs, the listed characters' depth-writing surfaces draw once, first in that
// pass and in the character prepass's order (hair last), into the scene prepass's targets and the
// character prepass's IDs and depth, packed in one colour target, since the depth attachment is the
// scene's and a pass binds four colour targets at the device floor: R and G the IDs, as the
// character prepass writes them (hair's pipelines write R alone), B and A the depth's bits. Drawn
// before anything else, a fragment passes the depth test only where it is the nearest character
// so far, so the last one written is the nearest, the value the character prepass's own depth
// holds; `fs_character_depth` then unpacks it into that pass's targets. The vertex stages are
// the scene prepass's, with the ID the character prepass's, and the fragments' targets the scene
// prepass's, so each target holds what the two passes wrote apart.

struct CharacterScenePrepassVaryings {
    @builtin(position) @invariant clip_position: vec4<f32>,
    @location(0) world_normal: vec3<f32>,
    @location(1) current: vec4<f32>,
    @location(2) previous: vec4<f32>,
    @location(3) @interpolate(flat) id: u32,
    // The material's reflection ask (M6 W10, `character_reflection_ask`): 0 without `REFLECTION_ASK`.
    @location(4) @interpolate(flat) ask: f32,
}

// The scene prepass's targets (`ScenePrepassTargets`, `MaskedScenePrepassTargets`), then the
// character prepass's IDs and depth, packed (`character_values`).
struct CharacterScenePrepassTargets {
    @location(0) normal: vec2<f32>,
    @location(1) velocity: vec2<f32>,
    @location(2) outline: vec2<f32>,
    @location(3) character: vec4<u32>,
}

// The ID in R and G and the depth's bits in B and A, low half first, which `fs_character_depth`
// puts back together bit for bit.
fn character_values(id: u32, depth: f32) -> vec4<u32> {
    let bits = bitcast<u32>(depth);
    return vec4<u32>(id, id, bits & 0xffffu, bits >> 16u);
}

@vertex
fn vs_character_scene_prepass(
    @location(0) position: vec4<f32>,
    @location(1) normal: vec2<f32>,
    @location(10) previous_position: vec4<f32>,
    draw: DrawRecord,
) -> CharacterScenePrepassVaryings {
    let instance = instances[draw.instance];
    let world_position = instance.world_from_object * vec4<f32>(object_position(position, draw), 1.0);
    var out: CharacterScenePrepassVaryings;
    out.clip_position = view.clip_from_world * world_position;
    if SCENE_PREPASS_VELOCITY {
        let previous_world =
            instance.previous_world_from_object * vec4<f32>(object_position(previous_position, draw), 1.0);
        out.current = view.unjittered_clip_from_world * world_position;
        out.previous = view.previous_clip_from_world * previous_world;
    }
    out.world_normal = instance.normal_from_object * oct_decode(normal);
    out.id = character_id(instance.character, materials[draw.material].modes.z);
    out.ask = 0.0;
    if REFLECTION_ASK {
        out.ask = character_reflection_ask(draw.material);
    }
    return out;
}

@fragment
fn fs_character_scene_prepass(
    in: CharacterScenePrepassVaryings,
    @builtin(front_facing) front: bool,
) -> CharacterScenePrepassTargets {
    let normal = facing_normal(in.world_normal, front);
    let targets = scene_prepass_targets(ScenePrepassVaryings(in.clip_position, normal, in.current, in.previous));
    return CharacterScenePrepassTargets(
        targets.normal,
        targets.velocity,
        vec2<f32>(targets.outline.x, in.ask),
        character_values(in.id, in.clip_position.z),
    );
}

struct MaskedCharacterScenePrepassVaryings {
    @builtin(position) @invariant clip_position: vec4<f32>,
    @location(0) world_normal: vec3<f32>,
    @location(1) current: vec4<f32>,
    @location(2) previous: vec4<f32>,
    @location(3) uv: vec2<f32>,
    @location(4) @interpolate(flat) material: u32,
    @location(5) @interpolate(flat) fade: f32,
    @location(6) @interpolate(flat) character: u32,
    @location(7) @interpolate(flat) dissolve: f32,
    @location(8) @interpolate(flat) vertex_region: u32,
    @location(9) @interpolate(flat) id: u32,
    // The material's reflection ask (M6 W10, `character_reflection_ask`): 0 without `REFLECTION_ASK`.
    @location(10) @interpolate(flat) ask: f32,
}

@vertex
fn vs_character_scene_prepass_masked(
    @location(0) position: vec4<f32>,
    @location(1) normal: vec2<f32>,
    @location(3) uv: vec2<f32>,
    @location(4) color: vec4<f32>,
    @location(10) previous_position: vec4<f32>,
    draw: DrawRecord,
) -> MaskedCharacterScenePrepassVaryings {
    let instance = instances[draw.instance];
    let world_position = instance.world_from_object * vec4<f32>(object_position(position, draw), 1.0);
    var out: MaskedCharacterScenePrepassVaryings;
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
    out.fade = instance.fade;
    out.character = instance.character;
    out.dissolve = instance.dissolve;
    out.vertex_region = vertex_material_id(color);
    out.id = character_id(instance.character, materials[draw.material].modes.z);
    out.ask = 0.0;
    if REFLECTION_ASK {
        out.ask = character_reflection_ask(draw.material);
    }
    return out;
}

// The targets where the main pass keeps the pixel, cut as `fs_scene_prepass_masked` cuts it: a
// listed character's entry is its instance's, so the character prepass's cut is the same.
@fragment
fn fs_character_scene_prepass_masked(
    in: MaskedCharacterScenePrepassVaryings,
    @builtin(front_facing) front: bool,
) -> CharacterScenePrepassTargets {
    let uv = MaterialUv(in.uv, dpdx(in.uv), dpdy(in.uv));
    let normal = facing_normal(in.world_normal, front);
    let targets = scene_prepass_targets(ScenePrepassVaryings(in.clip_position, normal, in.current, in.previous));
    let cut = MaskedCut(in.material, uv, in.character, in.fade, in.dissolve, in.vertex_region);
    let fade = masked_fade(cut);
    let outline = select(0.0, OUTLINE_MASK_FADING, fade > 0.0);
    if !masked_keeps(cut, in.clip_position.xy, fade) {
        discard;
    }
    let character = character_values(in.id, in.clip_position.z);
    return CharacterScenePrepassTargets(targets.normal, targets.velocity, vec2<f32>(outline, in.ask), character);
}

// The character prepass's targets from the colour the character section wrote (M6 F4): a triangle
// over the target, each pixel's IDs written as its IDs and its bits as its depth, no test, so the
// character prepass's readers find what its own pass would have left. The values are the shared
// pass's transient target, bound in group 0 past frame.wgsl's bindings, on a layout of its own.
@group(0) @binding(24) var character_values_written: texture_2d<u32>;

struct CharacterPrepassTargets {
    @builtin(frag_depth) depth: f32,
    @location(0) ids: vec2<u32>,
}

@vertex
fn vs_character_depth(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    let corner = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    return vec4<f32>(corner * 2.0 - 1.0, 0.0, 1.0);
}

@fragment
fn fs_character_depth(@builtin(position) position: vec4<f32>) -> CharacterPrepassTargets {
    let values = textureLoad(character_values_written, vec2<u32>(position.xy), 0);
    return CharacterPrepassTargets(bitcast<f32>(values.z | (values.w << 16u)), values.xy);
}

// An alpha-tested anime character surface as a shadow caster (M5 L12; `shadows::draw_casters`):
// its position as `vs_shadow_caster` (shadows.wgsl) gives it, and what the cut needs.
struct MaskedCasterVaryings {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) @interpolate(flat) material: u32,
    @location(2) @interpolate(flat) character: u32,
    @location(3) @interpolate(flat) dissolve: f32,
    @location(4) @interpolate(flat) vertex_region: u32,
}

@vertex
fn vs_shadow_caster_masked(
    @location(0) position: vec4<f32>,
    @location(3) uv: vec2<f32>,
    @location(4) color: vec4<f32>,
    draw: DrawRecord,
) -> MaskedCasterVaryings {
    let instance = instances[draw.instance];
    let world_position = instance.world_from_object * vec4<f32>(object_position(position, draw), 1.0);
    var out: MaskedCasterVaryings;
    out.clip_position = view.clip_from_world * world_position;
    out.uv = draw.uv_transform.xy + draw.uv_transform.zw * uv;
    out.material = draw.material;
    out.character = instance.character;
    out.dissolve = instance.dissolve;
    out.vertex_region = vertex_material_id(color);
    return out;
}

// Masked casters (M5 L12): the depth where the main pass keeps the pixel, so a hair card casts its
// cutout rather than its quad, a dissolved part casts nothing and a see-through region casts its
// share. The same cut as the masked prepasses' (`masked_keeps`), but for the proximity fade, which
// leaves a character's shadow whole: a see-through region's dither alone, which holds still in a
// shadow view (its `dither` never turns) and which the receivers' tent filters into a lighter
// shadow.
@fragment
fn fs_shadow_caster_masked(in: MaskedCasterVaryings) {
    let uv = MaterialUv(in.uv, dpdx(in.uv), dpdy(in.uv));
    let cut = MaskedCut(in.material, uv, in.character, 0.0, in.dissolve, in.vertex_region);
    if !masked_keeps(cut, in.clip_position.xy, masked_fade(cut)) {
        discard;
    }
}
