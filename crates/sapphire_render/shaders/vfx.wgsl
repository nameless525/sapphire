// The frame's effects (M2 E2; `sapphire_render::vfx`, whose docs have the design): instanced quads,
// sprites then the stretches of ribbons, drawn in ranges of four vertices an instance, pulling everything
// from storage buffers. The program is frame.wgsl, materials.wgsl, then this file.
//
// Blending is premultiplied, so one pipeline draws light and surfaces alike: its alpha is how much
// of what's behind it covers, coverage × (1 − additive). The fog, the light and the exposure are
// the vertex stage's: a particle is small, and a frame can stack many.

// `vfx::AFTER_RESOLVE_CONSTANT`: this pipeline draws over temporal AA's resolved frame, at the
// output's size, unjittered, testing depth by hand against the scene prepass's (and fading into it);
// otherwise in the main pass, against its depth, which nothing here can read.
override VFX_AFTER_RESOLVE: bool = false;

// `vfx::SHEETS_CONSTANT` (M6 N4b): the textured variant, which draws a frame with painted sheets in it, its sprites
// that name one through their library's atlas (group 3's binding 2) and the rest as the plain pipeline does. Off,
// nothing here reads the atlas, and the program is the plain one's.
override VFX_SHEETS: bool = false;

// `vfx::BANDED_CONSTANT` (M6 N5): the banded variant, which draws a frame with banded light in it, its banded quads'
// key light in hard steps by how far each point faces the light, with a rim where the light is behind them, and the
// rest as the pipeline without it does. Off, the vertex stage writes what it always has, and no fragment entry point
// the other pipelines use reads anything of it.
override VFX_BANDED: bool = false;

// `vfx::STRIP_BANDS_CONSTANT` (M6 N6b): the banded variant's ribbon path, set with `VFX_BANDED`, which draws a frame with
// banded strips in it, their stretches' light in bands across them as a tube facing the camera takes it, with a rim
// where the light is behind them, and the rest as the banded variant without it does. Off, the vertex stage writes
// what it always has, and no fragment entry point reads anything of it.
override VFX_STRIP_BANDS: bool = false;

// `GpuVfxSprite::flags`: the shape's layer in the low byte, then whether it's lit.
const VFX_LAYER_MASK: u32 = 255u;
const VFX_LIT: u32 = 256u;
// A painted sheet's frame in place of the shape (M6 N4b): its layer in the atlas in the high half, and whether
// the atlas holds its coverage in alpha (ASTC's luminance and alpha) rather than green (BC5's).
const VFX_SHEET: u32 = 512u;
const VFX_COVERAGE_IN_ALPHA: u32 = 1024u;
const VFX_SHEET_LAYER_SHIFT: u32 = 16u;
// Banded light (M6 N5): the flags' bit, which the banded variant's vertex stage also sets in the varyings' `layer` of
// such a sprite (never a ribbon's, whose `layer` has every low bit set), so its fragment stage knows it.
const VFX_BANDED_FLAG: u32 = 2048u;
// The key light falls in this many bands, each edge a pixel wide: the sheets' rule, for light.
const VFX_LIGHT_BANDS: f32 = 3.0;
// How much of the key light a banded quad takes at its brightest band: the lit quads' share over the bands' mean,
// two thirds across a ball half lit, so a banded puff is about as bright on the whole as a lit one.
const VFX_BANDED_KEY: f32 = 0.675;
// The rim: of the key light behind a banded quad, how much lights the edge of its coverage, which is where it
// covers less than this; and from how far behind the light starts to show it to where it shows whole, as the cosine
// between the light and the way from the camera.
const VFX_RIM: f32 = 1.5;
const VFX_RIM_EDGE: f32 = 0.4;
const VFX_RIM_BEHIND: vec2<f32> = vec2<f32>(0.0, 0.5);
// A sheet's grey shows in this many bands of its color, each edge a pixel wide: the stepped read of drawn
// effects, not a soft ramp.
const VFX_SHEET_BANDS: f32 = 3.0;
// A ribbon's stretch in the varyings' `layer`, which reads no map.
const VFX_RIBBON: u32 = 65535u;
// `GpuVfxRibbonPoint::flags`' bit for a point in banded light (M6 N6b).
const VFX_RIBBON_BANDED: u32 = 1u;
// A banded strip's stretch in the varyings' `layer` (M6 N6b), which the ribbon path's vertex stage alone writes: a
// ribbon's with the banded bit taken off, so no sprite's (whose low byte is its shape) and never a banded sprite's.
const VFX_BANDED_RIBBON: u32 = VFX_RIBBON & ~VFX_BANDED_FLAG;
// How much of the key light a lit quad takes: a puff of dust scatters it every way, so no N·L.
const VFX_LIT_KEY: f32 = 0.45;
// Past this share of the strip's width the glow has faded at its base rail.
const VFX_BASE_FADE: f32 = 0.2;

