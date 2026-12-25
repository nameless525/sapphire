// Material blocks (M1 A3): one struct per material family, each the exact mirror of its
// `sapphire_assets::material::*Params` (the layout test in `shaders.rs` checks sizes against
// naga). Each family's parameter buffer is an array of its own block, bound as group 2 binding
// 1 by that family's pipelines; the anime character family's is `materials` in frame.wgsl.
// `shaders.rs` puts this file after frame.wgsl in every scene pass.
//
// Every block has `modes` (x: bit `i` set when texture slot `i` binds a texture, then the
// family's flags) and `swizzles` (each slot's swizzle code, two to a word). A family's textures
// are group 3: slot `i` at binding `i`, the trilinear repeating sampler at 8, the clamped ramp
// sampler at 9 and the nearest level-0 sampler for material IDs at 10
// (`pipelines::material_binding`).

// --- Anime character (`AnimeCharacterParams`): the anime character shader and its outlines.

struct AnimeCharacterRegion {
    // rgb: first shade (band mode), a multiplier on albedo; a: daylight ramp row.
    shade: vec4<f32>,
    // rgb: deep shade (three bands); a: night ramp row.
    deep_shade: vec4<f32>,
    // rgb: the subsurface tint ramp rows mix with (ramp mode); a: the character light rig's GI
    // sphere weight (`RegionGi::sphere`).
    subsurface: vec4<f32>,
    // rgb: specular color × intensity; a: size.
    specular: vec4<f32>,
    // rgb: rim tint; a: the GI's skin weight (`RegionGi::skin`).
    rim: vec4<f32>,
    // rgb: outline color; a: outline width scale.
    outline: vec4<f32>,
}

// One region's layers (M1 C7; `CharacterLayerRegion`).
struct CharacterLayerRegion {
    // rgb: the matcap's tint; a: its channel, -1 none, 0 the color matcap, 1 to 4 R, G, B or A.
    matcap: vec4<f32>,
    // x: metallic; y: the reflection's roughness; z: the stockings' weight; w: the matcap's
    // blend, 0 added, 1 multiplying the albedo.
    surface: vec4<f32>,
    // rgb: emission × intensity.
    emission: vec4<f32>,
    // M5 L11: x how much of the region the fade's dither leaves out, 1 − its opacity (0 for
    // all of it, `CHARACTER_FLAG_SEE_THROUGH`); y its glass reflection's strength
    // (`CHARACTER_FLAG_GLASS`).
    see_through: vec4<f32>,
}

