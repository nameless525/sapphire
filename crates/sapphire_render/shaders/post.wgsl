// Post-processing (spec §5.12 "Post-processing"): the bloom chain and the fused composite.
// Unlike the scene passes this file stands alone; none of frame.wgsl's groups are bound.
//
// Bind groups:
//   0  post   constants (`PostUniforms`, written in `prepare`) and a linear clamp sampler
//   1  pass   the textures one pass reads:
//
//      pass        texture0                     texture1               lut_a, lut_b   diffusion_level
//      prefilter   post's input (full size)     scene color (its alpha) —              —
//      down        the previous, larger level   —                      —              —
//      up          the next, smaller level      this size's down level —              —
//                  (at the arms' level on a tier with glare, M6 V15, `fs_bloom_up_glare`: they read the down level)
//      composite   post's input                 bloom (half size)      the two LUTs   bloom's widest
//      inset       an inset's scene (M3 U6)     its scene again        the two LUTs   its scene again
//
//      and the composite's mask_source: scene color, whose alpha is the character mask (post's
//      input itself unless a screen effect reads the mask).
//
// Post's input is the main pass's scene color, or temporal AA's resolve of it. Every pass draws
// one fullscreen triangle and writes every pixel. Bloom levels hold pre-exposed light (exposure
// × scene), so thresholds don't move when exposure does. Sizes are the scene's, which is the
// target's at render scale 1; only the composite writes the target.
//
// The compositing layers (M1 P2) are pipeline variants: `POST_LAYERS` (the diffusion glow, the
// gradient layers, the lens flare and the vignette's tint) and `POST_SHARPEN` (RCAS) in the
// composite, `POST_CHARACTERS` (the character mask) in the prefilter. With all three off, the
// passes run the code they ran before the layers. The screen effects (M1 P3) are two more in the
// composite: `POST_LENS_EFFECTS` (the radial blur and chromatic aberration, reading the scene in
// place of sharpening) and `POST_COLOR_EFFECTS` (the inversion, the duotone and speed lines over
// the display values, and M5 L9's pack: the desaturation, the halftone, the flash, the CRT, and the
// glitch, which moves where the scene is read by whole pixels), each effect in them behind a branch
// every pixel takes alike;
// `POST_RADIAL_TAPS` is the tier's radial blur taps. Reduced flashes (M4 A3) hold both kinds
// within a swing of relative luminance, a uniform in those variants.

// Mirrors `post::PostUniforms`.
struct PostUniforms {
    // x: exposure multiplier; y: bloom intensity; z: LUT blend (0: A alone, 1: B alone);
    // w: how scene color is read at the pixel: in the frame's, 1 when it is smaller than the target (render
    // scale below 1), else 0; in an inset's resolve (M6 E2), 0 for one tap, 1 for the footprint's box (a scene
    // 1.5 times the picture) and 2 for a cut-in's 1x scene filtered along its edges.
    composite: vec4<f32>,
    // x: threshold; y: knee width (threshold × knee); z: 1 / (4 × knee width); w: scatter.
    bloom: vec4<f32>,
    // The LUT shaper: x: 1 / ε; y: 1 / log2(1 + max / ε); z: (size - 1) / size; w: 0.5 / size.
    lut: vec4<f32>,
    // x: vignette intensity; y: start radius; z: 1 / (1 - start).
    vignette: vec4<f32>,
    // The compositing layers' (M1 P2), appended.
    // rgb: the color the vignette's corners go toward, linear.
    vignette_color: vec4<f32>,
    // Characters' bloom: xyz as `bloom`'s, with their own threshold; w: their strength relative
    // to the world's.
    character_bloom: vec4<f32>,
    // rgb: the diffusion glow's color, linear; w: its intensity (0: none).
    diffusion: vec4<f32>,
    // The diffusion's soft threshold, as `bloom`'s xyz.
    diffusion_threshold: vec4<f32>,
    // x: the frame's width / height; yz: one output pixel in texture coordinates (an inset's picture's, in
    // its resolve); w: sharpening, the RCAS lobe's scale (0: none).
    frame: vec4<f32>,
    // xy: the sun's disc's center in texture coordinates; z: its radius in frame heights (0: no
    // flare); w: the luminance, before exposure, at which a disc pixel counts as fully visible.
    flare_sun: vec4<f32>,
    // rgb: the lens flare's color × intensity, linear; w: the sun's visibility, eased over frames, which the
    // flare's step writes (M6 V10b, `cs_lens_flare`; 0: none).
    flare: vec4<f32>,
    // x: gradient layers in use.
    counts: vec4<u32>,
    gradients: array<GradientLayer, MAX_GRADIENT_LAYERS>,
    flare_elements: array<FlareElement, FLARE_ELEMENTS>,
    // The screen effects' (M1 P3), appended.
    effects: PostEffects,
    // Depth of field's (M5 L8, focus.wgsl), appended. x: the sharp plane's view depth; y: how far either
    // side stays sharp; z: 1 / the growth in front; w: 1 / the growth behind (metres).
    focus: vec4<f32>,
    // x: the largest blur, as a fraction of the picture's height (0: none); y: the camera's near plane;
    // z: an inset's soft backdrop's blur, as a fraction of its scene's height (0: none).
    focus_blur: vec4<f32>,
    // A cut-in's backdrop (M5 L10), appended: only an inset's resolve reads it.
    cutin: InsetCutIn,
    // The moon's flare (M6 V10b), appended. As `flare_sun`, for the moon's disc.
    flare_moon: vec4<f32>,
    // As `flare`, for the moon: rgb its color × the moon's intensity; w its eased visibility.
    flare_moon_light: vec4<f32>,
}

// Mirrors `post::GpuCutIn`.
struct InsetCutIn {
    // rgb: the backdrop's far side less its near side (the main pass's clear), linear.
    far: vec4<f32>,
    // xy: from the near side to the far, in texture coordinates over the picture's extent along it; z: 1 for a
    // gradient.
    toward: vec4<f32>,
}

// Mirrors `post::effects::GpuEffects`. Effects with no amount, strength or opacity are off.
struct PostEffects {
    // xy: the radial blur's center (texture coordinates); z: its strength, the share of the way to
    // the center its taps reach; w: chromatic aberration's strength.
    lens: vec4<f32>,
    // xy: chromatic aberration's center; z: the most the effects may move a pixel's relative
    // luminance (M4 A3), 1 for no hold.
    chromatic: vec4<f32>,
    // x: inversion's amount; y: its weight on the world; z: on characters.
    inversion: vec4<f32>,
    // x: the duotone's amount; y: its weight on the world; z: on characters; w: the display
    // luminance where its ramp starts.
    duotone: vec4<f32>,
    // rgb: the duotone's dark color, sRGB-encoded; w: 1 / its ramp's width.
    duotone_dark: vec4<f32>,
    // rgb: its light color, sRGB-encoded.
    duotone_light: vec4<f32>,
    // x: speed lines' opacity; y: their weight on the world; z: on characters; w: lines around the
    // center.
    lines: vec4<f32>,
    // xy: the lines' center; z: a line's width at its outer end, as a share of its slot; w: the
    // clear radius, in frame heights.
    lines_shape: vec4<f32>,
    // rgb: the lines' color, sRGB-encoded; w: how far past the clear radius their tips scatter.
    lines_color: vec4<f32>,
    // x: the lines' seed; y: 1 when an effect reads the character mask; z: the glitch's seed.
    flags: vec4<u32>,
    // The effects pack's (M5 L9), appended.
    // x: the desaturation's amount; y: its weight on the world; z: on characters.
    desaturation: vec4<f32>,
    // rgb: what the grey's light is multiplied by, linear, over its own relative luminance.
    desaturation_tint: vec4<f32>,
    // x: the halftone's amount; y: its weight on the world; z: on characters; w: its cell, in frame heights.
    halftone: vec4<f32>,
    // rgb: its ink, sRGB-encoded.
    halftone_ink: vec4<f32>,
    // xy: the grid's turn, its cosine and sine.
    halftone_turn: vec4<f32>,
    // x: the flash's amount; y: its weight on the world; z: on characters.
    flash: vec4<f32>,
    // rgb: its color, sRGB-encoded.
    flash_color: vec4<f32>,
    // x: the glitch's amount; y: bands per frame height; z: the share displaced; w: the farthest shift, in
    // frame widths.
    glitch: vec4<f32>,
    // x: the red and blue split, in frame widths.
    glitch_split: vec4<f32>,
    // x: the CRT's amount; y: scanlines per frame height; z: their gaps' depth; w: the grille's.
    crt: vec4<f32>,
    // x: the corners' radius, in frame heights.
    crt_corner: vec4<f32>,
}

