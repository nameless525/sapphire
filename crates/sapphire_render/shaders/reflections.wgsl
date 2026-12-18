// Reflection probes as surfaces read them (M5 L3; the `ambient::reflection_probes` module): a
// zone's local cubes, each its baked keys blended by the day's key with the live sky added through
// their baked sky share, prefiltered into a roughness chain (`probes.wgsl`'s composition), read
// through `probe_cube_sample` (`probe_cubes.wgsl` or `probe_faces.wgsl`).
//
// The environment finds the probe of the cell around a point in a table built at load from the
// probes' reaches (the two probes reaching into a cell with the largest weight anywhere in it, and
// of those the one whose weight at the point is larger), corrects the
// reflected ray by the box (box parallax, `REFLECTION_PROBES` 2) or reads along it as it is (1),
// and takes the probe whole inside its box and on its faces, where a room's walls lie, fading to
// the light it read before probes (the grid's or the hemisphere's) over a short reach past them;
// beyond every reach and with specular off, that light alone. A character reads
// the probe its record names (`CharacterReflection`, chosen on the CPU by where it stands) along
// the plain direction. Either replaces only the source of the reflected light, never how a
// surface responds to it.

// One probe as the environment reads it (`ambient::reflection_probes::GpuProbe`). 48 bytes.
struct ReflectionProbe {
    // xyz: the least corner of its box, world space; w: 0.
    box_min: vec4<f32>,
    // xyz: the greatest corner; w: how far past the box its cube reaches, fading out, metres.
    box_max: vec4<f32>,
    // xyz: where its cubes were baked from; w: 0.
    position: vec4<f32>,
}

// The environment's probes (`ambient::reflection_probes::ProbeUniforms`). 2,048 bytes.
struct ReflectionUniforms {
    // xyz: the cell table's least corner, world space; w: a cell's side, metres.
    cells_origin: vec4<f32>,
    // xyz: cells along each axis (0 without probes); w: probes.
    cells: vec4<u32>,
    probes: array<ReflectionProbe, 42>,
}

// Per cell, the two probes the environment reads there (`CellTable`), or `NO_CELL_PROBE`.
@group(0) @binding(18) var probe_cells: texture_3d<u32>;
@group(0) @binding(19) var<uniform> reflection: ReflectionUniforms;

// Whether the environment reads probes: 0 not (no probes expected, or Mobile-Low, which has no
// environment specular), 1 along the reflected ray as it is (Mobile-High), 2 with box parallax
// (the desktop tiers).
override REFLECTION_PROBES: u32 = 0u;

// A cell with no probe (`ambient::reflection_probes::NO_CELL_PROBE`).
const NO_CELL_PROBE: u32 = 255u;
// A character with no probe (`ambient::reflection_probes::NO_PROBE`).
const NO_CHARACTER_PROBE: u32 = 0xffffffffu;

// The two probes the cell around `position` names, or `NO_CELL_PROBE` outside the table.
fn cell_probes(position: vec3<f32>) -> vec2<u32> {
    if reflection.cells.w == 0u {
        return vec2<u32>(NO_CELL_PROBE);
    }
    let dims = vec3<f32>(reflection.cells.xyz);
    let cell = floor((position - reflection.cells_origin.xyz) / reflection.cells_origin.w);
    let inside = all(cell >= vec3<f32>(0.0)) && all(cell < dims);
    let clamped = vec3<i32>(clamp(cell, vec3<f32>(0.0), max(dims - 1.0, vec3<f32>(0.0))));
    let named = textureLoad(probe_cells, clamped, 0).rg;
    return select(vec2<u32>(NO_CELL_PROBE), named, inside);
}

// How much of probe `index`'s cube a point at `position` takes: 1 inside its box and on its faces,
// falling to 0 over the box's fade past them, by the distance to the box (`ProbeBox::weight`).
fn probe_weight(index: u32, position: vec3<f32>) -> f32 {
    let probe = reflection.probes[index];
    let outside = max(max(probe.box_min.xyz - position, position - probe.box_max.xyz), vec3<f32>(0.0));
    return saturate(1.0 - length(outside) / probe.box_max.w);
}

