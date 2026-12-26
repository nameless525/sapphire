// The frame's effect meshes (M5 L5; `sapphire_render::vfx::mesh`, whose docs have the design): generated
// shapes, each an instance drawn indexed, unlit, with a generated pattern scrolled over them, an erosion and a
// flipbook. The program is frame.wgsl, materials.wgsl, then this file.
//
// Blending is the sprites' (vfx.wgsl): premultiplied, its alpha the share of what's behind it that it covers,
// coverage × (1 − additive). The fog and the exposure are the vertex stage's, as a sprite's are.

// `vfx::mesh::AFTER_RESOLVE_CONSTANT`: over temporal AA's resolved frame, unjittered, testing depth by hand and
// fading into the scene's surfaces; otherwise in the main pass, against its depth, with no soft fade.
override VFX_MESH_AFTER_RESOLVE: bool = false;

// `GpuVfxMesh::flags`.
const VFX_MESH_ERODES: u32 = 1u;
const VFX_MESH_FLIPBOOK: u32 = 2u;
// Bit 2 (`vfx::mesh::DISTORTS`) is kept for M5 L6: a mesh that offsets what's behind it rather than adding
// light writes its offset to a second target there, and post's fused pass applies it. Nothing sets it yet.
// The widest an erosion's edge is smoothed over, in the mask's values, however far its texels spread.
const VFX_MESH_EDGE_AA: f32 = 0.05;

// Mirrors `vfx::mesh::GpuVfxMesh`.
struct VfxMesh {
    world_from_local: mat4x4<f32>,
    color: vec3<f32>,
    alpha: f32,
    edge_color: vec3<f32>,
    edge: f32,
    scroll: vec2<f32>,
    tiling: vec2<f32>,
    mask_tiling: vec2<f32>,
    threshold: f32,
    additive: f32,
    // xy: this frame's cell's corner in the sheet; zw: the next frame's.
    cells: vec4<f32>,
    cell_size: vec2<f32>,
    blend: f32,
    soft: f32,
    pattern: u32,
    mask: u32,
    flags: u32,
    // How much of the frame's fog lies over it, 0 to 1 (M6 W8b): 1 for the world's share.
    fog: f32,
}

// Mirrors `vfx::mesh::GpuVfxMeshUniforms`.
struct VfxMeshUniforms {
    // xy: the current draw target's size in pixels; zw: reciprocals.
    target_size: vec4<f32>,
    // What a color is multiplied by: the reciprocal of the frame's exposure.
    emissive: f32,
    padding_a: f32,
    padding_b: f32,
    padding_c: f32,
}

// The vertex stage alone reads the meshes: the fragment stage has no storage buffer to spare (frame.wgsl).
@group(2) @binding(0) var<storage, read> vfx_meshes: array<VfxMesh>;
@group(2) @binding(1) var<uniform> vfx_mesh: VfxMeshUniforms;
// Repeats, so a pattern scrolls with no seam.
@group(2) @binding(2) var vfx_mesh_sampler: sampler;

// The generated patterns, a layer each (`VfxPattern`).
@group(3) @binding(0) var vfx_mesh_patterns: texture_2d_array<f32>;
// The scene prepass's depth over temporal AA's frame, else a 1×1 stand-in nothing reads.
@group(3) @binding(1) var vfx_mesh_scene_depth: texture_depth_2d;

struct VfxMeshVertex {
    @location(0) position: vec3<f32>,
    @location(1) uv: vec2<f32>,
    // How much of the layer shows here: 0 on the shape's open borders.
    @location(2) fade: f32,
}

struct VfxMeshVaryings {
    @builtin(position) clip_position: vec4<f32>,
    // xy: where the pattern is read, this frame's cell of a flipbook; zw: the next frame's, or xy again.
    @location(0) uv: vec4<f32>,
    // Where the erosion's mask is read.
    @location(1) mask_uv: vec2<f32>,
    // rgb: the color with the fog over it, without the fog's own light. a: opacity, with the shape's fade.
    @location(2) color: vec4<f32>,
    // rgb: the erosion edge's color likewise. a: the edge's width.
    @location(3) edge: vec4<f32>,
    // rgb: the fog's own light in front of it, where it covers. a: its soft distance.
    @location(4) air: vec4<f32>,
    // x: the erosion's threshold; y: how far toward the next frame; z: 1 − additive.
    @location(5) params: vec3<f32>,
    // x: the pattern's layer; y: the mask's; z: the flags.
    @location(6) @interpolate(flat) layers: vec3<u32>,
}