// Mirrors `vfx::GpuVfxSprite`.
struct VfxSprite {
    position: vec3<f32>,
    half_width: f32,
    // World direction its length lies along; zero faces the camera whole, turned by `rotation`.
    axis: vec3<f32>,
    rotation: f32,
    color: vec3<f32>,
    alpha: f32,
    half_length: f32,
    additive: f32,
    soft: f32,
    flags: u32,
}

// Mirrors `vfx::GpuVfxRibbonPoint`.
struct VfxRibbonPoint {
    base: vec3<f32>,
    // Not 0: its ribbon's last point, which joins nothing to the next.
    ends: u32,
    tip: vec3<f32>,
    core_position: f32,
    color: vec3<f32>,
    alpha: f32,
    core: vec3<f32>,
    core_half_width: f32,
    glow_reach: f32,
    additive: f32,
    soft: f32,
    // `VFX_RIBBON_BANDED` where it's in banded light (M6 N6b).
    flags: u32,
}

// Mirrors `vfx::GpuVfxUniforms`.
struct VfxUniforms {
    // xy: the output's size in pixels; zw: reciprocals.
    target_size: vec4<f32>,
    // Instances below this are sprites; the rest are ribbons' stretches.
    sprite_count: u32,
    // What an emissive color is multiplied by: the reciprocal of the frame's exposure.
    emissive: f32,
    padding: vec2<f32>,
}

// The vertex stage alone reads these: the fragment stage has no storage buffer to spare (frame.wgsl).
@group(2) @binding(0) var<storage, read> vfx_sprites: array<VfxSprite>;
@group(2) @binding(1) var<storage, read> vfx_ribbon: array<VfxRibbonPoint>;
@group(2) @binding(2) var<uniform> vfx: VfxUniforms;
@group(2) @binding(3) var vfx_sampler: sampler;
// Froxel fog's gathered light (M6 V14b, `froxel_lookup.wgsl`), which only `vs_vfx_froxels` reads, through the
// sampler above: its pipelines' group 2 alone binds it.
@group(2) @binding(4) var vfx_froxels: texture_3d<f32>;

// The generated shapes, a layer each (`VfxShape`).
@group(3) @binding(0) var vfx_map: texture_2d_array<f32>;
// The scene prepass's depth over temporal AA's frame, else a 1×1 stand-in nothing reads.
@group(3) @binding(1) var vfx_scene_depth: texture_depth_2d;
// The textured variant's (M6 N4b): the library's effects atlas, each sheet's frames a layer. Only its fragment
// entry points read it, so the plain pipelines' layout leaves it out.
@group(3) @binding(2) var vfx_atlas: texture_2d_array<f32>;