// Box parallax (Lagarde and Zanuttini 2012). A ray parallel to a face, even on the face,
// cannot leave through it. Outside the box a ray missing it reads toward the surface itself.
fn probe_exit(probe: ReflectionProbe, position: vec3<f32>, ray: vec3<f32>) -> f32 {
    let parallel = abs(ray) < vec3<f32>(1e-6);
    let lo = probe.box_min.xyz - position;
    let hi = probe.box_max.xyz - position;
    let outside = select(vec3<f32>(0.0), max(lo, -hi), parallel);
    // Interpolating the surface position can round a point on the wall just
    // outside it. Allow one f32 epsilon at the coordinate's scale.
    let rounding = max(abs(position), vec3<f32>(1.0)) * 1.1920929e-7;
    let misses = any(outside > rounding) || all(parallel);
    let safe = select(ray, vec3<f32>(1.0), parallel);
    let a = lo / safe;
    let b = hi / safe;
    let near = select(min(a, b), vec3<f32>(0.0), parallel);
    let far = select(max(a, b), vec3<f32>(1e30), parallel);
    let entry = max(max(near.x, near.y), max(near.z, 0.0));
    let exit = min(min(far.x, far.y), far.z);
    return select(0.0, exit, !misses && exit >= entry);
}

// The light the environment reflects at `position` along `reflected` at `roughness`: `fallback`
// (what it read before probes) where no probe reaches, else the cube of the one of its cell's two
// probes whose weight at `position` is larger (the first where they tie), fading into it past the
// box's faces (`CellTable::probe_at`).
fn environment_reflection(position: vec3<f32>, reflected: vec3<f32>, roughness: f32, fallback: vec3<f32>) -> vec3<f32> {
    let named = cell_probes(position);
    var index = named.x;
    var weight = 0.0;
    if index != NO_CELL_PROBE {
        weight = probe_weight(index, position);
    }
    if named.y != NO_CELL_PROBE {
        let other = probe_weight(named.y, position);
        if other > weight {
            index = named.y;
            weight = other;
        }
    }
    var light = fallback;
    if index != NO_CELL_PROBE {
        let probe = reflection.probes[index];
        var direction = reflected;
        if REFLECTION_PROBES == 2u {
            let distance = probe_exit(probe, position, reflected);
            direction = position + reflected * distance - probe.position.xyz;
        }
        let level = roughness * (probe_cube_levels() - 1.0);
        let probed = probe_cube_sample(direction, index, level);
        light = mix(fallback, probed, weight);
    }
    return light;
}

// The light a character reflects along `direction` at `roughness`: `fallback` (the sky's
// reflection) without a probe, else its probe's cube by its weight.
fn character_reflection(probe: CharacterReflection, direction: vec3<f32>, roughness: f32, fallback: vec3<f32>) -> vec3<f32> {
    var light = fallback;
    if probe.probe != NO_CHARACTER_PROBE {
        let level = roughness * (probe_cube_levels() - 1.0);
        light = mix(fallback, probe_cube_sample(direction, probe.probe, level), probe.weight);
    }
    return light;
}

// Screen-space reflections as surfaces read them (M6 W10, `sapphire_render::screen_reflections`): on the desktops,
// the frame's trace at half or a quarter of the scene's size, its colour premultiplied by its confidence in alpha,
// which a surface mixes over the reflection it read (its probe's, its box-corrected probe's or the sky's) by that
// confidence and its own roughness, so a miss, a ray that left the screen and a fading hit keep the fallback.
// The environment's wet surfaces, water and the anime character's reflection add read it, each only in pipelines
// built with their read constant; the renderer binds a transparent 1 × 1 stand-in where nothing traces and in
// every inset. On Mobile-High, which traces nothing, the binding holds the characters mirrored in water (M6 W11),
// which the water alone reads (`planar_reflection_over`). The anime character's, the environment's, outlines' and
// water's programs include this file.
@group(0) @binding(25) var screen_reflections: texture_2d<f32>;

// The roughness over which a traced reflection fades out toward the surface's own: a puddle, a wet film, calm
// water and a polished metal take it whole, a dry street none (`screen_reflections::ROUGHNESS`).
const SCREEN_REFLECTION_ROUGHNESS: vec2<f32> = vec2<f32>(0.2, 0.35);
// How far a surface's tilt from its mesh's normal moves where it reads the trace, a share of the frame's height a
// unit of tilt: water's waves and ripples, the rain's rings and a wet film's normal map waver the traced
// reflection as they waver the probe's, which the march, tracing the mesh's normal, can't.
const SCREEN_REFLECTION_BEND: f32 = 0.12;

// How much of the trace a surface of `roughness` takes where it is sure: 1 up to the first roughness, 0 past the
// second.
fn screen_reflection_share(roughness: f32) -> f32 {
    return 1.0 - smoothstep(SCREEN_REFLECTION_ROUGHNESS.x, SCREEN_REFLECTION_ROUGHNESS.y, roughness);
}