struct AnimeCharacterParams {
    // Linear RGBA; multiplies the base color map.
    base_color: vec4<f32>,
    // x: light-split threshold on N·L; y: split softness; z: deep shade threshold; w: alpha cutoff.
    split: vec4<f32>,
    // x: rim width in pixels at a 1080-pixel-high target at the outline curve's mid distance
    // (M1 C5); y: rim strength; z: outline width, likewise; w: outline Z offset in meters.
    edges: vec4<f32>,
    // x: ramp mix; y: specular softness; z, w: matcap strength lit and in shadow.
    terms: vec4<f32>,
    // Face: x shadow softness, y nose line threshold, z highlight strength, w highlight reveal.
    // Hair: x highlight strength, y width, z shift, w transmission strength (M1 C8). Eye: x the
    // parallax's depth in meters (M1 C6).
    surface: vec4<f32>,
    // Face: rgb blush color. Hair: rgb highlight color, w transmission sharpness (M1 C8). Eye
    // (M1 C6), by layer: the eye and iris layers' iris ellipse, xy its center and zw its radii in
    // texture coordinates (zero for none); a highlight's motion, x drift in meters, y its rate, z
    // sparkle, w its rate.
    surface_color: vec4<f32>,
    // x: flags; y: region count; z: surface (CHARACTER_SURFACE_*); w: specular model | a hair's
    // highlight style << 8 | an eye's layer << 16 (CHARACTER_EYE_LAYER_*).
    modes: vec4<u32>,
    swizzles: vec4<u32>,
    // Picked per pixel by the control map's alpha, read unfiltered so IDs never blend across
    // region borders, or by the vertex's material ID without a control map. Regions from
    // `modes.y` on are zero, so the shaders clamp the ID below `modes.y`.
    regions: array<AnimeCharacterRegion, 8>,
    // Outlines v2 (M1 C4; `OutlineCurve`): the width's distance curve in effective meters, x near,
    // y mid, z far, w the LOD cutoff.
    outline_curve: vec4<f32>,
    // x: the curve's near scale; y: its far scale; z: model scale; w: view-space flattening.
    outline_shape: vec4<f32>,
    // x: how much of the albedo the line takes; y: how much it is lit.
    outline_color: vec4<f32>,
    // The depth-offset rim (M1 C5; `Rim`): x the depth step in meters; y the Fresnel extent; z
    // the light gate; w the back-light weighting.
    rim: vec4<f32>,
    // A face's hair shadow (`HairShadow`): x distance in meters; y strength; z softness in meters.
    hair_shadow: vec4<f32>,
    // Eyes through hair (`ThroughHair`): x opacity (0 for none); y, z the cosines of the yaw and
    // pitch at which they have faded; w how far behind the hair, in meters.
    through_hair: vec4<f32>,
    // Per region: x rim strength scale; y rim width scale; z rim where the character overlaps
    // itself.
    rim_regions: array<vec4<f32>, 8>,
    // The layers (M1 C7): x the highlight's albedo share; y emission's breaths a second (0
    // steady); z the breath's depth; w how much of the glow blooms as the world's light.
    layers: vec4<f32>,
    // Stockings: rgb the fabric's color; a its opacity at the silhouette.
    stocking_color: vec4<f32>,
    // x, y: the N·V range from the silhouette to facing; z: the opacity facing the camera; w:
    // weave cells per UV unit.
    stocking_shape: vec4<f32>,
    // rgb: the sheen's color × strength; a: its sharpness.
    stocking_sheen: vec4<f32>,
    // x: the weave's strength; y: 1 for fabric along UV v, 0 along u.
    stocking_weave: vec4<f32>,
    layer_regions: array<CharacterLayerRegion, 8>,
    // The dissolve (M5 L11; `Dissolve`): x the noise's cells to a UV unit; y the edge's width in
    // noise; z how many tiles a side the maps hold, 1 but for a merged body's atlas (M6 Z3).
    dissolve: vec4<f32>,
    // rgb: the dissolve edge's glow × intensity.
    dissolve_edge: vec4<f32>,
    // Per region (M6 K4), what the anime character shader takes without a control map, or with
    // one the cook folded into these: x the highlight's mask, y the shadow bias, z the
    // highlight's threshold (`CharacterRegion::specular_mask`, `shadow_bias`,
    // `specular_threshold`); w which of the maps' tiles are skin to the weather there (M6 Z3), a
    // bit each (`CharacterRegion::wet_skin`, `MergedSkin`).
    control_regions: array<vec4<f32>, 8>,
}

// Texture slots (`AnimeCharacterMaterial::TEXTURE_SLOTS`).
const CHARACTER_BASE_COLOR: u32 = 0u;
const CHARACTER_CONTROL: u32 = 1u;
const CHARACTER_NORMAL: u32 = 2u;
const CHARACTER_RAMP: u32 = 3u;
const CHARACTER_FACE_SHADOW: u32 = 4u;
const CHARACTER_SURFACE_MASK: u32 = 5u;
const CHARACTER_MATCAP: u32 = 6u;
const CHARACTER_EXPRESSION: u32 = 7u;

// Flags in `modes.x` above the slot bits.
const CHARACTER_FLAG_RAMP: u32 = 256u;
const CHARACTER_FLAG_DEEP_SHADE: u32 = 512u;
const CHARACTER_FLAG_ALPHA_TEST: u32 = 1024u;
const CHARACTER_FLAG_TRANSPARENT: u32 = 2048u;
// The layers (M1 C7), each set when a region turns it on.
const CHARACTER_FLAG_SPECULAR: u32 = 4096u;
const CHARACTER_FLAG_MATCAP: u32 = 8192u;
const CHARACTER_FLAG_REFLECTION: u32 = 16384u;
const CHARACTER_FLAG_STOCKINGS: u32 = 32768u;
const CHARACTER_FLAG_EMISSION: u32 = 65536u;
const CHARACTER_FLAG_GLASS: u32 = 131072u;
const CHARACTER_FLAG_LAYERS: u32 = 258048u;
// A region sees through (M5 L11): not a layer, since every pass that cuts the material's pixels
// reads it (`see_through_fade`).
const CHARACTER_FLAG_SEE_THROUGH: u32 = 262144u;

