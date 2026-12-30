//! The footprints' pool (M6 V7): a print where each foot lands on ground that takes one, held for the frame's
//! stamps ([`FramePacket::stamps`](sapphire_render::FramePacket)), which the renderer lays over the ground it drew.
//! Presentation alone: it reads where feet landed and what the weather lets fall, never the simulation, and draws
//! no random number, so a replay is the same bytes with it on or off.
//!
//! - **What lays one:** a [`Footfall`], a foot on a kind of ground whose row has a [`Print`] (M6 A6's surfaces), as
//!   a fight's footsteps find it ([`Scene::offer_footfall`](super::Scene::offer_footfall), which the game hands its
//!   contacts to), or the zone walk's character, which no graph poses: a step every [`STRIDE`] it covers, feet in
//!   turn either side of its line, each on the zone's terrain as its field stands it, on the kind its layer there
//!   names (M6 W13b's `GroundLayers`, as a fight's footsteps hear it; [`walk_footfalls`]). Ground with no print
//!   lays nothing, nor does a step on a bridge, whose kind the walk doesn't know.
//! - **Which are kept:** a frame's footfalls within [`REACH`] of the camera, nearest first, at most the pool's cap
//!   (`QualityTier::footprints`, 64, 48, 32 and 16); a print laid on a full pool replaces the oldest.
//! - **How it goes:** a print starts as deep as it reads (1) and loses `1 / lifetime` of that a second, and its
//!   [`Refill`]'s share of the falling weather over [`REFILL_SECONDS`] a second besides: snow by the snowfall's
//!   density, so a blizzard closes a trail in seconds, sand by blown dust's, wetness by rain's; none under the
//!   shelter's roof. Each loss is linear in the time stepped, so a minute in one step and in sixty land together.
//!   A print that reaches 0 is gone: counted refilled if what fell was filling it then.
//!
//! The pool allocates only as it first grows to its cap and as a frame lists more footfalls than any before.

use std::collections::VecDeque;

use sapphire_look::{StampShape, VfxStamp};
use sapphire_math::{Quat, Vec3};
use sapphire_render::ShelterMap;
use sapphire_world::weather::{Precipitation, PrecipitationKind, Temperature};
use sapphire_zone::{GroundKind, Print, Refill};

/// How far from the camera a foot may land and print, in metres.
pub const REACH: f32 = 48.0;
/// Seconds for the heaviest fall (density 1) to fill a fresh print back in, on its own.
pub const REFILL_SECONDS: f32 = 12.0;
/// How far the zone walk's character goes between its steps, in metres: a run's (it walks at the arena's run speed).
pub const STRIDE: f32 = 1.0;
/// How far either side of its line the zone walk's character puts each foot, in metres.
pub const STANCE: f32 = 0.11;
/// How far over the terrain the zone walk's line runs before it's on something else, a bridge or a floor, in metres.
const BRIDGE: f32 = 1.5;
/// The step either side of a foot the terrain's normal there is read across, in metres.
const NORMAL_STEP: f32 = 0.25;

/// A foot landing on ground that takes a print: where, which way it pointed, the ground's normal there, and the
/// ground's [`Print`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Footfall {
    /// On the ground where the foot planted.
    pub at: Vec3,
    /// The way the foot points across the ground, as an actor's yaw: radians, +Z at 0, turning toward +X.
    pub yaw: f32,
    /// The ground's normal at [`Self::at`], out of it.
    pub normal: Vec3,
    /// Terrain and mesh ground take different snow cover at the same slope.
    pub terrain: bool,
    pub print: Print,
}

impl Footfall {
    /// A foot landing on `ground` at `at`, pointing `yaw`, where its normal is `normal`: none on ground no row
    /// names, or on a kind with no print.
    #[must_use]
    pub fn on(ground: Option<&GroundKind>, at: Vec3, yaw: f32, normal: Vec3) -> Option<Self> {
        let ground = ground?;
        Some(Self { at, yaw, normal, terrain: ground.terrain, print: ground.print? })
    }
}