// Mirrors `post::layers::GpuGradient`.
struct GradientLayer {
    // rgb: color, sRGB-encoded; w: opacity (times the player's filter strength).
    color: vec4<f32>,
    // xy: a linear layer's direction into the frame (over the frame's extent along it), or a
    // radial one's center; z: where it has faded out; w: 1 / (start - end).
    geometry: vec4<f32>,
    // x: the shape (GRADIENT_*); y: how it blends (BLEND_*).
    mode: vec4<u32>,
    // The affine modes' blend, `a × scale + offset`, worked out on the CPU from the color.
    scale: vec4<f32>,
    offset: vec4<f32>,
}

// Mirrors `post::layers::GpuFlareElement`.
struct FlareElement {
    // x: position along the axis from the sun (0) through the middle (0.5) to its mirror (1);
    // y: radius in frame heights; z: softness; w: the kind (FLARE_*).
    shape: vec4<f32>,
    // rgb: linear color.
    color: vec4<f32>,
    // Where it draws anything, in frame heights from its center: xy the half-extents of a box
    // around it; z the radius of a hole in its middle (a ring's).
    reach: vec4<f32>,
}

const MAX_GRADIENT_LAYERS: u32 = 4u;
const FLARE_ELEMENTS: u32 = 8u;

// `GradientShape`.
const GRADIENT_LINEAR: u32 = 0u;
const GRADIENT_RADIAL: u32 = 1u;
// How a gradient layer blends (`layers::BlendKind`): normal, multiply, screen and add are affine in
// the frame's value, `a × scale + offset` clamped to white; overlay and soft light are curves.
const BLEND_AFFINE: u32 = 0u;
const BLEND_OVERLAY: u32 = 1u;
const BLEND_SOFT_LIGHT: u32 = 2u;
// `layers::FlareKind`.
const FLARE_DISC: u32 = 0u;
const FLARE_RING: u32 = 1u;
const FLARE_HEXAGON: u32 = 2u;
const FLARE_STREAK: u32 = 3u;

const LUMA: vec3<f32> = vec3<f32>(0.2126, 0.7152, 0.0722);
// The largest finite f16, as temporal.wgsl has it: scene color can hold infinities.
const COLOR_MAX: f32 = 65504.0;
// The blue channel in Rg11b10Ufloat tops out at 64512 (R/G at 65024, f16 at 65504).
const BLOOM_MAX: f32 = 64512.0;
// FSR 1's RCAS limit, 1/4 - 1/16: the strongest negative lobe sharpening uses.
const RCAS_LIMIT: f32 = 0.1875;

const PI: f32 = 3.14159265359;
const TAU: f32 = 6.28318530718;
// How far past its tip a speed line reaches its full width, in frame heights.
const LINE_TAPER: f32 = 0.5;

// The pipeline variants (see the header).
override POST_LAYERS: bool = false;
override POST_SHARPEN: bool = false;
override POST_CHARACTERS: bool = false;
override POST_LENS_EFFECTS: bool = false;
override POST_COLOR_EFFECTS: bool = false;
// The radial blur's taps per pixel: 4, 8, 12 or 16, in unrolled groups of four.
override POST_RADIAL_TAPS: u32 = 12u;

@group(0) @binding(0) var<uniform> post: PostUniforms;
@group(0) @binding(1) var linear_clamp: sampler;
@group(1) @binding(0) var texture0: texture_2d<f32>;
@group(1) @binding(1) var texture1: texture_2d<f32>;
@group(1) @binding(2) var lut_a: texture_3d<f32>;
@group(1) @binding(3) var lut_b: texture_3d<f32>;
@group(1) @binding(4) var diffusion_level: texture_2d<f32>;
@group(1) @binding(5) var mask_source: texture_2d<f32>;

struct FullscreenVaryings {
    @builtin(position) position: vec4<f32>,
    // 0 at the top-left corner of the target, 1 at the bottom-right.
    @location(0) uv: vec2<f32>,
}

@vertex
fn vs_fullscreen(@builtin(vertex_index) index: u32) -> FullscreenVaryings {
    // Vertices (-1, -1), (3, -1), (-1, 3) cover the target with one triangle.
    let corner = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    var out: FullscreenVaryings;
    out.position = vec4<f32>(corner * 2.0 - 1.0, 0.0, 1.0);
    out.uv = vec2<f32>(corner.x, 1.0 - corner.y);
    return out;
}

fn max3(c: vec3<f32>) -> f32 {
    return max(c.r, max(c.g, c.b));
}

fn sample0(uv: vec2<f32>) -> vec3<f32> {
    return textureSampleLevel(texture0, linear_clamp, uv, 0.0).rgb;
}

// Soft-knee threshold: a quadratic fade-in over threshold ± knee width, linear above, with
// `shape`'s x the threshold, y the knee width and z 1 / (4 × knee width). Scaling the whole
// color keeps its hue.
fn soft_threshold(color: vec3<f32>, shape: vec4<f32>) -> vec3<f32> {
    let brightness = max3(color);
    let knee = shape.y;
    let soft = clamp(brightness - shape.x + knee, 0.0, 2.0 * knee);
    let contribution = max(soft * soft * shape.z, brightness - shape.x);
    return color * (contribution / max(brightness, 1e-4));
}

// The world's bloom threshold.
fn bloom_threshold(color: vec3<f32>) -> vec3<f32> {
    return soft_threshold(color, post.bloom);
}

// The dual-filter downsample (Bjørge, SIGGRAPH 2015): the 2×2 block under the destination
// pixel, weighted 4, plus four diagonal blocks one source texel out, over a 4×4 footprint.
// Each tap is one bilinear sample, so five taps cover sixteen texels.
struct DownTaps {
    center: vec3<f32>,
    corners: array<vec3<f32>, 4>,
}

fn down_taps(uv: vec2<f32>) -> DownTaps {
    let texel = 1.0 / vec2<f32>(textureDimensions(texture0));
    var taps: DownTaps;
    taps.center = sample0(uv);
    taps.corners[0] = sample0(uv + vec2<f32>(-1.0, -1.0) * texel);
    taps.corners[1] = sample0(uv + vec2<f32>(1.0, -1.0) * texel);
    taps.corners[2] = sample0(uv + vec2<f32>(-1.0, 1.0) * texel);
    taps.corners[3] = sample0(uv + vec2<f32>(1.0, 1.0) * texel);
    return taps;
}

// A prefilter tap exposed and held to the ceiling, where the threshold's division stays finite and
// a level can store the light at any exposure. `PostUniforms::new` keeps exposure positive and
// finite, so an infinity stays one until the clamp, never NaN.
fn exposed_tap(color: vec3<f32>) -> vec3<f32> {
    // Signed fog corrections belong to the scene. Only positive light can bloom. The ceiling first, as
    // `scene_hdr` has it.
    return max(min(color * post.composite.x, vec3<f32>(BLOOM_MAX)), vec3<f32>(0.0));
}

// Exposure and the threshold, then the tap's Karis weight, 1 / (1 + brightness).
fn prefilter_tap(color: vec3<f32>, weight: f32) -> vec4<f32> {
    let bright = bloom_threshold(exposed_tap(color));
    let karis = weight / (1.0 + max3(bright));
    return vec4<f32>(bright * karis, karis);
}

// The world's share of the pixel at `uv`: scene color's alpha, 0 on characters (the character
// mask; see the post module's docs).
fn world_at(uv: vec2<f32>) -> f32 {
    return textureSampleLevel(texture1, linear_clamp, uv, 0.0).a;
}

// `prefilter_tap` where `world` of the pixel is the world's: the rest takes the characters'
// threshold and strength. A strength above 1 can carry the light past the ceiling again.
fn character_tap(color: vec3<f32>, world: f32, weight: f32) -> vec4<f32> {
    let exposed = exposed_tap(color);
    let character = soft_threshold(exposed, post.character_bloom) * post.character_bloom.w;
    let bright = min(mix(character, bloom_threshold(exposed), saturate(world)), vec3<f32>(BLOOM_MAX));
    let karis = weight / (1.0 + max3(bright));
    return vec4<f32>(bright * karis, karis);
}

// Clamp at the final store after the Karis division or glare addition.
fn bloom_store(color: vec3<f32>) -> vec4<f32> {
    return vec4<f32>(min(color, vec3<f32>(BLOOM_MAX)), 1.0);
}

// The first level: exposure and the threshold per tap, then a Karis average, so a lone very
// bright pixel can't flicker into a big blob of bloom as it moves.
@fragment
fn fs_bloom_prefilter(in: FullscreenVaryings) -> @location(0) vec4<f32> {
    let taps = down_taps(in.uv);
    if POST_CHARACTERS {
        // The mask is read at the taps' own coordinates, whatever its size.
        let texel = 1.0 / vec2<f32>(textureDimensions(texture0));
        let sum = character_tap(taps.center, world_at(in.uv), 4.0)
            + character_tap(taps.corners[0], world_at(in.uv + vec2<f32>(-1.0, -1.0) * texel), 1.0)
            + character_tap(taps.corners[1], world_at(in.uv + vec2<f32>(1.0, -1.0) * texel), 1.0)
            + character_tap(taps.corners[2], world_at(in.uv + vec2<f32>(-1.0, 1.0) * texel), 1.0)
            + character_tap(taps.corners[3], world_at(in.uv + vec2<f32>(1.0, 1.0) * texel), 1.0);
        return bloom_store(sum.rgb / sum.a);
    }
    let sum = prefilter_tap(taps.center, 4.0) + prefilter_tap(taps.corners[0], 1.0)
        + prefilter_tap(taps.corners[1], 1.0) + prefilter_tap(taps.corners[2], 1.0)
        + prefilter_tap(taps.corners[3], 1.0);
    return bloom_store(sum.rgb / sum.a);
}

