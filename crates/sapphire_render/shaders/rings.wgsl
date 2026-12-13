// Ring events (M6 §5's "The ring include"): rings spreading on water and in puddles from a point and a start
// time, as pure functions of world position and time. W7 writes this file (rain's ring ripples, inside
// `WET_SURFACES`); W5 (wakes and a swimmer's rings) and H6 (rain on water) read it. It follows `frame.wgsl` in
// the programs that include it: the environment's (`environment.wgsl`, whose wet surfaces ring their puddles)
// and the water surface's (`water.wgsl`, M6 W3b), whose lakes, rivers and sea ring in the rain (M6 H6).
//
// The rain's rings (M6 W7, `sapphire_render::rain_surfaces`): an event is one of the frame's ring layers
// (`frame.rain.x` of them, 0 without rain). A layer is a lattice of RING_CELL cells, shifted from the others'
// so no two line up, each of which may hold one ring every RING_PERIOD, with the chance `frame.rain.y` (the
// rain's density times the weather's rings share). A ring's place in its cell and its start within the period
// are a hash of its cell and its period, so nothing is kept between frames and a frame is a function of its
// time. A ring spreads at RING_SPEED as a short packet of waves and fades over RING_LIFE, never reaching past
// half a cell, so a point reads only the four cells nearest it a layer.
//
// The rain rings a program only where its pipelines set RAIN_RINGS: the environment's wet ones (`WET_SURFACES`)
// and water's on the tiers that ring it (M6 H6, `WaterSettings::rain_rings`, which walks at most the frame's
// layers), each past the shelter map. Events at points (W5's wakes and a swimmer's strokes) are water's alone:
// water.wgsl reads them from its own buffer past the rain's layers, which `ring_slope` leaves at 0, so the
// environment never loops or binds them. A caller fades the slope where its pixels are wider than
// RING_WAVELENGTH, which the rings can't show (`ring_fade`).
//
// Ring events at points (M6 W5, `sapphire_render::water::RingEvent`): a swimmer's stroke, an entry, a dive, a leave,
// or a point of a moving swimmer's wake, each a ring of its own from where and when it started, its age given by
// the CPU, so nothing wraps with the clock. `event_ring` is one event's slope, as `ring_in_cell` is one rain
// cell's: a packet of longer waves than the rain's, spreading at EVENT_RING_SPEED and fading over EVENT_RING_LIFE,
// both by the event's size. A wake is a run of such rings along the swimmer's path, one every so many metres: each
// spreads slower than she swims, so behind her they meet in a V at the angle whose sine is their speed over hers,
// as a boat's or a duck's does (Huygens' construction of a wake's arms); a wake's ring is weaker ahead of the way
// she went, where she has already passed. Read by water alone, from its own buffer.

// A ring layer's cells, meters a side (`rain_surfaces::RING_CELL`).
const RING_CELL: f32 = 0.5;
// How often a cell may hold a ring, seconds (`rain_surfaces::RING_PERIOD`).
const RING_PERIOD: f32 = 1.0;
// How long a ring lasts, seconds, and how fast its crest spreads, meters a second.
const RING_LIFE: f32 = 0.65;
const RING_SPEED: f32 = 0.3;
// Half the packet's width about its crest, and its waves' length, meters. RING_SPEED × RING_LIFE +
// RING_HALF_WIDTH stays under half a cell.
const RING_HALF_WIDTH: f32 = 0.04;
const RING_WAVELENGTH: f32 = 0.035;
// The steepest slope a ring raises, as it starts.
const RING_TILT: f32 = 0.35;
// The pixel footprints, meters, over which the rings fade out: their waves are RING_WAVELENGTH long.
const RING_FADE: vec2<f32> = vec2<f32>(0.008, 0.02);

// Whether the rain rings this program's surfaces (`rain_surfaces::RAIN_RINGS`): set by the environment's wet
// pipelines and water's that ring (M6 H6), off in every other.
override RAIN_RINGS: bool = false;

// How many of the rain's ring layers are live this frame: none where the program doesn't ring.
fn rain_ring_layers() -> u32 {
    return select(0u, u32(frame.rain.x), RAIN_RINGS);
}