/// What fills prints back in this frame: the falling weather's densities for each [`Refill`], each 0 to 1.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Fills {
    /// Snow below freezing.
    pub snow: f32,
    /// Blown dust.
    pub sand: f32,
    /// Rain, hail, and snow above freezing.
    pub wetness: f32,
}

impl Fills {
    /// What `layers` let fall at `temperature` (none known is cold enough to snow), each held to 1: snow above
    /// freezing falls as sleet, which wets.
    #[must_use]
    pub fn of(layers: &[Option<Precipitation>], temperature: Option<Temperature>) -> Self {
        let sleet = matches!(temperature, Some(Temperature::Warm | Temperature::Mild));
        let mut fills = Self::default();
        for layer in layers.iter().flatten() {
            let density = if layer.density > 0.0 { layer.density } else { 0.0 };
            match layer.kind {
                PrecipitationKind::Rain | PrecipitationKind::Hail => fills.wetness += density,
                PrecipitationKind::Snow if sleet => fills.wetness += density,
                PrecipitationKind::Snow => fills.snow += density,
                PrecipitationKind::Dust => fills.sand += density,
            }
        }
        Self { snow: fills.snow.min(1.0), sand: fills.sand.min(1.0), wetness: fills.wetness.min(1.0) }
    }

    /// How much of what falls fills `refill`'s prints, 0 to 1.
    fn of_refill(self, refill: Refill) -> f32 {
        match refill {
            Refill::Lifetime => 0.0,
            Refill::Snow => self.snow,
            Refill::Sand => self.sand,
            Refill::Wetness => self.wetness,
        }
    }
}

/// What the pool's last frame came to: the prints it holds, and those it laid and saw filled back in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FootprintStats {
    /// Prints held: each a stamp the frame drew where the zone may print (`Scene::may_print`); elsewhere the pool
    /// still steps them while the frame lists none.
    pub live: u32,
    /// Prints laid.
    pub laid: u32,
    /// Prints gone while what fell was filling them, rather than faded by their lifetimes alone.
    pub refilled: u32,
}

/// A print the pool holds.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Held {
    footfall: Footfall,
    /// How deep it still reads, above 0 to 1.
    depth: f32,
}

/// The footprints' pool: see the [module docs](self).
#[derive(Debug)]
pub struct Footprints {
    /// Oldest first.
    held: VecDeque<Held>,
    cap: usize,
    /// The footfalls offered since the last frame.
    offered: Vec<Footfall>,
    /// The last frame's clock, in seconds: `None` before the first.
    seconds: Option<f64>,
    stats: FootprintStats,
    on: bool,
}

impl Default for Footprints {
    /// On, holding Desktop-High's 64.
    fn default() -> Self {
        Self {
            held: VecDeque::new(),
            cap: 64,
            offered: Vec::new(),
            seconds: None,
            stats: FootprintStats::default(),
            on: true,
        }
    }
}

impl Footprints {
    /// Holds at most `cap` prints from the next frame on (the tier's `footprints`): fewer than it holds lets the
    /// oldest go.
    pub fn set_cap(&mut self, cap: usize) {
        self.cap = cap;
        let over = self.held.len().saturating_sub(cap);
        self.held.drain(..over);
    }

    /// Lays prints (on, the default), or none: off lets every print go and refuses what's offered, so a frame lists
    /// no stamp (`--footprints off`).
    pub fn set_on(&mut self, on: bool) {
        self.on = on;
        if !on {
            self.held.clear();
            self.offered.clear();
        }
    }

    /// Whether it lays prints.
    #[must_use]
    pub fn on(&self) -> bool {
        self.on
    }

    /// Offers `footfall` to the next frame, which keeps it if it's among the nearest within reach.
    pub fn offer(&mut self, footfall: Footfall) {
        if self.on {
            self.offered.push(footfall);
        }
    }

    /// What it came to.
    #[must_use]
    pub fn stats(&self) -> FootprintStats {
        self.stats
    }

    /// Lets every print go, and what was offered, for a stage starting over. The counts go on.
    pub fn clear(&mut self) {
        self.held.clear();
        self.offered.clear();
        self.seconds = None;
    }