@fragment
fn fs_bloom_down(in: FullscreenVaryings) -> @location(0) vec4<f32> {
    let taps = down_taps(in.uv);
    let corners = taps.corners[0] + taps.corners[1] + taps.corners[2] + taps.corners[3];
    return vec4<f32>((4.0 * taps.center + corners) / 8.0, 1.0);
}

// The dual-filter upsample: a tent over the smaller level, from four taps one texel out along
// the axes (weight 1) and four half a texel out on the diagonals (weight 2). The result
// replaces `scatter` of this size's own level, so wider levels add their glow while the total
// light stays the same.
@fragment
fn fs_bloom_up(in: FullscreenVaryings) -> @location(0) vec4<f32> {
    let texel = 1.0 / vec2<f32>(textureDimensions(texture0));
    var wide = sample0(in.uv + vec2<f32>(-1.0, 0.0) * texel) + sample0(in.uv + vec2<f32>(1.0, 0.0) * texel)
        + sample0(in.uv + vec2<f32>(0.0, -1.0) * texel) + sample0(in.uv + vec2<f32>(0.0, 1.0) * texel);
    wide += 2.0 * (sample0(in.uv + vec2<f32>(-0.5, -0.5) * texel) + sample0(in.uv + vec2<f32>(0.5, -0.5) * texel)
        + sample0(in.uv + vec2<f32>(-0.5, 0.5) * texel) + sample0(in.uv + vec2<f32>(0.5, 0.5) * texel));
    let own = textureLoad(texture1, vec2<i32>(in.position.xy), 0).rgb;
    return vec4<f32>(mix(own, wide / 12.0, post.bloom.w), 1.0);
}

// Glare (M6 V15, the `post::glare` module): a star of arms about point-like bright lights, made in bloom's up pass at
// the level `glare::level` picks for the input's height (the quarter up to 720 rows, the eighth at 1080 and 1440) by
// `fs_bloom_up_glare`, a twin of `fs_bloom_up` built only on a tier with glare. Its constants are the
// tier's, set when that pipeline is built: the arms (4, 6 or 8), an arm's reach in frame heights, the light of this
// size's down level past which a tap throws arms, and what the arms' light is scaled by.
override GLARE_ARMS: u32 = 4u;
override GLARE_LENGTH: f32 = 0.1;
override GLARE_THRESHOLD: f32 = 0.5;
override GLARE_GAIN: f32 = 0.6;
// The taps an arm takes from the pixel out (`glare::TAPS`).
const GLARE_TAPS: f32 = 6.0;
// How many times its surround a point's light must be to throw arms (`glare::SURROUND`).
const GLARE_SURROUND: f32 = 3.0;

// The point-like light of this size's down level at `uv` past the glare's threshold: its brightness less three times
// its surround's, the next level's up result (`texture0`, a wider blur of the same light, bilinear here), so a flat
// bright area and its edges throw next to nothing and a hot point most of it; the whole color scaled so it keeps its
// hue. A tap's light past the threshold is weighed by the share of its bilinear footprint on screen (`size`, the
// level's texels), much as a zero border would make it; the surround still reads through the clamp. Unweighed,
// the clamping sampler reads the edge's light again past the edge, once for every farther tap of an arm square to it
// (M6 Z3). The share falls from 1 half a texel inside the edge to 0 half a texel outside, so a tap on the edge itself
// reads half the edge texel's light on every backend, not all of it or none as its coordinate happens to round.
fn glare_tap(uv: vec2<f32>, size: vec2<f32>) -> vec3<f32> {
    let light = textureSampleLevel(texture1, linear_clamp, uv, 0.0).rgb;
    let surround = max3(textureSampleLevel(texture0, linear_clamp, uv, 0.0).rgb);
    let brightness = max3(light);
    let point = max(brightness - GLARE_SURROUND * surround - GLARE_THRESHOLD, 0.0);
    let on_screen = saturate(min(uv, 1.0 - uv) * size + 0.5);
    return light * (point / max(brightness, 1e-4)) * (on_screen.x * on_screen.y);
}

// One arm through the pixel: the light `step` back along it, then twice as far and on to six steps, each weighed
// (1 - j / 7)², so the arm fades to nothing at its tip. Unrolled: Metal won't unroll a loop under wgpu's bound.
fn glare_arm(uv: vec2<f32>, step: vec2<f32>, size: vec2<f32>) -> vec3<f32> {
    return glare_tap(uv - step, size) * 0.734694 + glare_tap(uv - 2.0 * step, size) * 0.510204
        + glare_tap(uv - 3.0 * step, size) * 0.326531 + glare_tap(uv - 4.0 * step, size) * 0.183673
        + glare_tap(uv - 5.0 * step, size) * 0.081633 + glare_tap(uv - 6.0 * step, size) * 0.020408;
}

// Arm `arm`'s step in texture coordinates, of `reach` (one tap's reach, round in frame heights): the first points up
// the frame, the rest evenly round.
fn glare_step(arm: u32, reach: vec2<f32>) -> vec2<f32> {
    let angle = 0.5 * PI + f32(arm) * TAU / f32(GLARE_ARMS);
    return vec2<f32>(cos(angle), -sin(angle)) * reach;
}

// The arms' light at `uv`: four arms, then the fifth and sixth, then the seventh and eighth, as the tier has them.
fn glare(uv: vec2<f32>) -> vec3<f32> {
    let size = vec2<f32>(textureDimensions(texture1));
    let reach = GLARE_LENGTH / GLARE_TAPS * vec2<f32>(size.y / size.x, 1.0);
    var light = glare_arm(uv, glare_step(0u, reach), size) + glare_arm(uv, glare_step(1u, reach), size)
        + glare_arm(uv, glare_step(2u, reach), size) + glare_arm(uv, glare_step(3u, reach), size);
    if GLARE_ARMS >= 6u {
        light += glare_arm(uv, glare_step(4u, reach), size) + glare_arm(uv, glare_step(5u, reach), size);
    }
    if GLARE_ARMS >= 8u {
        light += glare_arm(uv, glare_step(6u, reach), size) + glare_arm(uv, glare_step(7u, reach), size);
    }
    return light * GLARE_GAIN;
}

// `fs_bloom_up` with the glare's arms added after the tent and the scatter, held to the ceiling a level stores.
@fragment
fn fs_bloom_up_glare(in: FullscreenVaryings) -> @location(0) vec4<f32> {
    let texel = 1.0 / vec2<f32>(textureDimensions(texture0));
    var wide = sample0(in.uv + vec2<f32>(-1.0, 0.0) * texel) + sample0(in.uv + vec2<f32>(1.0, 0.0) * texel)
        + sample0(in.uv + vec2<f32>(0.0, -1.0) * texel) + sample0(in.uv + vec2<f32>(0.0, 1.0) * texel);
    wide += 2.0 * (sample0(in.uv + vec2<f32>(-0.5, -0.5) * texel) + sample0(in.uv + vec2<f32>(0.5, -0.5) * texel)
        + sample0(in.uv + vec2<f32>(-0.5, 0.5) * texel) + sample0(in.uv + vec2<f32>(0.5, 0.5) * texel));
    let own = textureLoad(texture1, vec2<i32>(in.position.xy), 0).rgb;
    let bloom = mix(own, wide / 12.0, post.bloom.w);
    return bloom_store(bloom + glare(in.uv));
}

// Same as frame.wgsl's; post passes don't include it. WESL imports will share it (M1).
fn srgb_to_linear(c: vec3<f32>) -> vec3<f32> {
    let low = c / 12.92;
    let high = pow((c + 0.055) / 1.055, vec3<f32>(2.4));
    return select(high, low, c <= vec3<f32>(0.04045));
}

fn linear_to_srgb(c: vec3<f32>) -> vec3<f32> {
    let clamped = saturate(c);
    let low = clamped * 12.92;
    let high = 1.055 * pow(clamped, vec3<f32>(1.0 / 2.4)) - 0.055;
    return select(high, low, clamped <= vec3<f32>(0.0031308));
}

// How far the vignette reaches at `uv`, 0 in the middle to 1 at the corners, round at any
// aspect.
fn vignette_reach(uv: vec2<f32>, size: vec2<f32>) -> f32 {
    let radius = length((uv - 0.5) * size) / length(0.5 * size);
    let t = saturate((radius - post.vignette.y) * post.vignette.z);
    return t * t * (3.0 - 2.0 * t);
}