const CHARACTER_SURFACE_BODY: u32 = 0u;
const CHARACTER_SURFACE_FACE: u32 = 1u;
const CHARACTER_SURFACE_HAIR: u32 = 2u;
const CHARACTER_SURFACE_EYE: u32 = 3u;

// Specular models (M1 C7), in `modes.w`'s first byte.
const CHARACTER_SPECULAR_BLINN: u32 = 0u;
const CHARACTER_SPECULAR_GGX: u32 = 1u;

// Hair highlight styles, in `modes.w`'s second byte.
const CHARACTER_HIGHLIGHT_PAINTED_BAND: u32 = 0u;
const CHARACTER_HIGHLIGHT_ANGEL_RING: u32 = 1u;
const CHARACTER_HIGHLIGHT_KAJIYA_KAY: u32 = 2u;

// Eye layers (M1 C6), in `modes.w`'s third byte: also the order they draw in.
const CHARACTER_EYE_LAYER_EYE: u32 = 0u;
const CHARACTER_EYE_LAYER_SHADOW: u32 = 1u;
const CHARACTER_EYE_LAYER_IRIS: u32 = 2u;
const CHARACTER_EYE_LAYER_HIGHLIGHT: u32 = 3u;
const CHARACTER_EYE_LAYER_SHIFT: u32 = 16u;

// The eye layer of a block with `modes`: an eye's, 0 (the eye itself) for any other surface
// (`AnimeCharacterParams::eye_layer`).
fn character_eye_layer(modes: vec4<u32>) -> u32 {
    return select(0u, (modes.w >> CHARACTER_EYE_LAYER_SHIFT) & 0xffu, modes.z == CHARACTER_SURFACE_EYE);
}

// M6 A21: the expressions' material binds (`CharacterBind` in frame.wgsl), which the anime character
// shader and its outlines read; never the prepasses, since binds move what draws, never what's cut.

// The bind of character `character`'s draws of `material`: its index among the character's binds,
// or CHARACTER_BINDS for none, after one read for a character with no binds. The same for every
// pixel of a draw.
fn material_bind(character: u32, material: u32) -> u32 {
    var found = CHARACTER_BINDS;
    for (var entry = 0u; entry < CHARACTER_BINDS; entry++) {
        let bound = characters[character].drive.binds[entry].material.x;
        if bound == NO_BIND || bound == material {
            found = select(CHARACTER_BINDS, entry, bound == material);
            break;
        }
    }
    return found;
}

// `own` moved toward `toward`'s rgb by its weight (a), exactly `own` at a weight of 0.
fn bound_color(own: vec3<f32>, toward: vec4<f32>) -> vec3<f32> {
    return select(own, mix(own, toward.rgb, toward.a), toward.a > 0.0);
}

// M5 L11: see-through regions and the dissolve, which every pass that cuts a character's pixels
// shares (anime_character.wgsl, its outlines and the masked prepasses), so each keeps the same
// pixels. A pixel's region comes from the control map or the vertex, as each pass reads it.

// How far the fade's dither leaves out a pixel of region `region` of `material`, on a character
// faded by `fade`: the region's see-through share of what the fade keeps. Just `fade` for
// materials without see-through regions, which skip the lookup.
fn see_through_fade(material: u32, region: u32, fade: f32) -> f32 {
    var cut = fade;
    if (materials[material].modes.x & CHARACTER_FLAG_SEE_THROUGH) != 0u {
        cut = fade + materials[material].layer_regions[region].see_through.x * (1.0 - fade);
    }
    return cut;
}

// The dissolve's value at lattice cell `cell` (whole numbers), in [0, 1): an integer hash, so
// every backend computes the same lattice.
fn dissolve_hash(cell: vec2<f32>) -> f32 {
    let c = bitcast<vec2<u32>>(vec2<i32>(cell));
    var h = (c.x * 0x8da6b343u) ^ (c.y * 0xd8163841u);
    h = (h ^ (h >> 16u)) * 0x7feb352du;
    h = (h ^ (h >> 15u)) * 0x846ca68bu;
    h = h ^ (h >> 16u);
    return f32(h >> 8u) * (1.0 / 16777216.0);
}

