//! The sea at its coast (M6 H2): shore waves and swash, from the sea's info texture (the bed's depth and the
//! signed distance to the shore, `sapphire_zone::water::drawn`'s layout), which the renderer's `waves.wgsl`
//! mirrors operation for operation, as it does [`ResolvedWaves`].
//!
//! - **The coast's map** ([`ShoreMap`]): the sea's info texture as the twin reads it, sampled as the vertex stage
//!   samples it, by four texel reads and a bilinear sum ([`ShoreMap::at`]), never the GPU's filter, whose weights
//!   are a few bits: so the depth, the shore distance and its gradient are the same numbers on both.
//! - **The breakers** ([`ShoreTrain`]): one train of waves running in along the shore distance's gradient, at the
//!   period and the amplitude of the sea's largest wave at the frame's share ([`SeaState::shore`]), so a calm sea
//!   has none. It comes in where the bed is shallower than [`SHORE_DEPTH`] and nearer the shore than [`SHORE_FAR`]
//!   (its share of the sea, the envelope), and the sea's own waves give way to it there, and under the land past
//!   the swash's reach whatever the map's gradient, so they rest under the sand. Its speed is shallow
//!   water's, `√(g d)`, so its crests close up as the bed rises and its phase is the time it has left to the
//!   shore (`2 s / √(g d)`, exact on a plane beach); it shoals by Green's law (`d^-1/4`), its steepness rising
//!   from [`SHORE_STEEPNESS`] to 1 where it breaks (its amplitude [`BREAK_RATIO`] of the depth), and in the
//!   surf it is that share of the depth, dying to nothing at the waterline.
//! - **The swash** ([`ShoreTrain::rise`], [`ShoreTrain::lift`]): the waterline's band rises by [`RUN_UP`] of the
//!   train's amplitude as each breaker arrives and falls back over the rest of its period, a pure function of
//!   the time, so the sea's surface runs up the sand and back: where it stands over the sand, the water shader's
//!   land side draws it as a sheet of foam and wet film.
//! - **Open water is untouched:** where the map says the bed is deep or the shore is far (and outside the cooked
//!   band, which reads as its nearest edge texel, open sea but on its landward side), the sum is
//!   [`ResolvedWaves::displacement`]'s, byte for byte.

use std::f32::consts::TAU;

use glam::{Vec2, Vec3};

use super::{
    FOLD_FLOOR, GRAVITY, HEIGHT_HALVINGS, HEIGHT_STEPS, ResolvedWaves, SeaState, WAVE_PERIOD, fract, solve,
};

/// How deep a bed the breakers come in over, metres: past it the sea's waves are the open sea's, and the coast's
/// info texture is cooked over no deeper bed than this (`sapphire_zone::water::drawn::SEA_BAND_DEPTH`,
/// `waves.wgsl`'s `SHORE_DEPTH`).
pub const SHORE_DEPTH: f32 = 8.0;

/// How far from the shore the breakers come in, metres: within the reach of the info texture's shore distance
/// (32 m), coming in over [`SHORE_FAR_FADE`] metres (`waves.wgsl`'s `SHORE_FAR`).
pub const SHORE_FAR: f32 = 30.0;

/// Over how many metres in from [`SHORE_FAR`] the breakers come in (`waves.wgsl`'s `SHORE_FAR_FADE`).
pub const SHORE_FAR_FADE: f32 = 6.0;

/// A breaker's amplitude as a share of the bed's depth where it breaks: a wave breaks at a height of about 0.78
/// of its depth (`waves.wgsl`'s `SHORE_BREAK`).
pub const BREAK_RATIO: f32 = 0.39;

/// The shallowest bed the train's speed and shoaling read, metres (`waves.wgsl`'s `SHORE_SHALLOWEST`).
pub const SHORE_SHALLOWEST: f32 = 0.05;

/// A breaker's steepness offshore: it rises to 1 as it breaks (`waves.wgsl`'s `SHORE_STEEPNESS`).
pub const SHORE_STEEPNESS: f32 = 0.5;

/// How high the swash runs, as a share of the train's amplitude offshore (`waves.wgsl`'s `SHORE_RUN_UP`).
pub const RUN_UP: f32 = 1.0;

/// How far the swash's rise reaches seaward of the waterline, metres, easing out (`waves.wgsl`'s
/// `SHORE_SWASH_SEAWARD`).
pub const SWASH_SEAWARD: f32 = 8.0;