// 1 in the middle, falling smoothly toward 1 - intensity at the corners, round at any aspect.
fn vignette(uv: vec2<f32>, size: vec2<f32>) -> f32 {
    return 1.0 - post.vignette.x * vignette_reach(uv, size);
}

// Bound each HDR tap before combining or weighting it. The ceiling first: a filtered tap among or beside
// infinite texels can be NaN (infinity − infinity or infinity × 0, on lavapipe). `min` takes that to the
// ceiling there, where `clamp` took it to 0 and drew the brightest light black.
fn scene_hdr(color: vec3<f32>) -> vec3<f32> {
    return max(min(color, vec3<f32>(COLOR_MAX)), vec3<f32>(0.0));
}

fn inset_hdr(color: vec4<f32>) -> vec4<f32> {
    return vec4<f32>(scene_hdr(color.rgb), color.a);
}

// The scene at the pixel, before exposure. A uniform branch: at render scale 1 scene color is
// loaded texel for texel, as it always was; a smaller scene is filtered up bilinearly at the
// pixel's position.
fn scene_at(position: vec2<f32>, uv: vec2<f32>) -> vec3<f32> {
    if post.composite.w > 0.0 {
        return scene_hdr(textureSampleLevel(texture0, linear_clamp, uv, 0.0).rgb);
    }
    return scene_hdr(textureLoad(texture0, vec2<i32>(position), 0).rgb);
}

// Exposed scene-linear light to display values (sRGB-encoded): the shaper into the two grading
// LUTs, which hold the tone curve and grade.
fn graded(color: vec3<f32>) -> vec3<f32> {
    let shaped = log2(1.0 + scene_hdr(color) * post.lut.x) * post.lut.y;
    let coordinate = shaped * post.lut.z + post.lut.w;
    var display = textureSampleLevel(lut_a, linear_clamp, coordinate, 0.0).rgb;
    // A uniform branch: grade B costs a second LUT fetch only while it is blending in, and
    // weights 0 and 1 show each LUT exactly.
    let blend = post.composite.z;
    if blend > 0.0 {
        let display_b = textureSampleLevel(lut_b, linear_clamp, coordinate, 0.0).rgb;
        display = select(mix(display, display_b, blend), display_b, blend >= 1.0);
    }
    return display;
}

// The fused pass (spec §3.3: bloom, tonemap and LUT in one pass on mobile): exposure, bloom,
// vignette, then the shaper into the two grading LUTs, which hold the tone curve and grade.
// Below render scale 1 it is also the upsample to the target. This is the plain variant; the
// compositing layers' variants draw `fs_composite`.
@fragment
fn fs_post(in: FullscreenVaryings) -> @location(0) vec4<f32> {
    let size = vec2<f32>(textureDimensions(texture0));
    var color = scene_at(in.position.xy, in.uv) * post.composite.x;
    color += textureSampleLevel(texture1, linear_clamp, in.uv, 0.0).rgb * post.composite.y;
    color *= vignette(in.uv, size);
    // The LUT holds sRGB-encoded values; the sRGB target encodes what this returns.
    return vec4<f32>(srgb_to_linear(graded(color)), 1.0);
}

// One texel of an inset's scene, clamped to its edge: what `inset_footprint` weighs.
fn inset_texel(texel: vec2<i32>, last: vec2<i32>) -> vec4<f32> {
    return inset_hdr(textureLoad(texture0, clamp(texel, vec2<i32>(0), last), 0));
}

// The box of an inset's scene under the picture pixel at `position` (M6 E2): every scene texel its footprint
// touches, weighted by the area it covers. At 1.5 times a footprint is one and a half texels a side; where an
// odd side rounded up it is a little more and may start partway into a texel, so three texels a side hold it.
fn inset_footprint(position: vec2<f32>) -> vec4<f32> {
    // The picture's size, whole again from its pixel, so 1.5 times holds exactly and the weights are halves.
    let picture = round(1.0 / post.frame.yz);
    let size = vec2<f32>(textureDimensions(texture0));
    if all(size * 2.0 == picture * 3.0) {
        // Even sides: each axis's weights are two thirds and one third over two texels, which one bilinear tap
        // a twelfth of a texel off the footprint's centre, toward the texel it holds a third of, reads.
        let pixel = floor(position);
        let odd = pixel - 2.0 * floor(pixel * 0.5);
        let center = (pixel + 0.5) * 1.5 + (1.0 - 2.0 * odd) / 12.0;
        return inset_hdr(textureSampleLevel(texture0, linear_clamp, center / size, 0.0));
    }
    let ratio = size / picture;
    let low = floor(position) * ratio;
    let high = low + ratio;
    let first = vec2<i32>(floor(low));
    let last = vec2<i32>(textureDimensions(texture0)) - 1;
    var sum = vec4<f32>(0.0);
    var weights = 0.0;
    for (var y = 0; y < 3; y++) {
        let row = f32(first.y + y);
        let tall = max(min(high.y, row + 1.0) - max(low.y, row), 0.0);
        for (var x = 0; x < 3; x++) {
            let column = f32(first.x + x);
            let weight = max(min(high.x, column + 1.0) - max(low.x, column), 0.0) * tall;
            sum += inset_texel(first + vec2<i32>(x, y), last) * weight;
            weights += weight;
        }
    }
    return sum / weights;
}

// The cut-in's 1x filter (M6 E2): a pixel acts only where its cross's compressed luma steps by more than an
// eighth of its brightest, and by at least 1/32.
const INSET_EDGE_RELATIVE: f32 = 0.125;
const INSET_EDGE_FLOOR: f32 = 0.03125;

// A texel's exposed luma compressed into [0, 1), where the 1x filter weighs steps as the eye does. The cut-in's
// `gradient` at the pixel is added where the texel's mask shows the backdrop, as the resolve adds it.
fn inset_luma(texel: vec4<f32>, gradient: vec3<f32>) -> f32 {
    let light = clamp(texel.rgb + gradient * saturate(texel.a), vec3<f32>(0.0), vec3<f32>(COLOR_MAX));
    let luma = dot(light, LUMA) * post.composite.x;
    return luma / (1.0 + luma);
}

// A cut-in's scene at 1x, filtered along its edges (M6 E2, `InsetSettings::cutin_filter`): a 3 x 3 neighbourhood
// read where the scene is the picture's size, so it has no supersample to antialias it. Where the cross's luma
// steps (an edge), the pixel blends toward its neighbour across the edge, the more the further it stands from
// its neighbourhood's mean: a staircase's step stands out and softens, while a long straight edge barely moves
// and flat areas are left exact. No search along the edge, so a long, shallow stair keeps part of its steps.
// Luma is read with the backdrop's `gradient` added by the mask, so a silhouette as dark as the clear colour
// but not as the gradient over it is still an edge. The blend is in the compressed luma, each side weighted by
// `1 / (1 + luma)` and the weights undone after, as temporal AA blends: a linear blend of an edge brighter than
// white (a rim's glow, a blade's glint) stays white past the grade, so its stair would survive. It dims thin
// features, by the same share at any brightness in the compressed luma: a dark line one pixel wide keeps about
// three quarters of its contrast along a row or column and a little over half on a diagonal (0.19 and 0.28 for
// a 0.05 line on 0.8), and a lone pixel (a glint) about half (1.1 for a 20 on 0.1).
fn inset_edge_filtered(position: vec2<f32>, gradient: vec3<f32>) -> vec4<f32> {
    let last = vec2<i32>(textureDimensions(texture0)) - 1;
    let at = vec2<i32>(floor(position));
    let center = inset_texel(at, last);
    let north = inset_texel(at + vec2<i32>(0, -1), last);
    let south = inset_texel(at + vec2<i32>(0, 1), last);
    let west = inset_texel(at + vec2<i32>(-1, 0), last);
    let east = inset_texel(at + vec2<i32>(1, 0), last);
    let lc = inset_luma(center, gradient);
    let ln = inset_luma(north, gradient);
    let ls = inset_luma(south, gradient);
    let lw = inset_luma(west, gradient);
    let le = inset_luma(east, gradient);
    let high = max(lc, max(max(ln, ls), max(lw, le)));
    let contrast = high - min(lc, min(min(ln, ls), min(lw, le)));
    if contrast < max(INSET_EDGE_FLOOR, high * INSET_EDGE_RELATIVE) {
        return center;
    }
    let lnw = inset_luma(inset_texel(at + vec2<i32>(-1, -1), last), gradient);
    let lne = inset_luma(inset_texel(at + vec2<i32>(1, -1), last), gradient);
    let lsw = inset_luma(inset_texel(at + vec2<i32>(-1, 1), last), gradient);
    let lse = inset_luma(inset_texel(at + vec2<i32>(1, 1), last), gradient);
    // Which way the edge runs: the luma's second difference down the columns against along the rows.
    let down = 2.0 * abs(ln + ls - 2.0 * lc) + abs(lnw + lsw - 2.0 * lw) + abs(lne + lse - 2.0 * le);
    let along = 2.0 * abs(lw + le - 2.0 * lc) + abs(lnw + lne - 2.0 * ln) + abs(lsw + lse - 2.0 * ls);
    let horizontal = down >= along;
    // Across it, the side whose luma steps further from the pixel's.
    let one = select(west, north, horizontal);
    let other = select(east, south, horizontal);
    let sides = vec2<f32>(select(lw, ln, horizontal), select(le, ls, horizontal));
    let toward_one = abs(sides.x - lc) >= abs(sides.y - lc);
    let across = select(other, one, toward_one);
    let la = select(sides.y, sides.x, toward_one);
    let mean = (2.0 * (ln + ls + lw + le) + lnw + lne + lsw + lse) / 12.0;
    let stands = smoothstep(0.0, 1.0, saturate(abs(mean - lc) / contrast));
    // Each side weighted by 1 / (1 + its luma), which is 1 less its compressed luma, and the weights undone. Past
    // about 1.6e7 exposed luma both weights round to 0, so the sum is held off zero.
    let share = 0.5 * stands * stands;
    let near = (1.0 - lc) * (1.0 - share);
    let far = (1.0 - la) * share;
    return (center * near + across * far) / max(near + far, 1e-6);
}

