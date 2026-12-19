// Light beams (M6 V10; `sapphire_render::beams`, whose docs have the design): a soft cone of light in
// the air along a lamp's or a window's light, one instanced draw of every beam a frame keeps. Each
// beam is a cone of `BEAM_SIDES` sides built from the vertex index, wide enough at every side to hold
// the round cone it stands for, capped at both ends. A pixel of its hull marches the eye's ray through
// the round cone in `BEAM_TAPS` steps, between where the ray enters and leaves it, found analytically
// (never before the near plane), or the scene's surface after temporal AA's resolve: the light it gathers is
// the beam's light times its density (soft at its edge by its softness, fading along its length),
// thickened where the frame's fog is dense, its fog volumes' too (M6 V17), and dimmed by the fog in front. It adds
// light and keeps scene color's alpha (post's character mask). The program is frame.wgsl, then this file.

// `beams::AFTER_RESOLVE_CONSTANT`: this pipeline draws over temporal AA's resolved frame, at the
// output's size, unjittered, testing depth by hand against the scene prepass's; otherwise at the end
// of the main pass, against its depth. After the resolve the hull draws its back faces alone, one a
// pixel wherever the eye is; in the main pass, whose depth test would hide a back face behind anything
// inside the hull, its front faces from outside and its back faces from inside or near it.
override BEAMS_AFTER_RESOLVE: bool = false;
// `fog::override_constant::BEAM_VOLUMES` (M6 V17): how a beam takes the frame's fog volumes. 0, which the pipeline is
// built with until a frame or a load has volumes, compiles them out; 1 dims it by those in front; 2 thickens it by
// those it crosses too. This pipeline never takes `FOG_VOLUMES`: `fog_ray` gives it the layers and the water alone.
override BEAM_VOLUMES: u32 = 0u;

// The sides of a beam's hull, and its vertices: a quad a side for each segment along its length, and a triangle a
// side at each end.
const BEAM_SIDES: u32 = 24u;
// The segments along a beam's length, between its rings, where it takes fog volumes (M6 V17b; one without): its
// volumes are taken at each ring's middle on its axis, so an edge of a volume along the beam reads within a segment.
// The nature zone's lamps' beams are 4 m, so half a metre a segment there, inside the volumes' soft edges. The sides
// are flat, so the rings between cover the same pixels; the pipeline without volumes keeps its one segment and its
// 288 vertices (`beams::vertices`), and a beam that names no volume its one segment, so both draw as they did, to the
// bit.
const BEAM_SEGMENTS: u32 = 8u;
const BEAM_VERTICES: u32 = 1296u;
// What the hull's radius is over the round cone's, so its flat sides hold the cone: 1 / cos(π / 24).
const BEAM_HULL: f32 = 1.008629;
// The steps a pixel marches through its beam.
const BEAM_TAPS: u32 = 12u;
// The share of a beam's light that one metre of its air scatters toward the eye, in clear air.
const BEAM_SCATTER: f32 = 0.02;
// How much the fog's extinction per metre thickens it: at 0.005 a metre, the air scatters twice.
const BEAM_FOG_GAIN: f32 = 200.0;
// The most the fog thickens it.
const BEAM_FOG_MAX: f32 = 3.0;

// One beam (`beams::GpuBeam`, 64 bytes).
struct GpuBeam {
    // xyz: its light's position; w: its radius there, metres.
    apex: vec4<f32>,
    // xyz: its unit axis; w: its length, metres.
    axis: vec4<f32>,
    // x: the tangent of its half angle; y: its softness; z: how far behind the light its cone's tip is.
    cone: vec4<f32>,
    // rgb: its light (its light's colour × intensity × its strength); a: the frame's fog volumes that may stand in
    // front of it or over it (M6 V17), a bit each (`beams::named`).
    color: vec4<f32>,
}

struct BeamList {
    beams: array<GpuBeam, 16>,
}

