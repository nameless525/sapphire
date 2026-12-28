// Screen-space reflections on the desktops (M6 W10, `sapphire_render::screen_reflections`; spec §5.12,
// "As built (M6 W10)"). One compute pass between the scene prepass and the main pass, at half the scene's width and
// height on Desktop-High and a quarter on Desktop-Low, over the pixels that ask for a traced reflection:
// - **the outline mask's G**, which the scene prepass writes where a surface asks, at the roughness it may come to:
//   on a wet frame where a surface faces up (`reflection_ask` in frame.wgsl), and where a character's material
//   has a metal smooth enough to take the trace (`character_reflection_ask`);
// - **water**, which draws after the opaques and so isn't in the prepass: where the lakes' and rivers' rest
//   surfaces lie nearer than the prepass's depth (`reflection_water_depth`, drawn by `screen_reflections`'s own
//   depth pass of their cooked meshes, unmoved by the waves, at this pass's size) or the sea's rest plane does
//   (its height in the uniforms, out to its horizon), the pixel starts on that rest surface where it faces up as
//   a puddle must to ask (`REFLECTION_START_FACING`): the sea's plane always, a lake's or a river's by the normal
//   rebuilt from its rest depth at the pixel and its neighbours, so a fall's face, which faces the camera, starts
//   nothing, whatever the prepass holds behind it. `fs_water` moves its read by the waves' and ripples' tilt.
// Elsewhere it writes nothing to read: transparent black.
//
// Per asked pixel, in the main view's space (frame.wgsl's `view`, jittered as the prepass drew):
// - **The ray** leaves the prepass's surface, or water's rest surface, along the camera's direction reflected about
//   its normal (the mesh's, not its normal map's: this look's puddles are mirror-flat, and a surface's read moves
//   by its normal's tilt, `screen_reflection_over` in reflections.wgsl), out to the reach, held in front of the
//   camera. A ray from water never meets the bed under it: leaving a rest surface that faces up, it rises above
//   it, nearer the camera than anything the water covers.
// - **The march** is a fixed number of steps along the ray's segment on the screen (clipped to it), each a
//   perspective-correct depth compared against the prepass's depth: the first step behind a surface, by no more
//   than its thickness, is refined by bisection. No Hi-Z chain: a puddle's rays climb the screen over a few
//   hundred pixels at most at these sizes, and a fixed count costs the same on every pixel, which the kill line's
//   budget wants more than reach.
// - **The colour** is the last resolved frame's (temporal AA's history) where the hit was then, by the prepass's
//   velocity there: linear light, effects never in it (they draw after the resolve).
// - **The confidence** in alpha fades the hit out toward the screen's edges and the reach's end, and is 0 for a
//   miss, a ray that leaves the screen, a hit on a surface's back and a hit whose last place was off the screen.
//   The colour is stored premultiplied by it, so the readers' bilinear tap between a hit and a miss reads half of
//   the hit's light over half of their own. The surfaces that read the result (`screen_reflection_over`) mix it
//   over their own reflection, the probe's or the sky's, by it and by their own roughness: every fallback is
//   theirs.
// - **Counted** (`cs_screen_reflections_counted`, a dev measurement's pipeline alone): the pixels that marched,
//   their hits and their fallbacks, as atomics read back a few frames late. The shipping entry point binds no
//   counters and touches no atomic.

struct ScreenReflectionUniforms {
    // xy: this pass's target in pixels; zw: the scene's (the prepass's) size in pixels.
    sizes: vec4<f32>,
    // x: scene pixels per target pixel along each axis (2 or 4); y: 1 where the last resolved frame is readable,
    // 0 on a frame that dropped its history; z: the frame's turn of the step jitter, 0 to 1.
    frame: vec4<f32>,
    // x: the ray's longest reach, metres; y: a surface's thickness at the camera, metres; z: its growth per metre
    // of distance; w: the screen-edge fade's width, a share of the screen.
    march: vec4<f32>,
    // Water: x the sea's height, metres; y 1 where a sea draws; z 1 where the lakes' and rivers' rest depth is
    // drawn; w how far from the camera the sea's grid reaches, metres.
    water: vec4<f32>,
}

