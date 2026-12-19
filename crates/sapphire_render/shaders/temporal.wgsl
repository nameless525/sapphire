// Temporal anti-aliasing and upsampling (M1 R7, outlines M1 P1; spec §5.12 "Anti-aliasing and
// upscaling"): the resolve, which works out the responsive mask inline (M6 F6). Like post.wgsl
// this file stands alone; none of frame.wgsl's groups are bound.
//
// Bind groups:
//   0  temporal  constants (`TemporalUniforms`, written each frame), a linear clamp sampler and a
//                nearest clamp one
//   1  pass      the textures one pass reads and writes:
//
//      pass        bindings
//      resolve     0 scene color, 1 scene depth, 2 velocity, 3 character depth (all the scene's
//                  size), 4 history (the output's size), 5 last frame's scene depth (last
//                  frame's scene size), 6 the resolved frame (written, the output's size), 7 the
//                  outline mask (the scene's size); `cs_temporal_resolve_display` also 8, the
//                  display frame (written, the output's size)
//      mask        0 character depth, 1 scene depth, 2 the outline mask (all the scene's size,
//                  from the prepasses): the measurement arm's separate pass (M6 F6)
//      masked      the resolve's 0 to 6, with 3 the mask pass's output: the arm's resolve
//      inputs      the mask pass's 0 to 2, and 3 the velocity: MetalFX's inputs pass (M6 W17a), its
//                  reactive mask and completed motion (`fs_upscaler_inputs`); MetalFX's scaler then
//                  runs in the resolve's place, below wgpu
//
// The resolve works out each pixel's reactivity from the character prepass's depth, the scene
// prepass's and the outline mask as it gathers its tile (`reactivity`, M6 F6), so the frame has no
// mask pass and no mask texture. The display frame is the history's twin, written on frames whose
// effects draw over the resolve without depth of field: the history must never hold them (the
// `vfx` module), and the twin lets them draw over the frame with no whole-frame copy. A dev
// build's `--resolve-outputs separate` keeps the mask pass and the resolve that reads it (the
// masked entry point), and the effects' copy, as before M6 F6, to price the change; the two draw
// the same bytes.
//
// The resolve runs at the output's size and reads the scene at its own (temporal upsampling when
// the scene is smaller), on HDR scene color before bloom and the tone curve: WuWa found that
// resolving after them amplified edge noise. It blends in a tonemap-weighted space, so a bright
// sample can't dominate a pixel and flicker (Karis, SIGGRAPH 2014). The history's alpha holds
// how many frames' worth of samples it carries, which is what makes upsampling work: a frame
// counts in proportion to how close its samples landed to the pixel.
//
// The resolve is a compute pass, written for its cost (half the first, fragment version's on an
// M5): each workgroup gathers the scene pixels its output pixels' 3 × 3 neighborhoods cover into
// workgroup memory once, already in the resolve's color space; the hot path has no loops, from
// when wgpu's bound on every loop kept Metal from unrolling them (`shaders::module`), and it reads
// textures through samplers, which need none of the bounds checks `textureLoad` gets.

// Mirrors `temporal::TemporalUniforms`.
struct TemporalUniforms {
    // xy: the scene's size in pixels (the resolve's input); zw: reciprocals.
    input_size: vec4<f32>,
    // xy: the output's size in pixels (the history's); zw: reciprocals.
    output_size: vec4<f32>,
    // xy: this frame's jitter in scene pixels, x right and y down: scene pixel p sampled what
    // lies at p + 0.5 - jitter without it. z: the reconstruction filter's sharpness, per square
    // output pixel. w: how much nearer, as a fraction of depth, a surface must be to count as
    // another one: to lend its motion to a neighbor, or to make a pixel it covered disoccluded.
    jitter: vec4<f32>,
    // This frame's unjittered clip space to the last frame's, for reprojecting from depth.
    previous_clip_from_clip: mat4x4<f32>,
    // x: exposure multiplier; y: 1 drops the history (a reset); z: the history's weight cap,
    // in frames, for pixels that hold still; w: for pixels moving at `response.x` or faster.
    history: vec4<f32>,
    // x: the speed, in output pixels per frame, where the moving cap applies; y: characters'
    // reactivity, the value an `R8Unorm` mask stores (see `reactivity`); z: the
    // clip box's half-width in standard deviations; w: the same on responsive pixels moving at
    // `response.x` or faster.
    response: vec4<f32>,
    // x: lines' reactivity, on outline hulls; y: the reactivity above which a pixel is a line's
    // (between characters' and lines'); z: 1 when the camera moved since the last frame.
    outlines: vec4<f32>,
}