@group(2) @binding(8) var<uniform> beam_list: BeamList;
// Read only after the resolve.
@group(2) @binding(11) var beam_scene_depth: texture_depth_2d;

struct BeamVaryings {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) world_position: vec3<f32>,
    @location(1) @interpolate(flat) beam: u32,
    // The frame's fog volumes at the vertex's point on the beam's axis (M6 V17b, `beam_axis_volumes`), across the
    // hull between: x, their depth from the eye; y, their extinction per metre there. Zero with `BEAM_VOLUMES` 0.
    @location(2) volumes: vec2<f32>,
}

fn beam_clip(world: vec3<f32>) -> vec4<f32> {
    if BEAMS_AFTER_RESOLVE {
        return view.unjittered_clip_from_world * vec4<f32>(world, 1.0);
    }
    return view.clip_from_world * vec4<f32>(world, 1.0);
}

// Two unit vectors across `axis`.
fn beam_basis(axis: vec3<f32>) -> mat2x3<f32> {
    let helper = select(vec3<f32>(0.0, 1.0, 0.0), vec3<f32>(1.0, 0.0, 0.0), abs(axis.y) > 0.9);
    let u = normalize(cross(axis, helper));
    return mat2x3<f32>(u, cross(axis, u));
}

@vertex
fn vs_beam(@builtin(vertex_index) vertex: u32, @builtin(instance_index) index: u32) -> BeamVaryings {
    let beam = beam_list.beams[index];
    let axis = beam.axis.xyz;
    let length = beam.axis.w;
    let basis = beam_basis(axis);
    // One segment for a beam no volume reaches, its hull's first 288 vertices as it drew before, the rest folded to
    // a point (no triangle), so it draws to the bit as without volumes.
    let segments = select(1u, BEAM_SEGMENTS, BEAM_VOLUMES > 0u && beam.color.a > 0.0);
    let unused = vertex >= (segments + 1u) * BEAM_SIDES * 6u;
    // Which side, and which of its corners: (around, along) in sides and rings.
    var corner = vec2<u32>(0u, 0u);
    var side = 0u;
    var cap = false;
    if vertex < segments * BEAM_SIDES * 6u {
        let quad_index = vertex / 6u;
        side = quad_index % BEAM_SIDES;
        let quad = array<vec2<u32>, 6>(
            vec2<u32>(0u, 0u), vec2<u32>(1u, 0u), vec2<u32>(1u, 1u),
            vec2<u32>(0u, 0u), vec2<u32>(1u, 1u), vec2<u32>(0u, 1u),
        );
        corner = quad[vertex % 6u] + vec2<u32>(0u, quad_index / BEAM_SIDES);
    } else {
        // The caps: a fan about each end's middle, wound to face out of the cone as its sides do.
        let rest = vertex - segments * BEAM_SIDES * 6u;
        let end = rest / (BEAM_SIDES * 3u);
        side = (rest % (BEAM_SIDES * 3u)) / 3u;
        let point = rest % 3u;
        let next = select(point == 0u, point == 1u, end == 1u);
        corner = vec2<u32>(select(0u, 1u, next), end * segments);
        cap = point == 2u;
    }
    // Exactly 0 and 1 at the ends, as one ring's vertices are the same in every quad that meets it.
    let along = f32(corner.y) / f32(segments);
    let radius = (beam.apex.w + along * length * beam.cone.x) * BEAM_HULL;
    let angle = f32((side + corner.x) % BEAM_SIDES) * (6.2831853 / f32(BEAM_SIDES));
    let ring = (basis[0] * cos(angle) + basis[1] * sin(angle)) * select(radius, 0.0, cap);
    let world = select(beam.apex.xyz + axis * (along * length) + ring, beam.apex.xyz, unused);
    var out: BeamVaryings;
    out.volumes = vec2<f32>(0.0);
    if BEAM_VOLUMES > 0u {
        if beam.color.a > 0.0 {
            out.volumes = beam_axis_volumes(u32(beam.color.a), view.position.xyz, beam.apex.xyz + axis * (along * length));
        }
    }
    out.clip_position = beam_clip(world);
    out.world_position = world;
    out.beam = index;
    return out;
}