// `vfx::mesh::PARTICLE`: a mesh particle (M6 N16), which the floor below keeps from shrinking to nothing.
const VFX_MESH_PARTICLE: u32 = 32u;
// The fewest pixels of the target a mesh particle's length draws across (M6 N16): a far leaf, a unit long at its
// scale, grows about its middle to it, so it reads as a fleck on a phone rather than vanishing. A near one is as it
// was, to the bit.
const VFX_MESH_PARTICLE_MIN_PIXELS: f32 = 3.0;

// `position`, a vertex of `mesh`'s shape, in the world: as its transform places it, and for a mesh particle drawn
// shorter than `VFX_MESH_PARTICLE_MIN_PIXELS`, moved out from its middle as much as reaches it. Every shape is about
// a unit long at scale 1, so its length is its scale; the view's vertical focal length turns that into pixels at
// its distance.
fn vfx_mesh_world(mesh: VfxMesh, position: vec3<f32>) -> vec3<f32> {
    let world = (mesh.world_from_local * vec4<f32>(position, 1.0)).xyz;
    if (mesh.flags & VFX_MESH_PARTICLE) == 0u {
        return world;
    }
    let middle = mesh.world_from_local[3].xyz;
    let length_now = length(mesh.world_from_local[1].xyz);
    let distance = max(length(middle - view.position.xyz), 1e-4);
    let across = length_now * view.clip_from_view[1][1] * vfx_mesh.target_size.y * 0.5 / distance;
    if across >= VFX_MESH_PARTICLE_MIN_PIXELS {
        return world;
    }
    return middle + (world - middle) * (VFX_MESH_PARTICLE_MIN_PIXELS / max(across, 1e-6));
}

fn vfx_mesh_clip(world: vec3<f32>) -> vec4<f32> {
    if VFX_MESH_AFTER_RESOLVE {
        return view.unjittered_clip_from_world * vec4<f32>(world, 1.0);
    }
    return view.clip_from_world * vec4<f32>(world, 1.0);
}

@vertex
fn vs_vfx_mesh(vertex: VfxMeshVertex, @builtin(instance_index) instance: u32) -> VfxMeshVaryings {
    let mesh = vfx_meshes[instance];
    let world = vfx_mesh_world(mesh, vertex.position);
    var out: VfxMeshVaryings;
    out.clip_position = vfx_mesh_clip(world);
    // A scroll moves the pattern toward +u and +v: along a slash's sweep, from its tail to its head.
    let pattern_uv = vertex.uv * mesh.tiling - mesh.scroll;
    out.uv = vec4<f32>(pattern_uv, pattern_uv);
    if (mesh.flags & VFX_MESH_FLIPBOOK) != 0u {
        // A frame fills the shape's UVs, inside its cell.
        let inside = clamp(vertex.uv, vec2<f32>(0.0), vec2<f32>(1.0)) * mesh.cell_size;
        out.uv = vec4<f32>(mesh.cells.xy + inside, mesh.cells.zw + inside);
    }
    out.mask_uv = vertex.uv * mesh.mask_tiling;
    // The fog as a sprite's (vfx.wgsl's `vfx_fogged`): one ray's transmittance over its light, and the fog's
    // own light only for the share of what's behind that it covers.
    var transmittance = 1.0;
    var air = vec3<f32>(0.0);
    if fog_on() {
        let offset = world - view.position.xyz;
        let distance = length(offset);
        let ray = fog_ray(view.position.xyz, offset / max(distance, 1e-6), distance, mesh.fog);
        transmittance = ray.transmittance;
        air = (ray.light + ray.sun) * (1.0 - ray.transmittance);
    }
    let light = vfx_mesh.emissive * transmittance;
    out.color = vec4<f32>(mesh.color * light, mesh.alpha * vertex.fade);
    out.edge = vec4<f32>(mesh.edge_color * light, mesh.edge);
    out.air = vec4<f32>(air * (1.0 - mesh.additive), mesh.soft);
    out.params = vec3<f32>(mesh.threshold, mesh.blend, 1.0 - mesh.additive);
    out.layers = vec3<u32>(mesh.pattern, mesh.mask, mesh.flags);
    return out;
}

