// Surface data and shading shared by anime_character.wgsl and outline.wgsl.
// Each program supplies its own entry points.

// The control map's shadow bias (`character_maps::ilm`): neutral, and the values at and beyond
// which a point stays lit or in shadow whatever the light.
const SHADOW_BIAS_NEUTRAL: f32 = 0.5;
const SHADOW_BIAS_LIT: f32 = 0.95;
const SHADOW_BIAS_SHADOWED: f32 = 0.05;
// Ramp rows (`character_maps::ramp::ROWS`): each region's day row, then its night row.
const RAMP_ROWS: f32 = 16.0;
// The control map's material IDs, k stored as k / (MATERIAL_ID_LEVELS - 1).
const MATERIAL_ID_LEVELS: f32 = 8.0;

// Widths are pixels on a 1080-row target, through a 45° lens (outlines, and the rim).
const OUTLINE_REFERENCE_HEIGHT: f32 = 1080.0;
// tan(22.5°): widths are normalized to a 45° vertical field of view.
const OUTLINE_REFERENCE_TAN_HALF_FOV: f32 = 0.41421356;
// The share of the cutoff distance, at its end, over which the width fades out
// (`OutlineCurve::FADE`).
const OUTLINE_CUTOFF_FADE: f32 = 0.25;

// Static permutation bits (`pipelines::Permutation`), set per pipeline.
override PERMUTATION_ALPHA_TEST: bool = false;

// The main pass's samples a pixel, for the proximity fade's dither (M1 C7; `faded_out` in
// frame.wgsl): set under MSAA on the alpha-tested variants' covered entry points, which cover a
// share of them, and on the outline hulls' masked prepass (outline.wgsl), which keeps the pixels
// where that share isn't empty; 1 for every other pipeline, which keeps or discards whole pixels.
override FADE_SAMPLES: u32 = 1u;

// Measurement switches (M6 B6; `sapphire_render::measure`, m6-plan §3's "Measurement switches"): each takes
// one term of the character pixel away, or makes it cheaper, so a bench can price it. Only a dev sandbox's
// flags set them. At their defaults, which every shipping pipeline is built with, each compiles away and
// the program is the shipping one. They are never a look anyone ships.
// The depth-offset rim's mask isn't taken: no rim.
override MEASURE_NO_RIM: bool = false;
// The local lights' loop, and the derivatives it reads, skipped.
override MEASURE_NO_LOCAL_LIGHTS: bool = false;
// The most local lights a character pixel walks; the default caps nothing.
override MEASURE_LIGHT_CAP: u32 = 4294967295u;
// Another character's shadow from the first received slot alone.
override MEASURE_ONE_RECEIVED_SLOT: bool = false;
// How a material texture is read: 0 two whole levels, blended (the shipping read); 1 one read at the
// fractional level; 2 one read at the nearest whole level.
override MEASURE_MATERIAL_READ: u32 = 0u;
// The three paths before M6 P3's cleanups: a face takes the key light into head space a pixel
// (`face_margin`'s cross, dots, atan2 and asin), hair computes all three highlight coordinates and
// selects one, and a frame at full night reads both ramp rows and blends them.
override MEASURE_CHARACTER_CLEANUPS_OFF: bool = false;
// Outline hulls skip their cast and received shadows (outline.wgsl).
override MEASURE_NO_HULL_SHADOW: bool = false;
// Outline hulls are their line color, unlit and unshadowed (outline.wgsl).
override MEASURE_UNLIT_HULLS: bool = false;
// Outline hulls take the shadow path before M6 P2: the cascades' tent and the received slots, both
// computed, one selected (outline.wgsl), not the cascades' one read.
override MEASURE_HULL_SHADOW_BOTH: bool = false;
// The control map is never read, as if unbound: each pixel takes its vertex's region and the region's
// own mask, bias and threshold, the neutral ones unless authored or folded (m6-plan K4's probe;
// surfaces and hulls).
override MEASURE_CONTROL_UNBOUND: bool = false;
// No weather on characters (M6 W9's probe): its branch compiled out, so the dry pixel's price (the
// entry's weather read and the branch) is the difference from the shipping pipeline.
override MEASURE_NO_WET_CHARACTERS: bool = false;

