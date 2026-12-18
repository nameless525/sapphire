// Froxel fog (M6 V14a; `sapphire_render::froxels`, whose docs have the design): a grid of cells over the
// main view's frustum, `FROXELS_X` × `FROXELS_Y` across it and `FROXELS_Z` deep to `froxels.depth.y` metres,
// exponential in depth, lit by what the analytic fog can't give, then integrated front to back and laid over
// what lies behind each pixel after temporal AA's resolve. Two compute entries and a fullscreen composite:
//
//   light      at each froxel's centre, the medium (the analytic layers' and the frame's fog volumes' extinction
//              and in-scatter colour, re-derived at a point here, and the share of it V3's darkness leaves unlit),
//              then what scatters toward the eye there that the analytic fog doesn't hold: the key light's lobe
//              lost to the cascades' shadow (negative), the zone's sun share of the in-scatter lit by the key light
//              through the cascades by a Henyey–Greenstein phase in place of the analytic fog's even share, and the
//              clustered local lights' in-scatter, which darkness doesn't take (a lamp lifts the dark around it)
//   integrate  front to back down each column: in-scatter gathered and transmittance, per slice's far edge
//   composite  over each pixel: what its column gathered to its surface's depth, or to the grid's far end for the
//              sky and everything past it (the light in front of a surface is the same whatever lies behind);
//              characters' share as `fog_share`
//
// So a frame with no shadow, no local light and no sun share composes to the analytic picture exactly: every term
// the grid adds is 0 there. The program is frame.wgsl, materials.wgsl, lights.wgsl, then this file.

// The grid's froxels across, down and deep (`froxels::GRID`).
const FROXELS_X: u32 = 128u;
const FROXELS_Y: u32 = 72u;
const FROXELS_Z: u32 = 64u;
// The light entry's workgroup: 4 × 4 × 4 froxels.
const FROXEL_GROUP: u32 = 4u;
// The integrate entry's: 8 × 8 columns.
const FROXEL_COLUMNS: u32 = 8u;
// The share of the local lights' light (or, with none, the light itself) under which the key light's lost lobe can't
// move a stored froxel (`froxel_lobe_held`, M6 V14d): 2^-26.
const FROXEL_LOBE_ROOM: f32 = 0x1p-26f;

// The grid's uniforms (`froxels::GpuFroxels`, 48 bytes).
struct FroxelUniforms {
    // x: where the exponential starts, metres: view depth at grid depth t is x · exp(z · t), slice k
    // running from t = k / FROXELS_Z to (k + 1) / FROXELS_Z, but slice 0 reaching back to the eye; y: the
    // grid's far end, metres; z: ln(y / x); w: 0.
    depth: vec4<f32>,
    // x: the share of a local light's radiance the medium scatters toward the eye per unit of extinction;
    // y: the sun share, the share of the medium's in-scatter the key light carries (the zone's, 0 to 1);
    // z: the key light's phase asymmetry, Henyey–Greenstein's g; w: 0.
    scatter: vec4<f32>,
    // x: the main view's near plane, metres (view depth is x / reverse-Z depth); y: the sea's height, metres;
    // z: 1 where the frame draws a sea (M6 V14b); w: 0.
    view: vec4<f32>,
}

@group(2) @binding(0) var<uniform> froxels: FroxelUniforms;
// What each froxel scatters toward the eye per metre (rgb, the key light's loss negative) and its extinction
// per metre (a).
@group(2) @binding(3) var froxel_lit_out: texture_storage_3d<rgba16float, write>;
@group(2) @binding(4) var froxel_lit: texture_3d<f32>;
// Gathered to each slice's far edge: rgb the light, a the transmittance.
@group(2) @binding(5) var froxel_gathered_out: texture_storage_3d<rgba16float, write>;
@group(2) @binding(6) var froxel_gathered: texture_3d<f32>;
@group(2) @binding(7) var froxel_sampler: sampler;
@group(2) @binding(8) var froxel_scene_depth: texture_depth_2d;
@group(2) @binding(9) var froxel_character_depth: texture_depth_2d;
// The lakes' and rivers' rest depth (M6 W10's, drawn at the reflections' size), or a 1 × 1 stand-in at the far
// plane where the frame draws none (M6 V14b): the composite stops at a water surface.
@group(2) @binding(10) var froxel_water_depth: texture_depth_2d;

