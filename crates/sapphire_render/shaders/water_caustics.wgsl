// Caustics (M6 H4; `sapphire_render::water`, "Caustics"): the light the moving surface gathers into lines on what
// lies under it. Part of the water's program, before water.wgsl, whose bindings it reads: `fs_water` adds the
// lines on the bed through the surface (`WATER_CAUSTICS`), and `fs_water_dive` draws them on everything under the
// surface while the camera is under it too.
//
// - **The pattern** is generated (`caustic_pattern`), no texture: cells round the points of three drifting, turned
//   lattices, bright where a place lies nearly as far from its second nearest point as from its nearest, so the
//   lines are thin along the cells' edges and swell where edges meet, as gathered light does. A second, wider and
//   slower layer crosses it by a `min`, breaking the net up, and the crossing is cut in two steps, a pale line and
//   a bright core, rather than glowing softly. The lattices drift by whole turns in the hour, the shaders' clock's
//   period, and their bends by whole waves, so nothing jumps as it wraps: where they stand is the frame's, not a
//   pixel's, so the CPU says it (`frame.caustics`, `water::CausticFrame`).
// - **When:** by day, from the sun's own height, less as a storm comes in (`frame.time.y`, `water::sun_gathers`):
//   nothing from the moon, nor in a full storm.
// - **Where it falls:** the pattern lies on the surface, and a point under it takes the light that entered where
//   the sun's ray, bent into the water, passed (`caustic_gathered`), so the lines lean with the sun and slide over
//   a step as light does.
// - **Distance:** the cuts widen with the pixel's footprint and the whole eases to its mean (`CAUSTIC_MEAN`) as the
//   lines grow finer than a pixel, where the pattern isn't worked out at all, so it neither sparkles nor changes a
//   bed's brightness with distance.

// The lattices' cells to a metre, the fine layer's and the wide one's.
const CAUSTIC_FINE: f32 = 1.1;
const CAUSTIC_WIDE: f32 = 0.62;
// How much of the wide layer the crossing takes, over a floor: at the floor the fine net's faintest edges stay.
const CAUSTIC_CROSS: vec2<f32> = vec2<f32>(0.62, 0.5);
// The two cuts through the crossing, the line and its core, how bright each is, and half their edges' width.
const CAUSTIC_CUTS: vec2<f32> = vec2<f32>(0.66, 0.84);
const CAUSTIC_STEPS: vec2<f32> = vec2<f32>(0.4, 0.6);
const CAUSTIC_EDGE: f32 = 0.03;
// How much the crossing changes a metre where it's steepest, about: what a footprint widens the cuts by.
const CAUSTIC_SLOPE: f32 = 2.5;
// The pattern's mean over the plane (`the_caustics_keep_their_mean_as_the_footprint_grows`), which it eases to over
// these footprints, metres.
const CAUSTIC_MEAN: f32 = 0.175;
const CAUSTIC_FAR: vec2<f32> = vec2<f32>(0.03, 0.12);
// Over how many metres under the surface the light gathers into lines, so a waterline shows no edge.
const CAUSTIC_FOCUS: f32 = 0.25;
// How bright a whole line is, a share of the sunlight on the bed: through the surface, and seen from under it.
const CAUSTIC_THROUGH: f32 = 0.85;
const CAUSTIC_DIVE: f32 = 2.0;
// Under water, the share of the caustics' light lost each clear depth the light has come down.
const CAUSTIC_DEEP: f32 = 0.5;

// One lattice's nearest point's distance from `p`, squared, in cells: the lattice turned and scaled by `turned`
// (its cosine and sine by its cells a metre) and moved by `offset`.
fn caustic_lattice(p: vec2<f32>, turned: vec2<f32>, offset: vec2<f32>) -> f32 {
    let q = vec2<f32>(turned.x * p.x - turned.y * p.y, turned.y * p.x + turned.x * p.y) + offset;
    let away = fract(q) - 0.5;
    return dot(away, away);
}

// How near a place lies to a cell's edge, 0 at a cell's point to 1 on an edge, from the squared distances to the two
// nearest points. Where two lattices' points all but meet, no edge is drawn between them, which would be a speck.
fn caustic_edge(nearest: f32, second: f32) -> f32 {
    return nearest / max(second, 0.03);
}

