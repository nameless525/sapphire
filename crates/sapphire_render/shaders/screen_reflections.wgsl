// Screen-space reflections on the desktops (M6 W10, `sapphire_render::screen_reflections`; spec §5.12,
// "As built (M6 W10)"). One compute pass between the scene prepass and the main pass, at half the scene's width and
// height on Desktop-High and a quarter on Desktop-Low, over the pixels the scene prepass asked for a traced
// reflection: the outline mask's G, which the plain scene prepass writes on a wet frame where a surface faces up
// (`reflection_ask` in prepass.wgsl), the roughness the weather can bring it to. Elsewhere it writes nothing to
// read: transparent black.
//
// Per asked pixel, in the main view's space (frame.wgsl's `view`, jittered as the prepass drew):
// - **The ray** leaves the prepass's surface along the camera's direction reflected about its normal (the mesh's,
//   not its normal map's: this look's puddles are mirror-flat), out to the reach, held in front of the camera.
// - **The march** is a fixed number of steps along the ray's segment on the screen (clipped to it), each a
//   perspective-correct depth compared against the prepass's depth: the first step behind a surface, by no more
//   than its thickness, is refined by bisection. No Hi-Z chain: a puddle's rays climb the screen over a few
//   hundred pixels at most at these sizes, and a fixed count costs the same on every pixel, which the kill line's
//   budget wants more than reach.
// - **The colour** is the last resolved frame's (temporal AA's history) where the hit was then, by the prepass's
//   velocity there: linear light, effects never in it (they draw after the resolve).
// - **The confidence** in alpha fades the hit out toward the screen's edges and the reach's end, and is 0 for a
//   miss, a ray that leaves the screen, a hit on a surface's back and a hit whose last place was off the screen.
//   The surfaces that read the result (environment.wgsl's `ambient_specular`) mix it over their own reflection,
//   the probe's or the sky's, by it and by their own roughness: every fallback is theirs.

struct ScreenReflectionUniforms {
    // xy: this pass's target in pixels; zw: the scene's (the prepass's) size in pixels.
    sizes: vec4<f32>,
    // x: scene pixels per target pixel along each axis (2 or 4); y: 1 where the last resolved frame is readable,
    // 0 on a frame that dropped its history; z: the frame's turn of the step jitter, 0 to 1.
    frame: vec4<f32>,
    // x: the ray's longest reach, metres; y: a surface's thickness at the camera, metres; z: its growth per metre
    // of distance; w: the screen-edge fade's width, a share of the screen.
    march: vec4<f32>,
}

// Group 2, past frame.wgsl's instances and materials there: the prepass's targets, the history and the target;
// group 3 the uniforms and the history's sampler (`screen_reflections::ScreenReflectionPass`).
@group(3) @binding(0) var<uniform> reflections: ScreenReflectionUniforms;
@group(2) @binding(3) var reflection_depth: texture_depth_2d;
@group(2) @binding(4) var reflection_normals: texture_2d<f32>;
@group(2) @binding(5) var reflection_mask: texture_2d<f32>;
@group(2) @binding(6) var reflection_velocity: texture_2d<f32>;
@group(2) @binding(7) var reflection_history: texture_2d<f32>;
@group(3) @binding(1) var reflection_sampler: sampler;
@group(2) @binding(9) var reflection_out: texture_storage_2d<rgba16float, write>;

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

// View-space depth (negative ahead) at the prepass's depth `d`, from the jittered projection: the jitter moves x
// and y alone.
fn view_depth(d: f32) -> f32 {
    let m = view.clip_from_view;
    return (m[3][2] - d * m[3][3]) / (d * m[2][3] - m[2][2]);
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

// A per-pixel offset of the steps, 0 to 1, moved each frame (Jimenez's interleaved gradient noise), which
// temporal AA averages.
fn step_jitter(pixel: vec2<f32>) -> f32 {
    let p = pixel + 5.588238 * reflections.frame.z * 64.0;
    return fract(52.9829189 * fract(dot(p, vec2<f32>(0.06711056, 0.00583715))));
}

// The traced reflection at the scene pixel `pixel`: colour and confidence.
fn trace(pixel: vec2<u32>) -> vec4<f32> {
    let centre = vec2<f32>(pixel) + 0.5;
    let d = textureLoad(reflection_depth, pixel, 0);
    // Nothing drawn there (the sky's far plane).
    if d <= 0.0 {
        return vec4<f32>(0.0);
    }
    let uv = scene_uv(centre);
    let ndc = vec2<f32>(uv.x * 2.0 - 1.0, 1.0 - uv.y * 2.0);
    let world = view.world_from_clip * vec4<f32>(ndc, d, 1.0);
    let start = (view.view_from_world * vec4<f32>(world.xyz / world.w, 1.0)).xyz;
    let world_normal = oct_decode(textureLoad(reflection_normals, pixel, 0).xy);
    let normal = normalize((view.view_from_world * vec4<f32>(world_normal, 0.0)).xyz);
    let ray = reflect(normalize(start), normal);
    // Held in front of the camera: a ray turning back toward it ends a tenth of the way to it.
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
    var before = 0.0;
    var hit = -1.0;
    for (var i = 0u; i < REFLECTION_STEPS; i++) {
        let t = share * mix(first, 1.0, (f32(i) + jitter) / f32(REFLECTION_STEPS));
        let at = mix(near_end.xy, far_end.xy, t);
        let k = mix(near_end.z, far_end.z, t);
        let ray_z = mix(depth_k.x, depth_k.y, t) / k;
        let scene = textureLoad(reflection_depth, vec2<u32>(clamp(at, vec2<f32>(0.0), reflections.sizes.zw - 1.0)), 0);
        let scene_z = view_depth(scene);
        let thickness = reflections.march.y + reflections.march.z * -scene_z;
        if scene > 0.0 && ray_z < scene_z && scene_z - ray_z < thickness {
            hit = t;
            break;
        }
        before = t;
    }
    if hit < 0.0 {
        return vec4<f32>(0.0);
    }
    // Bisect between the last step in front and the first behind.
    var low = before;
    var high = hit;
    for (var i = 0u; i < REFLECTION_REFINES; i++) {
        let t = 0.5 * (low + high);
        let at = mix(near_end.xy, far_end.xy, t);
        let ray_z = mix(depth_k.x, depth_k.y, t) / mix(near_end.z, far_end.z, t);
        let scene = textureLoad(reflection_depth, vec2<u32>(clamp(at, vec2<f32>(0.0), reflections.sizes.zw - 1.0)), 0);
        if scene > 0.0 && ray_z < view_depth(scene) {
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
    let reach_fade = saturate((1.0 - high) / REFLECTION_REACH_FADE);
    return vec4<f32>(color, edge_fade(hit_uv) * reach_fade);
}

@compute @workgroup_size(REFLECTION_GROUP, REFLECTION_GROUP)
fn cs_screen_reflections(@builtin(global_invocation_id) id: vec3<u32>) {
    let march_size = vec2<u32>(reflections.sizes.xy);
    if any(id.xy >= march_size) {
        return;
    }
    // The scene pixel at the centre of this one's block.
    let scale = u32(reflections.frame.x);
    let scene_size = vec2<u32>(reflections.sizes.zw);
    let pixel = min(id.xy * scale + scale / 2u, scene_size - 1u);
    let ask = textureLoad(reflection_mask, pixel, 0).g;
    var traced = vec4<f32>(0.0);
    if ask > 0.0 && reflections.frame.y > 0.0 {
        traced = trace(pixel);
    }
    textureStore(reflection_out, id.xy, traced);
}