// Value noise at `p`, in lattice cells: its cell's corners blended smoothly, in [0, 1).
fn dissolve_value(p: vec2<f32>) -> f32 {
    let cell = floor(p);
    let f = p - cell;
    let s = f * f * (3.0 - 2.0 * f);
    let bottom = mix(dissolve_hash(cell), dissolve_hash(cell + vec2<f32>(1.0, 0.0)), s.x);
    let top = mix(dissolve_hash(cell + vec2<f32>(0.0, 1.0)), dissolve_hash(cell + vec2<f32>(1.0, 1.0)), s.x);
    return mix(bottom, top, s.y);
}

// The dissolve's noise at `uv` on `material` (`Dissolve`): two octaves of value noise, the
// second finer and offset, in [0, 1). It reads no texture.
fn dissolve_noise(material: u32, uv: vec2<f32>) -> f32 {
    let p = uv * materials[material].dissolve.x;
    return 0.65 * dissolve_value(p) + 0.35 * dissolve_value(p * 2.31 + vec2<f32>(17.0, 31.0));
}

// Whether the dissolve keeps a point whose noise is `noise`, on a character dissolved by
// `amount`: every point at 0, none at 1, and between them the points the noise puts above it.
fn dissolve_keeps(noise: f32, amount: f32) -> bool {
    return amount < 1.0 && noise >= amount;
}

// How brightly a point the dissolve keeps glows at its edge, 0 to 1: 1 at the cut, falling to 0
// the material's edge width above it, and 0 without an edge.
fn dissolve_glow(material: u32, noise: f32, amount: f32) -> f32 {
    let width = materials[material].dissolve.y;
    return select(0.0, 1.0 - saturate((noise - amount) / max(width, 1e-6)), width > 0.0);
}

// --- Environment (`EnvironmentParams`): stylized GGX, the environment shader (M1 W4).

struct EnvironmentParams {
    // Linear RGBA; multiplies the base color map.
    base_color: vec4<f32>,
    // x: roughness; y: metallic; z: normal strength; w: specular clamp (a multiple of the
    // light's radiance).
    surface: vec4<f32>,
    // x, y: roughness range; z: alpha cutoff; w: diffuse wrap.
    shaping: vec4<f32>,
    // x: terminator half-width up close, in N·L; y: its growth per meter; z: band strength (0
    // without a band).
    terminator: vec4<f32>,
    // rgb: multiplies the frame's shadow tint. w: the authored porosity under
    // ENVIRONMENT_FLAG_POROSITY (M5 L4), else 0 and derived from the surface.
    shadow_tint: vec4<f32>,
    // x: start; y: end (meters); z: desaturation at the end. w: the authored puddle share under
    // ENVIRONMENT_FLAG_PUDDLES (M5 L4), else 0 and every flat place may hold a puddle.
    distance: vec4<f32>,
    // rgb: emission × intensity; multiplies the emission map. a: the share of it that shines the
    // same at every hour, 0 to 1; the rest follows time of day's emission scale
    // (`frame.emission_scale`, M1 W1's keyed emission).
    emission: vec4<f32>,
    // x: bound slots, then ENVIRONMENT_FLAG_*.
    modes: vec4<u32>,
    swizzles: vec4<u32>,
}

// Texture slots (`EnvironmentMaterial::TEXTURE_SLOTS`).
const ENVIRONMENT_BASE_COLOR: u32 = 0u;
const ENVIRONMENT_NORMAL: u32 = 1u;
const ENVIRONMENT_MASK: u32 = 2u;
const ENVIRONMENT_TERMINATOR_BAND: u32 = 3u;
const ENVIRONMENT_EMISSION: u32 = 4u;

// Flags in `modes.x` above the slot bits.
const ENVIRONMENT_FLAG_ALPHA_TEST: u32 = 256u;
const ENVIRONMENT_FLAG_TRANSPARENT: u32 = 512u;
// `shadow_tint.w` holds an authored porosity, `distance.w` an authored puddle share (M5 L4).
const ENVIRONMENT_FLAG_POROSITY: u32 = 1024u;
const ENVIRONMENT_FLAG_PUDDLES: u32 = 2048u;

// --- Foliage (`FoliageParams`): NPR leaves, canopies and grass, W6's shader (foliage.wgsl).

