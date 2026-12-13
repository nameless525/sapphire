// The waves on water (M6 H1a; `sapphire_look::water`, whose docs have the model): at most four Gerstner waves and
// two detail normals, read from a body's `Waves` (materials.wgsl, `ResolvedWaves` byte for byte) and summed
// operation for operation as the CPU's twin sums them, so the two differ only in the last bits of their `sin` and
// `cos`. It follows materials.wgsl in the program that includes it, the water surface's (`water.wgsl`), whose
// ocean grid (H1b) sums it too, and the sea's coast (H2) below.
//
// - **Time** is the shaders' clock (`frame.time.x`, wrapped to an hour). Each wave runs whole cycles in the hour,
//   and a phase is reduced to a cycle with `fract` before the `sin`, so the wrap never jumps and an hour-old clock
//   keeps its precision.
// - **A point at rest** at `rest` (world X and Z) moves across by `Σ Q A D cos θ` and up by `Σ A sin θ`.
// - **The slope** (rise per metre along world X and Z) is the height's gradient over the rest point carried
//   through that move's Jacobian, exactly, plus the detail normals'.
// - **The crest** (M6 H6, `waves_crest`): how near a point is to every wave cresting at once, which the storm's
//   whitecaps break by; drawn only, so the twin has no copy.

// The most Gerstner waves and detail normals (`sapphire_look::water::MAX_WAVES`, `MAX_DETAILS`).
const WAVES_MAX: u32 = 4u;
const WAVES_DETAILS: u32 = 2u;
// The clock's period (`sapphire_look::water::WAVE_PERIOD`).
const WAVES_PERIOD: f32 = 3600.0;
const WAVES_TAU: f32 = 6.2831853;
// What the Jacobian's determinant is held above near a fold (`sapphire_look::water::FOLD_FLOOR`).
const WAVES_FOLD_FLOOR: f32 = 0.02;

// A wave's phase at rest point `rest` at `time`, radians, 0 to 2π.
fn waves_phase(travel: vec4<f32>, rest: vec2<f32>, time: f32) -> f32 {
    let cycles = fract(travel.w * (time / WAVES_PERIOD));
    return WAVES_TAU * fract((travel.x * rest.x + travel.y * rest.y) * travel.z - cycles);
}

// How far the point at rest at `rest` moves at `time`, summing the first `count` waves at most.
fn waves_displacement(waves: Waves, count: u32, rest: vec2<f32>, time: f32) -> vec3<f32> {
    // A local copy, which a loop's counter may index.
    var held = waves;
    var moved = vec3<f32>(0.0);
    let live = min(min(held.live.x, count), WAVES_MAX);
    for (var i = 0u; i < live; i++) {
        let travel = held.travel[i];
        let shape = held.shape[i];
        let theta = waves_phase(travel, rest, time);
        let s = sin(theta);
        let c = cos(theta);
        moved.x += travel.x * shape.y * c;
        moved.z += travel.y * shape.y * c;
        moved.y += shape.x * s;
    }
    return moved;
}

// How much of a wave of `frequency` cycles a metre a pixel `footprint` metres wide shows (M6 H8a): all of it up to a
// quarter of its length, none past half, where it would alias into glitter, so it fades to its mean, a calm surface.
fn waves_shown(frequency: f32, footprint: f32) -> f32 {
    return 1.0 - smoothstep(0.2, 0.5, footprint * frequency);
}

// The surface's slope where the point at rest at `rest` has moved to at `time`: the first `count` waves at most,
// through the move's Jacobian, and the detail normals, each as far as a pixel `footprint` metres wide shows it (the
// twin's sum, which no pixel sees, is at 0).
fn waves_slope(waves: Waves, count: u32, rest: vec2<f32>, time: f32, footprint: f32) -> vec2<f32> {
    var held = waves;
    var gradient = vec2<f32>(0.0);
    // The Jacobian, symmetric: xx, xz, zz.
    var jacobian = vec3<f32>(1.0, 0.0, 1.0);
    let live = min(min(held.live.x, count), WAVES_MAX);
    for (var i = 0u; i < live; i++) {
        let travel = held.travel[i];
        let shape = held.shape[i];
        let theta = waves_phase(travel, rest, time);
        let s = sin(theta);
        let c = cos(theta);
        let heading = travel.xy;
        gradient += heading * (shape.w * c * waves_shown(travel.z, footprint));
        let fold = shape.z * s;
        jacobian.x -= fold * heading.x * heading.x;
        jacobian.y -= fold * heading.x * heading.y;
        jacobian.z -= fold * heading.y * heading.y;
    }
    let determinant = max(jacobian.x * jacobian.z - jacobian.y * jacobian.y, WAVES_FOLD_FLOOR);
    var slope = vec2<f32>(
        jacobian.z * gradient.x - jacobian.y * gradient.y,
        jacobian.x * gradient.y - jacobian.y * gradient.x,
    ) / determinant;
    let details = min(held.live.y, WAVES_DETAILS);
    for (var j = 0u; j < details; j++) {
        let travel = held.detail_travel[j];
        let shown = waves_shown(travel.z, footprint);
        if shown > 0.0 {
            let c = cos(waves_phase(travel, rest, time));
            slope += travel.xy * (held.detail_slope[j] * c * shown);
        }
    }
    return slope;
}