// An inset's resolve (M3 U6, `sapphire_render::inset`): its scene, exposed by its own exposure (its
// group 0's `composite.x`) and graded through the frame's LUTs, into its picture, which encodes on
// write. No bloom, vignette or effects. Where the picture is as large as the scene or half as wide and
// tall, a bilinear tap at each pixel's center is the scene's texel or the box of four under it; at 1.5 times
// the pixel's footprint is filtered instead, and a cut-in's 1x scene may be filtered along its edges
// (`composite.w`, uniform branches).
//
// A cut-in's (M5 L10) adds its backdrop's gradient and draws speed lines over it, both weighted by the scene's
// alpha, which is the frame's character mask: 1 where the clear shows, 0 on a character but for its glow, as
// the frame's screen effects weigh the world. Both are uniform branches a showcase skips, drawing as before.
@fragment
fn fs_inset(in: FullscreenVaryings) -> @location(0) vec4<f32> {
    var scene: vec4<f32>;
    if post.composite.w > 1.5 {
        var gradient = vec3<f32>(0.0);
        if post.cutin.toward.z > 0.0 {
            gradient = post.cutin.far.rgb * saturate(dot(in.uv - vec2<f32>(0.5), post.cutin.toward.xy) + 0.5);
        }
        scene = inset_edge_filtered(in.position.xy, gradient);
    } else if post.composite.w > 0.0 {
        scene = inset_footprint(in.position.xy);
    } else {
        scene = inset_hdr(textureSampleLevel(texture0, linear_clamp, in.uv, 0.0));
    }
    let backdrop = saturate(scene.a);
    var light = scene.rgb;
    if post.cutin.toward.z > 0.0 {
        let along = saturate(dot(in.uv - vec2<f32>(0.5), post.cutin.toward.xy) + 0.5);
        light += post.cutin.far.rgb * (along * backdrop);
    }
    var display = graded(light * post.composite.x);
    let lines = post.effects.lines;
    if lines.x > 0.0 {
        let cover = lines.x * speed_line(in.uv) * mix(lines.z, lines.y, backdrop);
        display = mix(display, post.effects.lines_color.rgb, cover);
    }
    return vec4<f32>(srgb_to_linear(display), 1.0);
}

// The scene `offset` output pixels from the pixel, before exposure, clamped to the frame: a
// neighbor for sharpening or split channels. A bend can move by a fraction of a texel.
fn scene_tap(position: vec2<f32>, uv: vec2<f32>, offset: vec2<f32>, bent: bool) -> vec3<f32> {
    if bent || post.composite.w > 0.0 {
        return scene_hdr(textureSampleLevel(texture0, linear_clamp, uv + offset * post.frame.yz, 0.0).rgb);
    }
    let last = vec2<i32>(textureDimensions(texture0)) - 1;
    let pixel = clamp(vec2<i32>(position + offset), vec2<i32>(0), last);
    return scene_hdr(textureLoad(texture0, pixel, 0).rgb);
}

// Exposed light compressed by its brightest channel into [0, 1), where sharpening works, and back. Infinities
// take the largest finite color first, as in temporal.wgsl, or the division is NaN.
fn compress(color: vec3<f32>) -> vec3<f32> {
    let exposed = scene_hdr(color) * post.composite.x;
    return exposed / (1.0 + max3(exposed));
}

fn expand(color: vec3<f32>) -> vec3<f32> {
    return color / max(1.0 - max3(color), 1e-4);
}

// The exposed scene at the pixel, sharpened: RCAS (FSR 1's robust contrast-adaptive
// sharpening). Its negative lobe over the four neighbors adapts to their contrast: the strongest
// that keeps every channel of the result inside the compressed range (0 to 1), so it never
// clips, scaled by the player's setting. It does ring past the neighbors at hard edges, which
// is why it is off by default (spec §5.12).
fn sharpened(position: vec2<f32>, uv: vec2<f32>) -> vec3<f32> {
    let center = compress(scene_at(position, uv));
    let up = compress(scene_tap(position, uv, vec2<f32>(0.0, -1.0), false));
    let left = compress(scene_tap(position, uv, vec2<f32>(-1.0, 0.0), false));
    let right = compress(scene_tap(position, uv, vec2<f32>(1.0, 0.0), false));
    let down = compress(scene_tap(position, uv, vec2<f32>(0.0, 1.0), false));
    let lowest = min(min(up, left), min(right, down));
    let highest = max(max(up, left), max(right, down));
    // How far the lobe may go before the result leaves [0, 1].
    let hit_min = min(lowest, center) / max(4.0 * highest, vec3<f32>(1e-5));
    let hit_max = (1.0 - max(highest, center)) / min(4.0 * lowest - 4.0, vec3<f32>(-1e-5));
    let lobe_rgb = max(-hit_min, hit_max);
    let lobe = max(-RCAS_LIMIT, min(max3(lobe_rgb), 0.0)) * post.frame.w;
    let result = (lobe * (up + left + right + down) + center) / (4.0 * lobe + 1.0);
    return expand(result);
}

// The vignette's tinted form: the corners multiply toward its color, black as the plain one.
fn tinted_vignette(uv: vec2<f32>, size: vec2<f32>) -> vec3<f32> {
    let reach = post.vignette.x * vignette_reach(uv, size);
    return 1.0 - reach * (1.0 - post.vignette_color.rgb);
}

// A ghost's body: soft at its edge, brighter toward its rim, as an aperture's image is.
fn ghost(distance: f32, softness: f32) -> f32 {
    let body = 1.0 - smoothstep(1.0 - softness, 1.0, distance);
    return body * (0.55 + 0.45 * distance * distance);
}

// One lens flare element's light at `uv`, `offset` from its center in frame heights (so every
// element is round on screen).
fn flare_element(element: FlareElement, uv: vec2<f32>, sun: vec2<f32>, axis: vec2<f32>) -> vec3<f32> {
    let offset = (uv - (sun + axis * element.shape.x)) * vec2<f32>(post.frame.x, 1.0);
    // Most of the frame is outside most elements: a box test first, without a square root.
    if any(abs(offset) > element.reach.xy) {
        return vec3<f32>(0.0);
    }
    let distance = length(offset);
    if distance < element.reach.z {
        return vec3<f32>(0.0);
    }
    let radius = element.shape.y;
    let softness = element.shape.z;
    var amount = 0.0;
    switch u32(element.shape.w) {
        case FLARE_DISC: {
            amount = ghost(distance / radius, softness);
        }
        case FLARE_RING: {
            let across = (distance - radius) / (radius * softness);
            amount = exp(-across * across);
        }
        case FLARE_HEXAGON: {
            let p = abs(offset);
            amount = ghost(max(p.x * 0.8660254 + p.y * 0.5, p.y) / radius, softness);
        }
        case FLARE_STREAK, default: {
            // A horizontal streak, fading along its length.
            let along = saturate(1.0 - abs(offset.x) / radius);
            amount = along * along * exp(-abs(offset.y) / softness);
        }
    }
    return element.color.rgb * amount;
}