// The anime character family's group 3 (`AnimeCharacterMaterial::TEXTURE_SLOTS`): slot `i` at
// binding `i`, each unbound one a white 1×1 fallback. Matcap reads join with C7.
@group(3) @binding(0) var base_color_map: texture_2d<f32>;
@group(3) @binding(1) var control_map: texture_2d<f32>;
@group(3) @binding(2) var normal_map: texture_2d<f32>;
@group(3) @binding(3) var ramp_map: texture_2d<f32>;
@group(3) @binding(4) var face_shadow_map: texture_2d<f32>;
@group(3) @binding(5) var surface_mask_map: texture_2d<f32>;
@group(3) @binding(6) var matcap_map: texture_2d<f32>;
@group(3) @binding(7) var expression_map: texture_2d<f32>;
@group(3) @binding(8) var material_sampler: sampler;
@group(3) @binding(9) var ramp_sampler: sampler;
@group(3) @binding(10) var material_id_sampler: sampler;

// Everything the lighting stages need about one shaded point.
struct CharacterSurface {
    // Material base color × base color map.
    albedo: vec3<f32>,
    // The shadow side's color: albedo × the diffuse mode's tint for this point.
    shade: vec3<f32>,
    normal: vec3<f32>,
    // Unit vector toward the camera.
    view_dir: vec3<f32>,
    // The vertex color's ambient occlusion.
    occlusion: f32,
    // The control map's channels: R specular mask, G shadow bias, B specular threshold (the
    // stylized specular reads the specular ones, M1 C7).
    specular_mask: f32,
    shadow_bias: f32,
    specular_threshold: f32,
    // The material's light split: x threshold on N·L, y softness.
    split: vec2<f32>,
    // The region this point shades with: the control map's material ID, or the vertex's. Fields
    // are read from the material buffer one by one rather than copying the whole block, which
    // a per-pixel region index would otherwise force into scratch memory on mobile GPUs.
    region: AnimeCharacterRegion,
}

// Texture slot `slot` at `uv`, through the slot's swizzle (`swizzles` from the block).
fn sample_material(map: texture_2d<f32>, swizzles: vec4<u32>, slot: u32, uv: MaterialUv) -> vec4<f32> {
    var sampled: vec4<f32>;
    if MEASURE_MATERIAL_READ != 0u {
        sampled = measured_material_read(map, uv);
    } else {
        sampled = material_sample(map, material_sampler, uv);
    }
    return material_swizzle(sampled, swizzles, slot);
}

// `material_sample`'s read as `MEASURE_MATERIAL_READ` asks (M6 B6): one read, at the fractional level or at
// the nearest whole one.
fn measured_material_read(map: texture_2d<f32>, uv: MaterialUv) -> vec4<f32> {
    let level = material_level(textureDimensions(map), uv);
    return textureSampleLevel(map, material_sampler, uv.uv, select(level, round(level), MEASURE_MATERIAL_READ == 2u));
}

// The light split's input: N·L, occluded, plus the shadow bias's offset `2·G − 1`, which a
// higher bias makes lighter. Exactly N·L with nothing occluding and a neutral bias.
fn split_input(n_dot_l: f32, occlusion: f32, bias: f32) -> f32 {
    return occluded(n_dot_l, occlusion) + (2.0 * bias - 1.0);
}

// `lit` with the shadow bias's locks: always lit at or above SHADOW_BIAS_LIT, always in shadow
// at or below SHADOW_BIAS_SHADOWED.
fn bias_locks(lit: f32, bias: f32) -> f32 {
    let shadowed = select(lit, 0.0, bias <= SHADOW_BIAS_SHADOWED);
    return select(shadowed, 1.0, bias >= SHADOW_BIAS_LIT);
}