// How near the point at rest at `rest` is to the waves' crests at `time` (M6 H6): each wave's steepness (its peak
// slope, k A) times its sine, summed over the most they reach together, so 1 where every wave crests at once, the
// surface's sharpest and most crowded point (its slope there is 0), below 0 in the troughs, and 0 with none summed.
// It is the fold's deficit (`Σ Q k A sin θ`) over its most, weighted by k A rather than Q k A. A share, so it
// doesn't change with the sea's: the storm's whitecaps break where it passes their threshold.
fn waves_crest(waves: Waves, count: u32, rest: vec2<f32>, time: f32) -> f32 {
    var held = waves;
    var crest = 0.0;
    var most = 0.0;
    let live = min(min(held.live.x, count), WAVES_MAX);
    for (var i = 0u; i < live; i++) {
        let steepness = held.shape[i].w;
        crest += steepness * sin(waves_phase(held.travel[i], rest, time));
        most += steepness;
    }
    return select(0.0, crest / max(most, 1e-6), most > 0.0);
}

// ---------------------------------------------------------------------------------------------------------------
// The sea at its coast (M6 H2; `sapphire_look::water::coast`, whose docs have the model): one train of breakers
// running in along the shore distance's gradient as the bed shoals, the sea's own waves giving way to it, and the
// swash lifting the waterline's band up the sand and back, from the sea's info texture read texel by texel and
// summed as the twin sums it (never the GPU's filter, whose weights are a few bits). The train is `vec2(amplitude,
// cycles in the hour)`, the sea's `WaterBody::shape.zw`.

// The model's constants (`sapphire_look::water::coast`'s `SHORE_DEPTH` to `SWASH_RISE`).
const SHORE_DEPTH: f32 = 8.0;
const SHORE_FAR: f32 = 30.0;
const SHORE_FAR_FADE: f32 = 6.0;
const SHORE_BREAK: f32 = 0.39;
const SHORE_SHALLOWEST: f32 = 0.05;
const SHORE_STEEPNESS: f32 = 0.5;
const SHORE_RUN_UP: f32 = 1.0;
const SHORE_SWASH_SEAWARD: f32 = 8.0;
const SHORE_SWASH_LANDWARD: f32 = 8.0;
const SHORE_SWASH_DEPTH: f32 = 2.0;
const SHORE_SWASH_RISE: f32 = 0.35;
// `sapphire_look::water::GRAVITY`.
const SHORE_GRAVITY: f32 = 9.81;
// How far the info texture's depth and shore distance tell, metres (`sapphire_zone::water::drawn::REACH`).
const WATER_INFO_REACH: f32 = 32.0;

// What the coast's info texture says at a point: the bed's depth and the signed shore distance, metres, and each
// one's rise per metre along world X and Z (`ShoreInfo`); and how far the ground stands over the sea there, metres, 0
// in the water (M6 H8a: what the wet sand is drawn on; drawn only, so the twin has no copy).
struct ShoreInfo {
    ground: f32,
    depth: f32,
    shore: f32,
    depth_gradient: vec2<f32>,
    gradient: vec2<f32>,
}

// One breaker at a rest point (`Breaker`): its heading to the land, height, reach across, phase and share of the
// sea; its peak slope (`A ∇θ`), its height's rise per metre (`∇A`) and its share of a fold along its heading.
struct ShoreBreaker {
    heading: vec2<f32>,
    amplitude: f32,
    reach: f32,
    phase: f32,
    envelope: f32,
    peak: vec2<f32>,
    growth: vec2<f32>,
    fold: f32,
}

fn shore_lerp(a: f32, b: f32, t: f32) -> f32 {
    return a + (b - a) * t;
}