// The local lights' lists, read on the clustered path (the environment's `light_lists`).
@group(0) @binding(2) var<storage, read> froxel_light_lists: array<u32>;

// View depth, metres, at grid depth `t` (0 the exponential's start, 1 the grid's far end).
fn froxel_view_depth(t: f32) -> f32 {
    return froxels.depth.x * exp(froxels.depth.z * t);
}

// The view depth slice `k`'s near edge lies at: 0 for the first, which reaches back to the eye.
fn froxel_slice_edge(k: u32) -> f32 {
    return select(froxel_view_depth(f32(k) / f32(FROXELS_Z)), 0.0, k == 0u);
}

// The world point under texture coordinate `uv` of the main view (its jitter's) at view depth `depth`.
fn froxel_world(uv: vec2<f32>, depth: f32) -> vec3<f32> {
    let ndc = vec2<f32>(2.0 * uv.x - 1.0, 1.0 - 2.0 * uv.y);
    let clip = view.world_from_clip * vec4<f32>(ndc, froxels.view.x / depth, 1.0);
    return clip.xyz / clip.w;
}

// About how wide a froxel at texture coordinate `uv` and view depth `depth` (its centre `p`) is, metres: the larger
// of its column's width there and its slice's depth.
fn froxel_size(uv: vec2<f32>, depth: f32, p: vec3<f32>) -> f32 {
    let across = distance(froxel_world(uv + vec2<f32>(1.0 / f32(FROXELS_X), 0.0), depth), p);
    let deep = depth * (exp(froxels.depth.z / f32(FROXELS_Z)) - 1.0);
    return max(across, deep);
}

// A froxel's centre in the world: its column's middle, its slice's middle in depth.
fn froxel_centre(id: vec3<u32>) -> vec3<f32> {
    let uv = (vec2<f32>(id.xy) + 0.5) / vec2<f32>(f32(FROXELS_X), f32(FROXELS_Y));
    let depth = 0.5 * (froxel_slice_edge(id.z) + froxel_slice_edge(id.z + 1u));
    return froxel_world(uv, depth);
}

// One fog volume's extinction per metre at `p` (`fog_volume_path`'s density at a point): its centre's density,
// thinned with height where the tier has it, softened inside its edge by how deep `p` lies.
fn froxel_volume_density(volume: FogVolumeUniforms, p: vec3<f32>) -> f32 {
    let c = volume.turn.x;
    let s = volume.turn.y;
    let extents = volume.extents.xyz;
    let offset = p - volume.center.xyz;
    let local = vec3<f32>(c * offset.x - s * offset.z, offset.y, s * offset.x + c * offset.z) / extents;
    let is_box = volume.turn.z > 0.5;
    var inset = (1.0 - length(local)) * min(min(extents.x, extents.y), extents.z);
    if is_box {
        let room = (vec3<f32>(1.0) - abs(local)) * extents;
        inset = min(min(room.x, room.y), room.z);
    }
    let edge = volume.extents.w;
    let soft = select(select(0.0, 1.0, inset >= 0.0), saturate(inset / edge), edge > 0.0);
    var thinned = 1.0;
    if FOG_VOLUME_FALLOFF {
        thinned = exp(min(-volume.color.a * offset.y, FOG_MAX_EXPONENT));
    }
    return volume.center.w * soft * thinned;
}

// The share of a dark volume's light its darkness takes at `p` (`fog_unlit` at a point): its darkness less what
// the frame's lifts lift there, each 1 − d²/r² inside its radius, summed and held to 1.
fn froxel_unlit(darkness: f32, p: vec3<f32>) -> f32 {
    var lifted = 0.0;
    let count = min(frame.fog_volumes.count.y, FOG_LIFT_SLOTS);
    for (var j = 0u; j < count; j += 1u) {
        let lift = frame.fog_volumes.lifts[j];
        let offset = p - lift.xyz;
        lifted += max(1.0 - dot(offset, offset) / (lift.w * lift.w), 0.0);
    }
    return darkness * (1.0 - saturate(lifted));
}