struct VfxVaryings {
    @builtin(position) clip_position: vec4<f32>,
    // A sprite's map coordinates, its length along y; a ribbon's along the strip and across it, y
    // from 0 at the base rail to 1 at the tip.
    @location(0) uv: vec2<f32>,
    // rgb: the color, its light and the fog over it, without the fog's own light. a: opacity.
    @location(1) color: vec4<f32>,
    // rgb: a ribbon's core likewise, or a banded strip's light's direction (M6 N6b). a: what's left of what's behind
    // where it covers, 1 − additive.
    @location(2) core: vec4<f32>,
    // rgb: the fog's own light in front of it, where it covers what's behind. a: its soft distance.
    @location(3) air: vec4<f32>,
    // A ribbon's cross-section: x the core's middle, y half its width, z the glow's reach.
    @location(4) cross_section: vec3<f32>,
    @location(5) @interpolate(flat) layer: u32,
}

fn vfx_clip(world: vec3<f32>) -> vec4<f32> {
    if VFX_AFTER_RESOLVE {
        return view.unjittered_clip_from_world * vec4<f32>(world, 1.0);
    }
    return view.clip_from_world * vec4<f32>(world, 1.0);
}

// What the varyings need of `fogged_anywhere` over the way from `world` to the camera, its two parts apart:
// what comes through it, and its own light. A quad's light adds to what's behind, which has its
// fog already, so only the share of it that covers what's behind brings the fog's own light.
fn vfx_fogged(out: ptr<function, VfxVaryings>, world: vec3<f32>, color: vec3<f32>, core: vec3<f32>, additive: f32) {
    var transmittance = 1.0;
    var air = vec3<f32>(0.0);
    if fog_on() {
        let offset = world - view.position.xyz;
        let distance = length(offset);
        let dir = offset / max(distance, 1e-6);
        let ray = fog_ray(view.position.xyz, dir, distance, 1.0);
        transmittance = ray.transmittance;
        air = apply_fog(vec3<f32>(0.0), ray);
    }
    // Subtracting two rounded fogged colors can erase T beside bright air. Read the one
    // ray's T directly for both sprite/ribbon color and ribbon core, before HDR multiplication.
    (*out).color = vec4<f32>(color * transmittance, (*out).color.a);
    (*out).core = vec4<f32>(core * transmittance, 1.0 - additive);
    (*out).air = vec4<f32>(air * (1.0 - additive), (*out).air.a);
}

fn vfx_sprite_vertex(index: u32, corner: vec2<f32>) -> VfxVaryings {
    var sprite = vfx_sprites[index];
    let local = (corner * 2.0 - 1.0) * vec2<f32>(sprite.half_width, sprite.half_length);
    // The camera's axes in the world: the view matrix's rows.
    let v = view.view_from_world;
    let right = vec3<f32>(v[0].x, v[1].x, v[2].x);
    let up = vec3<f32>(v[0].y, v[1].y, v[2].y);
    var world: vec3<f32>;
    if all(sprite.axis == vec3<f32>(0.0)) {
        let c = cos(sprite.rotation);
        let s = sin(sprite.rotation);
        world = sprite.position + right * (c * local.x - s * local.y) + up * (s * local.x + c * local.y);
    } else {
        // Its length along the axis, its width turned as far toward the camera as that leaves.
        let along = safe_normalize(sprite.axis);
        let side = safe_normalize(cross(along, view.position.xyz - sprite.position));
        world = sprite.position + side * local.x + along * local.y;
    }
    var color = sprite.color * vfx.emissive;
    if (sprite.flags & VFX_LIT) != 0u {
        color = sprite.color * (ambient_light(vec3<f32>(0.0, 0.5, 0.0)) + frame.sun_radiance.rgb * VFX_LIT_KEY);
    }
    var out: VfxVaryings;
    out.clip_position = vfx_clip(world);
    out.uv = corner;
    out.color.a = sprite.alpha;
    out.air.a = sprite.soft;
    vfx_fogged(&out, world, color, vec3<f32>(0.0), sprite.additive);
    out.cross_section = vec3<f32>(0.0);
    out.layer = sprite.flags & VFX_LAYER_MASK;
    if VFX_SHEETS && (sprite.flags & VFX_SHEET) != 0u {
        out.layer = sprite.flags;
    }
    if VFX_BANDED && (sprite.flags & VFX_BANDED_FLAG) != 0u {
        vfx_banded_vertex(&out, sprite, world);
    }
    return out;
}