// How far the rings show at a pixel covering `footprint` meters: none where it is wider than their waves.
fn ring_fade(footprint: f32) -> f32 {
    return 1.0 - smoothstep(RING_FADE.x, RING_FADE.y, footprint);
}

// Four values from 0 to 1 for a lattice cell and a salt: an integer hash (Jarzynski and Olano's pcg4d), so every
// backend and every frame agrees on it.
fn ring_hash(cell: vec2<i32>, salt: u32) -> vec4<f32> {
    var v = vec4<u32>(bitcast<u32>(cell.x), bitcast<u32>(cell.y), salt, salt ^ 0x9e3779b9u);
    v = v * 1664525u + 1013904223u;
    v.x += v.y * v.w;
    v.y += v.z * v.x;
    v.z += v.x * v.y;
    v.w += v.y * v.z;
    v ^= v >> vec4<u32>(16u);
    v.x += v.y * v.w;
    v.y += v.z * v.x;
    v.z += v.x * v.y;
    v.w += v.y * v.z;
    return vec4<f32>(v >> vec4<u32>(8u)) * (1.0 / 16777216.0);
}

// How far the rings' crests' foam shows at a pixel covering `footprint` meters (M6 H8a): a crest is the whole packet's
// width, over twice its waves' length, so it shows twice as far as they do.
fn ring_crest_fade(footprint: f32) -> f32 {
    return ring_fade(0.5 * footprint);
}

// The slope one cell's ring raises at `point`, in cell units of layer `index`'s lattice, at `time` (xy), and its
// packet's strength there, 0 to 1 of RING_TILT's (z): a smooth bump over its crest, which the waves in it don't break.
fn ring_in_cell(cell: vec2<f32>, index: u32, point: vec2<f32>, time: f32) -> vec3<f32> {
    let lattice = vec2<i32>(cell);
    // When in the period the cell's rings start, then where this period's starts and whether it does.
    let start = ring_hash(lattice, index * 0x632be5abu).x;
    let periods = time / RING_PERIOD + start;
    let period = floor(periods);
    let age = (periods - period) * RING_PERIOD;
    // The period's count wraps with the shaders' clock, every hour, so the hour's turn rings on unbroken.
    let hour = bitcast<u32>(i32(period) % 3600);
    let ring = ring_hash(lattice, index * 0x632be5abu + 0x85ebca6bu + hour * 0x27d4eb2fu);
    if age >= RING_LIFE || ring.z >= frame.rain.y {
        return vec3<f32>(0.0);
    }
    let toward = (point - (cell + ring.xy)) * RING_CELL;
    let radius = length(toward);
    let off = radius - RING_SPEED * age;
    if abs(off) >= RING_HALF_WIDTH {
        return vec3<f32>(0.0);
    }
    // The packet: (1 - (off / w)²)² × sin(k off) / k, a few waves under a smooth bump; its rise along the radius.
    let k = 6.2831853 / RING_WAVELENGTH;
    let across = off / RING_HALF_WIDTH;
    let bump = (1.0 - across * across) * (1.0 - across * across);
    let bump_rise = -4.0 * across * (1.0 - across * across) / RING_HALF_WIDTH;
    let rise = bump_rise * sin(k * off) / k + bump * cos(k * off);
    let fade = 1.0 - age / RING_LIFE;
    let strength = RING_TILT * fade * fade * (0.6 + 0.4 * ring.w);
    return vec3<f32>(toward / max(radius, 1e-4) * (strength * rise), strength * bump / RING_TILT);
}

// The slope (rise per metre along world X and Z) the rain's ring layer `index` raises on a surface at `ground`
// (world XZ) at `time` (the shaders' clock, `frame.time.x`) (xy), and its packets' strength there (z); 0 past the
// frame's layers.
fn ring_layer(index: u32, ground: vec2<f32>, time: f32) -> vec3<f32> {
    if index >= u32(frame.rain.x) {
        return vec3<f32>(0.0);
    }
    let shift = fract(vec2<f32>(0.37, 0.71) * f32(index));
    let point = ground / RING_CELL + shift;
    // The four cells nearest the point: a ring reaches at most half a cell from its own.
    let low = floor(point - 0.5);
    var slope = ring_in_cell(low, index, point, time);
    slope += ring_in_cell(low + vec2<f32>(1.0, 0.0), index, point, time);
    slope += ring_in_cell(low + vec2<f32>(0.0, 1.0), index, point, time);
    slope += ring_in_cell(low + vec2<f32>(1.0, 1.0), index, point, time);
    return slope;
}