// What the layer shows at a pixel: how much it covers, and its color there.
struct VfxMeshSurface {
    coverage: f32,
    color: vec3<f32>,
}

// Read in uniform control flow: every sample and derivative before anything is decided.
fn vfx_mesh_surface(in: VfxMeshVaryings) -> VfxMeshSurface {
    let now = textureSample(vfx_mesh_patterns, vfx_mesh_sampler, in.uv.xy, in.layers.x).r;
    let next = textureSample(vfx_mesh_patterns, vfx_mesh_sampler, in.uv.zw, in.layers.x).r;
    let mask = textureSample(vfx_mesh_patterns, vfx_mesh_sampler, in.mask_uv, in.layers.y).r;
    let half_aa = clamp(fwidth(mask), 1e-4, VFX_MESH_EDGE_AA) * 0.5;
    let pattern = mix(now, next, in.params.y);
    // The erosion: gone where the mask is under `low`, the edge's color from there over the edge's width,
    // the layer's own past it. `low` runs from −edge to 1 as the threshold does from 0 to 1, so at 0 no edge
    // shows and at 1 nothing does.
    let threshold = in.params.x;
    let edge = in.edge.a;
    let low = threshold * (1.0 + edge) - edge;
    let erodes = (in.layers.z & VFX_MESH_ERODES) != 0u;
    var shown = smoothstep(low - half_aa, low + half_aa, mask);
    var body = smoothstep(low + edge - half_aa, low + edge + half_aa, mask);
    shown = select(shown, 1.0, !erodes || threshold <= 0.0);
    shown = select(shown, 0.0, erodes && threshold >= 1.0);
    body = select(body, 1.0, !erodes || threshold <= 0.0 || edge <= 0.0);
    return VfxMeshSurface(pattern * in.color.a * shown, mix(in.edge.rgb, in.color.rgb, body));
}

// How much of it shows past the scene's surfaces over temporal AA's frame: vfx.wgsl's `vfx_scene_fade`.
fn vfx_mesh_scene_fade(in: VfxMeshVaryings) -> f32 {
    var fade = 1.0;
    if VFX_MESH_AFTER_RESOLVE {
        let depths = textureGather(vfx_mesh_scene_depth, character_sampler, in.clip_position.xy * vfx_mesh.target_size.zw);
        let near = view.clip_from_view[3][2];
        let own = near / in.clip_position.z;
        let scene = near / max(depths, vec4<f32>(1e-9));
        fade = dot(saturate((scene - vec4<f32>(own)) / max(in.air.a, 1e-4)), vec4<f32>(0.25));
    }
    return fade;
}

// An unlit mesh particle's closed solid (M6 N7, `VFX_MESH_SOLID`) shows its front faces alone, wound outward, so it
// covers once; a layer never sets the flag, and draws both faces. The test recompiles the entry, which moved two
// layer goldens on Metal by a few pixels (M6 N7).
@fragment
fn fs_vfx_mesh(in: VfxMeshVaryings, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    let surface = vfx_mesh_surface(in);
    let coverage = surface.coverage * vfx_mesh_scene_fade(in);
    let output = vec4<f32>((surface.color + in.air.rgb) * coverage, coverage * in.params.z);
    if (in.layers.z & VFX_MESH_SOLID) != 0u && !front {
        discard;
    }
    return output;
}

// Writes scene color's alpha alone, in the main pass, as `fs_vfx_mask` does a sprite's.
@fragment
fn fs_vfx_mesh_mask(in: VfxMeshVaryings, @builtin(front_facing) front: bool) -> @location(0) vec4<f32> {
    let output = vec4<f32>(0.0, 0.0, 0.0, vfx_mesh_surface(in).coverage);
    if (in.layers.z & VFX_MESH_SOLID) != 0u && !front {
        discard;
    }
    return output;
}

// ---------------------------------------------------------------------------------------------
// Mesh particles in banded light (M6 N7; `vfx::mesh`'s docs): the banded variant's own entry points, which the
// pipelines above never use. A particle takes N5's banded light (vfx.wgsl's `vfx_bands`)
// by each face's own normal, from how its point moves across the screen: the ambient's hemisphere and the key
// light in hard steps of half N·L plus a half, so a facet reads as one tone and its edges as painted lines. A
// closed solid's faces turned away from the camera are hidden, so it covers once.