// The medium at a point: its extinction per metre, the light it scatters toward the eye per metre as the analytic
// fog colours it (each layer's colour by its extinction, the far layer's on the sky's horizon, each volume's by
// its density less the share darkness takes), and the extinction darkness leaves unlit by the key light. The
// distance layers count from their starts and up to their ceiling above the eye, the height layer by its falloff.
struct FroxelMedium {
    extinction: f32,
    scatter: vec3<f32>,
    dark: f32,
}

fn froxel_medium(p: vec3<f32>) -> FroxelMedium {
    let eye = view.position.xyz;
    let distance = length(p - eye);
    let below = p.y - eye.y < FOG_CEILING;
    let near = select(0.0, frame.fog.near.a, below && distance >= frame.fog.shape.x);
    let far = select(0.0, frame.fog.far.a, below && distance >= frame.fog.shape.y);
    // The height layer holds its base's density below its base (M6 H6b).
    let above = max(p.y - frame.fog.shape.w, 0.0);
    let height = frame.fog.height.a * exp(min(-frame.fog.shape.z * above, FOG_MAX_EXPONENT));
    var medium = FroxelMedium(
        near + far + height,
        frame.fog.near.rgb * near + frame.fog.far.rgb * frame.sky_horizon.rgb * far + frame.fog.height.rgb * height,
        0.0,
    );
    if FOG_VOLUMES > 0u {
        let count = min(frame.fog_volumes.count.x, FOG_VOLUMES);
        for (var i = 0u; i < count; i += 1u) {
            let volume = frame.fog_volumes.volumes[i];
            // Only a volume whose bounding sphere holds `p` (M6 V14c): outside it `p` lies outside the shape, where
            // the density is exactly 0 and adds nothing, so a froxel far from every volume skips their arithmetic.
            // The sphere is the longest radius, or a box's half-diagonal, grown by a thousandth and a millimetre, far
            // past the rounding of the shape's own test.
            let offset = p - volume.center.xyz;
            let extents = volume.extents.xyz;
            let radius = select(max(max(extents.x, extents.y), extents.z), length(extents), volume.turn.z > 0.5);
            let reach = radius * 1.001 + 1e-3;
            if dot(offset, offset) <= reach * reach {
                let density = froxel_volume_density(volume, p);
                medium.extinction += density;
                var unlit = 0.0;
                if volume.turn.w > 0.0 {
                    unlit = density * froxel_unlit(volume.turn.w, p);
                }
                medium.scatter += volume.color.rgb * (density - unlit);
                medium.dark += unlit;
            }
        }
    }
    return medium;
}

// What the clustered local lights scatter toward the eye at `p`, per unit of extinction: each light's radiance
// through its range window and spot cone, scattered alike every way. `uv` and `depth` find `p`'s cluster.
fn froxel_local_light(p: vec3<f32>, uv: vec2<f32>, depth: f32) -> vec3<f32> {
    var light = vec3<f32>(0.0);
    if frame.lights.y == LIGHT_LISTS_CLUSTERS {
        let tiles = vec2<f32>(f32(CLUSTER_TILES_X), f32(CLUSTER_TILES_Y));
        let tile = min(vec2<u32>(uv * tiles), vec2<u32>(tiles) - 1u);
        let list = (cluster_slice(depth) * CLUSTER_TILES_Y + tile.y) * CLUSTER_TILES_X + tile.x;
        let base = list * frame.lights.z;
        let count = min(froxel_light_lists[base], frame.lights.w);
        // The froxel's size widens a spot's cone alone (`froxel_cone`): worked out once, and only for a froxel
        // a light's list reaches (M6 V14c).
        var size = 0.0;
        if count > 0u {
            size = froxel_size(uv, depth, p);
        }
        for (var i = 0u; i < count; i++) {
            let index = (froxel_light_lists[base + 1u + i / 2u] >> ((i & 1u) * 16u)) & 0xffffu;
            // A light whose beam the frame draws leaves the share of its light the beam carries to it (one glow a
            // lamp: `cone.w`), so a beam fading at the cap hands its light to the halo as it fades.
            if index < frame.lights.x {
                let local = lights[index];
                let to_light = local.position.xyz - p;
                let distance_squared = dot(to_light, to_light);
                let window = light_window(distance_squared, local.radiance.w);
                let distance = sqrt(distance_squared);
                let l = to_light / max(distance, 1e-4);
                let cone = froxel_cone(local, l, size / max(distance, 1e-4));
                light += local.radiance.rgb * (window * cone * (1.0 - local.cone.w));
            }
        }
    }
    return light * froxels.scatter.x;
}