// 0 below `edge0`, 1 above `edge1`, eased between.
fn shore_ease(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = clamp((x - edge0) / (edge1 - edge0), 0.0, 1.0);
    return t * t * (3.0 - 2.0 * t);
}

// A texel's depth, shore distance and ground over the sea, metres: on land the texture's depth is the ground's
// height, negative, and the sea has none.
fn shore_read(map: texture_2d<f32>, at: vec2<f32>) -> vec3<f32> {
    let texel = textureLoad(map, vec2<i32>(at), 0);
    return vec3<f32>(max(texel.r, 0.0), texel.g, max(-texel.r, 0.0));
}

// The info texture `map` placed at `placement` (xy its origin, zw one over its width and height in metres) at
// `ground`: four texels about it, summed bilinearly, the clamp's edge texels in the last half texel of its sides,
// and outside them its nearest edge texel, flat (`ShoreMap::at`): land on the band's landward side, where the sea
// rests under the sand, and open sea elsewhere.
fn shore_info(map: texture_2d<f32>, placement: vec4<f32>, ground: vec2<f32>) -> ShoreInfo {
    let size = vec2<f32>(textureDimensions(map));
    let uv = (ground - placement.xy) * placement.zw;
    if any(uv < vec2<f32>(0.0)) || any(uv > vec2<f32>(1.0)) {
        let edge = shore_read(map, clamp(floor(uv * size), vec2<f32>(0.0), size - 1.0));
        var outside: ShoreInfo;
        outside.depth = edge.x;
        outside.shore = edge.y;
        outside.ground = edge.z;
        return outside;
    }
    let at = uv * size - 0.5;
    let base = floor(at);
    let f = at - base;
    let low = clamp(base, vec2<f32>(0.0), size - 1.0);
    let high = clamp(base + 1.0, vec2<f32>(0.0), size - 1.0);
    let t00 = shore_read(map, low);
    let t10 = shore_read(map, vec2<f32>(high.x, low.y));
    let t01 = shore_read(map, vec2<f32>(low.x, high.y));
    let t11 = shore_read(map, high);
    let per_metre = size * placement.zw;
    var info: ShoreInfo;
    info.depth = shore_lerp(shore_lerp(t00.x, t10.x, f.x), shore_lerp(t01.x, t11.x, f.x), f.y);
    info.shore = shore_lerp(shore_lerp(t00.y, t10.y, f.x), shore_lerp(t01.y, t11.y, f.x), f.y);
    info.ground = shore_lerp(shore_lerp(t00.z, t10.z, f.x), shore_lerp(t01.z, t11.z, f.x), f.y);
    info.depth_gradient = vec2<f32>(
        shore_lerp(t10.x - t00.x, t11.x - t01.x, f.y) * per_metre.x,
        shore_lerp(t01.x - t00.x, t11.x - t10.x, f.x) * per_metre.y,
    );
    info.gradient = vec2<f32>(
        shore_lerp(t10.y - t00.y, t11.y - t01.y, f.y) * per_metre.x,
        shore_lerp(t01.y - t00.y, t11.y - t10.y, f.x) * per_metre.y,
    );
    return info;
}

// Where in its period the train stands at the waterline at `time`, 0 to 1.
fn shore_cycle(train: vec2<f32>, time: f32) -> f32 {
    return fract(train.y * (time / WAVES_PERIOD));
}

