// The waves on water (M6 H1a; `sapphire_look::water`, whose docs have the model): at most four Gerstner waves and
// two detail normals, read from a body's `Waves` (materials.wgsl, `ResolvedWaves` byte for byte) and summed
// operation for operation as the CPU's twin sums them, so the two differ only in the last bits of their `sin` and
// `cos`. It follows materials.wgsl in the programs that include it: the water surface's (`water.wgsl`), and the
// ocean's grid (H1b) when it lands.
//
// - **Time** is the shaders' clock (`frame.time.x`, wrapped to an hour). Each wave runs whole cycles in the hour,
//   and a phase is reduced to a cycle with `fract` before the `sin`, so the wrap never jumps and an hour-old clock
//   keeps its precision.
// - **A point at rest** at `rest` (world X and Z) moves across by `Σ Q A D cos θ` and up by `Σ A sin θ`.
// - **The slope** (rise per metre along world X and Z) is the height's gradient over the rest point carried
//   through that move's Jacobian, exactly, plus the detail normals'.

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

// The surface's slope where the point at rest at `rest` has moved to at `time`: the first `count` waves at most,
// through the move's Jacobian, and the detail normals.
fn waves_slope(waves: Waves, count: u32, rest: vec2<f32>, time: f32) -> vec2<f32> {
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
        gradient += heading * (shape.w * c);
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
        let c = cos(waves_phase(travel, rest, time));
        slope += travel.xy * (held.detail_slope[j] * c);
    }
    return slope;
}