@group(0) @binding(0) var<uniform> taa: TemporalUniforms;
@group(0) @binding(1) var linear_clamp: sampler;
// For point reads and gathers: clamping at the edges is what the 3 × 3 neighborhoods want.
@group(0) @binding(2) var nearest_clamp: sampler;

// The resolve's textures.
@group(1) @binding(0) var scene_color: texture_2d<f32>;
@group(1) @binding(1) var scene_depth: texture_depth_2d;
@group(1) @binding(2) var velocity_texture: texture_2d<f32>;
// The character prepass's depth and the scene prepass's outline mask, which `reactivity` reads.
@group(1) @binding(3) var resolve_character_depth: texture_depth_2d;
@group(1) @binding(7) var resolve_outline_mask: texture_2d<f32>;
@group(1) @binding(4) var history: texture_2d<f32>;
// Last frame's scene prepass depth, outline hulls included (M1 C4), kept for disocclusion.
@group(1) @binding(5) var previous_depth: texture_depth_2d;
@group(1) @binding(6) var resolved: texture_storage_2d<rgba16float, write>;
// The display frame, the history's twin that effects draw over (`cs_temporal_resolve_display`).
@group(1) @binding(8) var display: texture_storage_2d<rgba16float, write>;

// The measurement arm's mask pass (the same group, another layout).
@group(1) @binding(0) var character_depth: texture_depth_2d;
@group(1) @binding(1) var mask_scene_depth: texture_depth_2d;
@group(1) @binding(2) var outline_mask: texture_2d<f32>;
// The arm's resolve reads the mask in place of the character depth.
@group(1) @binding(3) var responsive_mask: texture_2d<f32>;

struct FullscreenVaryings {
    @builtin(position) position: vec4<f32>,
}

@vertex
fn vs_fullscreen(@builtin(vertex_index) index: u32) -> FullscreenVaryings {
    // Vertices (-1, -1), (3, -1), (-1, 3) cover the target with one triangle.
    let corner = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    var out: FullscreenVaryings;
    out.position = vec4<f32>(corner * 2.0 - 1.0, 0.0, 1.0);
    return out;
}

// The outline mask's codes (frame.wgsl's `OUTLINE_MASK_*`, which this file can't include): a
// line's 1 lies above the first threshold; a fading character's surfaces (0.25) and hulls (0.75)
// between the two.
const OUTLINE_MASK_LINES: f32 = 0.875;
const OUTLINE_MASK_FADES: f32 = 0.125;

// Each pixel's reactivity, the share of the moving history cap it gives up (FSR's reactive mask
// is fractional too), four pixels at a time, from the character prepass's depth, the scene
// prepass's and the outline mask at the same texels: the resolve's as it gathers its tile, and the
// measurement arm's mask pass's, which stores it in an `R8Unorm` mask, a reactive mask's format as
// an external upscaler takes one (characters' value is the one such a mask stores, M6 F6). 0 on
// the world, characters' reactivity where a character is the nearest surface, lines' where an
// outline hull is (M1 P1): more than characters', so the resolve tells lines apart by it. The
// character prepass writes the same depth as the scene prepass where a character is nearest, bit for bit,
// and less where something stands in front; it is cleared to 0 where no character is. The scene
// prepass's outline mask is 1 where a hull is nearest (M1 C4): lines, whatever they outline,
// are drawn from the current frame in motion, as Blue Protocol protects its outlines from blur.
//
// A fading character (M1 C7) is drawn through the proximity fade's screen-space dither, which
// turns every frame: it takes the world's 0, surfaces and lines alike (the masked prepasses mark
// them in the outline mask), so the history keeps every turn of the pattern, as it does where the
// dither shows what lies behind, and the resolve blends them into the fade rather than showing
// this frame's screen door. The pattern's order puts both in every 3 × 3 neighborhood from a
// fade of 3/16 to 13/16 (`FADE_ORDER` in frame.wgsl), so the clip keeps the blend.
fn reactivity(character: vec4<f32>, scene: vec4<f32>, outline: vec4<f32>) -> vec4<f32> {
    let nearest = character > vec4<f32>(0.0) & character >= scene;
    var reactive = select(vec4<f32>(0.0), vec4<f32>(taa.response.y), nearest);
    reactive = select(reactive, vec4<f32>(taa.outlines.x), outline > vec4<f32>(OUTLINE_MASK_LINES));
    let fading = outline > vec4<f32>(OUTLINE_MASK_FADES) & outline <= vec4<f32>(OUTLINE_MASK_LINES);
    return select(reactive, vec4<f32>(0.0), fading);
}