// The breaker at a rest point whose map reads `info`, at `time` (`ShoreTrain::breaker`).
fn shore_breaker(train: vec2<f32>, info: ShoreInfo, time: f32) -> ShoreBreaker {
    // Landward of the shore line no depth (M6 H8a: the true shoreline lies between texels).
    let depth = select(0.0, info.depth, info.shore > 0.0);
    let bed = max(depth, SHORE_SHALLOWEST);
    let along = length(info.gradient);
    var breaker: ShoreBreaker;
    // No heading where the shore's distance doesn't change, but under the land past the swash's reach the sea's
    // waves give way all the same: the sea rests under the sand however flat the beach.
    let dry = shore_ease(0.5 * SHORE_SWASH_LANDWARD, SHORE_SWASH_LANDWARD, -info.shore);
    breaker.envelope = (1.0 - shore_ease(0.5 * SHORE_DEPTH, SHORE_DEPTH, depth))
        * (1.0 - shore_ease(SHORE_FAR - SHORE_FAR_FADE, SHORE_FAR, info.shore))
        * max(clamp(2.0 * along, 0.0, 1.0), dry);
    breaker.heading = -info.gradient / max(along, 1e-4);
    let deepens = select(vec2<f32>(0.0), info.depth_gradient, depth > SHORE_SHALLOWEST);
    let shoaled = train.x * sqrt(sqrt(SHORE_DEPTH / bed));
    let broken = SHORE_BREAK * depth;
    if shoaled < broken {
        breaker.amplitude = breaker.envelope * shoaled;
        breaker.growth = deepens * (-0.25 * breaker.envelope * shoaled / bed);
    } else {
        breaker.amplitude = breaker.envelope * broken;
        breaker.growth = deepens * (breaker.envelope * SHORE_BREAK);
    }
    let steepness =
        SHORE_STEEPNESS + (1.0 - SHORE_STEEPNESS) * clamp(2.0 * shoaled / max(broken, 1e-4) - 1.0, 0.0, 1.0);
    let speed = sqrt(SHORE_GRAVITY * bed);
    let rate = train.y / WAVES_PERIOD;
    let out = max(info.shore, 0.0);
    let travel = 2.0 * out / speed;
    breaker.phase = WAVES_TAU * fract(-(shore_cycle(train, time) + travel * rate));
    let leaves = select(vec2<f32>(0.0), info.gradient, info.shore > 0.0);
    let travel_gradient = leaves * (2.0 / speed) - deepens * (out * SHORE_GRAVITY / (speed * speed * speed));
    breaker.peak = travel_gradient * (-WAVES_TAU * rate * breaker.amplitude);
    breaker.reach = steepness * breaker.amplitude;
    breaker.fold = steepness * dot(breaker.peak, breaker.heading);
    return breaker;
}

// How far up its run the swash stands at `time`, 0 to 1 (`ShoreTrain::rise`).
fn shore_rise(train: vec2<f32>, time: f32) -> f32 {
    let f = fract(shore_cycle(train, time) + 0.25);
    return shore_ease(0.0, SHORE_SWASH_RISE, f) - shore_ease(SHORE_SWASH_RISE, 1.0, f);
}

// How far the swash lifts the sea at a rest point whose map reads `info`, at `time`, metres (`ShoreTrain::lift`).
fn shore_lift(train: vec2<f32>, info: ShoreInfo, time: f32) -> f32 {
    let band = (1.0 - shore_ease(0.0, SHORE_SWASH_SEAWARD, info.shore))
        * (1.0 - shore_ease(0.5 * SHORE_SWASH_LANDWARD, SHORE_SWASH_LANDWARD, -info.shore))
        * (1.0 - shore_ease(0.5 * SHORE_SWASH_DEPTH, SHORE_SWASH_DEPTH, info.depth));
    return train.x * SHORE_RUN_UP * shore_rise(train, time) * band;
}

// How far the sea's point at rest moves at a coast whose map reads `info` there, its own waves having moved it by
// `swell`, at `time` (`ResolvedWaves::displacement_at_coast`): the breaker's own wave kept by `keep` (the grid's
// fade with distance; 1 near the eye), the sea's waves giving way to it whole at any distance, as the twin's do,
// and the swash's lift.
fn shore_moved(swell: vec3<f32>, info: ShoreInfo, train: vec2<f32>, time: f32, keep: f32) -> vec3<f32> {
    let breaker = shore_breaker(train, info, time);
    let lift = shore_lift(train, info, time);
    var moved = swell;
    if breaker.envelope != 0.0 || lift != 0.0 {
        let reach = breaker.reach * keep;
        let s = sin(breaker.phase);
        let c = cos(breaker.phase);
        moved = swell * (1.0 - breaker.envelope)
            + vec3<f32>(breaker.heading.x * reach * c, breaker.amplitude * keep * s + lift, breaker.heading.y * reach * c);
    }
    return moved;
}

// The sea's slope at a coast whose map reads `info` at the pixel's rest point, its own waves' slope `swell`, at
// `time` (`ResolvedWaves::slope_at_coast`), the breaker's own wave kept by `keep` and the sea's waves giving way
// to it whole.
fn shore_slope(swell: vec2<f32>, info: ShoreInfo, train: vec2<f32>, time: f32, keep: f32) -> vec2<f32> {
    let breaker = shore_breaker(train, info, time);
    var slope = swell;
    if breaker.envelope != 0.0 {
        let s = sin(breaker.phase);
        let c = cos(breaker.phase);
        let rise = (breaker.peak * c + breaker.growth * s) / max(1.0 - breaker.fold * keep * s, WAVES_FOLD_FLOOR);
        slope = swell * (1.0 - breaker.envelope) + rise * keep;
    }
    return slope;
}