/// How far it reaches landward, metres, easing out over the second half (`waves.wgsl`'s `SHORE_SWASH_LANDWARD`):
/// under the land past it, the sea lies at rest.
pub const SWASH_LANDWARD: f32 = 8.0;

/// How deep a bed the swash's rise reaches, metres, easing out over the second half (`waves.wgsl`'s
/// `SHORE_SWASH_DEPTH`): it lifts the waterline's band, not the surf.
pub const SWASH_DEPTH: f32 = 2.0;

/// The share of each period the swash runs up in, from a breaker's crest at the waterline; it runs back over the
/// rest (`waves.wgsl`'s `SHORE_SWASH_RISE`).
pub const SWASH_RISE: f32 = 0.35;

/// Where an info texture lies, as the renderer's `WaterBody::info` and [`ShoreMap::at`] read it: xy its origin
/// (x, z), zw one over its width and its height in metres.
#[must_use]
pub fn info_placement(origin: [f32; 2], texel: f32, width: u32, height: u32) -> [f32; 4] {
    [origin[0], origin[1], 1.0 / (width as f32 * texel), 1.0 / (height as f32 * texel)]
}

/// An [info placement](info_placement) whose coordinates and reciprocal spans are representable.
#[must_use]
pub fn checked_info_placement(origin: [f32; 2], texel: f32, width: u32, height: u32) -> Option<[f32; 4]> {
    let placement = info_placement(origin, texel, width, height);
    (placement.into_iter().all(f32::is_finite) && placement[2] > 0.0 && placement[3] > 0.0)
        .then_some(placement)
}

/// The sea's info texture as the twin reads it: `width × height` texels of four half floats, little-endian (R the bed's
/// depth, G the signed shore distance, metres, B and A the flow), rows along +X, row after row along +Z.
#[derive(Clone, Debug, PartialEq)]
pub struct ShoreMap {
    origin: [f32; 2],
    texel: f32,
    placement: [f32; 4],
    width: u32,
    height: u32,
    texels: Vec<[u8; 8]>,
}

/// What the coast's map says at a point: the bed's depth and the signed shore distance (metres, positive in the
/// water), and each one's rise per metre along world X and Z.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ShoreInfo {
    pub depth: f32,
    pub shore: f32,
    pub depth_gradient: Vec2,
    pub gradient: Vec2,
}

impl ShoreMap {
    /// The map of `texels` from `origin` (x, z) at `texel` metres, or `None` if they aren't `width × height` of
    /// at least one, or the texel isn't a length.
    #[must_use]
    pub fn new(
        origin: [f32; 2],
        texel: f32,
        (width, height): (u32, u32),
        texels: Vec<[u8; 8]>,
    ) -> Option<Self> {
        let whole = width >= 1 && height >= 1 && texels.len() as u64 == u64::from(width) * u64::from(height);
        let placement = checked_info_placement(origin, texel, width, height)?;
        whole.then_some(Self { origin, texel, placement, width, height, texels })
    }

    /// Its first texel's corner, `(x, z)`, metres.
    #[must_use]
    pub fn origin(&self) -> [f32; 2] {
        self.origin
    }

    /// A texel's side, metres.
    #[must_use]
    pub fn texel(&self) -> f32 {
        self.texel
    }

    /// Its texels across and along.
    #[must_use]
    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    #[must_use]
    pub fn texels(&self) -> &[[u8; 8]] {
        &self.texels
    }