// A banded sprite's light (M6 N5), in place of a lit one's: its color the ambient's alone, its `core` (which a sprite
// otherwise leaves dark) the key light's whole share, which the fragment stage bands, and its `cross_section` (a
// ribbon's alone otherwise) the direction toward the light in the quad's own frame: x across it, y along it, z
// toward the camera, the axes the vertex stage placed its corners by.
fn vfx_banded_vertex(out: ptr<function, VfxVaryings>, sprite: VfxSprite, world: vec3<f32>) {
    let v = view.view_from_world;
    let right = vec3<f32>(v[0].x, v[1].x, v[2].x);
    let up = vec3<f32>(v[0].y, v[1].y, v[2].y);
    var across: vec3<f32>;
    var along: vec3<f32>;
    if all(sprite.axis == vec3<f32>(0.0)) {
        let c = cos(sprite.rotation);
        let s = sin(sprite.rotation);
        across = right * c + up * s;
        along = up * c - right * s;
    } else {
        along = safe_normalize(sprite.axis);
        across = safe_normalize(cross(along, view.position.xyz - sprite.position));
    }
    let toward = safe_normalize(view.position.xyz - sprite.position);
    let light = frame.sun_direction.xyz;
    (*out).cross_section = vec3<f32>(dot(light, across), dot(light, along), dot(light, toward));
    let ambient = sprite.color * ambient_light(vec3<f32>(0.0, 0.5, 0.0));
    let key = sprite.color * frame.sun_radiance.rgb * VFX_BANDED_KEY;
    vfx_fogged(out, world, ambient, key, sprite.additive);
    (*out).layer |= VFX_BANDED_FLAG;
}

fn vfx_ribbon_vertex(index: u32, corner: vec2<f32>) -> VfxVaryings {
    var out: VfxVaryings;
    // Its ribbon's last point joins nothing: a stretch of no area, off the screen.
    out.clip_position = vec4<f32>(2.0, 2.0, 0.0, 1.0);
    out.layer = VFX_RIBBON;
    if vfx_ribbon[index].ends == 0u {
        var point = vfx_ribbon[index + u32(corner.x)];
        let world = mix(point.base, point.tip, corner.y);
        out.clip_position = vfx_clip(world);
        out.uv = corner;
        out.color.a = point.alpha;
        out.air.a = point.soft;
        out.cross_section = vec3<f32>(point.core_position, point.core_half_width, point.glow_reach);
        vfx_fogged(&out, world, point.color * vfx.emissive, point.core * vfx.emissive, point.additive);
        if VFX_STRIP_BANDS && (point.flags & VFX_RIBBON_BANDED) != 0u {
            vfx_banded_ribbon_vertex(&out, point, world);
        }
    }
    return out;
}

// A banded strip's stretch (M6 N6b), in place of an emissive one: its color its albedo through the fog, which the
// fragment stage lights by the frame's ambient and key light, and its `core` (unread on such a point) the direction
// toward the light across it (x, from its base rail to its tip) and toward the camera (y): the two axes the tube it
// reads as curves round. Its cross-section stays its own, which is why the light goes in the core.
fn vfx_banded_ribbon_vertex(out: ptr<function, VfxVaryings>, point: VfxRibbonPoint, world: vec3<f32>) {
    let across = safe_normalize(point.tip - point.base);
    let toward = safe_normalize(view.position.xyz - mix(point.base, point.tip, 0.5));
    let light = frame.sun_direction.xyz;
    vfx_fogged(out, world, point.color, vec3<f32>(0.0), point.additive);
    (*out).core = vec4<f32>(dot(light, across), dot(light, toward), 0.0, (*out).core.a);
    (*out).layer = VFX_BANDED_RIBBON;
}