// A spot's cone (`light_cone`) over a froxel that spans `spread` radians as seen from its light: its edge widened
// by that much, about its middle, so a cone sharper than a froxel fades across a froxel or more rather than cutting
// between neighbours (which the composite's trilinear lookup would draw as a staircase). Unchanged where the edge
// is already wider; the widening is held to the cone's own width in cosine (`1 − cos(outer)`), so a spot at most
// about doubles its angle and never lights behind itself, however near its light a froxel's centre falls. Always 1
// for point lights.
fn froxel_cone(light: LocalLight, to_light: vec3<f32>, spread: f32) -> f32 {
    if light.cone.x == 0.0 {
        return 1.0;
    }
    // The edge in cosine runs from cos(outer) to cos(outer) + 1 / x; a spread of s radians there is about
    // s × sin(outer) in cosine.
    let width = 1.0 / light.cone.x;
    let cos_outer = -light.cone.y * width;
    let middle = cos_outer + 0.5 * width;
    let widened = width + min(spread * sqrt(max(1.0 - cos_outer * cos_outer, 0.0)), 1.0 - cos_outer);
    let t = saturate(0.5 + (dot(-to_light, light.spot.xyz) - middle) / widened);
    return t * t * (3.0 - 2.0 * t);
}

// Whether the key light's lost lobe can't move what a froxel stores, however dark its shadow (M6 V14d): `most` is the
// most it takes (the lobe by the lit extinction, `visible` 0), `local` the local lights' light it is taken from, with
// no sun share to add (the caller reads the cascades wherever there is one). Each channel holds where `most` is at most
// 2^-26 of the local light, under half a unit in the last place of a 32-bit float, so the subtraction (with the lobe's
// product fused or not) returns the local light to the bit; or, with no local light, at most 2^-26, under half of the
// smallest 16-bit subnormal, so the store rounds it to a zero, which the integrate entry's sum can't tell from the zero
// it stores unshadowed. The skip is exact where the local light is rounded before the subtraction; within one 32-bit
// ulp (rarely one 16-bit step after the store) where a compiler fuses the local light's own multiply into it;
// byte-identical on Metal's 76 captures. Metal's fast math and Vulkan's and D3D12's drivers may fuse it, and no
// threshold above 0 avoids that: only V14c's exact zeros do. The night walk's moonlit lobe (0.06 at most, about 0.002
// of extinction) passes this past about 71 degrees from the moon, where the lobe's cos⁸ falls under 1.2e-4. Where
// `most` is 0 (no light toward the key light, or no lit medium: M6 V14c's skip) it always holds.
fn froxel_lobe_held(most: vec3<f32>, local: vec3<f32>) -> bool {
    let room = select(abs(local), vec3<f32>(1.0), local == vec3<f32>(0.0)) * FROXEL_LOBE_ROOM;
    return all(most <= room);
}

// Largest finite component in either rgba16float grid.
const FROXEL_MAX: f32 = 65504.0;