    /// The map at `ground` (world X and Z): four texels about it, summed bilinearly, the clamp's edge texels in the
    /// last half texel of its sides; outside them, its nearest edge texel, flat (`waves.wgsl`'s `shore_info`).
    /// The cook rings the band with land on its landward side and open sea elsewhere, so past the band the sea
    /// rests under the land and is open everywhere else. The water's pixels read their depth and shore distance as
    /// open sea outside it on every side (`water.wgsl`'s `water_info_at`), so the sea past the land's far edge, where
    /// no ground covers it, is drawn, though still and flat: its slope and crest foam read this map, as the grid does.
    #[must_use]
    pub fn at(&self, ground: Vec2) -> ShoreInfo {
        let size = Vec2::new(self.width as f32, self.height as f32);
        let [x, z, across, along] = self.placement;
        let uv = (ground - Vec2::new(x, z)) * Vec2::new(across, along);
        let texel = |i: f32, j: f32| self.texels[(j as u32 * self.width + i as u32) as usize];
        // On land the texture's depth is the ground's height over the sea, negative: no depth to the breakers.
        let read = |[a, b, c, d, ..]: [u8; 8]| {
            let channel = |low, high| half::f16::from_le_bytes([low, high]).to_f32();
            (channel(a, b).max(0.0), channel(c, d))
        };
        if uv.x < 0.0 || uv.y < 0.0 || uv.x > 1.0 || uv.y > 1.0 {
            let edge = (uv * size).floor().clamp(Vec2::ZERO, size - 1.0);
            let (depth, shore) = read(texel(edge.x, edge.y));
            return ShoreInfo { depth, shore, depth_gradient: Vec2::ZERO, gradient: Vec2::ZERO };
        }
        let at = uv * size - 0.5;
        let base = at.floor();
        let f = at - base;
        let low = base.clamp(Vec2::ZERO, size - 1.0);
        let high = (base + 1.0).clamp(Vec2::ZERO, size - 1.0);
        let (d00, s00) = read(texel(low.x, low.y));
        let (d10, s10) = read(texel(high.x, low.y));
        let (d01, s01) = read(texel(low.x, high.y));
        let (d11, s11) = read(texel(high.x, high.y));
        let per_metre = size * Vec2::new(across, along);
        let gradient = |v00: f32, v10: f32, v01: f32, v11: f32| {
            Vec2::new(
                lerp(v10 - v00, v11 - v01, f.y) * per_metre.x,
                lerp(v01 - v00, v11 - v10, f.x) * per_metre.y,
            )
        };
        ShoreInfo {
            depth: lerp(lerp(d00, d10, f.x), lerp(d01, d11, f.x), f.y),
            shore: lerp(lerp(s00, s10, f.x), lerp(s01, s11, f.x), f.y),
            depth_gradient: gradient(d00, d10, d01, d11),
            gradient: gradient(s00, s10, s01, s11),
        }
    }
}

/// `a` to `b` by `t`, as `waves.wgsl`'s `shore_lerp` writes it.
fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// 0 below `edge0`, 1 above `edge1`, eased between (`waves.wgsl`'s `shore_ease`).
fn ease(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The breakers at a frame (the [`water`](super) module's docs say how they run at the coast): the amplitude
/// offshore, metres, and the period as whole cycles in [`WAVE_PERIOD`], the sea's largest wave's at the frame's
/// share. What the renderer uploads in its sea's `WaterBody::shape.zw`. Zero is no train: a calm sea.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ShoreTrain {
    pub amplitude: f32,
    pub cycles: f32,
}

/// One breaker at a rest point: its heading (to the land), height and reach across, metres, its phase, radians,
/// and its share of the sea there (the envelope); for its slope, its height times its phase's rise per metre
/// (`A ∇θ`, its peak slope) and its height's own rise per metre as it shoals (`∇A`), and its share of a fold
/// along its heading (`Q A ∇θ · heading`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Breaker {
    pub heading: Vec2,
    pub amplitude: f32,
    pub reach: f32,
    pub phase: f32,
    pub envelope: f32,
    pub peak: Vec2,
    pub growth: Vec2,
    pub fold: f32,
}

impl SeaState {
    /// The breakers this sea sends to its coast: its largest wave's amplitude at this share (the first of them on
    /// a tie) and its period, from every wave of the storm's set, whatever a tier sums. None at a share of 0.
    #[must_use]
    pub fn shore(&self) -> ShoreTrain {
        let share = if self.share.is_finite() { self.share.clamp(0.0, 1.0) } else { 0.0 };
        let count = self.storm.wave_count();
        let mut largest: Option<usize> = None;
        for index in 0..count {
            if largest.is_none_or(|best| self.storm.shape[index][0] > self.storm.shape[best][0]) {
                largest = Some(index);
            }
        }
        match largest {
            Some(index) if share > 0.0 => ShoreTrain {
                amplitude: self.storm.shape[index][0] * share,
                cycles: self.storm.travel[index][3],
            },
            _ => ShoreTrain::default(),
        }
    }
}

impl ShoreTrain {
    /// Where in its period the train stands at the waterline at `time` (the shaders' clock), 0 to 1.
    fn cycle(&self, time: f32) -> f32 {
        fract(self.cycles * (time / WAVE_PERIOD))
    }