@vertex
fn vs_vfx(@builtin(vertex_index) vertex: u32, @builtin(instance_index) instance: u32) -> VfxVaryings {
    // A triangle strip: (0, 0), (1, 0), (0, 1), (1, 1).
    let corner = vec2<f32>(f32(vertex & 1u), f32((vertex >> 1u) & 1u));
    if instance < vfx.sprite_count {
        return vfx_sprite_vertex(instance, corner);
    }
    return vfx_ribbon_vertex(instance - vfx.sprite_count, corner);
}

// `vs_vfx` over froxel fog's grid (M6 V14b), on a frame that lights it: where the quad covers what's behind it, the
// light the grid gathered in front of it, which the composite added to what's behind and the quad would hide, joins
// the fog's own light in front of it (`air`), by the same share (`core.a`, 1 − additive). Read at the vertex, as the
// fog is, at its place in the output.
@vertex
fn vs_vfx_froxels(@builtin(vertex_index) vertex: u32, @builtin(instance_index) instance: u32) -> VfxVaryings {
    let corner = vec2<f32>(f32(vertex & 1u), f32((vertex >> 1u) & 1u));
    var out: VfxVaryings;
    if instance < vfx.sprite_count {
        out = vfx_sprite_vertex(instance, corner);
    } else {
        out = vfx_ribbon_vertex(instance - vfx.sprite_count, corner);
    }
    let in_front = froxel_in_front_of_clip(vfx_froxels, vfx_sampler, out.clip_position);
    // Never below none: the grid takes back a shadowed fog volume's light, which `air` holds too (M6 V17), so
    // this holds the grid's steps alone, where all the sun's share is in shadow, but on a tier that leaves the volumes
    // out of the effects (`FogVolumeSettings::after_resolve`).
    out.air = vec4<f32>(max(out.air.rgb + in_front * out.core.a, vec3<f32>(0.0)), out.air.a);
    return out;
}

// How the quad covers a pixel: light by the color and light by the core, and all it covers.
struct VfxShape {
    glow: f32,
    band: f32,
    coverage: f32,
}

// A ribbon's cross-section at `across`, 0 at the base rail and 1 at the tip: a crisp band, whose
// edges stay one pixel wide (`aa`, the across coordinate's change per pixel) however near the
// strip is, and a glow falling away from it to nothing at each rail.
fn vfx_ribbon_shape(across: f32, aa: f32, section: vec3<f32>) -> VfxShape {
    let from_core = abs(across - section.x);
    let band = 1.0 - smoothstep(section.y - aa, section.y + aa, from_core);
    // Its reach on the tip's side is what's left of the strip.
    let reach = select(section.z, max(1.0 - section.x, 1e-4), across > section.x);
    let falloff = saturate(1.0 - from_core / reach);
    let glow = falloff * falloff * smoothstep(0.0, VFX_BASE_FADE, across);
    return VfxShape(glow, band, max(glow, band));
}

// One exit, and no early return under the varyings' `layer`: WARP's compiler crashes on one.
fn vfx_shape(in: VfxVaryings, dx: vec2<f32>, dy: vec2<f32>) -> VfxShape {
    var shape: VfxShape;
    if in.layer == VFX_RIBBON {
        shape = vfx_ribbon_shape(in.uv.y, max(abs(dx.y) + abs(dy.y), 1e-4), in.cross_section);
    } else {
        let coverage = textureSampleGrad(vfx_map, vfx_sampler, in.uv, in.layer, dx, dy).r;
        shape = VfxShape(coverage, 0.0, coverage);
    }
    return shape;
}

// How much of it shows past the scene's surfaces, over temporal AA's frame: by the view depth to
// the surfaces around the pixel, each of the four fading it over its soft distance, so it cuts no
// hard line where it meets one, and a depth jittered under the resolved frame doesn't crawl. Reverse-Z
// with an infinite far plane: view depth is near / depth, and a pixel nothing covered (depth 0) is
// as far as the sky.
fn vfx_scene_fade(in: VfxVaryings) -> f32 {
    var fade = 1.0;
    if VFX_AFTER_RESOLVE {
        let depths = textureGather(vfx_scene_depth, character_sampler, in.clip_position.xy * vfx.target_size.zw);
        let near = view.clip_from_view[3][2];
        let own = near / in.clip_position.z;
        let scene = near / max(depths, vec4<f32>(1e-9));
        fade = dot(saturate((scene - vec4<f32>(own)) / max(in.air.a, 1e-4)), vec4<f32>(0.25));
    }
    return fade;
}