// Group 2, past frame.wgsl's instances and materials there: the prepass's targets, the history and the target;
// group 3 the uniforms and the history's sampler (`screen_reflections::ScreenReflectionPass`).
@group(3) @binding(0) var<uniform> reflections: ScreenReflectionUniforms;
@group(2) @binding(3) var reflection_depth: texture_depth_2d;
@group(2) @binding(4) var reflection_normals: texture_2d<f32>;
@group(2) @binding(5) var reflection_mask: texture_2d<f32>;
@group(2) @binding(6) var reflection_velocity: texture_2d<f32>;
@group(2) @binding(7) var reflection_history: texture_2d<f32>;
// The lakes' and rivers' rest surfaces' depth where the frame draws one (`water.z`), at this pass's size, else a
// 1 × 1 stand-in.
@group(2) @binding(8) var reflection_water_depth: texture_depth_2d;
@group(3) @binding(1) var reflection_sampler: sampler;
@group(2) @binding(9) var reflection_out: texture_storage_2d<rgba16float, write>;
// The counted pipeline's (`screen_reflections::Counts`): pixels marched, hits, fallbacks.
@group(3) @binding(2) var<storage, read_write> reflection_counts: array<atomic<u32>, 3>;

// The pass's square workgroups (`screen_reflections::WORKGROUP`).
const REFLECTION_GROUP: u32 = 8u;
// The march's steps along the ray's screen segment (`screen_reflections::override_constant::STEPS`, the tier's).
override REFLECTION_STEPS: u32 = 24u;
// Bisections of the step that first passed behind a surface.
const REFLECTION_REFINES: u32 = 5u;
// A hit nearer the start than this, in scene pixels, is the surface itself.
const REFLECTION_SELF_PIXELS: f32 = 1.5;
// The share of the reach over which a hit fades out at its end.
const REFLECTION_REACH_FADE: f32 = 0.2;
// Half floats' largest, which the history can hold.
const REFLECTION_COLOR_MAX: f32 = 65504.0;
// The upward facing (the normal's y) from which water's rest surface starts a ray: prepass.wgsl's
// `REFLECTION_ASK_FACING`, where a wet frame's puddles ask.
const REFLECTION_START_FACING: f32 = 0.95;

// View-space depth (negative ahead) at the prepass's depth `d`, from the jittered projection: the jitter moves x
// and y alone.
fn view_depth(d: f32) -> f32 {
    let m = view.clip_from_view;
    return (m[3][2] - d * m[3][3]) / (d * m[2][3] - m[2][2]);
}

// Both the march and the refinement require the ray to lie just behind the sampled surface.
// A depth discontinuity can otherwise move a confirmed wall hit onto a foreground object.
fn reflection_hit(scene: f32, ray_z: f32) -> bool {
    let scene_z = view_depth(scene);
    let thickness = reflections.march.y + reflections.march.z * -scene_z;
    return scene > 0.0 && ray_z < scene_z && scene_z - ray_z < thickness;
}

// A scene pixel's centre in texture coordinates.
fn scene_uv(pixel: vec2<f32>) -> vec2<f32> {
    return pixel / reflections.sizes.zw;
}

// Where the view-space point `p` lands, in scene pixels (xy), and its clip w's reciprocal (z).
fn project(p: vec3<f32>) -> vec3<f32> {
    let clip = view.clip_from_view * vec4<f32>(p, 1.0);
    let k = 1.0 / clip.w;
    let ndc = clip.xy * k;
    let uv = ndc * vec2<f32>(0.5, -0.5) + 0.5;
    return vec3<f32>(uv * reflections.sizes.zw, k);
}

// How far along the screen segment from `origin` toward `finish` (scene pixels) the segment stays on the screen: 1 if
// it never leaves.
fn on_screen_share(origin: vec2<f32>, finish: vec2<f32>) -> f32 {
    let delta = finish - origin;
    let size = reflections.sizes.zw;
    var share = 1.0;
    if delta.x > 0.0 {
        share = min(share, (size.x - origin.x) / delta.x);
    } else if delta.x < 0.0 {
        share = min(share, -origin.x / delta.x);
    }
    if delta.y > 0.0 {
        share = min(share, (size.y - origin.y) / delta.y);
    } else if delta.y < 0.0 {
        share = min(share, -origin.y / delta.y);
    }
    return max(share, 0.0);
}