// One lens flare's light at `uv`: the default lens's elements along the axis from its body at `source` (texture
// coordinates) through the middle of the frame, times `light` (the flare's color and intensity by the body's
// eased visibility). Unrolled, as the gradient layers are: under wgpu's bound on every loop, which kept Metal from
// unrolling it (`shaders::module`), the loop cost about three times the unrolled calls (an M5 at 1080p).
fn lens_flare(uv: vec2<f32>, source: vec2<f32>, light: vec3<f32>) -> vec3<f32> {
    let axis = (vec2<f32>(0.5) - source) * 2.0;
    let elements = flare_element(post.flare_elements[0], uv, source, axis)
        + flare_element(post.flare_elements[1], uv, source, axis)
        + flare_element(post.flare_elements[2], uv, source, axis)
        + flare_element(post.flare_elements[3], uv, source, axis)
        + flare_element(post.flare_elements[4], uv, source, axis)
        + flare_element(post.flare_elements[5], uv, source, axis)
        + flare_element(post.flare_elements[6], uv, source, axis)
        + flare_element(post.flare_elements[7], uv, source, axis);
    return elements * light;
}

// The lens flares' light at `uv` (M6 V10b): the sun's and the moon's, each by the visibility the flare's step
// (`cs_lens_flare`, post_adaptation.wgsl) eased into post's constants this frame, and none where that is 0. Flat
// across the frame: branches every pixel takes alike.
fn lens_flares(uv: vec2<f32>) -> vec3<f32> {
    var light = vec3<f32>(0.0);
    if post.flare.w > 0.0 {
        light += lens_flare(uv, post.flare_sun.xy, post.flare.rgb * post.flare.w);
    }
    if post.flare_moon_light.w > 0.0 {
        light += lens_flare(uv, post.flare_moon.xy, post.flare_moon_light.rgb * post.flare_moon_light.w);
    }
    return light;
}

// The diffusion glow at `uv`, sRGB-encoded: the bloom chain's widest smooth level through its
// soft threshold, building toward the glow's color.
fn diffusion_glow(uv: vec2<f32>) -> vec3<f32> {
    let wide = textureSampleLevel(diffusion_level, linear_clamp, uv, 0.0).rgb;
    let light = soft_threshold(wide, post.diffusion_threshold);
    return linear_to_srgb(post.diffusion.rgb * (1.0 - exp(-post.diffusion.w * light)));
}

fn screen(a: vec3<f32>, b: vec3<f32>) -> vec3<f32> {
    return 1.0 - (1.0 - a) * (1.0 - b);
}

// `layer` over `a` in its blend mode, on sRGB-encoded display values. Three cases rather than one
// per mode: each case is inlined into every unrolled layer, and fewer kept the shader smaller and
// faster.
fn blended(a: vec3<f32>, layer: GradientLayer) -> vec3<f32> {
    let b = layer.color.rgb;
    switch layer.mode.y {
        case BLEND_OVERLAY: {
            return select(screen(a, 2.0 * b - 1.0), 2.0 * a * b, a < vec3<f32>(0.5));
        }
        case BLEND_SOFT_LIGHT: {
            // The W3C compositing formula.
            let lifted = select(sqrt(a), ((16.0 * a - 12.0) * a + 4.0) * a, a <= vec3<f32>(0.25));
            let darker = a - (1.0 - 2.0 * b) * a * (1.0 - a);
            let lighter = a + (2.0 * b - 1.0) * (lifted - a);
            return select(lighter, darker, b <= vec3<f32>(0.5));
        }
        case BLEND_AFFINE, default: {
            return min(a * layer.scale.rgb + layer.offset.rgb, vec3<f32>(1.0));
        }
    }
}

// Packed gradient geometry modes (layers::GradientRamp).
const RAMP_DIRECT: u32 = 0u;
const RAMP_NORMALIZED: u32 = 1u;
const RAMP_REVERSED: u32 = 2u;
const RAMP_CONSTANT: u32 = 3u;
const RAMP_RADIAL: u32 = 4u;

fn gradient_ramp(uv: vec2<f32>, layer: GradientLayer) -> f32 {
    if layer.mode.z == RAMP_CONSTANT {
        return layer.geometry.z;
    }
    if layer.mode.z == RAMP_RADIAL {
        // Aspect is incorporated before CPU narrowing. Coordinates are bounded, so their
        // norm cannot overflow. Compare before dividing a narrow normalized span.
        let position = length(uv * vec2<f32>(layer.scale.w, layer.offset.w) - layer.geometry.xy);
        var difference = position - layer.geometry.z;
        if layer.mode.w != 0u {
            difference = -difference;
        }
        if difference <= 0.0 {
            return 0.0;
        }
        let width = layer.geometry.w;
        if width < 1.1754943508222875e-38 || difference >= width {
            return 1.0;
        }
        return difference / width;
    }
    if layer.mode.z != RAMP_DIRECT {
        var normalized: f32;
        if layer.mode.x == GRADIENT_RADIAL {
            let basis = vec2<f32>(layer.scale.w, layer.offset.w);
            normalized = length((uv * layer.geometry.w - layer.geometry.xy) * basis);
        } else {
            normalized = (dot(uv - 0.5, layer.geometry.xy) + 0.5) * layer.geometry.w;
        }
        if layer.mode.z == RAMP_REVERSED {
            return saturate(layer.geometry.z - normalized);
        }
        return saturate(layer.geometry.z + normalized);
    }
    let aspect = post.frame.x;
    var position: f32;
    if layer.mode.x == GRADIENT_RADIAL {
        let half_diagonal = 0.5 * sqrt(aspect * aspect + 1.0);
        position = length((uv - layer.geometry.xy) * vec2<f32>(aspect, 1.0)) / half_diagonal;
    } else {
        position = dot(uv - 0.5, layer.geometry.xy) + 0.5;
    }
    return saturate((position - layer.geometry.z) * layer.geometry.w);
}

// One gradient layer over `color` at `uv`.
fn gradient_layer(color: vec3<f32>, uv: vec2<f32>, layer: GradientLayer) -> vec3<f32> {
    let ramp = gradient_ramp(uv, layer);
    let weight = ramp * ramp * (3.0 - 2.0 * ramp) * layer.color.a;
    return mix(color, blended(color, layer), weight);
}

// The gradient layers over `display`, in order: unrolled (see `lens_flare`), each slot behind a
// branch every pixel takes alike.
fn gradient_layers(display: vec3<f32>, uv: vec2<f32>) -> vec3<f32> {
    var color = display;
    let count = post.counts.x;
    if count > 0u {
        color = gradient_layer(color, uv, post.gradients[0]);
    }
    if count > 1u {
        color = gradient_layer(color, uv, post.gradients[1]);
    }
    if count > 2u {
        color = gradient_layer(color, uv, post.gradients[2]);
    }
    if count > 3u {
        color = gradient_layer(color, uv, post.gradients[3]);
    }
    return color;
}

// Interleaved gradient noise (Jimenez, "Next Generation Post Processing in Call of Duty: Advanced
// Warfare", SIGGRAPH 2014): a per-pixel offset in [0, 1) that shifts each pixel's radial blur
// taps, so a few taps read as fine grain rather than as copies of the frame.
fn interleaved_noise(position: vec2<f32>) -> f32 {
    return fract(52.9829189 * fract(dot(position, vec2<f32>(0.06711056, 0.00583715))));
}

// Chromatic aberration's split at `uv`: its strength times the distance from its center in half
// frame diagonals, so the shift (the split times that distance) grows with its square.
fn chromatic_split(uv: vec2<f32>) -> f32 {
    let aspect = post.frame.x;
    let half_diagonal = 0.5 * sqrt(aspect * aspect + 1.0);
    let radius = length((uv - post.effects.chromatic.xy) * vec2<f32>(aspect, 1.0)) / half_diagonal;
    return post.effects.lens.w * radius;
}

// Chromatic aberration alone, before exposure: red sampled `split` of the way nearer its center
// and blue farther, green the pixel's own.
fn chromatic_aberration(position: vec2<f32>, uv: vec2<f32>, bent: bool) -> vec3<f32> {
    let center = post.effects.chromatic.xy;
    let offset = uv - center;
    let split = chromatic_split(uv);
    let red = textureSampleLevel(texture0, linear_clamp, center + offset * (1.0 - split), 0.0).r;
    let blue = textureSampleLevel(texture0, linear_clamp, center + offset * (1.0 + split), 0.0).b;
    return scene_hdr(vec3<f32>(red, scene_tap(position, uv, vec2<f32>(0.0), bent).g, blue));
}

// A pixel's radial blur taps: tap i reads the frame at `center + offset × scale`, scales running
// from `near` down by `step` a tap, shifted by the pixel's `jitter`. Each channel weighs the taps
// by a tent over its own window of the ray: green's around `middle`, red's `split` nearer the
// center and blue's farther, so chromatic aberration spreads the colors along the streaks.
struct RadialRay {
    center: vec2<f32>,
    offset: vec2<f32>,
    near: f32,
    step: f32,
    jitter: f32,
    split: f32,
    middle: f32,
    half_width: f32,
}

struct RadialSum {
    color: vec3<f32>,
    weight: vec3<f32>,
}