// The beam's density at `p`: 1 on its axis at its light, soft toward its edge by its softness and
// fading to nothing along its length; 0 outside it.
fn beam_density(beam: GpuBeam, p: vec3<f32>) -> f32 {
    let axis = beam.axis.xyz;
    let tip = beam.apex.xyz - axis * beam.cone.z;
    let from_tip = p - tip;
    let s = dot(from_tip, axis);
    let along = (s - beam.cone.z) / max(beam.axis.w, 1e-4);
    let radius = max(s * beam.cone.x, 1e-4);
    let across = length(from_tip - axis * s) / radius;
    let edge = saturate((1.0 - across) / max(beam.cone.y, 1e-3));
    let fall = (1.0 - saturate(along)) * (1.0 - saturate(along));
    let within = along >= 0.0 && along <= 1.0 && across < 1.0;
    return select(0.0, edge * edge * (3.0 - 2.0 * edge) * fall, within);
}

// Where the unit ray from `eye` along `dir` is inside the beam's round cone, cut at its light and its
// length: (enter, leave) in metres along it, from 0 at the eye; enter >= leave where it misses. The cone
// with its slab is convex, so the ray holds one span of it: the span of the infinite cone's quadric
// (whose other nappe the slab excludes, the slab lying wholly beyond the tip) that the slab overlaps.
fn beam_span(beam: GpuBeam, eye: vec3<f32>, dir: vec3<f32>) -> vec2<f32> {
    let axis = beam.axis.xyz;
    let tip = beam.apex.xyz - axis * beam.cone.z;
    let w = eye - tip;
    let da = dot(dir, axis);
    let wa = dot(w, axis);
    // The slab: cone.z <= s <= cone.z + length along the axis.
    let near_s = beam.cone.z;
    let far_s = beam.cone.z + beam.axis.w;
    var slab = vec2<f32>(-1e30, 1e30);
    if abs(da) > 1e-6 {
        let a = (near_s - wa) / da;
        let b = (far_s - wa) / da;
        slab = vec2<f32>(min(a, b), max(a, b));
    } else if wa < near_s || wa > far_s {
        return vec2<f32>(1.0, 0.0);
    }
    // Inside the cone: m (w·a)^2 - |w|^2 > 0, with m = 1 + tan^2.
    let m = 1.0 + beam.cone.x * beam.cone.x;
    let qa = m * da * da - 1.0;
    let qb = 2.0 * (m * da * wa - dot(dir, w));
    let qc = m * wa * wa - dot(w, w);
    var first = vec2<f32>(1.0, 0.0);
    var second = vec2<f32>(1.0, 0.0);
    if abs(qa) < 1e-6 {
        if abs(qb) > 1e-9 {
            let root = -qc / qb;
            first = select(vec2<f32>(-1e30, root), vec2<f32>(root, 1e30), qb > 0.0);
        } else if qc > 0.0 {
            first = vec2<f32>(-1e30, 1e30);
        }
    } else {
        let disc = qb * qb - 4.0 * qa * qc;
        if disc > 0.0 {
            // The stable form: never the difference of two near-equal terms, which loses the near
            // root to cancellation where the ray runs nearly along the cone's surface.
            let q = -0.5 * (qb + select(1.0, -1.0, qb < 0.0) * sqrt(disc));
            let t1 = q / qa;
            let t2 = qc / q;
            let lo = min(t1, t2);
            let hi = max(t1, t2);
            if qa < 0.0 {
                first = vec2<f32>(lo, hi);
            } else {
                first = vec2<f32>(-1e30, lo);
                second = vec2<f32>(hi, 1e30);
            }
        } else if qa > 0.0 {
            first = vec2<f32>(-1e30, 1e30);
        }
    }
    let a = vec2<f32>(max(first.x, slab.x), min(first.y, slab.y));
    let b = vec2<f32>(max(second.x, slab.x), min(second.y, slab.y));
    return select(b, a, a.y - a.x >= b.y - b.x);
}