// The hit's fade toward the screen's edges: 1 inside the edge band, 0 at the edge.
fn edge_fade(uv: vec2<f32>) -> f32 {
    let inside = min(min(uv.x, 1.0 - uv.x), min(uv.y, 1.0 - uv.y));
    return saturate(inside / reflections.march.w);
}

// Perspective-correct interpolation of the remaining fraction of view-space travel.
// Both the current hit and the history it reads need room at the edge.
fn reflection_confidence(hit: vec2<f32>, history: vec2<f32>, t: f32, near_k: f32, far_k: f32) -> f32 {
    let remaining = (1.0 - t) * near_k / mix(near_k, far_k, t);
    return min(edge_fade(hit), edge_fade(history)) * saturate(remaining / REFLECTION_REACH_FADE);
}

// A per-pixel offset of the steps, 0 to 1, moved each frame (Jimenez's interleaved gradient noise), which
// temporal AA averages.
fn step_jitter(pixel: vec2<f32>) -> f32 {
    let p = pixel + 5.588238 * reflections.frame.z * 64.0;
    return fract(52.9829189 * fract(dot(p, vec2<f32>(0.06711056, 0.00583715))));
}

// Where a pixel's ray starts: the point on the screen (texture coordinates), the depth and world normal of the
// surface it leaves there, and whether it asks.
struct ReflectionStart {
    uv: vec2<f32>,
    depth: f32,
    normal: vec3<f32>,
    asks: bool,
}

// The world point of the lakes' and rivers' rest surface at this pass's pixel `texel`, at its rest depth `depth`.
fn rest_point(texel: vec2<i32>, depth: f32) -> vec3<f32> {
    let uv = (vec2<f32>(texel) + 0.5) / reflections.sizes.xy;
    let world = view.world_from_clip * vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0, depth, 1.0);
    return world.xyz / world.w;
}

// The step along the rest surface from `centre` (its point at `texel`) toward this pass's next pixel along `axis`,
// taken to whichever neighbour on that axis lies nearer it (so a step never crosses from a fall's face to the pool
// below where the other side stays on the face), and turned to point along `axis`: zero where neither neighbour
// is water.
fn rest_step(texel: vec2<i32>, axis: vec2<i32>, centre: vec3<f32>) -> vec3<f32> {
    let size = vec2<i32>(reflections.sizes.xy);
    var step = vec3<f32>(0.0);
    var nearest = 3.4e38;
    for (var side = -1; side <= 1; side += 2) {
        let at = texel + axis * side;
        if any(at < vec2<i32>(0)) || any(at >= size) {
            continue;
        }
        let depth = textureLoad(reflection_water_depth, at, 0);
        if depth <= 0.0 {
            continue;
        }
        let offset = (rest_point(at, depth) - centre) * f32(side);
        let gap = dot(offset, offset);
        if gap < nearest {
            nearest = gap;
            step = offset;
        }
    }
    return step;
}

// The rest surface's world normal at this pass's pixel `texel`, at its rest depth `depth`, turned toward the
// camera: rebuilt from its points there and at its neighbours, zero where it has none on an axis.
fn rest_normal(texel: vec2<i32>, depth: f32) -> vec3<f32> {
    let centre = rest_point(texel, depth);
    let normal = cross(rest_step(texel, vec2<i32>(0, 1), centre), rest_step(texel, vec2<i32>(1, 0), centre));
    if dot(normal, normal) < 1e-20 {
        return vec3<f32>(0.0);
    }
    let n = normalize(normal);
    return select(n, -n, dot(n, view.position.xyz - centre) < 0.0);
}