// The measurement arm's responsive mask (R8Unorm, the scene's size): `reactivity` a pixel at a
// time, which the masked resolve reads back.
@fragment
fn fs_responsive_mask(in: FullscreenVaryings) -> @location(0) vec4<f32> {
    let pixel = vec2<i32>(in.position.xy);
    let character = vec4<f32>(textureLoad(character_depth, pixel, 0));
    let scene = vec4<f32>(textureLoad(mask_scene_depth, pixel, 0));
    let outline = vec4<f32>(textureLoad(outline_mask, pixel, 0).r);
    return vec4<f32>(reactivity(character, scene, outline).x, 0.0, 0.0, 0.0);
}

// The velocity MetalFX's inputs pass reads (`fs_upscaler_inputs`: the mask pass's 0 to 2, and this).
@group(1) @binding(3) var inputs_velocity: texture_2d<f32>;

// What MetalFX's temporal scaler takes beside color and depth (M6 W17a), at the scene's size.
struct UpscalerInputs {
    // Its reactive mask (R8Unorm): `reactivity`, by how fast the pixel moves. MetalFX's 1 drops the
    // history whatever the motion, where the resolve's only lowers a moving pixel's cap, so a still
    // line would lose all its history and alias: scaled by the pixel's speed against the moving
    // cap's (`response.x`, output pixels a frame), a still pixel keeps everything, as in the resolve.
    @location(0) reactive: vec4<f32>,
    // Its motion (Rg16Float, texture coordinates, `uv_now - uv_prev` as velocity has it): velocity
    // where geometry drew, and the camera's motion at infinity where none did (the sky), which the
    // resolve works out from depth and MetalFX, taking no camera matrices, can't.
    @location(1) motion: vec4<f32>,
}

// MetalFX's inputs pass (M6 W17a), at the scene's size: the mask pass's textures and the velocity.
@fragment
fn fs_upscaler_inputs(in: FullscreenVaryings) -> UpscalerInputs {
    let pixel = vec2<i32>(in.position.xy);
    let depth = textureLoad(mask_scene_depth, pixel, 0);
    let character = vec4<f32>(textureLoad(character_depth, pixel, 0));
    let outline = vec4<f32>(textureLoad(outline_mask, pixel, 0).r);
    var motion = textureLoad(inputs_velocity, pixel, 0).xy;
    if depth == 0.0 {
        motion = camera_motion(in.position.xy * taa.input_size.zw, 0.0);
    }
    let moving = saturate(length(motion * taa.output_size.xy) / taa.response.x);
    var out: UpscalerInputs;
    out.reactive = vec4<f32>(reactivity(character, vec4<f32>(depth), outline).x * moving, 0.0, 0.0, 0.0);
    out.motion = vec4<f32>(motion, 0.0, 0.0);
    return out;
}

const LUMA: vec3<f32> = vec3<f32>(0.2126, 0.7152, 0.0722);
// The largest finite f16: scene color can hold infinities, which would poison the history.
const COLOR_MAX: f32 = 65504.0;

// The space the resolve filters, clips and blends in: exposed color compressed by its luma, so
// every value stays below luma 1 and a bright sample weighs no more than a display-white one.
fn compress(color: vec3<f32>) -> vec3<f32> {
    let exposed = clamp(color, vec3<f32>(0.0), vec3<f32>(COLOR_MAX)) * taa.history.x;
    return exposed / (1.0 + dot(exposed, LUMA));
}

// The inverse of `compress`, back to linear HDR scene color.
fn expand(compressed: vec3<f32>) -> vec3<f32> {
    // The inverse magnifies rounding near a compressed luminance of one. Bound the result before
    // storing it in the half-float history, independently of the sample weight.
    let color = compressed / (max(1.0 - dot(compressed, LUMA), 1e-4) * taa.history.x);
    return clamp(color, vec3<f32>(0.0), vec3<f32>(COLOR_MAX));
}

// YCoCg separates brightness from chroma, so the clip box hugs the neighborhood's colors more
// tightly than an RGB box does (Karis 2014). The neighborhood is kept and filtered in it; both
// are linear, so the filtered color is the same in either.
fn to_ycocg(c: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(
        0.25 * c.r + 0.5 * c.g + 0.25 * c.b,
        0.5 * c.r - 0.5 * c.b,
        -0.25 * c.r + 0.5 * c.g - 0.25 * c.b,
    );
}

fn from_ycocg(c: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(c.x + c.y - c.z, c.x + c.z, c.x - c.y - c.z);
}

// Moves `point` toward `center` until it lies in the box of half-widths `extent` around it
// (Playdead, GDC 2016): clipping keeps the history's hue where clamping each axis would not.
fn clip_to_box(point: vec3<f32>, center: vec3<f32>, extent: vec3<f32>) -> vec3<f32> {
    let offset = point - center;
    let units = abs(offset) / max(extent, vec3<f32>(1e-6));
    let largest = max(units.x, max(units.y, units.z));
    return select(point, center + offset / largest, largest > 1.0);
}