// The slope alone (`ring_layer`).
fn ring_slope(index: u32, ground: vec2<f32>, time: f32) -> vec2<f32> {
    return ring_layer(index, ground, time).xy;
}

// A ring event's crest speed at size 1, metres a second (`water::RING_EVENT_SPEED`), and how long one lasts, seconds
// (`water::RING_EVENT_LIFE`).
const EVENT_RING_SPEED: f32 = 0.8;
const EVENT_RING_LIFE: f32 = 2.0;
// Half the packet's width about its crest as it starts and how much it widens a second, and its waves' length, at
// size 1, metres: a stroke's ring, a hand's width of waves.
const EVENT_RING_HALF_WIDTH: f32 = 0.12;
const EVENT_RING_WIDENING: f32 = 0.08;
const EVENT_RING_WAVELENGTH: f32 = 0.16;
// The steepest slope a ring event raises at full strength, as it starts.
const EVENT_RING_TILT: f32 = 0.3;
// How much weaker a wake's ring is ahead of the way its swimmer went, at a swimmer's pace or faster.
const EVENT_RING_AHEAD: f32 = 0.75;
// How far above or below the event's height the surface reads it, metres: the waves' bob, never a body over another.
const EVENT_RING_REACH: f32 = 1.0;
// The pixel footprints, meters, over which ring events fade out: their waves are EVENT_RING_WAVELENGTH long.
const EVENT_RING_FADE: vec2<f32> = vec2<f32>(0.03, 0.07);

// How far ring events show at a pixel covering `footprint` meters: none where it is wider than their waves.
fn event_ring_fade(footprint: f32) -> f32 {
    return 1.0 - smoothstep(EVENT_RING_FADE.x, EVENT_RING_FADE.y, footprint);
}

// How far their crests' foam shows (M6 H8a), twice as far, as the rain's (`ring_crest_fade`).
fn event_ring_crest_fade(footprint: f32) -> f32 {
    return event_ring_fade(0.5 * footprint);
}

// The slope (rise per metre along world X and Z) the ring event `place` (where it started, xyz, and its age, w,
// seconds) and `motion` (its swimmer's velocity along X and Z, its strength, its size) raises on the surface at
// `point` (xy), and its packet's strength there, 0 to 1 of EVENT_RING_TILT's (z): 0 past its life, past its packet,
// or more than EVENT_RING_REACH above or below it.
fn event_ring(point: vec3<f32>, place: vec4<f32>, motion: vec4<f32>) -> vec3<f32> {
    let age = place.w;
    let size = motion.w;
    if age < 0.0 || age >= EVENT_RING_LIFE || abs(point.y - place.y) > EVENT_RING_REACH {
        return vec3<f32>(0.0);
    }
    let toward = point.xz - place.xz;
    let radius = length(toward);
    let width = size * (EVENT_RING_HALF_WIDTH + EVENT_RING_WIDENING * age);
    let off = radius - size * EVENT_RING_SPEED * age;
    if abs(off) >= width {
        return vec3<f32>(0.0);
    }
    // The packet, as the rain's: (1 - (off / w)²)² × sin(k off) / k, its rise along the radius.
    let k = 6.2831853 / (size * EVENT_RING_WAVELENGTH);
    let across = off / width;
    let bump = (1.0 - across * across) * (1.0 - across * across);
    let bump_rise = -4.0 * across * (1.0 - across * across) / width;
    let rise = bump_rise * sin(k * off) / k + bump * cos(k * off);
    let out = toward / max(radius, 1e-4);
    // A wake's ring ahead of where its swimmer went is weaker: she has passed through it.
    let pace = length(motion.xy);
    let ahead = saturate(dot(out, motion.xy / max(pace, 1e-4))) * saturate(pace / EVENT_RING_SPEED - 1.0);
    let fade = 1.0 - age / EVENT_RING_LIFE;
    let strength = EVENT_RING_TILT * motion.z * fade * fade * (1.0 - EVENT_RING_AHEAD * ahead);
    return vec3<f32>(out * (strength * rise), strength * bump / EVENT_RING_TILT);
}