// Rasterized lakes and rivers use the rest depth texel's centre. For the analytic sea,
// intersect the ray through the same scene pixel as the opaque depth it competes with.
fn water_start(id: vec2<u32>, scene: vec2<f32>) -> ReflectionStart {
    let uv = (vec2<f32>(id) + 0.5) / reflections.sizes.xy;
    let up = vec3<f32>(0.0, 1.0, 0.0);
    var start = ReflectionStart(uv, 0.0, up, false);
    if reflections.water.z > 0.0 {
        let depth = textureLoad(reflection_water_depth, id, 0);
        if depth > 0.0 {
            let normal = rest_normal(vec2<i32>(id), depth);
            start = ReflectionStart(uv, depth, normal, normal.y >= REFLECTION_START_FACING);
        }
    }
    if reflections.water.y > 0.0 {
        let near = view.world_from_clip * vec4<f32>(scene.x * 2.0 - 1.0, 1.0 - scene.y * 2.0, 1.0, 1.0);
        let dir = normalize(near.xyz / near.w - view.position.xyz);
        let rise = reflections.water.x - view.position.y;
        if rise < 0.0 && dir.y < 0.0 {
            let at = view.position.xyz + dir * (rise / dir.y);
            if length(at.xz - view.position.xz) < reflections.water.w {
                let clip = view.clip_from_world * vec4<f32>(at, 1.0);
                if clip.w > 0.0 && clip.z > 0.0 && clip.z <= clip.w {
                    let depth = clip.z / clip.w;
                    if depth > start.depth {
                        start = ReflectionStart(scene, depth, up, true);
                    }
                }
            }
        }
    }
    return start;
}

// Where this pass's pixel `id`'s ray starts, its scene pixel `pixel`: on water's rest surface where it lies nearer
// than the prepass's depth, where it faces up (else nowhere); else on the prepass's surface, where its mask asks.
fn reflection_start(id: vec2<u32>, pixel: vec2<u32>) -> ReflectionStart {
    var start: ReflectionStart;
    start.uv = scene_uv(vec2<f32>(pixel) + 0.5);
    start.depth = textureLoad(reflection_depth, pixel, 0);
    // Nothing drawn there (the sky's far plane) never asks.
    start.asks = textureLoad(reflection_mask, pixel, 0).g > 0.0 && start.depth > 0.0;
    start.normal = oct_decode(textureLoad(reflection_normals, pixel, 0).xy);
    let water = water_start(id, start.uv);
    // Water that covers the pixel decides: a fall's face starts nothing, whatever lies behind it.
    if water.depth > start.depth {
        start = water;
    }
    return start;
}

