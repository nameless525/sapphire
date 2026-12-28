// Grass that reacts (M6 W15b, `sapphire_render::grass_trail`): the one interaction buffer, its refill, and what
// the foliage field's vertex stages read of it. Part of foliage's program, before foliage.wgsl.
//
// The buffer is a square of `trail.counts.x` texels a side laid toroidally about the eye (`trail_cell`), an RGBA8
// trail in whole units: bend x and z about 128 (`TRAIL_REST`), flatten, cut. The refill (`fs_grass_trail`) reads
// last frame's copy, starts each texel the camera's move brought in at rest, relaxes the rest by the frame's whole
// units, and keeps the frame's pushes where they push harder: each body's footprint (`trail_body`) and each
// blast's ring (`trail_blast`). Mobile-Low has no buffer: its vertex stages take the same pushes from the nearest
// bodies directly (`trail_written`).

const TRAIL_MAX_BODIES: u32 = 8u;
const TRAIL_MAX_BLASTS: u32 = 4u;
// A bend's rest, and its whole range either side, in units.
const TRAIL_REST: i32 = 128;
const TRAIL_BEND_UNITS: f32 = 127.0;
// How far past a body's radius it bends the plants about it, in metres.
const TRAIL_REACH: f32 = 0.6;
// How much of a body's way across the ground its bend leans along, beside away from it.
const TRAIL_ALONG: f32 = 0.5;
// How far a whole bend leans a plant's vertex sideways, per metre of its height above the root.
const TRAIL_LEAN: f32 = 0.9;
// The share of its height a plant lying flat loses.
const TRAIL_LIE: f32 = 0.8;
// The heights above the root over which the push fades out, in metres: grass and bushes bend, a crown stands.
const TRAIL_HEIGHT: vec2<f32> = vec2<f32>(1.2, 2.2);

struct TrailBody {
    // Its ground point (x, z), height (y) and radius (w).
    base: vec4<f32>,
    // Its velocity across the ground (x, z: metres a second), its push and its cut (0 to 1).
    motion: vec4<f32>,
}

// `grass_trail::TrailUniforms`.
struct GrassTrailUniforms {
    // The square's first cell this frame (xy) and last frame's (zw).
    origin: vec4<i32>,
    // x: metres a texel; y: the seconds since the last frame a moving body's footprint is swept over; z: 1 where
    // every read loads its texel, inside the square or not (as before M6 W28e, `trail_read`), 0 where only a point
    // inside it does.
    grid: vec4<f32>,
    // Texels a side, bodies, blasts, and 1 where every texel starts at rest.
    counts: vec4<u32>,
    // The units the bend, the flatten and the cut relax by this frame.
    relax: vec4<u32>,
    bodies: array<TrailBody, 8>,
    // Each blast's centre (xy, as x and z), radius and push.
    blasts: array<vec4<f32>, 4>,
}

// The field's group 2 holds the trail (6), the uniforms (7) and last frame's copy (8); the refill binds the last
// two alone, in a group 2 of its own.
@group(2) @binding(6) var grass_trail: texture_2d<f32>;
@group(2) @binding(7) var<uniform> trail: GrassTrailUniforms;
@group(2) @binding(8) var grass_trail_previous: texture_2d<f32>;

// `v` over its length, or zero for none.
fn trail_direction(v: vec2<f32>) -> vec2<f32> {
    let length_squared = dot(v, v);
    return select(vec2<f32>(0.0), v * inverseSqrt(max(length_squared, 1e-12)), length_squared > 1e-12);
}

// What `body` writes at ground point `p`: its bend (xy, away from it and along its way), its flatten under it
// (z) and its cut there (w), its footprint swept from where it stood the frame before (`trail.grid.y` seconds
// ago at its velocity), so a dash's lane is whole at any frame rate.
fn trail_body(body: TrailBody, p: vec2<f32>) -> vec4<f32> {
    let swept = body.motion.xy * trail.grid.y;
    let was = body.base.xz - swept;
    let along = clamp(dot(p - was, swept) / max(dot(swept, swept), 1e-12), 0.0, 1.0);
    let away = p - (was + swept * along);
    let distance = length(away);
    let radius = body.base.w;
    let push = body.motion.z;
    let near = 1.0 - smoothstep(0.5 * radius, radius + TRAIL_REACH, distance);
    let under = 1.0 - smoothstep(0.6 * radius, 1.1 * radius, distance);
    let way = body.motion.xy / max(length(body.motion.xy), 1.0);
    let lean = trail_direction(away) + way * TRAIL_ALONG;
    let bend = lean / max(length(lean), 1.0) * (near * push);
    return vec4<f32>(bend, under * push, under * body.motion.w);
}

// What `blast` writes at `p`: a ring flattening the plants and bending them away from its centre.
fn trail_blast(blast: vec4<f32>, p: vec2<f32>) -> vec4<f32> {
    let away = p - blast.xy;
    let ring = blast.w * (1.0 - smoothstep(0.6 * blast.z, blast.z, length(away)));
    return vec4<f32>(trail_direction(away) * ring, ring, 0.0);
}

// The harder of two pushes: the longer bend, the higher flatten and cut.
fn trail_harder(a: vec4<f32>, b: vec4<f32>) -> vec4<f32> {
    let bend = select(a.xy, b.xy, dot(b.xy, b.xy) > dot(a.xy, a.xy));
    return vec4<f32>(bend, max(a.zw, b.zw));
}