// The history at `uv` through a Catmull-Rom filter, from five bilinear taps (Jimenez, Filmic
// SMAA, SIGGRAPH 2016): bilinear history fetches soften the image a little every frame something
// moves; Catmull-Rom keeps it sharp. At a texel's center it returns that texel exactly.
fn sample_history(uv: vec2<f32>) -> vec4<f32> {
    let position = uv * taa.output_size.xy;
    let center = floor(position - 0.5) + 0.5;
    let f = position - center;
    let f2 = f * f;
    let f3 = f2 * f;
    let w0 = -0.5 * f3 + f2 - 0.5 * f;
    let w1 = 1.5 * f3 - 2.5 * f2 + 1.0;
    let w2 = -1.5 * f3 + 2.0 * f2 + 0.5 * f;
    let w3 = 0.5 * f3 - 0.5 * f2;
    let w12 = w1 + w2;
    let texel = taa.output_size.zw;
    let uv0 = (center - 1.0) * texel;
    let uv3 = (center + 2.0) * texel;
    let uv12 = (center + w2 / w12) * texel;
    let sum = textureSampleLevel(history, linear_clamp, vec2<f32>(uv12.x, uv0.y), 0.0) * (w12.x * w0.y)
        + textureSampleLevel(history, linear_clamp, vec2<f32>(uv0.x, uv12.y), 0.0) * (w0.x * w12.y)
        + textureSampleLevel(history, linear_clamp, uv12, 0.0) * (w12.x * w12.y)
        + textureSampleLevel(history, linear_clamp, vec2<f32>(uv3.x, uv12.y), 0.0) * (w3.x * w12.y)
        + textureSampleLevel(history, linear_clamp, vec2<f32>(uv12.x, uv3.y), 0.0) * (w12.x * w3.y);
    // The four corner taps are left out, so the weights are renormalized.
    let weight = w12.x * w0.y + w0.x * w12.y + w12.x * w12.y + w3.x * w12.y + w12.x * w3.y;
    // Catmull-Rom overshoots at hard edges; the clip box catches what's left.
    return max(sum / weight, vec4<f32>(0.0));
}

// NDC of a point at texture coordinates `uv`.
fn ndc(uv: vec2<f32>) -> vec2<f32> {
    return vec2<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0);
}

// Where the point at `uv` and reverse-Z `depth` lies in the last frame's clip space, if it held
// still: only the camera moved. Depth 0 is a direction at infinity, which homogeneous
// coordinates carry exactly.
fn reproject(uv: vec2<f32>, depth: f32) -> vec4<f32> {
    return taa.previous_clip_from_clip * vec4<f32>(ndc(uv), depth, 1.0);
}

// The camera's motion at `uv` and `depth`, in texture coordinates like the prepass's velocity.
fn camera_motion(uv: vec2<f32>, depth: f32) -> vec2<f32> {
    let previous = reproject(uv, depth);
    // A ray behind the previous eye has no history. Send a finite, offscreen velocity to the upscaler too.
    if previous.w <= 1e-6 {
        return vec2<f32>(2.0);
    }
    let motion = (ndc(uv) - previous.xy / previous.w) * vec2<f32>(0.5, -0.5);
    return clamp(motion, vec2<f32>(-2.0), vec2<f32>(2.0));
}

// Whether the surface at `uv` and reverse-Z `depth` was hidden last frame where it came from
// (`previous_uv`): every last-frame depth in the 3 × 3 pixels around that point is nearer, by
// the margin, than the surface would have been there were it still. A pixel's depth flips
// across an edge within it as the jitter moves its sample, so a single pixel's would reject the
// history of every edge now and then (they flicker); taking the farthest of the 3 × 3 keeps
// edges and slopes from rejecting their own history. The margin covers objects' own motion in
// depth.
fn disoccluded(uv: vec2<f32>, depth: f32, previous_uv: vec2<f32>) -> bool {
    let previous = reproject(uv, depth);
    if previous.w <= 1e-6 {
        return true;
    }
    let expected = previous.z / previous.w;
    // Gathers at the four corners of the pixel there cover the 3 × 3 around it.
    let size = vec2<f32>(textureDimensions(previous_depth));
    let texel = 1.0 / size;
    let corner = floor(previous_uv * size) * texel;
    let a = textureGather(previous_depth, nearest_clamp, corner);
    let b = textureGather(previous_depth, nearest_clamp, corner + vec2<f32>(texel.x, 0.0));
    let c = textureGather(previous_depth, nearest_clamp, corner + vec2<f32>(0.0, texel.y));
    let d = textureGather(previous_depth, nearest_clamp, corner + texel);
    let farther = min(min(a, b), min(c, d));
    let farthest = min(min(farther.x, farther.y), min(farther.z, farther.w));
    // Reverse-Z depth is proportional to 1 / distance, so the margin is a ratio of distances.
    return farthest > expected * (1.0 + taa.jitter.w) + 1e-7;
}