struct FoliageParams {
    base_color: vec4<f32>,
    // x: alpha cutoff (0: opaque); y: wrap; z: terminator width; w: its growth per meter.
    shading: vec4<f32>,
    // rgb: multiplies the frame's shadow tint.
    shadow_tint: vec4<f32>,
    // rgb: translucency color × strength; a: power.
    translucency: vec4<f32>,
    // rgb: the gradient's root color; a: canopy occlusion.
    gradient_root: vec4<f32>,
    // rgb: the gradient's tip color.
    gradient_tip: vec4<f32>,
    // x: sway; y: bend; z: flutter, in meters at unit wind; w: flutter frequency.
    wind: vec4<f32>,
    // x: desaturation start; y: end; z: amount.
    distance: vec4<f32>,
    // x: bound slots; y: each slot's texture's levels missing above its bound top, 4 bits a slot
    // (the renderer's, M5 M5); z: the palette table (M6 G4b), a byte a palette: its first tint in `tints` in
    // the low 4 bits, its count in the high 4, 0 for a palette the material lacks.
    modes: vec4<u32>,
    swizzles: vec4<u32>,
    // Every palette's tints, one after another, as RGBA8 words (linear RGB), four a vector.
    tints: array<vec4<u32>, 4>,
}

// --- Sky (`SkyParams`): W2's shader. Time of day supplies the sky's colors.

struct SkyParams {
    // x: sun size (radians); y: sun softness; z: moon size; w: moon softness.
    discs: vec4<f32>,
    // x: star twinkle.
    stars: vec4<f32>,
    // x: scale; y: dissolve softness; zw: scroll.
    clouds: vec4<f32>,
    cirrus: vec4<f32>,
    // x: bound slots; y: 1 when the key light shades the card clouds (`CloudShading::Lit`).
    modes: vec4<u32>,
    swizzles: vec4<u32>,
}

// --- Fog card (`FogCardParams`): W3's shader.

struct FogCardParams {
    // rgb: tint (× the time of day's card tint); a: opacity.
    color: vec4<f32>,
    // x: depth fade; y, z: camera fade start and end; w: sun scatter.
    fade: vec4<f32>,
    // xy: scroll.
    scroll: vec4<f32>,
    modes: vec4<u32>,
    swizzles: vec4<u32>,
}

// --- Water (`WaterParams`): W3b's shader, which reads it from its body's uniforms.

// A body's waves (M6 H1a, `sapphire_look::water::ResolvedWaves`), which `waves.wgsl` sums. 192 bytes.
struct Waves {
    // Each Gerstner wave's travel: xy its heading (x, z); z its cycles a metre; w its whole cycles an hour.
    travel: array<vec4<f32>, 4>,
    // Each wave's shape: x its amplitude A; y its reach across, Q A; z Q k A; w its peak slope, k A.
    shape: array<vec4<f32>, 4>,
    // Each detail normal's travel, as the waves'.
    detail_travel: array<vec4<f32>, 2>,
    // xy: each detail normal's peak slope.
    detail_slope: vec4<f32>,
    // x: the Gerstner waves summed; y: the detail normals.
    live: vec4<u32>,
}

struct WaterParams {
    // rgb: the bed band; a: where the middle band begins, metres under the surface.
    bed: vec4<f32>,
    // rgb: the middle band; a: where the deep band begins.
    middle: vec4<f32>,
    // rgb: the deep band; a: the bands' edge width, metres.
    deep: vec4<f32>,
    // x: the clear depth; y: the band map's depth; z: its row; w: the highlight's size (a multiple of the roughness).
    depths: vec4<f32>,
    // rgb: the foam; a: its width, metres.
    foam: vec4<f32>,
    // x: the foam's softness; y: the ripples' strength; z: the roughness; w: the reflection.
    surface: vec4<f32>,
    // x, y: the two ripple layers' sizes, metres; z: the highlight's intensity; w: its steps (0 smooth).
    ripple_sizes: vec4<f32>,
    // xy: the first layer's drift, zw: the second's, in repeats a second, whole cycles an hour.
    ripple_scroll: vec4<f32>,
    // x: the sparkles' size, metres; y: their threshold; z: their intensity.
    sparkles: vec4<f32>,
    // x: the texture flags; y: the highlight's colour, RGBA8 unorm.
    modes: vec4<u32>,
    swizzles: vec4<u32>,
    // The frame's sea state of the waves (M6 H1a): the renderer writes it over the cooked storm's.
    waves: Waves,
    // Running water (M6 H3b): x: how fast the ripples ride the current, a multiple of its speed; y: the phases a
    // second, whole cycles an hour; z: the rapids' foam; w: the falls' strength.
    flow: vec4<f32>,
}

// --- Every family.