@fragment
fn fs_vfx(in: VfxVaryings) -> @location(0) vec4<f32> {
    // Derivatives first, in uniform control flow.
    let shape = vfx_shape(in, dpdx(in.uv), dpdy(in.uv));
    let opacity = in.color.a * vfx_scene_fade(in);
    let light = shape.glow * in.color.rgb + shape.band * in.core.rgb + shape.coverage * in.air.rgb;
    return vec4<f32>(light * opacity, shape.coverage * opacity * in.core.a);
}

// Whether the textured variant's quad shows a painted sheet: a sprite whose flags say so, never a ribbon's
// stretch, whose `layer` has every low bit set.
fn vfx_painted(in: VfxVaryings) -> bool {
    return in.layer != VFX_RIBBON && (in.layer & VFX_SHEET) != 0u;
}

// A painted sheet's frame over the quad (M6 N4b), upright: its value (grey) lights it in bands of its color, and
// its coverage erodes by the quad's alpha, which for a sheet is how much of it is left, not how faint it is: what
// covers less than `1 − alpha` has gone, with an edge a pixel wide. Read for every quad of the textured variant, so
// its derivatives stay in uniform control flow; only a painted one's is used.
fn vfx_sheet(in: VfxVaryings, dx: vec2<f32>, dy: vec2<f32>) -> VfxShape {
    let uv = vec2<f32>(in.uv.x, 1.0 - in.uv.y);
    let flip = vec2<f32>(1.0, -1.0);
    let layer = in.layer >> VFX_SHEET_LAYER_SHIFT;
    let texel = textureSampleGrad(vfx_atlas, vfx_sampler, uv, layer, dx * flip, dy * flip);
    let coverage = select(texel.g, texel.a, (in.layer & VFX_COVERAGE_IN_ALPHA) != 0u);
    let threshold = 1.0 - in.color.a;
    let kept = coverage * saturate((coverage - threshold) / max(fwidth(coverage), 1.0 / 255.0));
    let aa = max(fwidth(texel.r), 1.0 / 255.0);
    var tone = 1.0;
    for (var band = 1.0; band < VFX_SHEET_BANDS; band += 1.0) {
        tone += smoothstep(band / VFX_SHEET_BANDS - aa, band / VFX_SHEET_BANDS + aa, texel.r);
    }
    return VfxShape(kept * tone / VFX_SHEET_BANDS, 0.0, kept);
}

// What the textured variant's quad shows, and its opacity: a painted one's sheet, whole but for the scene's fade;
// any other's shape, as `fs_vfx` draws it.
fn vfx_sheet_or_shape(in: VfxVaryings, fade: f32) -> vec4<f32> {
    let dx = dpdx(in.uv);
    let dy = dpdy(in.uv);
    let painted = vfx_painted(in);
    let sheet = vfx_sheet(in, dx, dy);
    var shaped = in;
    shaped.layer = select(in.layer, 0u, painted);
    let shape = vfx_shape(shaped, dx, dy);
    return vec4<f32>(
        select(shape.glow, sheet.glow, painted),
        select(shape.band, sheet.band, painted),
        select(shape.coverage, sheet.coverage, painted),
        select(in.color.a, 1.0, painted) * fade,
    );
}

// `fs_vfx` for a frame with painted sheets (M6 N4b).
@fragment
fn fs_vfx_sheet(in: VfxVaryings) -> @location(0) vec4<f32> {
    let drawn = vfx_sheet_or_shape(in, vfx_scene_fade(in));
    let light = drawn.x * in.color.rgb + drawn.y * in.core.rgb + drawn.z * in.air.rgb;
    return vec4<f32>(light * drawn.w, drawn.z * drawn.w * in.core.a);
}