// The history's distance from `current` at `uv`, in the resolve's space (YCoCg, luma first).
fn history_distance(uv: vec2<f32>, current: vec3<f32>) -> f32 {
    let difference = to_ycocg(compress(textureSampleLevel(history, linear_clamp, uv, 0.0).rgb)) - current;
    return dot(difference * difference, vec3<f32>(4.0, 1.0, 1.0));
}

// Where a line pixel's history is (M1 P1), as a velocity, from `own` (the pixel's; on a hull,
// its line's), its surface's reverse-Z `depth` and this frame's color there, `current`, in the
// resolve's space.
//
// A line moves with the silhouette it draws, not with the hull points it shows, which slide
// through the silhouette whenever the body turns against the view (about its own axis, or under
// a camera circling it): 1.7 px a frame at a line's inner edge on the GPU tests' sphere turning
// at 3 rad/s. History fetched there smears the line across itself. The hull writes the
// silhouette's motion as the facing's gradient extrapolates it (`fs_outline_prepass` in
// outline.wgsl), close but not exact, and the pixels beside a line keep their own surface's or
// the sky's. So pixels with a line in their 3 × 3 also try the reprojections a turning body's
// silhouette follows, the camera's motion alone (a body turning in place) and none (a
// silhouette holding still on screen), and keep whichever's history matches this frame best,
// their own on a tie. Rigid motion, translation and limbs swinging keep their own. Two more
// bilinear taps, on line pixels alone; nothing to try where neither the pixel nor the camera
// moved.
fn line_motion(uv: vec2<f32>, own: vec2<f32>, depth: f32, current: vec3<f32>) -> vec2<f32> {
    var best = own;
    if taa.outlines.z == 0.0 && all(own == vec2<f32>(0.0)) {
        return best;
    }
    var best_distance = history_distance(uv - own, current);
    if taa.outlines.z != 0.0 {
        let still = camera_motion(uv, depth);
        let distance = history_distance(uv - still, current);
        if distance < best_distance {
            best = still;
            best_distance = distance;
        }
    }
    if history_distance(uv, current) < best_distance {
        best = vec2<f32>(0.0);
    }
    return best;
}

// Each 8 × 16 workgroup covers 16 × 16 output pixels. Each invocation resolves a pixel in the
// left half and its counterpart in the right. At native size the two halves share one border,
// gathering 18 × 18 scene pixels instead of two tiles of 10 × 18. Even with an extra scene pixel
// for rounding on each axis, the 2 × 2 gathers need at most 10 × 10 of the 128 invocations.
const GROUP_X = 8u;
const GROUP_Y = 16u;
const GROUP = vec2<u32>(GROUP_X * 2u, GROUP_Y);
const TILE = GROUP + 4u;
const TILE_PIXELS = TILE.x * TILE.y;

// The tile, from the scene pixel at `tile_origin` (clamped to the scene: rows and columns past its
// edges repeat the edge's). xyz: color in the resolve's space (compressed, YCoCg); w: depth.
var<workgroup> tile_color: array<vec4<f32>, TILE_PIXELS>;
// Each pixel's reactivity.
var<workgroup> tile_responsive: array<f32, TILE_PIXELS>;

// The output pixel's center among the scene's pixels, without the jitter.
fn scene_position(pixel: vec2<u32>) -> vec2<f32> {
    return (vec2<f32>(pixel) + 0.5) * taa.input_size.xy * taa.output_size.zw;
}

// The scene pixel whose sample landed nearest `position`: scene pixel p sampled p + 0.5 - jitter.
fn nearest_pixel(position: vec2<f32>) -> vec2<i32> {
    return vec2<i32>(floor(position + taa.jitter.xy));
}

// One scene pixel of the tile, in the resolve's color space.
fn tile_color_at(uv: vec2<f32>, depth: f32) -> vec4<f32> {
    let color = textureSampleLevel(scene_color, nearest_clamp, uv, 0.0).rgb;
    return vec4<f32>(to_ycocg(compress(color)), depth);
}

// The shared corner of the tile's 2 × 2 block whose top-left pixel is `block` (in the tile), in
// the scene's texture coordinates; its pixels' centers lie half a pixel either way.
fn block_corner(tile_origin: vec2<i32>, block: vec2<u32>) -> vec2<f32> {
    return vec2<f32>(tile_origin + vec2<i32>(block) + 1) * taa.input_size.zw;
}