// `light`, the reflection a surface read, with the frame's trace at the frame pixel `pixel` over it, for a
// surface whose shading normal `normal` tilts from its mesh's `geometric` (both world space) and whose roughness
// is `roughness`: premultiplied, so a texel between a hit and a miss reads half of each.
fn screen_reflection_over(
    light: vec3<f32>,
    pixel: vec2<f32>,
    normal: vec3<f32>,
    geometric: vec3<f32>,
    roughness: f32,
) -> vec3<f32> {
    let tilt = (view.view_from_world * vec4<f32>(normal - geometric, 0.0)).xy;
    let at = pixel + vec2<f32>(tilt.x, -tilt.y) * (SCREEN_REFLECTION_BEND * view.viewport.y);
    let traced = textureSampleLevel(screen_reflections, ambient_sampler, at * view.viewport.zw, 0.0);
    let share = screen_reflection_share(roughness);
    return light * (1.0 - traced.a * share) + traced.rgb * share;
}

// How far the mirrored world is taken to lie from water's surface along the reflected ray, metres (M6 H8a): the trace
// keeps no distance, so one stands for all: a far bank's trees and the sky bend a little less than they should.
const SCREEN_REFLECTION_REACH: f32 = 8.0;

// Fade the last trace texel to the probe. A clamp sampler alone would repeat a
// confident border hit across every ripple that projects outside the image.
fn water_trace_coverage(uv: vec2<f32>, size: vec2<f32>) -> f32 {
    let inside = min(uv, vec2<f32>(1.0) - uv) * size;
    return saturate(min(inside.x, inside.y));
}

// `light`, the reflection water read, with the frame's trace over it as `screen_reflection_over` lays it, read where
// the tilted surface at `position`, seen along `dir`, sees it (M6 H8a): the trace holds what each pixel's ray sees off
// the flat surface, so what the ray off `normal` sees at SCREEN_REFLECTION_REACH, mirrored back under the flat surface,
// is at the pixel it stands behind. A low look draws a ripple's mirror out down the picture, as water does; a tilt
// alone moved it as far across as down.
fn water_reflection_over(
    light: vec3<f32>,
    position: vec3<f32>,
    dir: vec3<f32>,
    normal: vec3<f32>,
    geometric: vec3<f32>,
    roughness: f32,
) -> vec3<f32> {
    let seen = reflect(reflect(dir, normal), geometric);
    let clip = view.clip_from_world * vec4<f32>(position + seen * SCREEN_REFLECTION_REACH, 1.0);
    let ahead = clip.w > 0.0;
    let at = clip.xy / select(1.0, clip.w, ahead) * vec2<f32>(0.5, -0.5) + 0.5;
    let traced = textureSampleLevel(screen_reflections, ambient_sampler, at, 0.0);
    let coverage = water_trace_coverage(at, vec2<f32>(textureDimensions(screen_reflections, 0)));
    let share = select(0.0, screen_reflection_share(roughness) * coverage, ahead);
    return light * (1.0 - traced.a * share) + traced.rgb * share;
}

// `light`, the reflection water read, with the characters mirrored through its plane over it (M6 W11,
// `sapphire_render::planar_reflection`): on a renderer that mirrors them, binding 25 holds the mirrored view at half
// the scene's size, drawn flipped left for right over opaque black: the character pipelines write alpha 0 where a
// character covers (post's mask), so 1 − alpha is the coverage and the colour is premultiplied by it. Read at the
// frame pixel `pixel` flipped back and moved by the tilt as the trace's read is, and mixed as the trace is.
fn planar_reflection_over(
    light: vec3<f32>,
    pixel: vec2<f32>,
    normal: vec3<f32>,
    geometric: vec3<f32>,
    roughness: f32,
) -> vec3<f32> {
    let tilt = (view.view_from_world * vec4<f32>(normal - geometric, 0.0)).xy;
    let at = pixel + vec2<f32>(tilt.x, -tilt.y) * (SCREEN_REFLECTION_BEND * view.viewport.y);
    let uv = vec2<f32>(1.0 - at.x * view.viewport.z, at.y * view.viewport.w);
    let mirrored = textureSampleLevel(screen_reflections, ambient_sampler, uv, 0.0);
    let share = screen_reflection_share(roughness);
    let coverage = 1.0 - mirrored.a;
    return light * (1.0 - coverage * share) + mirrored.rgb * share;
}
