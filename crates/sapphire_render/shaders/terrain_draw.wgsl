// Terrain's pipelines (M6 W13a; `sapphire_render::terrain`'s module docs have the design): its patches in the
// main pass, the scene prepass and the shadow cascades, through terrain_fetch.wgsl's vertex.
//
// The plain shading (W13a): each pixel draws its nearest sample's dominant layer (the control map's base, bits
// 0 to 2 of the page or map texel's G) in that layer's plain colour, lit as the environment lights the world
// (`environment.wgsl`, through frame.wgsl's and ambient.wgsl's helpers): the key light through the terminator,
// wrapped, with the frame's shadow tint and cast shadows; the ambient hemisphere or the probe grid, with capsule
// AO and GTAO where on; distance desaturation; local lights on the clustered path; the frame's fog. Terrain is a
// rough dielectric with no highlight. W13b brings the layers' textures, the blend across the control map's
// neighbours, the slope rule, the macro tint and holes.

// The terrain's look at this tier, which the plain shading reads: the ground materials' (the benchmark's
// `EnvironmentMaterial`s for its cell meshes). W13b's blend reads them from its material instead.
const TERRAIN_WRAP: f32 = 0.4;
const TERRAIN_TERMINATOR: vec2<f32> = vec2<f32>(0.06, 0.008);
const TERRAIN_DISTANCE: vec4<f32> = vec4<f32>(30.0, 400.0, 0.4, 0.0);

override AMBIENT_PROBES: bool = false;
override AMBIENT_PROBES_PER_VERTEX: bool = false;
override CAPSULE_AO: bool = false;
override GTAO: bool = false;

@group(0) @binding(2) var<storage, read> light_lists: array<u32>;

struct TerrainVaryings {
    // Invariant, so the scene prepass computes the same depth.
    @builtin(position) @invariant clip_position: vec4<f32>,
    @location(0) world_position: vec3<f32>,
    @location(1) world_normal: vec3<f32>,
    // With the grid read per vertex: its irradiance along the normal (rgb) and its weight (a).
    @location(2) probe: vec4<f32>,
}

@vertex
fn vs_terrain(@builtin(vertex_index) index: u32, instance: TerrainPatch) -> TerrainVaryings {
    let vertex = terrain_vertex(index, instance);
    var out: TerrainVaryings;
    out.clip_position = view.clip_from_world * vec4<f32>(vertex.position, 1.0);
    out.world_position = vertex.position;
    out.world_normal = vertex.normal;
    if AMBIENT_PROBES && AMBIENT_PROBES_PER_VERTEX {
        let view_dir = safe_normalize(view.position.xyz - vertex.position);
        let grid = grid_lookup(vertex.position, vertex.normal, view_dir);
        out.probe = vec4<f32>(grid_irradiance(grid, vertex.normal), grid.weight);
    }
    return out;
}

// The ambient light reaching the terrain at `in` with normal `n`, seen along `v`, for `albedo`: the hemisphere
// or the probe grid's irradiance, then capsule AO and GTAO, each skipped without its constant.
fn terrain_ambient(in: TerrainVaryings, n: vec3<f32>, v: vec3<f32>, albedo: vec3<f32>) -> vec3<f32> {
    var irradiance = ambient_light(n);
    if AMBIENT_PROBES {
        var probed = in.probe;
        if !AMBIENT_PROBES_PER_VERTEX {
            let grid = grid_lookup(in.world_position, n, v);
            probed = vec4<f32>(grid_irradiance(grid, n), grid.weight);
        }
        irradiance = mix(irradiance, probed.rgb, probed.a);
    }
    if CAPSULE_AO || GTAO {
        var visibility = 1.0;
        if CAPSULE_AO {
            visibility *= capsule_occlusion(in.world_position, n);
        }
        if GTAO {
            let view_depth = -(view.view_from_world * vec4<f32>(in.world_position, 1.0)).z;
            visibility *= gtao_visibility(in.clip_position.xy, view_depth);
        }
        irradiance *= multibounce(visibility, albedo);
    }
    return irradiance;
}