// Gathers the tile's 2 × 2 block whose top-left pixel is `block` (in the tile), working out its
// pixels' reactivity from the same texels.
fn gather_block(tile_origin: vec2<i32>, block: vec2<u32>) {
    let corner = block_corner(tile_origin, block);
    let depth = textureGather(scene_depth, nearest_clamp, corner);
    let characters = textureGather(resolve_character_depth, nearest_clamp, corner);
    let outlines = textureGather(0, resolve_outline_mask, nearest_clamp, corner);
    store_block(block, corner, depth, reactivity(characters, depth, outlines));
}

// `gather_block` with the reactivity the measurement arm's mask pass stored.
fn gather_block_masked(tile_origin: vec2<i32>, block: vec2<u32>) {
    let corner = block_corner(tile_origin, block);
    let depth = textureGather(scene_depth, nearest_clamp, corner);
    store_block(block, corner, depth, textureGather(0, responsive_mask, nearest_clamp, corner));
}

// Keeps a gathered block in the tile: its colors, `depth` and `responsive`.
fn store_block(block: vec2<u32>, corner: vec2<f32>, depth: vec4<f32>, responsive: vec4<f32>) {
    let half_texel = 0.5 * taa.input_size.zw;
    // A gather's components are its pixels (0, 1), (1, 1), (1, 0) and (0, 0), as x, y, z, w.
    let i = block.y * TILE.x + block.x;
    tile_color[i] = tile_color_at(corner - half_texel, depth.w);
    tile_color[i + 1u] = tile_color_at(corner + vec2<f32>(half_texel.x, -half_texel.y), depth.z);
    tile_color[i + TILE.x] = tile_color_at(corner + vec2<f32>(-half_texel.x, half_texel.y), depth.x);
    tile_color[i + TILE.x + 1u] = tile_color_at(corner + half_texel, depth.y);
    tile_responsive[i] = responsive.w;
    tile_responsive[i + 1u] = responsive.z;
    tile_responsive[i + TILE.x] = responsive.x;
    tile_responsive[i + TILE.x + 1u] = responsive.y;
}

// What one pass over a pixel's 3 × 3 neighborhood gathers.
struct Neighborhood {
    // The reconstruction filter's weighted sum, and the color moments, in the resolve's space.
    filtered: vec3<f32>,
    moment1: vec3<f32>,
    moment2: vec3<f32>,
    // The nearest surface's depth and tile index.
    closest_depth: f32,
    closest: u32,
    // Its most reactive pixel's reactivity: whether a character or a line covers any of it.
    responsive: f32,
}

// Adds the tile's pixel `index`, of filter weight `weight`.
fn add_tap(neighborhood: ptr<function, Neighborhood>, index: u32, weight: f32) {
    let texel = tile_color[index];
    let color = texel.xyz;
    (*neighborhood).filtered += color * weight;
    (*neighborhood).moment1 += color;
    (*neighborhood).moment2 += color * color;
    if texel.w > (*neighborhood).closest_depth {
        (*neighborhood).closest_depth = texel.w;
        (*neighborhood).closest = index;
    }
    (*neighborhood).responsive = max((*neighborhood).responsive, tile_responsive[index]);
}

// The tile starts one scene pixel before the nearest of the workgroup `group`'s first output
// pixel.
fn tile_origin_of(group: vec2<u32>) -> vec2<i32> {
    return nearest_pixel(scene_position(group * GROUP)) - 1;
}

// The 2 × 2 blocks the tile gathers, a side: it ends one scene pixel after the nearest of the
// workgroup's last output pixel, so upsampled it takes fewer than TILE on each axis, and fewer blocks.
fn tile_blocks(group: vec2<u32>, tile_origin: vec2<i32>) -> vec2<u32> {
    let tile_end = nearest_pixel(scene_position(group * GROUP + GROUP - 1u)) + 1;
    return min(vec2<u32>(tile_end - tile_origin) / 2u + 1u, TILE / 2u);
}

// The top-left pixel of the block invocation `index` gathers, of `blocks` a side.
fn block_of(index: u32, blocks: vec2<u32>) -> vec2<u32> {
    return vec2<u32>(index % blocks.x, index / blocks.x) * 2u;
}