// Whether the banded variant's quad takes banded light (M6 N5): a sprite its vertex stage marked, never a ribbon's
// stretch.
fn vfx_is_banded(in: VfxVaryings) -> bool {
    return in.layer != VFX_RIBBON && (in.layer & VFX_BANDED_FLAG) != 0u;
}

// The quad as the pipelines without bands see it: the banded mark taken off its layer.
fn vfx_unbanded(in: VfxVaryings) -> VfxVaryings {
    var plain = in;
    // An `if`, not a `select`: an Adreno 640 leaves the mark on where one chooses between the layer and the layer
    // without the very bit its condition tests, and the quad then showed the last shape's layer.
    if vfx_is_banded(in) {
        plain.layer = in.layer & ~VFX_BANDED_FLAG;
    }
    if VFX_STRIP_BANDS {
        plain.layer = select(plain.layer, VFX_RIBBON, vfx_is_banded_strip(in));
    }
    return plain;
}

// Whether the ribbon path's quad is a banded strip's stretch (M6 N6b).
fn vfx_is_banded_strip(in: VfxVaryings) -> bool {
    return in.layer == VFX_BANDED_RIBBON;
}

// A banded strip's light at this pixel (M6 N6b), its albedo lit as a banded sprite's is: by the frame's ambient light,
// and by its key light in `VFX_LIGHT_BANDS` hard steps of half its N·L plus a half, each edge a pixel wide, read as a
// tube facing the camera, its normal turning across it from its base rail through the camera to its tip rail; with
// the light behind it, the edge of its `coverage` lit as a rim, as a banded sprite's. Over its coverage, its core's
// and its glow's alike: lit, a strip is a surface, its core no brighter. Read for every quad of the ribbon path, so
// its derivatives stay in uniform control flow; only a banded strip's is used.
fn vfx_strip_light(in: VfxVaryings, coverage: f32) -> vec3<f32> {
    let across = in.uv.y * 2.0 - 1.0;
    let normal = vec2<f32>(across, sqrt(saturate(1.0 - across * across)));
    let facing = dot(normal, in.core.xy) * 0.5 + 0.5;
    let aa = max(fwidth(facing), 1e-4);
    var tone = 1.0;
    for (var band = 1.0; band < VFX_LIGHT_BANDS; band += 1.0) {
        tone += smoothstep(band / VFX_LIGHT_BANDS - aa, band / VFX_LIGHT_BANDS + aa, facing);
    }
    let behind = smoothstep(VFX_RIM_BEHIND.x, VFX_RIM_BEHIND.y, -in.core.y);
    let edge_aa = max(fwidth(coverage), 1.0 / 255.0);
    let edge = 1.0 - smoothstep(VFX_RIM_EDGE - edge_aa, VFX_RIM_EDGE + edge_aa, coverage);
    let key = frame.sun_radiance.rgb * VFX_BANDED_KEY * (tone / VFX_LIGHT_BANDS + behind * edge * VFX_RIM);
    return in.color.rgb * coverage * (ambient_light(vec3<f32>(0.0, 0.5, 0.0)) + key);
}