    /// The breaker at a rest point whose map reads `info`, at `time` (`waves.wgsl`'s `shore_breaker`). Its phase
    /// is the time left to the shore, `2 s / √(g d)`; its slope reads that time's change across the ground with
    /// the depth's, so the drawn normal follows the moved surface wherever the bed isn't a plane.
    #[must_use]
    pub fn breaker(&self, info: &ShoreInfo, time: f32) -> Breaker {
        // Landward of the shore line no depth, whatever the bilinear read of the wet texel beside it leaves (M6 H8a's
        // true shoreline puts the line between texels).
        let depth = if info.shore > 0.0 { info.depth } else { 0.0 };
        let bed = depth.max(SHORE_SHALLOWEST);
        let along = info.gradient.length();
        // Where the shore's distance doesn't change (its ring, past the band, a plateau far inland) there is no
        // heading and no breaker; but under the land past the swash's reach the sea's waves give way all the same,
        // so the sea rests under the sand however flat the beach.
        let dry = ease(0.5 * SWASH_LANDWARD, SWASH_LANDWARD, -info.shore);
        let envelope = (1.0 - ease(0.5 * SHORE_DEPTH, SHORE_DEPTH, depth))
            * (1.0 - ease(SHORE_FAR - SHORE_FAR_FADE, SHORE_FAR, info.shore))
            * (2.0 * along).clamp(0.0, 1.0).max(dry);
        let heading = -info.gradient / along.max(1e-4);
        let deepens = if depth > SHORE_SHALLOWEST { info.depth_gradient } else { Vec2::ZERO };
        let shoaled = self.amplitude * (SHORE_DEPTH / bed).sqrt().sqrt();
        let broken = BREAK_RATIO * depth;
        let (amplitude, growth) = if shoaled < broken {
            (envelope * shoaled, deepens * (-0.25 * envelope * shoaled / bed))
        } else {
            (envelope * broken, deepens * (envelope * BREAK_RATIO))
        };
        let steepness = SHORE_STEEPNESS
            + (1.0 - SHORE_STEEPNESS) * (2.0 * shoaled / broken.max(1e-4) - 1.0).clamp(0.0, 1.0);
        let speed = (GRAVITY * bed).sqrt();
        let rate = self.cycles / WAVE_PERIOD;
        let out = info.shore.max(0.0);
        let travel = 2.0 * out / speed;
        let phase = TAU * fract(-(self.cycle(time) + travel * rate));
        // The time to the shore's change across the ground: the distance's, and the speed's with the depth.
        let leaves = if info.shore > 0.0 { info.gradient } else { Vec2::ZERO };
        let travel_gradient = leaves * (2.0 / speed) - deepens * (out * GRAVITY / (speed * speed * speed));
        let peak = travel_gradient * (-TAU * rate * amplitude);
        Breaker {
            heading,
            amplitude,
            reach: steepness * amplitude,
            phase,
            envelope,
            peak,
            growth,
            fold: steepness * peak.dot(heading),
        }
    }

    /// How far up its run the swash stands at `time`, 0 to 1: rising from a breaker's crest at the waterline over
    /// [`SWASH_RISE`] of the period, and back over the rest (`waves.wgsl`'s `shore_rise`). A pure function of the
    /// time and the period.
    #[must_use]
    pub fn rise(&self, time: f32) -> f32 {
        let f = fract(self.cycle(time) + 0.25);
        ease(0.0, SWASH_RISE, f) - ease(SWASH_RISE, 1.0, f)
    }

    /// How far the swash lifts the sea's surface at a rest point whose map reads `info`, at `time`, metres
    /// (`waves.wgsl`'s `shore_lift`): the waterline's band, by [`RUN_UP`] of the amplitude, as it rises.
    #[must_use]
    pub fn lift(&self, info: &ShoreInfo, time: f32) -> f32 {
        let band = (1.0 - ease(0.0, SWASH_SEAWARD, info.shore))
            * (1.0 - ease(0.5 * SWASH_LANDWARD, SWASH_LANDWARD, -info.shore))
            * (1.0 - ease(0.5 * SWASH_DEPTH, SWASH_DEPTH, info.depth));
        self.amplitude * RUN_UP * self.rise(time) * band
    }

    /// The most the train raises the sea anywhere, metres: its amplitude shoaled to the break (a fourth root of
    /// [`SHORE_DEPTH`] over [`SHORE_SHALLOWEST`]) and the swash's run.
    #[must_use]
    pub fn max_rise(&self) -> f32 {
        self.amplitude * ((SHORE_DEPTH / SHORE_SHALLOWEST).sqrt().sqrt() + RUN_UP)
    }
}