// The resolve, writing the history.
@compute @workgroup_size(GROUP_X, GROUP_Y)
fn cs_temporal_resolve(
    @builtin(workgroup_id) group: vec3<u32>,
    @builtin(local_invocation_id) local: vec3<u32>,
    @builtin(local_invocation_index) index: u32,
) {
    let tile_origin = tile_origin_of(group.xy);
    let blocks = tile_blocks(group.xy, tile_origin);
    if index < blocks.x * blocks.y {
        gather_block(tile_origin, block_of(index, blocks));
    }
    workgroupBarrier();
    let output = group.xy * GROUP + local.xy;
    if all(vec2<f32>(output) < taa.output_size.xy) {
        textureStore(resolved, output, resolve_pixel(output, tile_origin));
    }
    let next = output + vec2<u32>(GROUP_X, 0u);
    if all(vec2<f32>(next) < taa.output_size.xy) {
        textureStore(resolved, next, resolve_pixel(next, tile_origin));
    }
}

// The resolve writing the display frame too, the history's twin that effects draw over.
@compute @workgroup_size(GROUP_X, GROUP_Y)
fn cs_temporal_resolve_display(
    @builtin(workgroup_id) group: vec3<u32>,
    @builtin(local_invocation_id) local: vec3<u32>,
    @builtin(local_invocation_index) index: u32,
) {
    let tile_origin = tile_origin_of(group.xy);
    let blocks = tile_blocks(group.xy, tile_origin);
    if index < blocks.x * blocks.y {
        gather_block(tile_origin, block_of(index, blocks));
    }
    workgroupBarrier();
    let output = group.xy * GROUP + local.xy;
    if all(vec2<f32>(output) < taa.output_size.xy) {
        let value = resolve_pixel(output, tile_origin);
        textureStore(resolved, output, value);
        textureStore(display, output, value);
    }
    let next = output + vec2<u32>(GROUP_X, 0u);
    if all(vec2<f32>(next) < taa.output_size.xy) {
        let value = resolve_pixel(next, tile_origin);
        textureStore(resolved, next, value);
        textureStore(display, next, value);
    }
}

// The measurement arm's resolve, reading the reactivity its mask pass stored.
@compute @workgroup_size(GROUP_X, GROUP_Y)
fn cs_temporal_resolve_masked(
    @builtin(workgroup_id) group: vec3<u32>,
    @builtin(local_invocation_id) local: vec3<u32>,
    @builtin(local_invocation_index) index: u32,
) {
    let tile_origin = tile_origin_of(group.xy);
    let blocks = tile_blocks(group.xy, tile_origin);
    if index < blocks.x * blocks.y {
        gather_block_masked(tile_origin, block_of(index, blocks));
    }
    workgroupBarrier();
    let output = group.xy * GROUP + local.xy;
    if all(vec2<f32>(output) < taa.output_size.xy) {
        textureStore(resolved, output, resolve_pixel(output, tile_origin));
    }
    let next = output + vec2<u32>(GROUP_X, 0u);
    if all(vec2<f32>(next) < taa.output_size.xy) {
        textureStore(resolved, next, resolve_pixel(next, tile_origin));
    }
}