// Every local light of the pixel's cluster: diffuse through the terminator and the wrapped falloff, as the
// environment lights its surfaces. Terrain has no instance slot, so on the per-object path it takes none.
fn terrain_local_lights(
    n: vec3<f32>,
    position: vec3<f32>,
    list: u32,
    width: f32,
    normal_dx: vec3<f32>,
    normal_dy: vec3<f32>,
    position_dx: vec3<f32>,
    position_dy: vec3<f32>,
) -> vec3<f32> {
    let base = list * frame.lights.z;
    let count = min(light_lists[base], frame.lights.w);
    var diffuse = vec3<f32>(0.0);
    for (var i = 0u; i < count; i++) {
        let index = (light_lists[base + 1u + i / 2u] >> ((i & 1u) * 16u)) & 0xffffu;
        if index >= frame.lights.x {
            continue;
        }
        let light = lights[index];
        let to_light = light.position.xyz - position;
        let distance_squared = dot(to_light, to_light);
        let window = light_window(distance_squared, light.radiance.w);
        if window <= 0.0 {
            continue;
        }
        let distance = max(sqrt(distance_squared), 1e-4);
        let l = to_light / distance;
        let n_dot_l = dot(n, l);
        let dx = dot(normal_dx, l) + (n_dot_l * dot(l, position_dx) - dot(n, position_dx)) / distance;
        let dy = dot(normal_dy, l) + (n_dot_l * dot(l, position_dy) - dot(n, position_dy)) / distance;
        var lit = light_step(0.0, max(width, 0.5 * (abs(dx) + abs(dy))), n_dot_l);
        if SPOT_SHADOWS {
            if light.cone.z > 0.0 {
                lit *= spot_visibility(u32(light.cone.z) - 1u, position, n, l, distance);
            }
        }
        diffuse += light.radiance.rgb * (window * light_cone(light, l) * lit * wrapped(n_dot_l, TERRAIN_WRAP));
    }
    return diffuse;
}

@fragment
fn fs_terrain(in: TerrainVaryings) -> @location(0) vec4<f32> {
    // Derivatives first, in uniform control flow.
    let n = safe_normalize(in.world_normal);
    let position_dx = dpdx(in.world_position);
    let position_dy = dpdy(in.world_position);
    let normal_dx = dpdx(n);
    let normal_dy = dpdy(n);
    let to_camera = view.position.xyz - in.world_position;
    let distance = length(to_camera);
    let v = to_camera / max(distance, 1e-6);
    let base = terrain_draw.layers[terrain_layer(in.world_position)].rgb;
    let albedo = mix(base, vec3<f32>(dot(base, LUMINANCE)), TERRAIN_DISTANCE.z * distance_amount(distance, TERRAIN_DISTANCE));

    // The key light through the environment's terminator, its cast shadow entering it.
    let l = frame.sun_direction.xyz;
    let n_dot_l = dot(n, l);
    let x = occluded(n_dot_l, shadow_visibility(in.world_position, n));
    let width = TERRAIN_TERMINATOR.x + TERRAIN_TERMINATOR.y * distance;
    let lit = light_step(0.0, max(width, 0.5 * fwidth(x)), x);
    let key = frame.sun_radiance.rgb * mix(frame.shadow_tint.rgb, vec3<f32>(1.0), lit * wrapped(n_dot_l, TERRAIN_WRAP));
    var color = albedo * (key + terrain_ambient(in, n, v, albedo));
    // A uniform branch: frames without clustered lights skip them.
    if frame.lights.y == LIGHT_LISTS_CLUSTERS {
        let list = light_list(in.clip_position, 0u);
        color += albedo
            * terrain_local_lights(n, in.world_position, list, width, normal_dx, normal_dy, position_dx, position_dy);
    }
    // The ground's final colour, with the frame's fog over it, as every world pass's.
    return vec4<f32>(fogged(color, in.world_position, 1.0), 1.0);
}

// The scene prepass (frame.wgsl's targets): depth, normals and velocity. Terrain doesn't move, so its last
// drawn position is where it stands now, seen through the last frame's camera.
@vertex
fn vs_terrain_prepass(@builtin(vertex_index) index: u32, instance: TerrainPatch) -> ScenePrepassVaryings {
    let vertex = terrain_vertex(index, instance);
    var out: ScenePrepassVaryings;
    out.clip_position = view.clip_from_world * vec4<f32>(vertex.position, 1.0);
    out.world_normal = vertex.normal;
    if SCENE_PREPASS_VELOCITY {
        out.current = view.unjittered_clip_from_world * vec4<f32>(vertex.position, 1.0);
        out.previous = view.previous_clip_from_world * vec4<f32>(vertex.position, 1.0);
    }
    return out;
}

@fragment
fn fs_terrain_prepass(in: ScenePrepassVaryings) -> ScenePrepassTargets {
    return scene_prepass_targets(in);
}

// The shadow casters: through the shadow view bound at the cascade's offset, positions only, each cascade's own
// patches (`TerrainFrame::prepare_casts`: coarse levels in the far cascades).
@vertex
fn vs_terrain_caster(@builtin(vertex_index) index: u32, instance: TerrainPatch) -> @builtin(position) vec4<f32> {
    return view.clip_from_world * vec4<f32>(terrain_vertex(index, instance).position, 1.0);
}