// Whether the eye is inside the beam's hull or within `margin` metres of it: where the main pass draws
// its back faces, since the front ones are behind the eye or cut by the near plane.
fn beam_near(beam: GpuBeam, eye: vec3<f32>, margin: f32) -> bool {
    let axis = beam.axis.xyz;
    let from_tip = eye - (beam.apex.xyz - axis * beam.cone.z);
    let s = dot(from_tip, axis);
    let along = s - beam.cone.z;
    let across = length(from_tip - axis * s);
    let reach = (max(s, beam.cone.z) * beam.cone.x) * BEAM_HULL + margin * sqrt(1.0 + beam.cone.x * beam.cone.x);
    return along >= -margin && along <= beam.axis.w + margin && across < reach;
}

// The frame's fog's extinction per metre at `p`: its near layer's and its height layer's there, the
// height layer's held at its base's below its base (M6 H6b).
fn beam_fog(p: vec3<f32>) -> f32 {
    let height = exp(min(-frame.fog.shape.z * max(p.y - frame.fog.shape.w, 0.0), FOG_MAX_EXPONENT));
    return frame.fog.near.a + frame.fog.height.a * height;
}

// The frame's fog volumes at `point` on a beam's axis (M6 V17b), once a vertex rather than once a pixel: x, their
// depth from the eye to `point`, `fog_volume_path`'s to the bit at that point (`fog_volume_over`); y, with
// `BEAM_VOLUMES` 2, their extinction per metre at `point`. Each ring's vertices take its middle on the axis, and the
// hull carries both linearly between rings, so a pixel takes the volumes at the stretch of axis its face covers, an
// edge along the beam reading within a segment. Within one the blend is linear, so a volume thinner than a segment
// between two rings is missed or caught in part, and a segment is an eighth of the beam; the depth runs from the eye to the
// axis, not along the pixel's own ray, so with the eye inside the beam a sideways pixel mixes two directions. A volume
// the line misses costs its intersection alone.
fn beam_axis_volumes(named: u32, eye: vec3<f32>, point: vec3<f32>) -> vec2<f32> {
    let to = point - eye;
    let distance = length(to);
    let dir = to / max(distance, 1e-4);
    var depth = 0.0;
    var density = 0.0;
    var rest = named;
    let count = countOneBits(named);
    for (var i = 0u; i < count; i += 1u) {
        let index = firstTrailingBit(rest);
        rest &= rest - 1u;
        let volume = frame.fog_volumes.volumes[index];
        let ray = fog_volume_span(volume, eye, dir);
        depth += fog_volume_over(volume, ray, eye, dir, distance).depth;
        if BEAM_VOLUMES > 1u {
            if distance > ray.span.x && distance < ray.span.y {
                var here = volume.center.w * fog_volume_soft(volume, ray.origin + ray.step * distance);
                if FOG_VOLUME_FALLOFF {
                    here *= exp(min(-volume.color.a * (point.y - volume.center.y), FOG_MAX_EXPONENT));
                }
                density += here;
            }
        }
    }
    return vec2<f32>(depth, density);
}