// `cast_shadow` at `position`, on a surface whose geometric normal is `normal` (any length), of an
// instance whose character entry is `character`. The outline shader's lines take the cascades' in
// one read instead (M6 P2, `cascade_visibility_once`), and this only under `MEASURE_HULL_SHADOW_BOTH`.
fn cast_shadow_at(position: vec3<f32>, normal: vec3<f32>, character: u32) -> f32 {
    if !SHADOWS {
        return 1.0;
    }
    let n = safe_normalize(normal);
    // The cascades once for both, as each copy lengthens the program (`cascades_cast`).
    var visibility = cascade_visibility(position, n);
    if character != 0u {
        visibility *= received_visibility(position, n, character);
    } else {
        visibility = past_characters(visibility, position, n);
    }
    return visibility;
}

// The key light reaching `position` on character `character` past the other characters' shadows
// it receives (M5 L12, the `shadows` module docs, "Characters shadowing each other"), on a surface
// whose geometric normal is `normal` (unit): each slot's caster's map (desktop) or capsule, taken
// by its weight, which the shadow planner fades in and out so no caster pops; exactly 1 with no
// slot taken, so a character alone draws as before. It goes into the light split as occlusion,
// with the cascades', so another character's shadow lands in the receiver's authored shadow tones.
fn received_visibility(position: vec3<f32>, normal: vec3<f32>, character: u32) -> f32 {
    if !SHADOWS || MEASURE_NO_SHADOW_RECEIVING {
        return 1.0;
    }
    let received = characters[character].shadow.received;
    var visibility = 1.0;
    if any(received.weights > vec4<f32>(0.0)) {
        let n_dot_l = dot(normal, shadows.light_z.xyz);
        let slope = sqrt(saturate(1.0 - n_dot_l * n_dot_l));
        let p = light_space(position);
        let n = light_space(normal);
        for (var slot = 0u; slot < 4u; slot++) {
            let weight = received.weights[slot];
            let caster = received.casters[slot];
            if weight > 0.0 && (slot == 0u || !MEASURE_ONE_RECEIVED_SLOT) {
                var lit = 1.0;
                if (caster & RECEIVED_CAPSULE) != 0u {
                    lit = capsule_lookup(caster & ~RECEIVED_CAPSULE, position);
                } else if CHARACTER_SHADOW_MAPS {
                    lit = character_map_lookup(caster, p, n, slope);
                }
                visibility *= mix(1.0, lit, weight);
            }
        }
    }
    return visibility;
}

// The world key light reaching character `character`'s face past environment casters, sampled
// once a frame over a sphere around its head (the face pass, shadows.wgsl): a face takes it whole,
// as occlusion of its light split, never shadow-map texels on it. 1 without shadows.
fn face_shadow(character: u32) -> f32 {
    if !SHADOWS {
        return 1.0;
    }
    return saturate(characters[character].shadow.visibility.x);
}

// The control map's material ID at `uv`: level 0, unfiltered, so IDs never blend across region
// borders or in mips, and decoded by rounding, which tolerates block compression's error.
fn control_material_id(swizzles: vec4<u32>, uv: vec2<f32>) -> u32 {
    let sampled = textureSampleLevel(control_map, material_id_sampler, uv, 0.0);
    let level = material_swizzle(sampled, swizzles, CHARACTER_CONTROL).a;
    return u32(round(saturate(level) * (MATERIAL_ID_LEVELS - 1.0)));
}

// Row `row` of the ramp at `u`, through its swizzle.
fn ramp_row(swizzles: vec4<u32>, u: f32, row: f32) -> vec3<f32> {
    let sampled = textureSampleLevel(ramp_map, ramp_sampler, vec2<f32>(u, (row + 0.5) / RAMP_ROWS), 0.0);
    return material_swizzle(sampled, swizzles, CHARACTER_RAMP).rgb;
}

// The light on the shadow side of `character` lit by a key light of `key` (M1 C8; the
// `CharacterShade` docs): the key light's, blended by the character's shade share toward its
// luminance in the character's shade hue (scaled to a luminance of 1 when uploaded).
fn shade_light(character: u32, key: vec3<f32>) -> vec3<f32> {
    let shade = characters[character].style.shade;
    return mix(key, dot(key, LUMINANCE) * shade.rgb, shade.w);
}