    /// Steps the pool to the frame's clock `seconds` with `fills` falling, none under `shelter`'s roof, lays what was
    /// offered within [`REACH`] of `eye`, nearest first, and lists what it holds in `stamps`. A clock that steps
    /// back steps nothing.
    pub fn frame(
        &mut self,
        seconds: f64,
        eye: Vec3,
        fills: Fills,
        shelter: Option<&ShelterMap>,
        stamps: &mut Vec<VfxStamp>,
    ) {
        let elapsed = self.seconds.map_or(0.0, |last| (seconds - last).max(0.0)) as f32;
        self.seconds = Some(seconds);
        self.stats = FootprintStats::default();
        self.age(elapsed, fills, shelter);
        self.lay(eye);
        self.stats.live = self.held.len() as u32;
        stamps.extend(self.held.iter().map(|held| stamp(&held.footfall, held.depth)));
    }

    /// Each print `elapsed` seconds older, `fills` filling it unless a roof stands over it.
    fn age(&mut self, elapsed: f32, fills: Fills, shelter: Option<&ShelterMap>) {
        if elapsed <= 0.0 {
            return;
        }
        let mut refilled = 0;
        self.held.retain_mut(|held| {
            let Footfall { at, print, .. } = held.footfall;
            let roofed = shelter.and_then(|map| map.height_at(at.x, at.z)).is_some_and(|roof| roof > at.y);
            let falling = if roofed { 0.0 } else { fills.of_refill(print.refill) };
            let filled = elapsed * falling / REFILL_SECONDS;
            held.depth -= elapsed / print.lifetime + filled;
            if held.depth > 0.0 {
                return true;
            }
            refilled += u32::from(filled > 0.0);
            false
        });
        self.stats.refilled += refilled;
    }

    /// Lays the offered footfalls within reach of `eye`, nearest first, at most the cap of them, the oldest
    /// replaced on a full pool.
    fn lay(&mut self, eye: Vec3) {
        let reach = REACH * REACH;
        self.offered.retain(|footfall| footfall.at.distance_squared(eye) <= reach);
        // Stable, so footfalls as near land in the order they were offered.
        self.offered.sort_by(|a, b| a.at.distance_squared(eye).total_cmp(&b.at.distance_squared(eye)));
        self.offered.truncate(self.cap);
        for footfall in self.offered.drain(..) {
            if self.held.len() >= self.cap {
                self.held.pop_front();
            }
            self.held.push_back(Held { footfall, depth: 1.0 });
            self.stats.laid += 1;
        }
    }
}

/// `footfall`'s print, `depth` deep, as the renderer draws it.
fn stamp(footfall: &Footfall, depth: f32) -> VfxStamp {
    let shape = StampShape::of(footfall.print.shape);
    let facing = Quat::from_rotation_y(footfall.yaw);
    let normal = footfall.normal.normalize_or(Vec3::Y);
    let tilt = Quat::from_rotation_arc(Vec3::Y, if normal.y > 0.0 { normal } else { Vec3::Y });
    VfxStamp {
        position: footfall.at,
        terrain: footfall.terrain,
        rotation: (tilt * facing).normalize(),
        size: shape.size(),
        shape: shape.layer(),
        shade: Vec3::from(footfall.print.shade),
        depth,
    }
}