// `vfx::mesh::SOLID`.
const VFX_MESH_SOLID: u32 = 16u;
// vfx.wgsl's `VFX_LIGHT_BANDS` and `VFX_BANDED_KEY`: the key light in this many bands, at this share at its brightest.
const VFX_MESH_LIGHT_BANDS: f32 = 3.0;
const VFX_MESH_BANDED_KEY: f32 = 0.675;

struct VfxMeshBandedVaryings {
    @builtin(position) clip_position: vec4<f32>,
    // rgb: its color, with the fog over it. a: opacity, with the shape's fade.
    @location(0) color: vec4<f32>,
    // rgb: the key light's share at its brightest band. a: 1 − additive.
    @location(1) key: vec4<f32>,
    // rgb: the fog's own light in front of it, where it covers. a: its soft distance.
    @location(2) air: vec4<f32>,
    // Where it is in the world, whose derivatives are its face's normal.
    @location(3) world: vec3<f32>,
    // Its middle, which a solid's faces turn out from.
    @location(4) @interpolate(flat) middle: vec3<f32>,
    @location(5) @interpolate(flat) flags: u32,
}

@vertex
fn vs_vfx_mesh_banded(vertex: VfxMeshVertex, @builtin(instance_index) instance: u32) -> VfxMeshBandedVaryings {
    let mesh = vfx_meshes[instance];
    let world = vfx_mesh_world(mesh, vertex.position);
    var out: VfxMeshBandedVaryings;
    out.clip_position = vfx_mesh_clip(world);
    var transmittance = 1.0;
    var air = vec3<f32>(0.0);
    if fog_on() {
        let offset = world - view.position.xyz;
        let distance = length(offset);
        let ray = fog_ray(view.position.xyz, offset / max(distance, 1e-6), distance, mesh.fog);
        transmittance = ray.transmittance;
        air = (ray.light + ray.sun) * (1.0 - ray.transmittance);
    }
    out.color = vec4<f32>(mesh.color * transmittance, mesh.alpha * vertex.fade);
    out.key = vec4<f32>(frame.sun_radiance.rgb * VFX_MESH_BANDED_KEY, 1.0 - mesh.additive);
    out.air = vec4<f32>(air * (1.0 - mesh.additive), mesh.soft);
    out.world = world;
    out.middle = mesh.world_from_local[3].xyz;
    out.flags = mesh.flags;
    return out;
}

// `vfx_mesh_scene_fade` for the banded varyings.
fn vfx_mesh_banded_fade(in: VfxMeshBandedVaryings) -> f32 {
    var fade = 1.0;
    if VFX_MESH_AFTER_RESOLVE {
        let depths = textureGather(vfx_mesh_scene_depth, character_sampler, in.clip_position.xy * vfx_mesh.target_size.zw);
        let near = view.clip_from_view[3][2];
        let own = near / in.clip_position.z;
        let scene = near / max(depths, vec4<f32>(1e-9));
        fade = dot(saturate((scene - vec4<f32>(own)) / max(in.air.a, 1e-4)), vec4<f32>(0.25));
    }
    return fade;
}

@fragment
fn fs_vfx_mesh_banded(in: VfxMeshBandedVaryings) -> @location(0) vec4<f32> {
    let toward = view.position.xyz - in.world;
    let face = safe_normalize(cross(dpdx(in.world), dpdy(in.world)));
    // The side the camera sees, for an open shape's light; the way out of a solid, from its middle.
    let normal = select(-face, face, dot(face, toward) >= 0.0);
    let outward = select(-face, face, dot(face, in.world - in.middle) >= 0.0);
    let hidden = (in.flags & VFX_MESH_SOLID) != 0u && dot(outward, toward) < 0.0;
    let facing = dot(normal, frame.sun_direction.xyz) * 0.5 + 0.5;
    let aa = max(fwidth(facing), 1e-4);
    var tone = 1.0;
    for (var band = 1.0; band < VFX_MESH_LIGHT_BANDS; band += 1.0) {
        tone += smoothstep(band / VFX_MESH_LIGHT_BANDS - aa, band / VFX_MESH_LIGHT_BANDS + aa, facing);
    }
    let light = in.color.rgb * (ambient_light(normal) + in.key.rgb * (tone / VFX_MESH_LIGHT_BANDS));
    let opacity = in.color.a * vfx_mesh_banded_fade(in) * select(1.0, 0.0, hidden);
    return vec4<f32>((light + in.air.rgb) * opacity, opacity * in.key.a);
}