// A banded quad's light at this pixel (M6 N5), as shares of its key light: x where it's lit, y its rim. It reads as
// a ball facing the camera, its normal from the quad's coordinates, and takes the key light in `VFX_LIGHT_BANDS` hard
// steps of how far that faces the light (half of N·L, plus a half: a puff scatters light round its shadowed side),
// each edge a pixel wide, so its terminator is a painted line across it. With the light behind it, the edge of its
// `coverage` is lit too: a band, a pixel wide at its inner edge, where coverage is under `VFX_RIM_EDGE`. 0 for any
// other quad. Read for every quad of the variant, so its derivatives stay in uniform control flow.
fn vfx_bands(in: VfxVaryings, coverage: f32) -> vec2<f32> {
    let p = in.uv * 2.0 - 1.0;
    let on_ball = p / max(length(p), 1.0);
    let normal = vec3<f32>(on_ball, sqrt(saturate(1.0 - dot(on_ball, on_ball))));
    let facing = dot(normal, in.cross_section) * 0.5 + 0.5;
    let aa = max(fwidth(facing), 1e-4);
    var tone = 1.0;
    for (var band = 1.0; band < VFX_LIGHT_BANDS; band += 1.0) {
        tone += smoothstep(band / VFX_LIGHT_BANDS - aa, band / VFX_LIGHT_BANDS + aa, facing);
    }
    let behind = smoothstep(VFX_RIM_BEHIND.x, VFX_RIM_BEHIND.y, -in.cross_section.z);
    let edge_aa = max(fwidth(coverage), 1.0 / 255.0);
    let edge = 1.0 - smoothstep(VFX_RIM_EDGE - edge_aa, VFX_RIM_EDGE + edge_aa, coverage);
    let banded = select(0.0, 1.0, vfx_is_banded(in));
    return vec2<f32>(tone / VFX_LIGHT_BANDS, behind * edge * VFX_RIM) * banded;
}

// `fs_vfx` for a frame with banded light (M6 N5): a banded quad's ambient, its key light in bands over its shape, and
// its rim over its coverage; any other quad as `fs_vfx` draws it.
@fragment
fn fs_vfx_banded(in: VfxVaryings) -> @location(0) vec4<f32> {
    let shape = vfx_shape(vfx_unbanded(in), dpdx(in.uv), dpdy(in.uv));
    let bands = vfx_bands(in, shape.coverage);
    let opacity = in.color.a * vfx_scene_fade(in);
    let key = shape.glow * bands.x + shape.coverage * bands.y;
    var light = shape.glow * in.color.rgb + shape.band * in.core.rgb + key * in.core.rgb;
    if VFX_STRIP_BANDS {
        light = select(light, vfx_strip_light(in, shape.coverage), vfx_is_banded_strip(in));
    }
    light += shape.coverage * in.air.rgb;
    return vec4<f32>(light * opacity, shape.coverage * opacity * in.core.a);
}

// `fs_vfx_sheet` for a frame with painted sheets and banded light (M6 N5): a banded painted quad's sheet in its bands
// of grey, lit in bands of the key light.
@fragment
fn fs_vfx_sheet_banded(in: VfxVaryings) -> @location(0) vec4<f32> {
    let drawn = vfx_sheet_or_shape(vfx_unbanded(in), vfx_scene_fade(in));
    let bands = vfx_bands(in, drawn.z);
    let key = drawn.x * bands.x + drawn.z * bands.y;
    var light = drawn.x * in.color.rgb + drawn.y * in.core.rgb + key * in.core.rgb;
    if VFX_STRIP_BANDS {
        light = select(light, vfx_strip_light(in, drawn.z), vfx_is_banded_strip(in));
    }
    light += drawn.z * in.air.rgb;
    return vec4<f32>(light * drawn.w, drawn.z * drawn.w * in.core.a);
}

// `fs_vfx_mask` for a frame with painted sheets (M6 N4b).
@fragment
fn fs_vfx_sheet_mask(in: VfxVaryings) -> @location(0) vec4<f32> {
    let drawn = vfx_sheet_or_shape(in, 1.0);
    return vec4<f32>(0.0, 0.0, 0.0, drawn.z * drawn.w);
}

// Writes scene color's alpha alone, in the main pass: the world's share of the pixel (post's
// character mask, M1 P2), which rises by the quad's coverage, so a spark over a character blooms
// as a spark does anywhere, not as skin does.
@fragment
fn fs_vfx_mask(in: VfxVaryings) -> @location(0) vec4<f32> {
    let shape = vfx_shape(in, dpdx(in.uv), dpdy(in.uv));
    return vec4<f32>(0.0, 0.0, 0.0, shape.coverage * in.color.a);
}