/// The footfalls of a walk along `points`: a step every [`STRIDE`] from the first point, feet in turn either side of
/// its line, each with how far along the walk it lies and the print `print_at` says the ground where it lands
/// takes, none where it takes none (W13c's layers name a kind a layer, so a walk crosses kinds). On the ground
/// `height_at` gives where it covers the step (a terrain's field, or pushed cells over it: M6 W14c), at its height
/// there with its normal across [`NORMAL_STEP`]; none where the line passes more than [`BRIDGE`] over it; else on the
/// walk's line, facing up. Read once as a zone walk stands, and its steps to come again after a live push, so its
/// steps read no field.
#[must_use]
pub fn walk_footfalls(
    points: &[Vec3],
    height_at: impl Fn(f32, f32) -> Option<f32>,
    mut print_at: impl FnMut(Vec3) -> Option<Print>,
) -> Vec<(f32, Footfall)> {
    let mut footfalls = Vec::new();
    let (mut walked, mut next, mut left) = (0.0_f32, 0.0_f32, true);
    for leg in points.windows(2) {
        let (from, to) = (leg[0], leg[1]);
        let length = from.distance(to);
        if length <= 0.0 {
            continue;
        }
        let direction = (to - from) / length;
        let yaw = direction.x.atan2(direction.z);
        let side = Vec3::new(direction.z, 0.0, -direction.x).normalize_or(Vec3::X);
        while next <= walked + length {
            let on_line = from + direction * (next - walked);
            let foot = on_line + side * if left { STANCE } else { -STANCE };
            let terrain = on_terrain(foot, &height_at);
            let (at, normal) = terrain.unwrap_or((foot, Vec3::Y));
            let over = foot.y - at.y > BRIDGE;
            if let Some(print) = print_at(at).filter(|_| !over) {
                footfalls.push((next, Footfall { at, yaw, normal, terrain: terrain.is_some(), print }));
            }
            next += STRIDE;
            left = !left;
        }
        walked += length;
    }
    footfalls
}

/// `foot` set on the ground `height` gives, with its normal there, if it covers it and the steps about it.
fn on_terrain(foot: Vec3, height: impl Fn(f32, f32) -> Option<f32>) -> Option<(Vec3, Vec3)> {
    let y = height(foot.x, foot.z)?;
    let (step, (x, z)) = (NORMAL_STEP, (foot.x, foot.z));
    let across = height(x + step, z)? - height(x - step, z)?;
    let along = height(x, z + step)? - height(x, z - step)?;
    let normal = Vec3::new(-across, 2.0 * step, -along).normalize_or(Vec3::Y);
    Some((Vec3::new(foot.x, y, foot.z), normal))
}

#[cfg(test)]
mod tests {
    use super::*;
    use sapphire_core::Name;

    const SNOW: Print = Print { shape: 0, shade: [0.7, 0.75, 0.85], lifetime: 120.0, refill: Refill::Snow };

    fn footfall(x: f32) -> Footfall {
        Footfall { at: Vec3::new(x, 0.0, 0.0), yaw: 0.0, normal: Vec3::Y, terrain: false, print: SNOW }
    }

    fn snowing(density: f32) -> Fills {
        Fills { snow: density, ..Fills::default() }
    }

    /// The pool stepped to `seconds` with `fills` falling, the camera at the origin, and what it drew.
    fn frame(pool: &mut Footprints, seconds: f64, fills: Fills) -> Vec<VfxStamp> {
        let mut stamps = Vec::new();
        pool.frame(seconds, Vec3::ZERO, fills, None, &mut stamps);
        stamps
    }

    #[test]
    fn the_pool_holds_its_tiers_cap_and_replaces_the_oldest() {
        // 64, 48, 32 and 16, the tiers' (`tiers.ron`).
        for cap in [64, 48, 32, 16] {
            let mut pool = Footprints::default();
            pool.set_cap(cap);
            for at in 0..cap {
                pool.offer(footfall(at as f32 * 0.1));
                let _ = frame(&mut pool, at as f64, Fills::default());
            }
            assert_eq!(pool.stats().live as usize, cap);
            // One more: the first laid goes, and the newest is last.
            pool.offer(footfall(-1.0));
            let stamps = frame(&mut pool, cap as f64, Fills::default());
            assert_eq!(stamps.len(), cap, "{cap}");
            assert_eq!(stamps[0].position.x, 0.1, "{cap}: the oldest went");
            assert_eq!(stamps[cap - 1].position.x, -1.0, "{cap}");
            assert_eq!(pool.stats().laid, 1);
        }
        // A frame offering more than the cap keeps the nearest, the farthest left out; a cap lowered lets the
        // oldest go.
        let mut pool = Footprints::default();
        pool.set_cap(16);
        for at in (0..40).rev() {
            pool.offer(footfall(at as f32));
        }
        let stamps = frame(&mut pool, 0.0, Fills::default());
        let nearest: Vec<f32> = stamps.iter().map(|stamp| stamp.position.x).collect();
        assert_eq!(nearest, (0..16).map(|at| at as f32).collect::<Vec<_>>());
        pool.set_cap(4);
        assert_eq!(frame(&mut pool, 0.0, Fills::default()).len(), 4);
    }