// Every push the frame writes at `p`.
fn trail_written(p: vec2<f32>) -> vec4<f32> {
    var push = vec4<f32>(0.0);
    let bodies = min(trail.counts.y, TRAIL_MAX_BODIES);
    for (var i = 0u; i < bodies; i++) {
        var body = trail.bodies[i];
        push = trail_harder(push, trail_body(body, p));
    }
    let blasts = min(trail.counts.z, TRAIL_MAX_BLASTS);
    for (var i = 0u; i < blasts; i++) {
        push = trail_harder(push, trail_blast(trail.blasts[i], p));
    }
    return push;
}

// The cell `texel` holds in a square of `n` a side whose first cell is `origin` (`grass_trail::cell_of`).
fn trail_cell(texel: vec2<i32>, origin: vec2<i32>, n: i32) -> vec2<i32> {
    return origin + ((texel - origin) % n + n) % n;
}

// The refill's full-screen triangle.
@vertex
fn vs_grass_trail(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    let uv = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u));
    return vec4<f32>(uv * 2.0 - 1.0, 0.0, 1.0);
}

// A texel of this frame's trail.
@fragment
fn fs_grass_trail(@builtin(position) at: vec4<f32>) -> @location(0) vec4<f32> {
    let texel = vec2<i32>(at.xy);
    let n = i32(trail.counts.x);
    let now = trail_cell(texel, trail.origin.xy, n);
    let then = trail_cell(texel, trail.origin.zw, n);
    var units = vec4<i32>(round(textureLoad(grass_trail_previous, texel, 0) * 255.0));
    let rest = vec4<i32>(TRAIL_REST, TRAIL_REST, 0, 0);
    units = select(units, rest, trail.counts.w != 0u || any(now != then));
    // Each channel relaxes toward rest by the frame's whole units.
    let relax = vec4<i32>(trail.relax);
    let bend = units.xy - TRAIL_REST;
    units = vec4<i32>(
        TRAIL_REST + select(vec2<i32>(-1), vec2<i32>(1), bend > vec2<i32>(0)) * max(abs(bend) - relax.x, vec2<i32>(0)),
        max(units.z - relax.y, 0),
        max(units.w - relax.z, 0),
    );
    // The frame's pushes, where they push harder than what's there.
    let p = (vec2<f32>(now) + 0.5) * trail.grid.x;
    let push = trail_written(p);
    let written = vec4<i32>(round(vec4<f32>(push.xy * TRAIL_BEND_UNITS + f32(TRAIL_REST), push.zw * 255.0)));
    let kept = units.xy - TRAIL_REST;
    let pushed = written.xy - TRAIL_REST;
    let stronger = dot(pushed, pushed) > dot(kept, kept);
    units = vec4<i32>(select(units.xy, written.xy, stronger), max(units.zw, written.zw));
    return vec4<f32>(clamp(units, vec4<i32>(0), vec4<i32>(255))) / 255.0;
}

// The push `map` holds at ground point `p`, its square's first cell at `origin`: bend (xy, -1 to 1), flatten and
// cut (zw, 0 to 1); none outside the square.
fn trail_read(map: texture_2d<f32>, origin: vec2<i32>, p: vec2<f32>) -> vec4<f32> {
    let n = i32(trail.counts.x);
    // A square of none (before the buffer's first frame) reads rest; the modulo keeps a texel all the same.
    let m = max(n, 1);
    let cell = vec2<i32>(floor(p / max(trail.grid.x, 1e-6)));
    let inside = all(cell >= origin) && all(cell < origin + vec2<i32>(n));
    let texel = (cell % m + m) % m;
    // Only a point inside the square loads its texel (M6 W28e): outside, the select below returns none whatever the
    // load gave, so the load is skipped, the arithmetic after it the same either way. `trail.grid.z` loads every
    // point's, as before W28e (`grass_trail::TrailUniforms::grid`). A `textureLoad` takes no derivatives, so it may
    // sit under a branch that differs from vertex to vertex.
    var loaded = vec4<f32>(0.0);
    if (inside && n > 0) || trail.grid.z != 0.0 {
        loaded = textureLoad(map, texel, 0);
    }
    // Whole units, as the refill reads them, so rest is exactly rest whatever the adapter's decode.
    let raw = round(loaded * 255.0);
    let push = vec4<f32>((raw.xy - f32(TRAIL_REST)) / TRAIL_BEND_UNITS, raw.zw / 255.0);
    return select(vec4<f32>(0.0), push, inside && n > 0);
}

// `world`, a vertex of a plant rooted at `root` whose gradient coordinate is `weight`, moved by `push`: it leans
// along the bend by its height, and lies down by the flatten or the cut, what it loses in height laid along the
// lean; the push fades over `TRAIL_HEIGHT`. A plant with no push is left exact, and a vertex below its root (a
// trunk's foot in the ground) is never lifted.
fn trail_moved(world: vec3<f32>, root: vec3<f32>, weight: f32, push: vec4<f32>) -> vec3<f32> {
    if all(push == vec4<f32>(0.0)) {
        return world;
    }
    let height = max(world.y - root.y, 0.0);
    let share = weight * (1.0 - smoothstep(TRAIL_HEIGHT.x, TRAIL_HEIGHT.y, height));
    let bend = push.xy * share;
    let down = max(push.z, push.w) * share;
    let lowered = height * (1.0 - TRAIL_LIE * down);
    let sideways = bend * (height * TRAIL_LEAN) + trail_direction(bend) * (height - lowered);
    // Bending, not shearing: what moves sideways drops a little, as the wind's droop.
    let across = dot(sideways, sideways);
    let droop = min(across / (2.0 * max(height, 0.1)), sqrt(across));
    let y = max(world.y + (lowered - height) - droop, min(world.y, root.y));
    return vec3<f32>(world.x + sideways.x, y, world.z + sideways.y);
}