// Whether texture slot `slot` binds a texture, from a block's `modes`. Unbound slots hold a
// white 1×1 fallback.
fn material_has_texture(modes: vec4<u32>, slot: u32) -> bool {
    return (modes.x & (1u << slot)) != 0u;
}

const SWIZZLE_IDENTITY: u32 = 0x688u;

// The logical channels of a texel sampled from texture slot `slot`: A2's swizzle, by the code
// in the block's `swizzles` (3 bits per component naming its source: 0–3 R, G, B, A, 4 zero,
// 5 one; see `sapphire_assets::material::swizzle_code`). ASTC stores two-channel data as
// luminance plus alpha, so without this its normal maps and masks would read (x, x, x, y).
fn material_swizzle(sampled: vec4<f32>, swizzles: vec4<u32>, slot: u32) -> vec4<f32> {
    let code = (swizzles[slot / 2u] >> (12u * (slot % 2u))) & 0xfffu;
    if code == SWIZZLE_IDENTITY {
        return sampled;
    }
    var logical: vec4<f32>;
    for (var component = 0u; component < 4u; component++) {
        let source = (code >> (3u * component)) & 7u;
        logical[component] = select(f32(source == 5u), sampled[min(source, 3u)], source < 4u);
    }
    return logical;
}

// On Apple M5, Metal can merge adjacent opaque triangles into one derivative quad.
// Which triangle supplies a neighbouring lane can vary across identical draws, changing
// the mip at the shared edge. A live barycentric input keeps the quad on one triangle
// without exporting coverage. Even extrapolated weights sum to one, so at least one
// is positive. Keep the test in the color path: an unused input gets optimized away.
fn triangle_color(color: vec4<f32>, weights: vec3<f32>) -> vec4<f32> {
    return select(color, vec4<f32>(0.0), all(weights < vec3<f32>(0.0)));
}

// A UV-mapped sample's coordinates and their screen derivatives. The derivatives are taken once,
// in uniform control flow, so slots can be sampled inside branches on the block: WGSL counts
// those as non-uniform (the block is indexed by a varying), so implicit-derivative sampling and
// `fwidth` aren't allowed in them, while an explicit level is ([`material_sample`]).
struct MaterialUv {
    uv: vec2<f32>,
    dx: vec2<f32>,
    dy: vec2<f32>,
}

// The level a material texture `size` texels across is read at for `uv`'s derivatives: log2 of the
// larger of the two derivatives' lengths in texels, the textbook level. `textureSampleGrad` would
// leave it to the GPU, and the APIs let its answer stray: given the shader's own `dpdx`/`dpdy`,
// Metal on an Apple M5 samples as if the derivatives were implicit, and takes up to half a level
// coarser where the two derivatives point the same way. A figure's control map read that way gave
// a facet near its region's cell edge the next cell's highlight, unlike three other
// implementations. Where both derivatives are zero the level is far below 0.
//
// A streamed texture lowered by `k` levels (M5 M5) is `size >> k` across and must come out at
// `L - k` to the bit. So the float `log2` sees only the size over its largest power of two, which
// lowering leaves alone, the power comes back as a whole number, and the fraction is rounded to
// 1/65536 so the sum is exact at any power. That holds while lowering halves both sides exactly:
// power-of-two sides, above the level where the shorter one would clamp at 1.
fn material_level(size: vec2<u32>, uv: MaterialUv) -> f32 {
    let power = firstLeadingBit(max(size.x, size.y));
    let shape = ldexp(vec2<f32>(size), vec2<i32>(-i32(power)));
    let fraction = log2(max(max(length(uv.dx * shape), length(uv.dy * shape)), 1e-12));
    return f32(power) + round(fraction * 65536.0) / 65536.0;
}

// Material texture `map` at `uv`, trilinear at [`material_level`]: the two whole levels either side,
// each read at its exact level, blended by the level's fraction here. One read at the fractional
// level would be half the reads, but an Apple M5 resolves a fractional level more coarsely the
// larger it is, so a texture lowered by two or more levels blended its two levels differently
// from the whole one and moved pixels by a code value or two; at whole levels it reads alike.
fn material_sample(map: texture_2d<f32>, map_sampler: sampler, uv: MaterialUv) -> vec4<f32> {
    let level = material_level(textureDimensions(map), uv);
    let finer = floor(level);
    let near = textureSampleLevel(map, map_sampler, uv.uv, finer);
    let far = textureSampleLevel(map, map_sampler, uv.uv, finer + 1.0);
    return mix(near, far, level - finer);
}