    #[test]
    fn a_print_fades_over_its_lifetime_and_snow_fills_it_by_the_snowfall() {
        // Dry, it lasts its lifetime: half deep at half of it, gone at its end, not refilled.
        let mut pool = Footprints::default();
        pool.offer(footfall(1.0));
        assert_eq!(frame(&mut pool, 10.0, Fills::default())[0].depth, 1.0);
        let half = frame(&mut pool, 70.0, Fills::default());
        assert!((half[0].depth - 0.5).abs() < 1e-6, "{}", half[0].depth);
        assert!(frame(&mut pool, 130.0, Fills::default()).is_empty());
        assert_eq!(pool.stats(), FootprintStats { live: 0, laid: 0, refilled: 0 });
        // In a blizzard (density 1) it fills over REFILL_SECONDS and its lifetime together; a light fall takes
        // longer, by the snowfall's share; rain or sand fills a snow print no faster than none.
        let gone_after = |fills: Fills| {
            let mut pool = Footprints::default();
            pool.offer(footfall(1.0));
            let _ = frame(&mut pool, 0.0, fills);
            (1..=200).find(|&second| frame(&mut pool, f64::from(second), fills).is_empty()).expect("it fills")
        };
        let blizzard = gone_after(snowing(1.0));
        let light = gone_after(snowing(0.25));
        // 1 / (1/120 + 1/12) = 10.9 s; 1 / (1/120 + 0.25/12) = 34.3 s.
        assert_eq!((blizzard, light), (11, 35));
        let wet = gone_after(Fills { wetness: 1.0, sand: 1.0, ..Fills::default() });
        assert_eq!(wet, gone_after(Fills::default()), "its lifetime alone");
        let mut pool = Footprints::default();
        pool.offer(footfall(1.0));
        let _ = frame(&mut pool, 0.0, snowing(1.0));
        let _ = frame(&mut pool, 60.0, snowing(1.0));
        assert_eq!(pool.stats().refilled, 1, "gone while the snow fell");
        // A minute in one step and in sixty land together.
        let depth_after = |steps: u32| {
            let mut pool = Footprints::default();
            pool.offer(footfall(1.0));
            let _ = frame(&mut pool, 0.0, snowing(0.1));
            let mut last = Vec::new();
            for step in 1..=steps {
                last = frame(&mut pool, 6.0 * f64::from(step) / f64::from(steps), snowing(0.1));
            }
            last[0].depth
        };
        assert!((depth_after(1) - depth_after(60)).abs() < 1e-5);
    }

    #[test]
    fn only_ground_with_a_print_and_feet_within_reach_lay_one() {
        let grass = GroundKind { terrain: false, name: Name::new("grass"), print: None };
        let snow = GroundKind { terrain: false, name: Name::new("snow"), print: Some(SNOW) };
        assert_eq!(Footfall::on(Some(&grass), Vec3::ZERO, 0.0, Vec3::Y), None, "a kind with no print");
        assert_eq!(Footfall::on(None, Vec3::ZERO, 0.0, Vec3::Y), None, "ground no row names");
        assert_eq!(Footfall::on(Some(&snow), Vec3::ZERO, 0.0, Vec3::Y), Some(footfall(0.0)));
        let field = GroundKind { terrain: true, ..snow };
        let on_field = Footfall::on(Some(&field), Vec3::ZERO, 0.0, Vec3::Y).unwrap();
        assert!(stamp(&on_field, 1.0).terrain);
        assert!(!stamp(&footfall(0.0), 1.0).terrain);
        for height in [None, Some(0.0)] {
            let steps = walk_footfalls(&[Vec3::ZERO, Vec3::Z], |_, _| height, |_| Some(SNOW));
            assert_eq!(steps[0].1.terrain, height.is_some());
        }
        let mut pool = Footprints::default();
        pool.offer(footfall(REACH + 1.0));
        assert!(frame(&mut pool, 0.0, Fills::default()).is_empty(), "past the reach");
        // Off, nothing is laid or drawn.
        pool.offer(footfall(1.0));
        pool.set_on(false);
        pool.offer(footfall(2.0));
        assert!(frame(&mut pool, 1.0, Fills::default()).is_empty());
        assert_eq!(pool.stats().laid, 0);
    }