// A tap's `color` at `scale`, under each channel's tent. Infinities take the largest finite color
// first: a tap outside a tent weighs 0, and infinity × 0 is NaN.
fn radial_weighted(ray: RadialRay, scale: f32, color: vec3<f32>) -> RadialSum {
    let from_middle = vec3<f32>(scale) - (ray.middle + vec3<f32>(-ray.split, 0.0, ray.split));
    let weight = saturate(1.0 - abs(from_middle) / ray.half_width);
    return RadialSum(min(color, vec3<f32>(COLOR_MAX)) * weight, weight);
}

fn radial_tap(ray: RadialRay, index: f32) -> RadialSum {
    let scale = ray.near - ray.step * (index + ray.jitter);
    let color = scene_hdr(textureSampleLevel(texture0, linear_clamp, ray.center + ray.offset * scale, 0.0).rgb);
    return radial_weighted(ray, scale, color);
}

// Four taps from tap `first`, unrolled (see `lens_flare`).
fn radial_taps(ray: RadialRay, first: f32) -> RadialSum {
    let a = radial_tap(ray, first);
    let b = radial_tap(ray, first + 1.0);
    let c = radial_tap(ray, first + 2.0);
    let d = radial_tap(ray, first + 3.0);
    return RadialSum(a.color + b.color + c.color + d.color, a.weight + b.weight + c.weight + d.weight);
}

// The radial blur, before exposure: the frame averaged along the line from the pixel `strength`
// of the way toward the blur's center, over the tier's taps, with chromatic aberration's split
// (if any) spreading the colors along it.
fn radial_blur(position: vec2<f32>, uv: vec2<f32>) -> vec3<f32> {
    let strength = post.effects.lens.z;
    var ray: RadialRay;
    ray.center = post.effects.lens.xy;
    ray.offset = uv - ray.center;
    ray.split = 0.0;
    if post.effects.lens.w > 0.0 {
        ray.split = chromatic_split(uv);
    }
    ray.near = 1.0 + ray.split;
    ray.step = (strength + 2.0 * ray.split) / f32(POST_RADIAL_TAPS);
    ray.jitter = interleaved_noise(position);
    ray.middle = 1.0 - 0.5 * strength;
    ray.half_width = 0.5 * strength + ray.step;
    var sum = radial_taps(ray, 0.0);
    if POST_RADIAL_TAPS > 4u {
        let more = radial_taps(ray, 4.0);
        sum = RadialSum(sum.color + more.color, sum.weight + more.weight);
    }
    if POST_RADIAL_TAPS > 8u {
        let more = radial_taps(ray, 8.0);
        sum = RadialSum(sum.color + more.color, sum.weight + more.weight);
    }
    if POST_RADIAL_TAPS > 12u {
        let more = radial_taps(ray, 12.0);
        sum = RadialSum(sum.color + more.color, sum.weight + more.weight);
    }
    return sum.color / max(sum.weight, vec3<f32>(1e-5));
}

// The scene at the pixel through the lens effects, before exposure: the radial blur (chromatic
// aberration spread along it), or chromatic aberration alone.
fn lens_scene(position: vec2<f32>, uv: vec2<f32>, bent: bool) -> vec3<f32> {
    var color: vec3<f32>;
    if post.effects.lens.z > 0.0 {
        color = radial_blur(position, uv);
    } else {
        color = chromatic_aberration(position, uv, bent);
    }
    return color;
}

// PCG's output permutation (Jarzynski and Olano, "Hash Functions for GPU Rendering", JCGT 2020).
fn hash(value: u32) -> u32 {
    let state = value * 747796405u + 2891336453u;
    let word = ((state >> ((state >> 28u) + 4u)) ^ state) * 277803737u;
    return (word >> 22u) ^ word;
}

// How much of the pixel at `uv` a speed line covers, 0 to 1. The circle around the lines' center
// is cut into slots, one line each; the seed picks each line's width, place in its slot and tip
// (from hash bits). A line is a wedge: a point at its tip, its full width LINE_TAPER past it, and
// widening with its slot farther out. Its edges are box-filtered over one output pixel, measured
// in slot units at this radius.
fn speed_line(uv: vec2<f32>) -> f32 {
    let shape = post.effects.lines_shape;
    let count = post.effects.lines.w;
    let toward = (uv - shape.xy) * vec2<f32>(post.frame.x, 1.0);
    let radius = length(toward);
    let around = (atan2(toward.y, toward.x) / TAU + 0.5) * count;
    let slot = min(floor(around), count - 1.0);
    let bits = hash(u32(slot) ^ hash(post.effects.flags.x));
    let random = vec3<f32>(vec3<u32>(bits, bits >> 10u, bits >> 20u) & vec3<u32>(1023u)) / 1023.0;
    let width = shape.z * mix(0.35, 1.0, random.z);
    let middle = mix(0.5 * width, 1.0 - 0.5 * width, random.x);
    let tip = shape.w + random.y * post.effects.lines_color.w;
    let half_width = 0.5 * width * saturate((radius - tip) / LINE_TAPER);
    let pixel = count * post.frame.z / (TAU * max(radius, 1e-4));
    let off_middle = abs(around - slot - middle);
    let covered = min(off_middle + 0.5 * pixel, half_width) - max(off_middle - 0.5 * pixel, -half_width);
    return saturate(covered / pixel);
}

// How much of a halftone's dot covers the pixel at `uv`, whose display value is `display`, 0 to 1. The dots
// sit on a grid turned by the halftone's angle, one a cell, each covering as much of its cell as the display
// is dark, squared, so shadows take the screen and lit color stays nearly clean. On a square grid the nearest
// dot's center is always the cell's own, so dots grown into each other need no neighbors. Edges are
// box-filtered across an output pixel, and a dot smaller than one fades with its area rather than
// flickering.
fn halftone_ink(display: vec3<f32>, uv: vec2<f32>) -> f32 {
    let cell = post.effects.halftone.w;
    let turn = post.effects.halftone_turn.xy;
    let centered = (uv - 0.5) * vec2<f32>(post.frame.x, 1.0);
    let turned = vec2<f32>(turn.x * centered.x + turn.y * centered.y, turn.x * centered.y - turn.y * centered.x) / cell;
    let distance = length(fract(turned) - 0.5);
    // A dot of radius dark / √π covers dark² of its cell.
    let radius = (1.0 - saturate(dot(display, LUMA))) * 0.5641896;
    let pixel = post.frame.z / cell;
    // Under a pixel across, a dot's share of its pixel falls with its area.
    let fade = saturate(2.0 * radius / pixel);
    return saturate((radius - distance) / pixel + 0.5) * fade * fade;
}

// The color effects over the frame's display values, in order: the desaturation and the halftone (M5 L9),
// the inversion, the duotone (of the inverted values, if both), speed lines in their own color over
// them, then the flash (M5 L9) over everything. Each is a branch every pixel takes alike. `world` is
// the pixel's world share, the character mask, read only when an effect covers the world and
// characters differently; an effect's weight on the pixel blends its weights on characters and on
// the world by it.
fn effect_colors(display: vec3<f32>, uv: vec2<f32>) -> vec3<f32> {
    var world = 1.0;
    if post.effects.flags.y != 0u {
        world = saturate(textureSampleLevel(mask_source, linear_clamp, uv, 0.0).a);
    }
    var color = display;
    let desaturation = post.effects.desaturation;
    if desaturation.x > 0.0 {
        // Grey of the pixel's own relative luminance, in linear light, so it never changes the light.
        let grey = linear_to_srgb(dot(srgb_to_linear(color), LUMA) * post.effects.desaturation_tint.rgb);
        color = mix(color, grey, desaturation.x * mix(desaturation.z, desaturation.y, world));
    }
    let halftone = post.effects.halftone;
    if halftone.x > 0.0 {
        let cover = halftone.x * halftone_ink(color, uv) * mix(halftone.z, halftone.y, world);
        color = mix(color, post.effects.halftone_ink.rgb, cover);
    }
    let inversion = post.effects.inversion;
    if inversion.x > 0.0 {
        color = mix(color, 1.0 - color, inversion.x * mix(inversion.z, inversion.y, world));
    }
    let duotone = post.effects.duotone;
    if duotone.x > 0.0 {
        let ramp = saturate((dot(color, LUMA) - duotone.w) * post.effects.duotone_dark.w);
        let smooth_ramp = ramp * ramp * (3.0 - 2.0 * ramp);
        let toned = mix(post.effects.duotone_dark.rgb, post.effects.duotone_light.rgb, smooth_ramp);
        color = mix(color, toned, duotone.x * mix(duotone.z, duotone.y, world));
    }
    let lines = post.effects.lines;
    if lines.x > 0.0 {
        let cover = lines.x * speed_line(uv) * mix(lines.z, lines.y, world);
        color = mix(color, post.effects.lines_color.rgb, cover);
    }
    let flash = post.effects.flash;
    if flash.x > 0.0 {
        color = mix(color, post.effects.flash_color.rgb, flash.x * mix(flash.z, flash.y, world));
    }
    return color;
}