// The tint the shadow side's albedo is multiplied by, from the material's diffuse mode, for a
// point whose split input is `x` with a transition `width` wide.
fn shade_tint(surface: CharacterSurface, material: u32, x: f32, width: f32) -> vec3<f32> {
    let modes = materials[material].modes;
    if (modes.x & CHARACTER_FLAG_RAMP) != 0u {
        // How far into shadow: 0 facing away from the light, 1 at the terminator.
        let u = saturate((x + 1.0) / max(surface.split.x + 1.0, 1e-4));
        let swizzles = materials[material].swizzles;
        var ramp: vec3<f32>;
        // The whole frame takes these branches alike: a frame at full day reads the day row alone,
        // one at full night the night row alone (M6 P3), and one between them both rows, blended.
        let night = frame.day_night;
        if night >= 1.0 && !MEASURE_CHARACTER_CLEANUPS_OFF {
            ramp = ramp_row(swizzles, u, surface.region.deep_shade.a);
        } else {
            ramp = ramp_row(swizzles, u, surface.region.shade.a);
            if night > 0.0 {
                ramp = mix(ramp, ramp_row(swizzles, u, surface.region.deep_shade.a), saturate(night));
            }
        }
        return mix(surface.region.subsurface.rgb, ramp, materials[material].terms.x);
    }
    if (modes.x & CHARACTER_FLAG_DEEP_SHADE) != 0u {
        let above = bias_locks(light_step(materials[material].split.z, width, x), surface.shadow_bias);
        return mix(surface.region.deep_shade.rgb, surface.region.shade.rgb, above);
    }
    return surface.region.shade.rgb;
}

// How far `x` lies from `start` to `end`, clamped to 0..=1; 1 for an empty range.
fn outline_segment(start: f32, end: f32, x: f32) -> f32 {
    return select(1.0, saturate((x - start) / (end - start)), end > start);
}

// The width's scale at the effective distance `distance`: `OutlineCurve::scale`. The rim takes
// it alone, so it keeps its width past the outlines' cutoff and with outlines off.
fn outline_scale(material: u32, distance: f32) -> f32 {
    let knots = materials[material].outline_curve;
    let scales = materials[material].outline_shape.xy;
    let near = scales.x * knots.x / max(distance, 1e-6);
    let first = mix(scales.x, 1.0, outline_segment(knots.x, knots.y, distance));
    let second = mix(1.0, scales.y, outline_segment(knots.y, knots.z, distance));
    let far = scales.y * knots.z / max(distance, 1e-6);
    var scale = select(far, second, distance <= knots.z);
    scale = select(scale, first, distance <= knots.y);
    return select(scale, near, distance < knots.x);
}

// The outline width's scale at the effective distance `distance`, with the cutoff's fade:
// `OutlineCurve::scale × OutlineCurve::fade` (outline.wgsl).
fn outline_curve(material: u32, distance: f32) -> f32 {
    // The renderer's scale on the cutoff (`r.outline_distance`) applies to every material.
    let cutoff = materials[material].outline_curve.w * frame.outline_distance;
    let fade = saturate((cutoff - distance) / max(cutoff * OUTLINE_CUTOFF_FADE, 1e-6));
    return outline_scale(material, distance) * fade;
}

// The surface's normal turned toward a sphere around the head by the region's GI sphere weight
// (`RegionGi::sphere`, in the subsurface vector's spare channel), where the rig knows the head:
// faces and hair shade like one smooth ball, in the GI and the hair highlight.
fn spherized_normal(surface: CharacterSurface, rig: CharacterRig, position: vec3<f32>) -> vec3<f32> {
    let sphere = safe_normalize(position - rig.head.xyz);
    return safe_normalize(mix(surface.normal, sphere, surface.region.subsurface.a * rig.gi.w));
}