impl ResolvedWaves {
    /// [`Self::displacement`] at a coast: the sea's waves where its map says open water, byte for byte; nearer the
    /// shore, giving way to the train's breaker by its envelope, and lifted by the swash (`waves.wgsl`'s
    /// `shore_moved`).
    #[must_use]
    pub fn displacement_at_coast(&self, coast: (&ShoreMap, ShoreTrain), rest: Vec2, time: f32) -> Vec3 {
        let (map, train) = coast;
        let info = map.at(rest);
        let breaker = train.breaker(&info, time);
        let lift = train.lift(&info, time);
        let swell = self.displacement(rest, time);
        if breaker.envelope == 0.0 && lift == 0.0 {
            return swell;
        }
        let (sin, cos) = breaker.phase.sin_cos();
        swell * (1.0 - breaker.envelope)
            + Vec3::new(
                breaker.heading.x * breaker.reach * cos,
                breaker.amplitude * sin + lift,
                breaker.heading.y * breaker.reach * cos,
            )
    }

    /// The move's Jacobian at a coast (symmetric: xx, xz, zz): the sea's waves' by their share, and the breaker's
    /// along its heading. The envelope's and the swash's own change across the ground are left out: the height's
    /// steps halve where that misses.
    fn coast_jacobian(&self, coast: (&ShoreMap, ShoreTrain), rest: Vec2, time: f32) -> [f32; 3] {
        let (map, train) = coast;
        let breaker = train.breaker(&map.at(rest), time);
        let (_, swell) = self.gradient(rest, time);
        if breaker.envelope == 0.0 {
            return swell;
        }
        let keep = 1.0 - breaker.envelope;
        let fold = breaker.fold * breaker.phase.sin();
        let heading = breaker.heading;
        [
            1.0 - keep * (1.0 - swell[0]) - fold * heading.x * heading.x,
            keep * swell[1] - fold * heading.x * heading.y,
            1.0 - keep * (1.0 - swell[2]) - fold * heading.y * heading.y,
        ]
    }

    /// [`Self::slope`] at a coast: the sea's waves' by their share, and the breaker's through its own fold
    /// (`waves.wgsl`'s `shore_slope`). The swash's lift is too gentle across to bend the light.
    #[must_use]
    pub fn slope_at_coast(&self, coast: (&ShoreMap, ShoreTrain), rest: Vec2, time: f32) -> Vec2 {
        let (map, train) = coast;
        let breaker = train.breaker(&map.at(rest), time);
        let swell = self.slope(rest, time);
        if breaker.envelope == 0.0 {
            return swell;
        }
        let (sin, cos) = breaker.phase.sin_cos();
        let rise = (breaker.peak * cos + breaker.growth * sin) / (1.0 - breaker.fold * sin).max(FOLD_FLOOR);
        swell * (1.0 - breaker.envelope) + rise
    }

    /// [`Self::height`] at a coast: the height of the rest point that [`Self::displacement_at_coast`] moves over
    /// `ground`, by the same damped Newton steps.
    #[must_use]
    pub fn height_at_coast(&self, coast: (&ShoreMap, ShoreTrain), ground: Vec2, time: f32) -> f32 {
        if self.wave_count() == 0 && coast.1.amplitude == 0.0 {
            return 0.0;
        }
        self.displacement_at_coast(coast, self.rest_under_coast(coast, ground, time), time).y
    }

    /// [`Self::surface`] at a coast (M6 H5's floaters): from one search for the rest point that moves over `ground`,
    /// what [`Self::height_at_coast`] answers, and [`Self::slope_at_coast`] at that rest point.
    #[must_use]
    pub fn surface_at_coast(&self, coast: (&ShoreMap, ShoreTrain), ground: Vec2, time: f32) -> (f32, Vec2) {
        if self.wave_count() == 0 && coast.1.amplitude == 0.0 {
            return (0.0, self.slope_at_coast(coast, ground, time));
        }
        let rest = self.rest_under_coast(coast, ground, time);
        (self.displacement_at_coast(coast, rest, time).y, self.slope_at_coast(coast, rest, time))
    }