// The pattern at `ground`, metres on the surface along world X and Z, 0 to 1, for a pixel `footprint` metres wide.
fn caustic_pattern(ground: vec2<f32>, footprint: f32) -> f32 {
    // Where the frame's clock has them (`FrameUniforms::caustics`, from the CPU: nothing a pixel can change).
    let wave = frame.caustics[0];
    let drift_ab = frame.caustics[1];
    let drift_cd = frame.caustics[2];
    let drift_e = frame.caustics[3].xy;
    let p = ground + 0.18 * sin(vec2<f32>(2.3, 2.1) * ground.yx + vec2<f32>(wave.x, -wave.y))
        + 0.06 * sin(vec2<f32>(5.3, 4.9) * ground + vec2<f32>(-wave.z, wave.w));
    // The fine layer: three lattices, 62° apart, each a little finer than the last.
    let a = caustic_lattice(p, CAUSTIC_FINE * vec2<f32>(0.9394, 0.3429), drift_ab.xy);
    let b = caustic_lattice(p, CAUSTIC_FINE * vec2<f32>(0.1642, 1.1584), vec2<f32>(0.37, 0.71) + drift_ab.zw);
    let c = caustic_lattice(p, CAUSTIC_FINE * vec2<f32>(-1.0815, 0.7912), vec2<f32>(0.74, 0.42) + drift_cd.xy);
    let low = min(a, b);
    let high = max(a, b);
    let fine = caustic_edge(min(low, c), max(low, min(high, c)));
    // The wide one: two.
    let d = caustic_lattice(p, CAUSTIC_WIDE * vec2<f32>(0.6216, 0.7833), drift_cd.zw);
    let e = caustic_lattice(p, CAUSTIC_WIDE * vec2<f32>(-0.4655, 1.0734), vec2<f32>(0.37, 0.71) + drift_e);
    let wide = caustic_edge(min(d, e), max(d, e));
    let crossed = min(fine, CAUSTIC_CROSS.x + CAUSTIC_CROSS.y * wide);
    let edge = CAUSTIC_EDGE + CAUSTIC_SLOPE * footprint;
    let lines = dot(CAUSTIC_STEPS, smoothstep(CAUSTIC_CUTS - edge, CAUSTIC_CUTS + edge, vec2<f32>(crossed)));
    return mix(lines, CAUSTIC_MEAN, smoothstep(CAUSTIC_FAR.x, CAUSTIC_FAR.y, footprint));
}

// The light gathered at `ground`, `depth` metres under the surface, for a pixel `footprint` metres wide: the pattern
// where the sunlight that lands there entered, by the sun's ray bent into the water; or the pattern's mean, unread,
// where its lines are all finer than the pixel.
fn caustic_gathered(ground: vec2<f32>, depth: f32, footprint: f32) -> f32 {
    var gathered = CAUSTIC_MEAN;
    if footprint < CAUSTIC_FAR.y {
        gathered = caustic_pattern(ground + frame.caustics[3].zw * depth, footprint);
    }
    return gathered;
}

// The dive pass (`water::DIVE_PASS`, the desktops): a triangle over the scene's colour after the main pass, on a
// frame whose camera is under water. Each pixel's point is rebuilt from the scene prepass's depth, and where it lies
// under the surface what's drawn there is multiplied by one more than this (the pipeline's blend), so no copy of the
// colour is read; the sky, what stands out of the water and what the near plane sees from over the waterline are left
// as they are. It takes the share of the pixel's light that's the sun's, by the prepass's normal and the cascades'
// shadow, less what the water between it and the eye hides.

// The scene prepass's normals (`pipelines::NORMALS_FORMAT`), the dive's group's alone.
@group(2) @binding(6) var water_scene_normals: texture_2d<f32>;

// How far down the view the vertices' rays are taken, metres: far enough that they keep their precision anywhere in
// the world.
const CAUSTIC_RAY: f32 = 64.0;

struct DiveVaryings {
    @builtin(position) position: vec4<f32>,
    // From the eye to the pixel's point a metre down the view.
    @location(0) ray: vec3<f32>,
}

@vertex
fn vs_water_dive(@builtin(vertex_index) index: u32) -> DiveVaryings {
    let uv = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    let ndc = uv * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0);
    // Reverse-Z with an infinite far plane: near / depth metres down the view.
    let at = view.world_from_clip * vec4<f32>(ndc, view.clip_from_view[3][2] / CAUSTIC_RAY, 1.0);
    var out: DiveVaryings;
    out.position = vec4<f32>(ndc, 0.0, 1.0);
    out.ray = (at.xyz / at.w - view.position.xyz) / CAUSTIC_RAY;
    return out;
}

// Below this bound on the dive's light, `CAUSTIC_DIVE · frame.time.y · shown · max(share)` (the light a pixel takes
// with the pattern at its brightest, 1), the pattern isn't worked out (M6 H4c): the blend multiplies the scene's
// colour by one more than the light, and a light under 2⁻¹³ moves a half float by under a quarter of its last place,
// which rounds back to what was there (`water.rs`'s `the_dive_light_under_its_bound_leaves_the_colour_as_it_was`).
// The fog's transmittance is never 0, so without it the pattern ran on deep, fogged floor where it changes nothing
// drawn.
const CAUSTIC_UNSEEN: f32 = 1.0 / 8192.0;

