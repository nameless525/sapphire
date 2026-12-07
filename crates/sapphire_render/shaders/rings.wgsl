// Ring events (M6 §5's "The ring include"): rings spreading on water and in puddles from a point and a start
// time, as pure functions of world position and time. W7 writes this file (rain's ring ripples, inside
// `WET_SURFACES`); W5 (wakes and a swimmer's rings) and H6 (rain on water) read it. It follows `frame.wgsl` in
// the programs that include it: the water surface's (`water.wgsl`, M6 W3b), which loops over the live rings.
//
// Until W7 lands, no ring is live: the loop runs no time, and a surface is as it would be without it.

// How many rings are live this frame.
fn ring_events() -> u32 {
    return 0u;
}

// The slope (rise per metre along world X and Z) ring `index` raises on a surface at `ground` (world XZ) at
// `time` (the shaders' clock, `frame.time.x`).
fn ring_slope(index: u32, ground: vec2<f32>, time: f32) -> vec2<f32> {
    return vec2<f32>(0.0);
}