    #[test]
    fn the_same_frames_draw_the_same_stamps() {
        let run = || {
            let mut pool = Footprints::default();
            pool.set_cap(32);
            let mut drawn = Vec::new();
            for (step, (_, footfall)) in
                walk_footfalls(&[Vec3::ZERO, Vec3::new(0.0, 0.0, 30.0)], |_, _| None, |_| Some(SNOW))
                    .into_iter()
                    .enumerate()
            {
                pool.offer(footfall);
                drawn = frame(&mut pool, step as f64 * 0.25, snowing(0.5));
            }
            drawn
        };
        let first = run();
        assert!(!first.is_empty());
        assert_eq!(first, run());
    }

    #[test]
    fn a_walk_steps_every_stride_its_feet_in_turn() {
        let footfalls = walk_footfalls(&[Vec3::ZERO, Vec3::new(0.0, 0.0, 3.0)], |_, _| None, |_| Some(SNOW));
        let along: Vec<f32> = footfalls.iter().map(|(along, _)| *along).collect();
        assert_eq!(along, [0.0, 1.0, 2.0, 3.0]);
        let sides: Vec<f32> = footfalls.iter().map(|(_, footfall)| footfall.at.x).collect();
        assert_eq!(sides, [STANCE, -STANCE, STANCE, -STANCE]);
        assert!(footfalls.iter().all(|(_, footfall)| footfall.yaw == 0.0 && footfall.normal == Vec3::Y));
        // A print stands on its ground, its toe the way the foot pointed.
        let east = stamp(&Footfall { yaw: std::f32::consts::FRAC_PI_2, ..footfall(0.0) }, 1.0);
        assert!((east.rotation * Vec3::Z - Vec3::X).length() < 1e-6);
        assert!((east.rotation * Vec3::Y - Vec3::Y).length() < 1e-6);
        assert_eq!(east.size, StampShape::Boot.size());
    }

    /// M6 V7 on W13c's layers: a walk across kinds of ground lays each kind's own print where it lands, and none
    /// where its kind takes none (stone, bare grass), its feet still in turn on the ground between.
    #[test]
    fn a_walk_across_kinds_prints_each_kinds_own_and_none_on_ground_that_takes_none() {
        const SAND: Print =
            Print { shape: 1, shade: [0.8, 0.74, 0.62], lifetime: 90.0, refill: Refill::Sand };
        // Snow to 2 m, stone to 4 m, sand to 6 m, as a zone's layers would name them along +Z.
        let kind = |at: Vec3| match at.z {
            z if z < 2.0 => Some(SNOW),
            z if z < 4.0 => None,
            _ => Some(SAND),
        };
        let footfalls = walk_footfalls(&[Vec3::ZERO, Vec3::new(0.0, 0.0, 6.0)], |_, _| None, kind);
        let laid: Vec<(f32, Refill, f32)> = footfalls
            .iter()
            .map(|(along, footfall)| (*along, footfall.print.refill, footfall.at.x))
            .collect();
        assert_eq!(
            laid,
            [
                (0.0, Refill::Snow, STANCE),
                (1.0, Refill::Snow, -STANCE),
                (4.0, Refill::Sand, STANCE),
                (5.0, Refill::Sand, -STANCE),
                (6.0, Refill::Sand, STANCE),
            ]
        );
        assert!(walk_footfalls(&[Vec3::ZERO, Vec3::new(0.0, 0.0, 6.0)], |_, _| None, |_| None).is_empty());
    }
}