// The traced reflection from the scene pixel `pixel` leaving `origin`: colour premultiplied by the confidence, and
// the confidence.
fn trace(pixel: vec2<u32>, origin: ReflectionStart) -> vec4<f32> {
    let centre = vec2<f32>(pixel) + 0.5;
    let uv = origin.uv;
    let ndc = vec2<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0);
    let world = view.world_from_clip * vec4<f32>(ndc, origin.depth, 1.0);
    let start = (view.view_from_world * vec4<f32>(world.xyz / world.w, 1.0)).xyz;
    let normal = normalize((view.view_from_world * vec4<f32>(origin.normal, 0.0)).xyz);
    let ray = reflect(normalize(start), normal);
    // Held in front of the camera: a ray turning back toward it ends where its depth is a tenth of the start's.
    var reach = reflections.march.x;
    if ray.z > 0.0 {
        reach = min(reach, -0.9 * start.z / ray.z);
    }
    let end = start + ray * reach;
    let near_end = project(start);
    let far_end = project(end);
    // The segment's share on the screen, and in it a fixed number of steps, jittered.
    let share = on_screen_share(near_end.xy, far_end.xy);
    let length_pixels = length(far_end.xy - near_end.xy) * share;
    if length_pixels < REFLECTION_SELF_PIXELS {
        return vec4<f32>(0.0);
    }
    let first = REFLECTION_SELF_PIXELS / length_pixels;
    let jitter = step_jitter(centre);
    // Perspective-correct: the view depth over w and 1 / w are linear across the screen.
    let depth_k = vec2<f32>(start.z * near_end.z, end.z * far_end.z);
    // Even a hit on the first step must refine outside the source pixels.
    var before = share * first;
    var hit = -1.0;
    for (var i = 0u; i < REFLECTION_STEPS; i++) {
        let t = share * mix(first, 1.0, (f32(i) + jitter) / f32(REFLECTION_STEPS));
        let at = mix(near_end.xy, far_end.xy, t);
        let k = mix(near_end.z, far_end.z, t);
        let ray_z = mix(depth_k.x, depth_k.y, t) / k;
        let scene = textureLoad(reflection_depth, vec2<u32>(clamp(at, vec2<f32>(0.0), reflections.sizes.zw - 1.0)), 0);
        if reflection_hit(scene, ray_z) {
            hit = t;
            break;
        }
        before = t;
    }
    if hit < 0.0 {
        return vec4<f32>(0.0);
    }
    // Keep high confirmed even across an abrupt change of depth.
    var low = before;
    var high = hit;
    for (var i = 0u; i < REFLECTION_REFINES; i++) {
        let t = 0.5 * (low + high);
        let at = mix(near_end.xy, far_end.xy, t);
        let ray_z = mix(depth_k.x, depth_k.y, t) / mix(near_end.z, far_end.z, t);
        let scene = textureLoad(reflection_depth, vec2<u32>(clamp(at, vec2<f32>(0.0), reflections.sizes.zw - 1.0)), 0);
        if reflection_hit(scene, ray_z) {
            high = t;
        } else {
            low = t;
        }
    }
    let at = mix(near_end.xy, far_end.xy, high);
    let hit_pixel = vec2<u32>(clamp(at, vec2<f32>(0.0), reflections.sizes.zw - 1.0));
    // A surface seen from behind is no reflection of it.
    let hit_normal = oct_decode(textureLoad(reflection_normals, hit_pixel, 0).xy);
    if dot((view.view_from_world * vec4<f32>(hit_normal, 0.0)).xyz, ray) > 0.0 {
        return vec4<f32>(0.0);
    }
    let hit_uv = scene_uv(vec2<f32>(hit_pixel) + 0.5);
    let last_uv = hit_uv - textureLoad(reflection_velocity, hit_pixel, 0).xy;
    if any(last_uv < vec2<f32>(0.0)) || any(last_uv > vec2<f32>(1.0)) {
        return vec4<f32>(0.0);
    }
    let history = textureSampleLevel(reflection_history, reflection_sampler, last_uv, 0.0).rgb;
    let color = min(history, vec3<f32>(REFLECTION_COLOR_MAX));
    // The reach's end fades by how far along it the hit is (a segment the screen cut short ends before it).
    let confidence = reflection_confidence(hit_uv, last_uv, high, near_end.z, far_end.z);
    return vec4<f32>(color * confidence, confidence);
}

// What this pass's pixel `id` traced, and whether it marched: the scene pixel at the centre of its block, where it
// asks and the history is readable.
struct Traced {
    result: vec4<f32>,
    marched: bool,
}

fn traced_pixel(id: vec2<u32>) -> Traced {
    let scale = u32(reflections.frame.x);
    let scene_size = vec2<u32>(reflections.sizes.zw);
    let pixel = min(id * scale + scale / 2u, scene_size - 1u);
    var traced = Traced(vec4<f32>(0.0), false);
    if reflections.frame.y > 0.0 {
        let start = reflection_start(id, pixel);
        if start.asks {
            traced = Traced(trace(pixel, start), true);
        }
    }
    return traced;
}

@compute @workgroup_size(REFLECTION_GROUP, REFLECTION_GROUP)
fn cs_screen_reflections(@builtin(global_invocation_id) id: vec3<u32>) {
    if any(id.xy >= vec2<u32>(reflections.sizes.xy)) {
        return;
    }
    textureStore(reflection_out, id.xy, traced_pixel(id.xy).result);
}

// The same, counting each pixel that marched as a hit or a fallback (a dev measurement's pipeline).
@compute @workgroup_size(REFLECTION_GROUP, REFLECTION_GROUP)
fn cs_screen_reflections_counted(@builtin(global_invocation_id) id: vec3<u32>) {
    if any(id.xy >= vec2<u32>(reflections.sizes.xy)) {
        return;
    }
    let traced = traced_pixel(id.xy);
    textureStore(reflection_out, id.xy, traced.result);
    if traced.marched {
        atomicAdd(&reflection_counts[0], 1u);
        atomicAdd(&reflection_counts[select(2u, 1u, traced.result.a > 0.0)], 1u);
    }
}