// What each froxel scatters toward the eye per metre that the analytic fog doesn't, at its centre's medium (the
// inject step folded in, so no medium texture is kept):
// - the key light's lobe (`fog_ray`'s, toward its centre) lost where the cascades shadow it, by the share darkness
//   leaves lit (0 where it is lit: the analytic fog holds it);
// - the sun share of the medium's in-scatter (the zone's), which the analytic fog gives evenly every way: here it
//   is lit by the key light through the cascades by a Henyey–Greenstein phase of asymmetry `froxels.scatter.z`
//   (4π · p(θ), whose mean over the sphere is 1), less the even share the analytic fog already gave, so shadowed
//   air darkens by it from every angle and lit air brightens toward the key light;
// - the local lights', which darkness doesn't take.
// Its extinction in a.
@compute @workgroup_size(FROXEL_GROUP, FROXEL_GROUP, FROXEL_GROUP)
fn cs_froxel_light(@builtin(global_invocation_id) id: vec3<u32>) {
    if any(id >= vec3<u32>(FROXELS_X, FROXELS_Y, FROXELS_Z)) {
        return;
    }
    let uv = (vec2<f32>(id.xy) + 0.5) / vec2<f32>(f32(FROXELS_X), f32(FROXELS_Y));
    let depth = 0.5 * (froxel_slice_edge(id.z) + froxel_slice_edge(id.z + 1u));
    let p = froxel_world(uv, depth);
    let medium = froxel_medium(p);
    var scattered = vec3<f32>(0.0);
    if medium.extinction > 0.0 {
        let dir = normalize(p - view.position.xyz);
        let cosine = dot(dir, frame.sun_direction.xyz);
        let c = saturate(cosine);
        let c2 = c * c;
        let c4 = c2 * c2;
        let lobe = frame.fog.light.rgb * (c4 * c4);
        let lit = max(medium.extinction - medium.dark, 0.0);
        let local = froxel_local_light(p, uv, depth) * medium.extinction;
        // The cascades are read only where a term takes them (M6 V14c): the lost lobe where what it can take moves
        // the stored light, the sun share where the zone has one. Elsewhere `visible` stays 1, and each term it feeds
        // is a zero (of either sign) added to the local lights' light, which no zero changes, so the froxel stores
        // what it stored before to the bit: in a zone with no sun share (the night walk's), the froxels facing away
        // from the key light, and those whose lost lobe the stored light can't hold (`froxel_lobe_held`, M6 V14d),
        // read no shadow.
        var visible = 1.0;
        if !froxel_lobe_held(lobe * lit, local) || froxels.scatter.y != 0.0 {
            visible = cascade_visibility_once(p, shadows.light_z.xyz);
        }
        let g = froxels.scatter.z;
        let phase = (1.0 - g * g) / pow(max(1.0 + g * g - 2.0 * g * cosine, 1e-4), 1.5);
        let share = medium.scatter * (froxels.scatter.y * (phase * visible - 1.0));
        scattered = local - lobe * ((1.0 - visible) * lit) + share;
    }
    // Scale dense slices together so gathering divides by the same extinction that
    // produced the signed light. Saturating the channels independently changes the ratio.
    let lit = vec4<f32>(scattered, medium.extinction);
    let peak = max(max(abs(lit.r), abs(lit.g)), max(abs(lit.b), lit.a));
    let scale = FROXEL_MAX / max(peak, FROXEL_MAX);
    textureStore(froxel_lit_out, id, lit * scale);
}

// Front to back down each column: each slice gathers its in-scatter over its length along the column's ray,
// `S (1 − e^(−σ ℓ)) / σ` (ℓ where σ is 0), dimmed by the transmittance before it; what it stores is the
// light gathered and the transmittance at its far edge.
@compute @workgroup_size(FROXEL_COLUMNS, FROXEL_COLUMNS, 1)
fn cs_froxel_integrate(@builtin(global_invocation_id) id: vec3<u32>) {
    if any(id.xy >= vec2<u32>(FROXELS_X, FROXELS_Y)) {
        return;
    }
    let uv = (vec2<f32>(id.xy) + 0.5) / vec2<f32>(f32(FROXELS_X), f32(FROXELS_Y));
    // Metres along the column's ray a metre of view depth: the ray's length to view depth 1.
    let stretch = length(froxel_world(uv, 1.0) - view.position.xyz);
    var gathered = vec3<f32>(0.0);
    var transmittance = 1.0;
    var near = 0.0;
    for (var k = 0u; k < FROXELS_Z; k += 1u) {
        let far = froxel_slice_edge(k + 1u);
        let span = (far - near) * stretch;
        near = far;
        let lit = textureLoad(froxel_lit, vec3<u32>(id.xy, k), 0);
        let depth = lit.a * span;
        let kept = exp(-depth);
        let through = select(span, (1.0 - kept) / max(lit.a, 1e-12), depth > 1e-6);
        gathered += lit.rgb * (transmittance * through);
        transmittance *= kept;
        let stored = clamp(gathered, vec3<f32>(-FROXEL_MAX), vec3<f32>(FROXEL_MAX));
        textureStore(froxel_gathered_out, vec3<u32>(id.xy, k), vec4<f32>(stored, transmittance));
    }
}