    /// The rest point that [`Self::displacement_at_coast`] moves over `ground` at `time`, by the open sea's damped
    /// Newton steps on the coast's Jacobian.
    fn rest_under_coast(&self, coast: (&ShoreMap, ShoreTrain), ground: Vec2, time: f32) -> Vec2 {
        let miss_from = |rest: Vec2| {
            let moved = self.displacement_at_coast(coast, rest, time);
            rest + Vec2::new(moved.x, moved.z) - ground
        };
        let mut rest = ground;
        let mut miss = miss_from(rest);
        for _ in 0..HEIGHT_STEPS {
            let mut step = solve(self.coast_jacobian(coast, rest, time), miss);
            let mut next = (rest - step, miss_from(rest - step));
            for _ in 0..HEIGHT_HALVINGS {
                if next.1.length_squared() < miss.length_squared() {
                    break;
                }
                step *= 0.5;
                next = (rest - step, miss_from(rest - step));
            }
            (rest, miss) = next;
        }
        rest
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::water::{MAX_WAVES, Wave, WaveSet};

    /// A storm's swell coming in from the east: its largest 0.3 m and 48 m long.
    fn swell() -> ResolvedWaves {
        let wave = |direction, wavelength, amplitude| Wave {
            direction,
            wavelength,
            amplitude,
            steepness: 0.6,
            speed: None,
        };
        WaveSet::new(
            &[wave([-1.0, 0.2], 48.0, 0.3), wave([-1.0, -0.5], 36.0, 0.22), wave([-0.6, 1.0], 29.0, 0.14)],
            &[],
        )
        .expect("valid")
        .resolve()
    }

    /// A plane beach running north and south, falling 1 in 8 to the east from its waterline at x = 0, at 2 m
    /// texels from x = −40 to +72 and z = −16 to +16, its ring of texels land beside the sand and open sea
    /// elsewhere; as the cook makes it.
    fn beach() -> ShoreMap {
        let (texel, width, height) = (2.0_f32, 56_u32, 16_u32);
        let origin = [-40.0, -16.0];
        let mut texels = Vec::new();
        for j in 0..height {
            for i in 0..width {
                let x = origin[0] + (i as f32 + 0.5) * texel;
                let ring = i == 0 || j == 0 || i == width - 1 || j == height - 1;
                let (depth, shore) = match (ring, x < 0.0) {
                    (true, true) => (0.0, -32.0),
                    (true, false) => (32.0, 32.0),
                    (false, _) => (x / 8.0, x.clamp(-32.0, 32.0)),
                };
                let [a, b] = half::f16::from_f32(depth).to_le_bytes();
                let [c, d] = half::f16::from_f32(shore).to_le_bytes();
                texels.push([a, b, c, d, 0, 0, 0, 0]);
            }
        }
        ShoreMap::new(origin, texel, (width, height), texels).expect("whole")
    }

    fn storm(share: f32) -> (ResolvedWaves, ShoreTrain) {
        let state = SeaState { storm: swell(), share };
        (state.waves(MAX_WAVES), state.shore())
    }

    #[test]
    fn shoreline_coordinates_must_be_representable() {
        for (x, texel) in
            [(f32::NAN, 1.0), (f32::INFINITY, 1.0), (0.0, 0.0), (0.0, f32::from_bits(1)), (0.0, f32::MAX)]
        {
            assert!(ShoreMap::new([x, 0.0], texel, (2, 1), vec![[0; 8]; 2]).is_none());
        }
        let map = ShoreMap::new([1.0, 2.0], 2.0, (2, 1), vec![[0; 8]; 2]).unwrap();
        assert_eq!(map.placement, [1.0, 2.0, 0.25, 0.5]);
    }

    /// The map reads as the bilinear sum of its texels, its gradient the shore's rise across the plane beach.
    #[test]
    fn the_map_reads_the_beach_bilinearly() {
        let map = beach();
        let at = map.at(Vec2::new(5.0, 3.0));
        assert!((at.shore - 5.0).abs() < 0.13, "{at:?}");
        assert!((at.depth - 5.0 / 8.0).abs() < 0.06, "{at:?}");
        assert!((at.gradient - Vec2::X).length() < 1e-5, "{at:?}");
        let land = map.at(Vec2::new(-20.0, 0.0));
        assert!(land.shore < -19.0 && land.depth == 0.0, "{land:?}");
        // In the last half texel the clamp reads the ring: land inland, open sea offshore.
        let ring = map.at(Vec2::new(-39.5, 0.0));
        assert_eq!((ring.depth, ring.shore, ring.gradient.x), (0.0, -32.0, 0.0), "{ring:?}");
        let edge = map.at(Vec2::new(71.5, 0.0));
        assert_eq!((edge.depth, edge.shore, edge.gradient.x), (32.0, 32.0, 0.0), "{edge:?}");
        // Outside the band it reads its nearest edge texel, flat: land on its landward side, open sea elsewhere,
        // with no shore between them carried out to the horizon.
        let (land, open) = ((0.0, -32.0), (32.0, 32.0));
        for (outside, (depth, shore)) in [
            ((-40.5, 0.0), land),
            ((-500.0, 0.0), land),
            ((-30.0, 17.0), land),
            ((-5.0, -16.5), land),
            ((500.0, 900.0), open),
            ((5.0, -16.5), open),
            ((72.5, 3.0), open),
        ] {
            let read = map.at(Vec2::from(outside));
            assert_eq!(
                (read.depth, read.shore, read.depth_gradient, read.gradient),
                (depth, shore, Vec2::ZERO, Vec2::ZERO),
                "{outside:?}"
            );
        }
        assert!(ShoreMap::new([0.0; 2], 1.0, (2, 2), vec![[0; 8]; 3]).is_none());
    }

    /// Under the land past the swash's reach the sea's waves give way however flat the shore's distance is there:
    /// in the band's landward ring and past it the sea rests at a storm, so no swell stands through a flat beach,
    /// while past its seaward side the sea is open water's, byte for byte.
    #[test]
    fn the_sea_rests_under_the_land_past_its_band() {
        let map = beach();
        let (waves, train) = storm(1.0);
        for time in [0.0, 1.3, 7.9] {
            for rest in [(-39.5, 0.0), (-45.0, 3.0), (-300.0, -10.0), (-30.0, 20.0)] {
                let rest = Vec2::from(rest);
                assert_eq!(waves.displacement_at_coast((&map, train), rest, time), Vec3::ZERO, "{rest}");
                assert_eq!(waves.slope_at_coast((&map, train), rest, time), Vec2::ZERO, "{rest}");
            }
            for rest in [(80.0, 0.0), (20.0, 40.0), (500.0, -300.0)] {
                let rest = Vec2::from(rest);
                assert_eq!(
                    waves.displacement_at_coast((&map, train), rest, time),
                    waves.displacement(rest, time)
                );
            }
        }
    }

    /// The train is the sea's largest wave at the share, and none when calm.
    #[test]
    fn the_train_is_the_largest_waves_at_the_share() {
        let (_, train) = storm(0.5);
        assert!((train.amplitude - 0.15).abs() < 1e-6);
        assert_eq!(train.cycles, swell().travel[0][3]);
        assert_eq!(storm(0.0).1, ShoreTrain::default());
    }

    /// The breakers shoal and steepen as the bed rises, break at the break ratio's depth and die at the waterline;
    /// past the shallows and the reach, none.
    #[test]
    fn breakers_shoal_steepen_and_die_at_the_waterline() {
        let (_, train) = storm(1.0);
        let map = beach();
        let breaker = |x: f32| train.breaker(&map.at(Vec2::new(x, 1.0)), 7.0);
        let (outer, middle, surf, line) = (breaker(28.0), breaker(18.0), breaker(4.0), breaker(-1.0));
        assert!(outer.envelope > 0.0 && outer.envelope < 1.0, "{outer:?}");
        assert!(middle.amplitude > outer.amplitude, "shoaling: {middle:?} over {outer:?}");
        assert!(middle.reach / middle.amplitude < 1.0 && surf.reach == surf.amplitude, "steepening to 1");
        assert!((surf.amplitude - BREAK_RATIO * map.at(Vec2::new(4.0, 1.0)).depth).abs() < 1e-5);
        assert_eq!(line.amplitude, 0.0, "nothing on the land");
        assert!((middle.heading - Vec2::NEG_X).length() < 1e-5, "it runs in to the land");
        for x in [40.0, 70.0, 300.0] {
            assert_eq!(breaker(x).envelope, 0.0, "{x}");
        }
    }

    /// The swash's rise is a pure function of the time: the same a period on and at the same time, rising from 0
    /// as a crest reaches the waterline to 1 at `SWASH_RISE` of the period, and back.
    #[test]
    fn the_swash_rises_and_falls_by_the_period_alone() {
        let (_, train) = storm(1.0);
        let period = WAVE_PERIOD / train.cycles;
        let crest = 0.75 * period;
        assert!(train.rise(crest).abs() < 1e-3, "a crest at the waterline: {}", train.rise(crest));
        assert!((train.rise(crest + SWASH_RISE * period) - 1.0).abs() < 1e-3);
        for time in [0.0, 3.3, 17.9, 1234.5] {
            assert_eq!(train.rise(time), train.rise(time), "the same time");
            assert!((train.rise(time) - train.rise(time + period)).abs() < 1e-3, "a period on: {time}");
            assert!((0.0..=1.0).contains(&train.rise(time)));
        }
        let calm = ShoreTrain::default();
        let map = beach();
        assert_eq!(calm.lift(&map.at(Vec2::new(0.5, 0.0)), 9.0), 0.0, "a calm sea runs up nothing");
        let lift = train.lift(&map.at(Vec2::new(-1.0, 0.0)), crest + SWASH_RISE * period);
        assert!((lift - RUN_UP * train.amplitude).abs() < 0.05, "the sheet on the sand: {lift}");
    }

    /// Where the map says open water the sum is the open sea's, byte for byte; at the coast it moves.
    #[test]
    fn open_water_sums_the_seas_waves_byte_for_byte() {
        let (waves, train) = storm(1.0);
        let map = beach();
        for time in [0.0, 41.37, 3599.9] {
            for rest in [Vec2::new(60.0, 3.0), Vec2::new(300.0, -40.0), Vec2::new(900.0, 1200.0)] {
                let coast = waves.displacement_at_coast((&map, train), rest, time);
                assert_eq!(
                    coast.to_array().map(f32::to_bits),
                    waves.displacement(rest, time).to_array().map(f32::to_bits)
                );
                assert_eq!(waves.height_at_coast((&map, train), rest, time), waves.height(rest, time));
            }
            let surf = Vec2::new(6.0, 0.0);
            assert_ne!(
                waves.displacement_at_coast((&map, train), surf, time),
                waves.displacement(surf, time)
            );
        }
    }

    /// The height a point of the world reads at the coast is the height of the rest point that moved there,
    /// across the break and the swash.
    #[test]
    fn the_height_at_the_coast_is_the_moved_surfaces() {
        let (waves, train) = storm(1.0);
        let map = beach();
        let mut worst = 0.0_f32;
        for time in [0.0, 7.3, 1801.25] {
            for step in 0..120 {
                let rest = Vec2::new(-8.0 + 0.37 * step as f32, 2.0 - 0.05 * step as f32);
                let moved = waves.displacement_at_coast((&map, train), rest, time);
                let ground = rest + Vec2::new(moved.x, moved.z);
                let height = waves.height_at_coast((&map, train), ground, time);
                worst = worst.max((height - moved.y).abs());
            }
        }
        assert!(worst < 1e-3, "{worst} m at worst");
    }

    /// A surface sample at the coast (M6 H5) is the height's answer to the bit, and the slope at the rest point that
    /// moved there, across the open sea, the break and the swash.
    #[test]
    fn a_surface_sample_at_the_coast_is_the_heights_answer_and_the_slope_there() {
        let (waves, train) = storm(1.0);
        let map = beach();
        for time in [0.0, 7.3, 1801.25] {
            for step in 0..60 {
                let ground = Vec2::new(-30.0 + 1.1 * step as f32, 3.0 - 0.1 * step as f32);
                let (height, slope) = waves.surface_at_coast((&map, train), ground, time);
                assert_eq!(height.to_bits(), waves.height_at_coast((&map, train), ground, time).to_bits());
                let rest = waves.rest_under_coast((&map, train), ground, time);
                assert_eq!(slope, waves.slope_at_coast((&map, train), rest, time), "{ground} at {time}");
            }
        }
        let calm = ResolvedWaves::default();
        let still = ShoreTrain { amplitude: 0.0, ..train };
        let ground = Vec2::new(10.0, 0.0);
        assert_eq!(calm.surface_at_coast((&map, still), ground, 2.0).0, 0.0);
    }

    /// The slope at the coast is the moved surface's rise per metre, as its finite differences give it, out in the
    /// surf, where the envelope is whole: within what the steepening reach adds across the step, which the fold
    /// along the heading leaves out.
    #[test]
    fn the_slope_at_the_coast_follows_the_breaker() {
        let (_, train) = storm(1.0);
        let map = beach();
        let calm = ResolvedWaves::default();
        for time in [2.0, 3.1, 5.5] {
            let rest = Vec2::new(14.0, 0.5);
            let slope = calm.slope_at_coast((&map, train), rest, time);
            let h = 1e-2;
            let moved = |offset: Vec2| calm.displacement_at_coast((&map, train), rest + offset, time);
            let (east, west) = (moved(Vec2::X * h), moved(-Vec2::X * h));
            let wanted = (east.y - west.y) / (2.0 * h + east.x - west.x);
            assert!((slope.x - wanted).abs() < 5e-3, "{time}: {slope} against {wanted}");
            assert!(slope.y.abs() < 1e-6, "{slope}");
        }
    }
}