// Output pixel `output`'s resolved value, from its workgroup's tile, gathered from the scene pixel
// at `tile_origin`: HDR scene color, and in alpha the history's weight.
fn resolve_pixel(output: vec2<u32>, tile_origin: vec2<i32>) -> vec4<f32> {
    let uv = (vec2<f32>(output) + 0.5) * taa.output_size.zw;
    let position = scene_position(output);
    let nearest = nearest_pixel(position);
    let last = vec2<i32>(taa.input_size.xy) - 1;

    // The reconstruction filter, exp(-k d²) in output pixels, is separable: the weights of the
    // three columns and rows around the nearest scene pixel, whose samples landed at
    // p + 0.5 - jitter.
    let scale = taa.output_size.xy * taa.input_size.zw;
    let offset = (vec2<f32>(nearest) + 0.5 - taa.jitter.xy - position) * scale;
    let columns = vec3<f32>(offset.x - scale.x, offset.x, offset.x + scale.x);
    let rows = vec3<f32>(offset.y - scale.y, offset.y, offset.y + scale.y);
    let wx = exp(-taa.jitter.z * columns * columns);
    let wy = exp(-taa.jitter.z * rows * rows);

    // One pass over the 3 × 3 scene pixels around it: the filter, the neighborhood's color
    // moments, its nearest surface and whether a character or a line covers it.
    let tap = clamp(nearest - tile_origin, vec2<i32>(1), vec2<i32>(TILE) - 2);
    let center_index = u32(tap.y) * TILE.x + u32(tap.x);
    let top = center_index - TILE.x;
    let bottom = center_index + TILE.x;
    var neighborhood = Neighborhood(vec3<f32>(0.0), vec3<f32>(0.0), vec3<f32>(0.0), 0.0, 0u, 0.0);
    add_tap(&neighborhood, top - 1u, wx.x * wy.x);
    add_tap(&neighborhood, top, wx.y * wy.x);
    add_tap(&neighborhood, top + 1u, wx.z * wy.x);
    add_tap(&neighborhood, center_index - 1u, wx.x * wy.y);
    add_tap(&neighborhood, center_index, wx.y * wy.y);
    add_tap(&neighborhood, center_index + 1u, wx.z * wy.y);
    add_tap(&neighborhood, bottom - 1u, wx.x * wy.z);
    add_tap(&neighborhood, bottom, wx.y * wy.z);
    add_tap(&neighborhood, bottom + 1u, wx.z * wy.z);
    let weight = dot(wx, vec3<f32>(1.0)) * dot(wy, vec3<f32>(1.0));
    let current = from_ycocg(neighborhood.filtered / weight);
    // How much this frame knows about the pixel: 1 when a sample landed on its center, less
    // the farther they all are. Upsampled pixels between samples gather theirs over frames.
    let confidence = min(weight, 1.0);
    let mean = neighborhood.moment1 / 9.0;
    let deviation = sqrt(max(neighborhood.moment2 / 9.0 - mean * mean, vec3<f32>(0.0)));
    let responsive = neighborhood.responsive;

    // Whose motion the pixel follows. Its own surface's, unless a surface clearly nearer covers
    // part of the neighborhood: then that one's (velocity dilation), so a silhouette's edge
    // pixels move with it rather than with what lies behind. A surface only slightly nearer is
    // the pixel's own, curving: its faster front would drag the edge ahead.
    let own_depth = tile_color[center_index].w;
    var source = center_index;
    var source_depth = own_depth;
    if neighborhood.closest_depth > own_depth * (1.0 + taa.jitter.w) {
        source = neighborhood.closest;
        source_depth = neighborhood.closest_depth;
    }
    let source_pixel = clamp(tile_origin + vec2<i32>(vec2<u32>(source % TILE.x, source / TILE.x)), vec2<i32>(0), last);

    // Where no geometry is, the camera's motion at infinity.
    var velocity = textureSampleLevel(velocity_texture, nearest_clamp, (vec2<f32>(source_pixel) + 0.5) * taa.input_size.zw, 0.0).xy;
    if source_depth == 0.0 {
        velocity = camera_motion(uv, 0.0);
    }
    // A line's pixels, and those beside one that its antialiased edges reach, follow the line.
    if taa.history.y == 0.0 && responsive > taa.outlines.y {
        velocity = line_motion(uv, velocity, source_depth, neighborhood.filtered / weight);
    }
    let previous_uv = uv - velocity;
    let on_screen = all(previous_uv >= vec2<f32>(0.0)) && all(previous_uv <= vec2<f32>(1.0));
    // Against last frame's scene depth, outline hulls included (M1 C4), so the pixels an outline
    // has just moved off are disoccluded too.
    let kept = taa.history.y == 0.0 && on_screen && !disoccluded(uv, own_depth, previous_uv);

    // The history weighs at most `cap` frames: fewer the faster the pixel moves (the current
    // frame's weight rises with motion, as WuWa's does), and fewer again on moving responsive
    // pixels, by their reactivity, which also clip tighter: characters' light splits don't smear,
    // and a moving line is drawn from the current frame. A character that holds still
    // accumulates like everything else: its thin outlines need the full history and the wide box
    // to keep their contrast.
    //
    // Motion by a fraction of a pixel counts as fast motion does: every such frame resamples the
    // history between its texels, which a one- or two-pixel line doesn't survive many times (at
    // half a pixel Catmull-Rom halves its peak). The loss is 4 f (1 - f) for an offset of f.
    let moved = velocity * taa.output_size.xy;
    let fraction = abs(moved - round(moved));
    let resampling = 4.0 * max(fraction.x * (1.0 - fraction.x), fraction.y * (1.0 - fraction.y));
    let motion = max(saturate(length(moved) / taa.response.x), resampling);
    let cap = mix(taa.history.z, taa.history.w, motion) * (1.0 - responsive * motion);
    let gamma = mix(taa.response.z, taa.response.w, select(0.0, motion, responsive > 0.0));

    // Fetched whether or not it is kept, so the fetches start before the test is done.
    let sampled = sample_history(previous_uv);
    let clipped = clip_to_box(to_ycocg(compress(sampled.rgb)), mean, gamma * deviation);
    // The box is in YCoCg, so a clipped color can fall outside RGB's gamut. A history that isn't
    // kept is replaced outright, not weighted by 0, so nothing in it can reach the result.
    let history_color = select(current, max(from_ycocg(clipped), vec3<f32>(0.0)), kept);
    let history_weight = select(0.0, min(sampled.a, cap), kept);
    let blended = (history_color * history_weight + current * confidence) / (history_weight + confidence);
    return vec4<f32>(expand(blended), history_weight + confidence);
}