// How far the glitch moves the pixel at `uv`, in whole output pixels: x its band's shift, y the red and blue
// split. The frame is cut into bands, their grid moved by the seed so one drawing's edges aren't the next's,
// and the seed picks which bands move and how far either way (PCG, as speed lines are picked).
fn glitch_offsets(uv: vec2<f32>) -> vec2<f32> {
    let glitch = post.effects.glitch;
    let seed = hash(post.effects.flags.z);
    let band = u32(max(uv.y * glitch.y + f32(seed & 1023u) / 1024.0, 0.0));
    let bits = hash(band ^ seed);
    let random = vec2<f32>(vec2<u32>(bits, bits >> 10u) & vec2<u32>(1023u)) / 1023.0;
    let moved = select(0.0, (random.y * 2.0 - 1.0) * glitch.w, random.x < glitch.z);
    return round(vec2<f32>(moved, post.effects.glitch_split.x) * glitch.x / post.frame.y);
}

// The exposed scene at the pixel through the glitch's split: red read `split` output pixels to the right,
// blue as far to the left, green the pixel's own. Whole pixels, so nothing is resampled.
fn glitch_scene(position: vec2<f32>, uv: vec2<f32>, split: f32, bent: bool) -> vec3<f32> {
    let red = scene_tap(position, uv, vec2<f32>(split, 0.0), bent).r;
    let blue = scene_tap(position, uv, vec2<f32>(-split, 0.0), bent).b;
    return vec3<f32>(red, scene_tap(position, uv, vec2<f32>(0.0), bent).g, blue) * post.composite.x;
}

// The CRT (M5 L9) over the finished display values at output pixel `position`, `uv` (the screen's, which
// the glitch doesn't move): scanlines, a cosine across each line box-filtered over the pixel, so lines finer
// than about two pixels fade to their mean rather than alias; an aperture grille lighting one channel of
// each pixel column in turn and dimming the other two; and the corners rounded off, their edge filtered
// across a pixel. Nothing is resampled, so lines and edges stay where they were.
fn crt(display: vec3<f32>, position: vec2<f32>, uv: vec2<f32>) -> vec3<f32> {
    let tv = post.effects.crt;
    let across = tv.y * post.frame.z;
    let taper = select(sin(PI * across) / (PI * across), 1.0, across < 1e-4);
    let gap = 0.5 - 0.5 * cos(TAU * uv.y * tv.y) * max(taper, 0.0);
    let column = u32(position.x) % 3u;
    let grille = select(vec3<f32>(1.0 - tv.w), vec3<f32>(1.0), vec3<u32>(0u, 1u, 2u) == vec3<u32>(column));
    var television = display * (1.0 - tv.z * gap) * grille;
    let corner = post.effects.crt_corner.x;
    if corner > 0.0 {
        let extent = vec2<f32>(0.5 * post.frame.x, 0.5);
        let from_middle = abs((uv - 0.5) * vec2<f32>(post.frame.x, 1.0));
        let outside = length(max(from_middle - (extent - corner), vec2<f32>(0.0))) - corner;
        television *= saturate(0.5 - outside / post.frame.z);
    }
    return mix(display, television, tv.x);
}

// The display values the fused pass composites from `scene`, the exposed scene at the pixel: the
// bloom and the lens flare added to the light and the vignette over it before the grade, then the
// diffusion glow screened and the gradient layers blended over the display values.
fn composited(scene: vec3<f32>, in: FullscreenVaryings, size: vec2<f32>) -> vec3<f32> {
    var color = scene;
    color += textureSampleLevel(texture1, linear_clamp, in.uv, 0.0).rgb * post.composite.y;
    if POST_LAYERS {
        color += lens_flares(in.uv);
        color *= tinted_vignette(in.uv, size);
    } else {
        color *= vignette(in.uv, size);
    }
    var display = graded(color);
    if POST_LAYERS {
        if post.diffusion.w > 0.0 {
            display = screen(display, diffusion_glow(in.uv));
        }
        display = gradient_layers(display, in.uv);
    }
    return display;
}

// The exposed scene at the pixel without the lens effects: sharpened, or as it is.
fn plain_scene(position: vec2<f32>, uv: vec2<f32>) -> vec3<f32> {
    // Lens variants replace sharpening for the effect alone. Their held-swing reference
    // (also through an unbent part of a distorted frame) keeps the player's setting.
    if POST_SHARPEN || (POST_LENS_EFFECTS && post.frame.w > 0.0) {
        return sharpened(position, uv);
    }
    return scene_at(position, uv) * post.composite.x;
}

// `light` held within `swing` of `plain`'s relative luminance (M4 A3): what reduced flashes keep the
// screen effects to, under WCAG 2.3.1's general flash threshold. Past it the pixel mixes back toward
// the frame without effects, in linear light, where luminance mixes as the colors do, so it lands on
// the swing exactly and keeps what color the effects gave it.
fn held_swing(light: vec3<f32>, plain: vec3<f32>, swing: f32) -> vec3<f32> {
    let change = abs(dot(light - plain, LUMA));
    if change <= swing {
        return light;
    }
    return mix(plain, light, swing / change);
}

// The fused pass with the compositing layers (M1 P2), sharpening, the screen effects (M1 P3), or
// any of them: as `fs_post`, with the scene through the lens effects or sharpened, then
// `composited`, and the color effects over it. With the player's flashes reduced (M4 A3), the
// screen effects are held to their swing against the frame without them, drawn again.
@fragment
fn fs_composite(in: FullscreenVaryings) -> @location(0) vec4<f32> {
    let size = vec2<f32>(textureDimensions(texture0));
    // Where the frame is read: the pixel, or with the glitch (M5 L9) its band's shift away, by whole output
    // pixels, the composite and the color effects with it. The CRT stays on the screen.
    var at = in;
    var split = 0.0;
    let glitched = POST_COLOR_EFFECTS && post.effects.glitch.x > 0.0;
    if glitched {
        let offsets = glitch_offsets(in.uv);
        // Held inside the frame, so a band moved past its edge repeats the edge's pixel rather than
        // reading outside the scene's texture.
        let moved = clamp(in.position.x + offsets.x, 0.5, 1.0 / post.frame.y - 0.5);
        at.position.x = moved;
        at.uv.x += (moved - in.position.x) * post.frame.y;
        split = offsets.y;
    }
    var scene: vec3<f32>;
    // The lens effects replace sharpening: a streaked or split frame has nothing to sharpen. So does
    // the glitch's split.
    if POST_LENS_EFFECTS {
        scene = lens_scene(at.position.xy, at.uv, false) * post.composite.x;
    } else if glitched {
        scene = glitch_scene(at.position.xy, at.uv, split, false);
    } else {
        scene = plain_scene(in.position.xy, in.uv);
    }
    var display = composited(scene, at, size);
    if POST_COLOR_EFFECTS {
        display = effect_colors(display, at.uv);
        if post.effects.crt.x > 0.0 {
            display = crt(display, in.position.xy, in.uv);
        }
    }
    let light = srgb_to_linear(display);
    // A branch every pixel takes alike, and only a variant with effects has.
    let swing = post.effects.chromatic.z;
    if (POST_LENS_EFFECTS || POST_COLOR_EFFECTS) && swing < 1.0 {
        let plain = srgb_to_linear(composited(plain_scene(in.position.xy, in.uv), in, size));
        return vec4<f32>(held_swing(light, plain, swing), 1.0);
    }
    return vec4<f32>(light, 1.0);
}

// The colour-vision debug view (M4 A5, `sapphire_render::color_vision`): the finished frame, the interface
// and debug lines included, as a dichromat sees it, through Machado et al.'s matrix (these constants, by
// rows) on linear light. Its input is the frame in the target's sRGB format, which decodes as it's read and
// encodes again on write, and as large as the target, so each pixel loads its own texel.
override COLOR_VISION_00: f32 = 1.0;
override COLOR_VISION_01: f32 = 0.0;
override COLOR_VISION_02: f32 = 0.0;
override COLOR_VISION_10: f32 = 0.0;
override COLOR_VISION_11: f32 = 1.0;
override COLOR_VISION_12: f32 = 0.0;
override COLOR_VISION_20: f32 = 0.0;
override COLOR_VISION_21: f32 = 0.0;
override COLOR_VISION_22: f32 = 1.0;

@fragment
fn fs_color_vision(in: FullscreenVaryings) -> @location(0) vec4<f32> {
    let seen = textureLoad(texture0, vec2<i32>(in.position.xy), 0).rgb;
    // WGSL's matrices are built by columns.
    let matrix = mat3x3<f32>(
        vec3<f32>(COLOR_VISION_00, COLOR_VISION_10, COLOR_VISION_20),
        vec3<f32>(COLOR_VISION_01, COLOR_VISION_11, COLOR_VISION_21),
        vec3<f32>(COLOR_VISION_02, COLOR_VISION_12, COLOR_VISION_22),
    );
    return vec4<f32>(clamp(matrix * seen, vec3<f32>(0.0), vec3<f32>(1.0)), 1.0);
}