// The light the beam gathers along the ray from `eye` along `dir` from `start` to `end` metres.
// `volumes` is the hull's `BeamVaryings::volumes` under the pixel.
fn beam_light(beam: GpuBeam, eye: vec3<f32>, dir: vec3<f32>, start: f32, end: f32, volumes: vec2<f32>) -> vec3<f32> {
    let span = max(end - start, 0.0);
    let step = span / f32(BEAM_TAPS);
    var gathered = 0.0;
    for (var tap = 0u; tap < BEAM_TAPS; tap++) {
        gathered += beam_density(beam, eye + dir * (start + (f32(tap) + 0.5) * step));
    }
    let middle = eye + dir * (0.5 * (start + end));
    var fog = beam_fog(middle);
    // Compiled out, and then a flat branch, so a beam no volume reaches draws as it did.
    if BEAM_VOLUMES > 1u {
        if beam.color.a > 0.0 {
            fog += volumes.y;
        }
    }
    let scatter = BEAM_SCATTER * (1.0 + min(BEAM_FOG_GAIN * fog, BEAM_FOG_MAX));
    var light = beam.color.rgb * (gathered * step * scatter);
    if fog_on() {
        let distance = 0.5 * (start + end);
        light *= fog_ray(eye, dir, distance, 1.0).transmittance;
    }
    if BEAM_VOLUMES > 0u {
        if beam.color.a > 0.0 {
            light *= exp(-volumes.x);
        }
    }
    return light;
}

// How far along the unit ray `dir` from the eye the near plane is.
fn beam_near_plane(dir: vec3<f32>) -> f32 {
    let near = view.clip_from_view[3][2];
    let v = view.view_from_world;
    let forward = -vec3<f32>(v[0].z, v[1].z, v[2].z);
    return near / max(dot(dir, forward), 1e-4);
}

// What a pixel of a beam's hull adds: the light gathered along the eye's ray through the round cone,
// from where it enters (never before the near plane) to where it leaves or meets the scene at `scene`.
fn beam_pixel(in: BeamVaryings, scene: f32) -> vec4<f32> {
    let beam = beam_list.beams[in.beam];
    let eye = view.position.xyz;
    let dir = normalize(in.world_position - eye);
    let span = beam_span(beam, eye, dir);
    let start = max(span.x, beam_near_plane(dir));
    let end = min(span.y, scene);
    var light = vec3<f32>(0.0);
    if end > start {
        light = beam_light(beam, eye, dir, start, end, in.volumes);
    }
    return vec4<f32>(light, 0.0);
}

// In the main pass, whose depth test has hidden what's behind the scene's surfaces: one face a pixel, the
// front one from outside the hull and the back one from inside or within twice the near plane of it.
@fragment
fn fs_beam(in: BeamVaryings, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    // One exit: WARP's JIT crashes at the first draw on an early return under a per-pixel condition (the face's side).
    let near = beam_near(beam_list.beams[in.beam], view.position.xyz, 2.0 * view.clip_from_view[3][2]);
    var light = vec4<f32>(0.0);
    if front != near {
        light = beam_pixel(in, FOG_SKY_DISTANCE);
    }
    return light;
}

// Over temporal AA's frame, with no depth test: the march ends at the scene's surface, by the scene
// prepass's depth under the pixel. An entry of its own, so the main pass's pipeline never binds it.
// The pipeline culls front faces, so each pixel the hull covers draws once, from its far side.
@fragment
fn fs_beam_resolved(in: BeamVaryings) -> @location(0) vec4<f32> {
    // Held inside the scene: where its width rounds down against its height, the last column or two land one or
    // two texels past it (M6 Z3).
    let texel = min(vec2<u32>(in.clip_position.xy / view.lines.x), textureDimensions(beam_scene_depth) - 1u);
    let depth = textureLoad(beam_scene_depth, texel, 0);
    let near = view.clip_from_view[3][2];
    let v = view.view_from_world;
    let forward = -vec3<f32>(v[0].z, v[1].z, v[2].z);
    let dir = normalize(in.world_position - view.position.xyz);
    let ahead = max(dot(dir, forward), 1e-4);
    let scene = select(FOG_SKY_DISTANCE, near / depth / ahead, depth > 0.0);
    return beam_pixel(in, scene);
}