// Stylized character GI (see the top of this file): the light the GI gives the point, which
// its albedo then takes.
fn character_gi(
    surface: CharacterSurface,
    rig: CharacterRig,
    ambient: CharacterAmbient,
    position: vec3<f32>,
) -> vec3<f32> {
    // Faces and hair shade like one smooth ball around the head, by the region's weight.
    let spherized = spherized_normal(surface, rig, position);
    // The whole character leans toward the camera, which flattens it.
    let normal = safe_normalize(spherized + rig.gi.x * surface.view_dir);
    let gi = hsv_clamp(character_ambient_light(ambient, normal) * rig.head.w, rig.gi.y, rig.gi.z);
    // Skin takes the rig's tint by the region's weight (`RegionGi::skin`, in the rim vector's
    // spare channel), so its shadow side never reads grey.
    let skin = mix(vec3<f32>(1.0), rig.skin_tint.rgb, surface.region.rim.a);
    return gi * skin * surface.occlusion;
}

// `color` with its HSV saturation held to `max_saturation` and its value (the brightest channel)
// to `max_value`, its hue kept: the channels move toward the value, then all scale down. A color
// within both comes back exactly.
fn hsv_clamp(color: vec3<f32>, max_saturation: f32, max_value: f32) -> vec3<f32> {
    let value = max(max(max(color.r, color.g), color.b), 1e-12);
    let saturation = 1.0 - min(min(color.r, color.g), color.b) / value;
    let kept = select(1.0, max_saturation / max(saturation, 1e-6), saturation > max_saturation);
    let held = mix(vec3<f32>(value), color, kept) * (min(value, max_value) / value);
    return select(color, held, saturation > max_saturation || value > max_value);
}

// How far a character has faded (`CharacterFade`): 0 for whole, and for instances that aren't
// characters.
fn character_fade(character: u32) -> f32 {
    return characters[character].fade.amount.x;
}

// How far a character has dissolved (M5 L11; `CharacterDrive`): 0 for whole, and for instances
// that aren't characters.
fn character_dissolve(character: u32) -> f32 {
    return characters[character].drive.levels.x;
}

// The sample mask the proximity fade's dither covers at `pixel` (FADE_SAMPLES of them).
fn fade_mask(fade: f32, pixel: vec2<f32>, character: u32) -> u32 {
    let threshold = fade_threshold(pixel, character);
    return fade_sample_mask(fade_coverage(fade, threshold, FADE_SAMPLES), threshold, FADE_SAMPLES);
}

// A covered entry point's output (M1 C7): the color, and the proximity fade's sample mask.
struct CoveredOutput {
    @location(0) color: vec4<f32>,
    @builtin(sample_mask) mask: u32,
}

// What drew a pixel (the values' x): a surface, or an outline hull (outline.wgsl).
const DEBUG_DRAWN_SURFACE: f32 = 1.0;
const DEBUG_DRAWN_LINE: f32 = 2.0;
// The values' z for the band modes, which read no ramp: two bands, and three.
const DEBUG_TWO_BANDS: f32 = -1.0;
const DEBUG_THREE_BANDS: f32 = -2.0;
// The coverage from which a transparent surface stands for its pixel.
const DEBUG_COVERS: f32 = 0.5;
// Material slots as the values' w holds them: modulo this, exact in a half float.
const DEBUG_MATERIALS: u32 = 2048u;

// A pixel's values (`debug_view::VALUES_FORMAT`, bounded integer codes exact in half floats): x what
// drew it, y its region, z the ramp rows its shadow side reads in ramp mode (the day row +
// RAMP_ROWS × the night row; time of day blends the two), or the band mode's code, and w
// `extra`: a surface's material slot, or a line's width.
fn character_debug_values(drawn: f32, material: u32, region: u32, extra: f32) -> vec4<f32> {
    let modes = materials[material].modes.x;
    let day = materials[material].regions[region].shade.a;
    let night = materials[material].regions[region].deep_shade.a;
    let bands = select(DEBUG_TWO_BANDS, DEBUG_THREE_BANDS, (modes & CHARACTER_FLAG_DEEP_SHADE) != 0u);
    let rows = select(bands, day + RAMP_ROWS * night, (modes & CHARACTER_FLAG_RAMP) != 0u);
    return vec4<f32>(drawn, f32(region), rows, extra);
}