// What a dive pixel is, from the scene prepass's depth and normal: everything its light needs but the cascades'
// shadow.
struct DivePoint {
    position: vec3<f32>,
    n: vec3<f32>,
    dir: vec3<f32>,
    distance: f32,
    down: f32,
    under: f32,
    facing: f32,
    deep: f32,
    wet: f32,
    focus: f32,
}

fn dive_point(in: DiveVaryings) -> DivePoint {
    let texel = vec2<i32>(in.position.xy);
    let depth = textureLoad(water_scene_depth, texel, 0);
    let n = oct_decode(textureLoad(water_scene_normals, texel, 0).xy);
    let down = view.clip_from_view[3][2] / max(depth, 1e-6);
    let position = view.position.xyz + in.ray * down;
    let spread = length(in.ray);
    let dir = in.ray / spread;
    let distance = spread * down;
    let water = frame.under_water;
    // How far over the surface the ray leaves the near plane, as the water's fog has it (`under_water_over`).
    let entry = view.position.y + in.ray.y * water.forward.w - water.surface.x;
    let under = water.surface.x - position.y;
    let facing = saturate(dot(n, frame.sun_direction.xyz)) * smoothstep(-0.2, 0.2, n.y);
    // The water's fog's extinction is `UNDER_HIDDEN` over `UNDER_CLEAR_DEPTHS` clear depths
    // (`sapphire_stage::water`): 3/8 of one over the material's clear depth. The pixel already has the frame's fog
    // over it, the water's, the air's layers' and its volumes', which the light lies behind as what it falls on does.
    let clear = under * water.color.a * (8.0 / 3.0);
    let deep = exp(-CAUSTIC_DEEP * clear);
    let wet = select(0.0, 1.0, depth > 0.0 && under > 0.0 && entry < 0.0);
    let focus = smoothstep(0.0, CAUSTIC_FOCUS, under);
    return DivePoint(position, n, dir, distance, down, under, facing, deep, wet, focus);
}

// The dive's light at `point`, whose cascades' shadow is `visibility`.
fn dive_light(point: DivePoint, visibility: f32) -> vec3<f32> {
    var light = vec3<f32>(0.0);
    // The fog's transmittance is never 0 short of underflow, where the light it leaves is 0 too: so the fog is walked
    // only where the light can show (M6 H4b), not on the sky, what stands out of the water, the faces turned from the
    // sun or those in shadow. It has no read, so no read stands behind the branch.
    if point.wet * point.deep * point.focus * visibility * point.facing > 0.0 {
        let through = point.deep * fog_pixel_ray(view.position.xyz, point.dir, point.distance, 1.0).transmittance;
        let shown = point.wet * through * point.focus * visibility;
        // The sun's share of the light on the surface: none of a cloud's or a shadow's even light gathers.
        let sun = frame.sun_radiance.rgb * point.facing;
        let share = sun / max(sun + ambient_light(point.n), vec3<f32>(1e-4));
        let most = CAUSTIC_DIVE * frame.time.y * shown;
        if most * max(share.x, max(share.y, share.z)) >= CAUSTIC_UNSEEN {
            // A pixel's width at the point, wider the more the surface leans away.
            let width = 2.0 * point.down * view.viewport.w / view.clip_from_view[1][1];
            let footprint = width / max(abs(dot(point.n, point.dir)), 0.1);
            light = share * (CAUSTIC_DIVE * frame.time.y * caustic_gathered(point.position.xz, point.under, footprint) * shown);
        }
    }
    return light;
}

// The dive's light where a pixel can show it (M6 H4c): the cascades' shadow read only past the terms that cost no read,
// what's wet, in focus, not too deep and facing the sun, so the sky, what stands out of the water and the faces turned
// away take no shadow read.
@fragment
fn fs_water_dive(in: DiveVaryings) -> @location(0) vec4<f32> {
    let point = dive_point(in);
    var light = vec3<f32>(0.0);
    if point.wet * point.deep * point.focus * point.facing > 0.0 {
        light = dive_light(point, cascade_visibility_once(point.position, point.n));
    }
    return vec4<f32>(light, 0.0);
}

// The dive's light for WARP (`water::draws_no_bank`): every read taken whatever the pixel shows, and what shows no
// caustics weighed out, since no read may stand behind a per-pixel branch there (WARP's compiler, outline.wgsl).
@fragment
fn fs_water_dive_flat(in: DiveVaryings) -> @location(0) vec4<f32> {
    let point = dive_point(in);
    return vec4<f32>(dive_light(point, cascade_visibility_once(point.position, point.n)), 0.0);
}