struct FroxelVaryings {
    @builtin(position) clip_position: vec4<f32>,
}

// A triangle over the whole target.
@vertex
fn vs_froxel_composite(@builtin(vertex_index) index: u32) -> FroxelVaryings {
    let uv = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    return FroxelVaryings(vec4<f32>(uv * 2.0 - 1.0, 0.0, 1.0));
}

// What a pixel's column gathered in front of what lies behind it, the light it adds over the analytic fog: to its
// surface's depth inside the grid, to the grid's far end for the sky (depth 0) and everything past it, since the
// light gathered in front of a surface is the same whatever lies behind (`gathered` at the far end carries on, so
// there is no step there). Characters take their share (`fog_share`). Water isn't in the scene prepass, so a water
// pixel's surface is the nearer of the scene's and the water's (M6 V14b): a lake's or a river's rest depth, the sea's
// plane seen from above it. The air's light stops there, and none is added through the water to its bed.
@fragment
fn fs_froxel_composite(in: FroxelVaryings) -> @location(0) vec4<f32> {
    // The scene's texel under the pixel, held inside the scene: `lines.x` is the heights' ratio alone and each side
    // of the scene rounds on its own, so where the width rounds down the last column or two land one or two texels
    // past the edge, which Vulkan's robust access and D3D12 read as 0, the sky (M6 Z3).
    let unheld = vec2<u32>(in.clip_position.xy / view.lines.x);
    let texel = min(unheld, textureDimensions(froxel_scene_depth) - 1u);
    // The scene's texture coordinates: the resolved frame is the output's size, the scene's `lines.x` smaller.
    let uv = in.clip_position.xy / view.lines.x * view.viewport.zw;
    let water_size = textureDimensions(froxel_water_depth);
    let water_texel = min(vec2<u32>(uv * vec2<f32>(water_size)), water_size - 1u);
    var depth = max(textureLoad(froxel_scene_depth, texel, 0), textureLoad(froxel_water_depth, water_texel, 0));
    let character = textureLoad(froxel_character_depth, min(unheld, textureDimensions(froxel_character_depth) - 1u), 0);
    if froxels.view.z > 0.0 {
        // The sea's plane, where this pixel's ray falls to it from above.
        let rise = froxel_world(uv, 1.0).y - view.position.y;
        let fall = froxels.view.y - view.position.y;
        if rise < 0.0 && fall < 0.0 {
            // Use the nearer depth for both the grid and the character's share of its light.
            depth = max(depth, froxels.view.x / (fall / rise));
        }
    }
    let z = select(froxels.depth.y, min(froxels.view.x / max(depth, 1e-30), froxels.depth.y), depth > 0.0);
    // Grid depth: slice k's far edge lies at t = (k + 1) / FROXELS_Z, the texel centre (k + 0.5) / FROXELS_Z.
    let t = log(max(z, 1e-6) / froxels.depth.x) / froxels.depth.z;
    let w = t - 0.5 / f32(FROXELS_Z);
    let gathered = textureSampleLevel(froxel_gathered, froxel_sampler, vec3<f32>(uv, w), 0.0).rgb;
    // Inside the first slice the eye's stretch gathers in proportion to its depth.
    let first = froxel_view_depth(1.0 / f32(FROXELS_Z));
    let near = saturate(z / first);
    let nearest = character > 0.0 && character >= depth;
    let share = select(1.0, frame.fog.light.a, nearest);
    return vec4<f32>(gathered * (near * share), 0.0);
}
