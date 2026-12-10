//! Floaters (M6 H5): a zone's instances marked `floats` riding the water's waves each frame, as presentation alone.
//!
//! - **On the twin:** each floater's height is H1a's twin's ([`WaterTwin`]) at its anchor, on the shaders' clock,
//!   so it rides the waves the GPU draws; its tilt is the waves' slope there ([`WaterTwin::surface`]), at most
//!   [`MAX_TILT_DEGREES`] from upright. A hull of [`FOOTPRINT_SIZE`] or more samples the twin at its bow, its stern
//!   and either beam as well and rides their mean, tilting by their differences, so it lags waves shorter than
//!   itself and rocks on the long ones: five evaluations against a small floater's one.
//! - **On a river:** a floater with a tether drifts with the current over its anchor, downstream by up to four
//!   fifths of its tether as the current reaches [`FULL_DRIFT_SPEED`], and sways across it by up to two fifths over
//!   [`SWAY_SECONDS`], so it stays within its tether; a lake's and the sea's current is none.
//! - **Over no water** a floater rests where it was placed.
//! - **The tier's cap** (`tiers.ron`'s `water.floaters`: 64, 64, 32 and 16): the nearest the camera ride, by the
//!   distance to their anchors, ties by entity; the rest hold their rest pose. A floater crossing the cap's edge
//!   doesn't pop: one leaving it blends from its last riding pose to rest over [`BLEND_SECONDS`] with no evaluation,
//!   and one joining it blends from rest to riding over the same; one placed (its cell come in) takes its pose at
//!   once, since nothing drew it before.
//! - **What moves:** only the instance's drawn transform ([`RenderTransform`]), written when it changes. Its
//!   colliders, if it names any, stay where the simulation put them, and nothing the simulation steps reads it, so no
//!   checksum moves and no zone digest: floaters are the zone's presentation half
//!   ([`sapphire_zone::floaters`]).
//! - **Counters (R9):** [`FloaterStats`], the counts' `floaters` and `floaters riding`, and the CPU table's `water
//!   twin`; each sample counts in the twin's `water twin evaluations`.

use sapphire_ecs::prelude::*;
use sapphire_math::{Mat4, Quat, Vec2, Vec3};
use sapphire_zone::Floats;
pub use sapphire_zone::floaters::{FOOTPRINT_SIZE, MAX_TILT_DEGREES};

use sapphire_render::{CasterReach, InstanceId};

use crate::extract::{RenderTransform, instance_id};
use crate::water::WaterTwin;

/// How long a floater crossing the cap's edge blends between its riding pose and rest, in seconds.
pub const BLEND_SECONDS: f32 = 0.5;
/// The current at which a tethered floater drifts as far downstream as it may, metres a second.
pub const FULL_DRIFT_SPEED: f32 = 1.0;
/// How long a tethered floater's sway across the current takes, in seconds: a whole number of them in the shaders'
/// hour (`SHADER_TIME_PERIOD`), so the clock's wrap never jumps it.
pub const SWAY_SECONDS: f32 = 8.0;
/// The steepest slope a floater tilts to: the tangent of [`MAX_TILT_DEGREES`].
const MAX_SLOPE: f32 = 0.577_350_3;
/// A step longer than this, in seconds, blends as this: a held clock, a load's long frame, a wrap.
const LONGEST_STEP: f32 = 0.1;
/// The step a drift is walked in from its anchor, metres: a drift stops where its rest surface falls faster than a
/// river's fall ([`FALL_SLOPE`]) over a step, so at most about 0.12 m down from a fall's lip.
const LIP_STEP: f32 = 0.1;
/// A river's fall's slope, the least rise per metre along its way (`sapphire_zone::water::river::FALL_SLOPE`).
const FALL_SLOPE: f32 = sapphire_zone::water::river::FALL_SLOPE as f32;

/// A placed instance that floats: its rest pose in the world, how it floats, and where it is between its rest and
/// its riding pose.
#[derive(Component, Clone, Debug)]
pub struct Floater {
    translation: Vec3,
    rotation: Quat,
    scale: Vec3,
    floats: Floats,
    /// Its sway's phase, radians, from its anchor.
    phase: f32,
    /// 0 at rest to 1 riding; `None` until its first frame.
    ride: Option<f32>,
    /// Its last riding pose, which it blends to rest from once past the cap.
    held: Pose,
}

impl Floater {
    /// A floater at `rest` (its instance's transform in the world) that floats as `floats` says.
    #[must_use]
    pub fn new(rest: Mat4, floats: Floats) -> Self {
        let (scale, rotation, translation) = rest.to_scale_rotation_translation();
        let phase = std::f32::consts::TAU * (translation.x * 0.37 + translation.z * 0.61).rem_euclid(1.0);
        Self { translation, rotation, scale, floats, phase, ride: None, held: Pose::REST }
    }

    /// Where it rests, in the world.
    #[must_use]
    pub fn anchor(&self) -> Vec3 {
        self.translation
    }

    /// Its transform at `pose`.
    #[must_use]
    pub fn transform(&self, pose: Pose) -> Mat4 {
        Mat4::from_scale_rotation_translation(
            self.scale,
            pose.tilt * self.rotation,
            self.translation + pose.offset,
        )
    }

    /// Its riding pose on `twin` at `seconds` on the shaders' clock: rest over no water. A drifted floater stands
    /// on its body's rest surface where it drifted to (a river's falls along it), and never drifts off the water: a
    /// drift that would leave it stops at the water's edge along its way, one down a river's fall at the fall's lip,
    /// and one that would take it more than its tether above or below its anchor's rest surface where that begins.
    #[must_use]
    pub fn ride(&self, twin: &WaterTwin, seconds: f32) -> Pose {
        let anchor = Vec2::new(self.translation.x, self.translation.z);
        let Some((anchor_rest, flow)) = twin.column(anchor.x, anchor.y) else { return Pose::REST };
        let tether = self.floats.tether;
        let (place, rest) =
            on_water(twin, anchor, anchor_rest, tether, drift(flow, tether, seconds, self.phase));
        let (height, slope) = if self.floats.size < FOOTPRINT_SIZE {
            let Some(surface) = twin.surface(place.x, place.y, seconds) else { return Pose::REST };
            (surface.height, surface.slope)
        } else {
            // Bow and stern along its heading (the instance's local +Z, turned), either beam across it, each half
            // its footprint out: a square footprint.
            let ahead = self.rotation * Vec3::Z;
            let ahead = Vec2::new(ahead.x, ahead.z).try_normalize().unwrap_or(Vec2::Y);
            let beam = ahead.perp();
            let half = self.floats.size * 0.5;
            let height = |at: Vec2| twin.height(at.x, at.y, seconds);
            let [middle, bow, stern, port, starboard] =
                [Vec2::ZERO, ahead * half, -ahead * half, beam * half, -beam * half]
                    .map(|out| height(place + out));
            let size = self.floats.size;
            let slope = ahead * ((bow - stern) / size) + beam * ((port - starboard) / size);
            ((middle + bow + stern + port + starboard) / 5.0, slope)
        };
        let offset = Vec3::new(place.x - anchor.x, rest - anchor_rest + height, place.y - anchor.y);
        Pose { offset, tilt: tilt(slope) }
    }
}

/// Where a floater anchored at `anchor` (over water whose rest surface is `anchor_rest`) with `tether` stands after
/// drifting by `drift`, and the rest surface there: the drifted place if the whole way to it stays on the water, else
/// the furthest point along the drift before it first leaves it. The way is walked from the anchor in steps of
/// [`LIP_STEP`], one column read each, and a step leaves the water where its end has no water under it (a bank),
/// where its rest surface changes faster than a river's fall's slope
/// ([`FALL_SLOPE`](sapphire_zone::water::river::FALL_SLOPE)) since the step's start (a fall's face), or where it lies
/// more than the tether from the anchor's (so the floater stays within its place's cooked reach,
/// [`sapphire_zone::Floats::reach`], however long a gentle slope it drifts down). The step that leaves is halved
/// eight times to find where. So a drift reaching a bank slides along it, and one reaching any fall stops at its lip
/// (within [`LIP_STEP`]'s fall of its top) rather than running down its face or across it into the pool below. The
/// longest drift (√0.8 of the longest tether, `MAX_TETHER`'s 16 m: 14.3 m) takes at most 144 steps and 8 halvings,
/// each a column read; a floater on a lake or the sea, with no current, reads none.
fn on_water(twin: &WaterTwin, anchor: Vec2, anchor_rest: f32, tether: f32, drift: Vec2) -> (Vec2, f32) {
    let length = drift.length();
    if length == 0.0 {
        return (anchor, anchor_rest);
    }
    let way = drift / length;
    // Whether the place `along` metres down the drift stays on the water, having been on it at `from` with
    // `from_rest`: its rest surface there, if so.
    let on = |from: f32, from_rest: f32, along: f32| {
        let place = anchor + way * along;
        let (rest, _) = twin.column(place.x, place.y)?;
        let face = (rest - from_rest).abs() > FALL_SLOPE * (along - from);
        (!face && (rest - anchor_rest).abs() <= tether).then_some((place, rest))
    };
    let (mut from, mut found) = (0.0, (anchor, anchor_rest));
    while from < length {
        let next = (from + LIP_STEP).min(length);
        match on(from, found.1, next) {
            Some(place) => (from, found) = (next, place),
            None => {
                let (start, start_rest, mut off) = (from, found.1, next);
                for _ in 0..8 {
                    let middle = 0.5 * (from + off);
                    match on(start, start_rest, middle) {
                        Some(place) => (from, found) = (middle, place),
                        None => off = middle,
                    }
                }
                return found;
            }
        }
    }
    found
}

/// Where a floater is against its rest pose: moved by `offset` and turned by `tilt` about its anchor.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub offset: Vec3,
    pub tilt: Quat,
}

impl Pose {
    pub const REST: Self = Self { offset: Vec3::ZERO, tilt: Quat::IDENTITY };

    /// `by` of the way from rest to this pose.
    #[must_use]
    pub fn from_rest(self, by: f32) -> Self {
        if by >= 1.0 {
            return self;
        }
        if by <= 0.0 {
            return Self::REST;
        }
        Self { offset: self.offset * by, tilt: Quat::IDENTITY.slerp(self.tilt, by) }
    }
}

/// The turn that stands a floater's up on the surface of `slope` (rise per metre along X and Z), the slope held to
/// [`MAX_TILT_DEGREES`].
fn tilt(slope: Vec2) -> Quat {
    let steepness = slope.length();
    let slope = if steepness > MAX_SLOPE { slope * (MAX_SLOPE / steepness) } else { slope };
    Quat::from_rotation_arc(Vec3::Y, Vec3::new(-slope.x, 1.0, -slope.y).normalize())
}

/// How far a floater with `tether` drifts from its anchor in `flow` (metres a second along X and Z) at `seconds`:
/// downstream by up to four fifths of its tether, across by up to two fifths, so within it.
fn drift(flow: Vec2, tether: f32, seconds: f32, phase: f32) -> Vec2 {
    let speed = flow.length();
    if tether == 0.0 || speed == 0.0 {
        return Vec2::ZERO;
    }
    let along = flow / speed;
    let pull = (speed / FULL_DRIFT_SPEED).min(1.0) * tether;
    let sway = (std::f32::consts::TAU * (seconds / SWAY_SECONDS).rem_euclid(1.0) + phase).sin();
    along * (0.8 * pull) + along.perp() * (0.4 * pull * sway)
}

/// What the floaters did in the last frame (M6 H5, R9).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FloaterStats {
    /// Floaters placed: the zone's floating instances in its active cells.
    pub placed: u32,
    /// Those that rode the twin this frame, at most the tier's cap; a floater blending to rest past it isn't one.
    pub riding: u32,
    /// The time their poses took, the twin's samples included: the CPU table's `water twin`.
    pub time: std::time::Duration,
}

/// The scene's floaters: whether they ride, the tier's cap, and what a frame needs.
pub(crate) struct Floaters {
    /// Whether they ride (`--floaters`, development builds); off, every floater holds its rest pose.
    pub on: bool,
    /// The tier's cap (`tiers.ron`'s `water.floaters`).
    pub cap: usize,
    /// Made on the first frame a floater exists, so a world with none never registers the component (pixels in
    /// goldens follow the world's component IDs; see the scene's weather).
    query: Option<QueryState<(Entity, &'static mut Floater, &'static mut RenderTransform)>>,
    /// Each floater's distance from the eye, squared, nearest first: kept, so a frame allocates nothing.
    nearest: Vec<(f32, Entity)>,
    /// The last frame's clock, for the blends' step.
    last_seconds: Option<f32>,
    pub stats: FloaterStats,
}

impl Default for Floaters {
    fn default() -> Self {
        Self {
            on: true,
            cap: 64,
            query: None,
            nearest: Vec::new(),
            last_seconds: None,
            stats: FloaterStats::default(),
        }
    }
}

impl Floaters {
    /// Poses every placed floater in `world` for the frame on `twin` at `seconds` on the shaders' clock, the cap's
    /// nearest to `eye` riding.
    pub(crate) fn pose(&mut self, world: &mut World, twin: &WaterTwin, eye: Vec3, seconds: f32) {
        let stopwatch = sapphire_time::Stopwatch::start();
        let step = self.last_seconds.map_or(0.0, |last| (seconds - last).clamp(0.0, LONGEST_STEP));
        self.last_seconds = Some(seconds);
        if self.query.is_none() && world.components().component_id::<Floater>().is_some() {
            self.query = Some(world.query());
        }
        let Some(query) = &mut self.query else {
            self.stats = FloaterStats::default();
            return;
        };
        self.nearest.clear();
        self.nearest.extend(
            query
                .iter_mut(world)
                .map(|(entity, floater, _)| (floater.anchor().distance_squared(eye), entity)),
        );
        self.nearest.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let mut riding = 0;
        for (rank, &(_, entity)) in self.nearest.iter().enumerate() {
            let Ok((_, mut floater, mut transform)) = query.get_mut(world, entity) else { continue };
            let rides = self.on && rank < self.cap;
            let wanted = if rides { 1.0 } else { 0.0 };
            let ride = match (floater.ride, self.on) {
                // Placed this frame, or the arm off: nothing drew it otherwise.
                (None, _) | (_, false) => wanted,
                (Some(ride), true) if rides => (ride + step / BLEND_SECONDS).min(1.0),
                (Some(ride), true) => (ride - step / BLEND_SECONDS).max(0.0),
            };
            floater.ride = Some(ride);
            let pose = if rides {
                riding += 1;
                let live = floater.ride(twin, seconds);
                floater.held = live;
                live.from_rest(ride)
            } else {
                floater.held.from_rest(ride)
            };
            let drawn = RenderTransform(floater.transform(pose));
            transform.set_if_neq(drawn);
        }
        self.stats = FloaterStats { placed: self.nearest.len() as u32, riding, time: stopwatch.elapsed() };
    }

    /// Names every placed floater, riding or at rest, as casting into the fresh cascades alone
    /// ([`CasterReach::Fresh`]): sent every frame, so a renderer made again, or a floater's cell come back, has
    /// it at once.
    pub(crate) fn cast_near(&self, reaches: &mut Vec<(InstanceId, CasterReach)>) {
        reaches.extend(self.nearest.iter().map(|&(_, entity)| (instance_id(entity), CasterReach::Fresh)));
    }
}

#[cfg(test)]
mod tests {
    use sapphire_look::water::{MAX_AMPLITUDE, MAX_WAVES, ResolvedWaves, Wave, WaveSet};
    use sapphire_zone::water::{RiverPoint, WaterShape};

    use super::*;
    use crate::water::{TwinBody, UnderLook};

    /// A body of `shape` with `storm`'s waves, and no coast.
    fn body(shape: WaterShape, storm: ResolvedWaves) -> TwinBody {
        TwinBody { shape, storm, coast: None, under: UnderLook::default() }
    }

    /// One long wave along X over a lake 100 m about the origin, and a river along +Z west of it.
    fn twin(share: f32) -> WaterTwin {
        let wave =
            Wave { direction: [1.0, 0.0], wavelength: 20.0, amplitude: 0.3, steepness: 0.5, speed: None };
        let storm = WaveSet::new(&[wave], &[]).expect("valid").resolve();
        let outline = vec![[-50.0, -50.0], [50.0, -50.0], [50.0, 50.0], [-50.0, 50.0]];
        let lake = body(WaterShape::Lake { outline, height: 0.0 }, storm);
        let point = |z: f32| RiverPoint { at: [-100.0, 0.0, z], width: 20.0, speed: 2.0 };
        let river =
            body(WaterShape::River { points: vec![point(-50.0), point(50.0)] }, ResolvedWaves::default());
        let twin = WaterTwin::new(vec![lake, river]);
        twin.follow(share, MAX_WAVES, MAX_WAVES);
        twin
    }

    fn floater(at: Vec3, size: f32, tether: f32) -> Floater {
        Floater::new(Mat4::from_translation(at), Floats { size, tether })
    }

    /// The zone's bound on a floater's rise is the waves' own: four of the most any wave may be, and one more for a
    /// coast's swash (M6 H2), which lifts the waterline's band by the train's amplitude, at most one wave's.
    #[test]
    fn the_zones_rise_is_the_waves_most() {
        assert_eq!(sapphire_zone::floaters::MAX_RISE, (MAX_WAVES + 1) as f32 * MAX_AMPLITUDE);
        assert!((MAX_SLOPE - MAX_TILT_DEGREES.to_radians().tan()).abs() < 1e-6);
    }

    /// A small floater's height is the twin's at its anchor at every time, and it tilts down the slope: its up leans
    /// against the slope's sign along X, and not at all along Z, where this wave doesn't rise.
    #[test]
    fn a_floater_rides_the_twins_height_and_tilts_with_its_slope() {
        let twin = twin(1.0);
        let crate_ = floater(Vec3::new(3.0, 0.0, -7.0), 1.0, 0.0);
        let mut leaned = [false; 2];
        for step in 0..40 {
            let seconds = step as f32 * 0.37 + 1800.0;
            let pose = crate_.ride(&twin, seconds);
            let wanted = twin.height(3.0, -7.0, seconds);
            assert!(
                (pose.offset.y - wanted).abs() <= 1e-6,
                "{} against {wanted} at {seconds}",
                pose.offset.y
            );
            assert_eq!((pose.offset.x, pose.offset.z), (0.0, 0.0), "a lake carries it nowhere");
            let slope = twin.surface(3.0, -7.0, seconds).expect("on the lake").slope;
            let up = pose.tilt * Vec3::Y;
            if slope.x.abs() > 1e-3 {
                assert_eq!(up.x.signum(), -slope.x.signum(), "leans down the slope at {seconds}");
                leaned[usize::from(slope.x > 0.0)] = true;
            }
            assert!(up.z.abs() < 1e-5);
        }
        assert_eq!(leaned, [true, true], "both ways over the wave");
    }

    /// A hull longer than the waves' detail rides its footprint's mean and tilts by its ends: turned 30 degrees off
    /// the wave, its bow and stern lie along its turned heading (its local +Z) and its beams across it, so its
    /// height is the mean of those five samples and its slope their differences along each; it pitches the way the
    /// wave slopes under it, by less than a small floater does at its middle.
    #[test]
    fn a_hull_rides_its_footprints_mean_and_pitches_by_its_ends() {
        let twin = twin(1.0);
        let at = Vec3::new(2.0, 0.0, 4.0);
        let turn = 30f32.to_radians();
        let rest = Mat4::from_rotation_translation(Quat::from_rotation_y(turn), at);
        let hull = Floater::new(rest, Floats { size: 10.0, tether: 0.0 });
        let small = floater(at, 0.5, 0.0);
        let (ahead, beam) = (Vec2::new(turn.sin(), turn.cos()), Vec2::new(-turn.cos(), turn.sin()));
        let middle = Vec2::new(at.x, at.z);
        let samples = |seconds: f32| {
            let height = |out: Vec2| twin.height(middle.x + out.x, middle.y + out.y, seconds);
            [Vec2::ZERO, ahead * 5.0, -ahead * 5.0, beam * 5.0, -beam * 5.0].map(height)
        };
        let slope_at = |[_, bow, stern, port, starboard]: [f32; 5]| {
            ahead * ((bow - stern) / 10.0) + beam * ((port - starboard) / 10.0)
        };
        // A time in the wave's period where its slope under the hull is steepest, so the pitch is plain.
        let seconds = (0..16)
            .map(|step| 12.0 + step as f32 * 0.25)
            .max_by(|a, b| slope_at(samples(*a)).x.abs().total_cmp(&slope_at(samples(*b)).x.abs()))
            .expect("times");
        let [centre, bow, stern, port, starboard] = samples(seconds);
        twin.take_evaluations();
        let (pose, point) = (hull.ride(&twin, seconds), small.ride(&twin, seconds));
        assert_eq!(twin.take_evaluations(), 6, "five for the hull, one for the small one");
        assert!((pose.offset.y - (centre + bow + stern + port + starboard) / 5.0).abs() < 1e-6);
        let slope = slope_at([centre, bow, stern, port, starboard]);
        assert!(slope.x.abs() > 0.01, "the wave slopes under it: {slope}");
        assert!(
            (pose.tilt * Vec3::Y).distance(tilt(slope) * Vec3::Y) < 1e-5,
            "tilted by its ends along its heading"
        );
        // Unturned, its ends would lie across the wave and pitch otherwise.
        let unturned =
            Floater::new(Mat4::from_translation(at), Floats { size: 10.0, tether: 0.0 }).ride(&twin, seconds);
        assert!((unturned.tilt * Vec3::Y).distance(pose.tilt * Vec3::Y) > 1e-3, "the heading counts");
        let (hull_up, small_up) = (pose.tilt * Vec3::Y, point.tilt * Vec3::Y);
        assert_eq!(hull_up.x.signum(), small_up.x.signum(), "the same way");
        assert!(hull_up.x.abs() < small_up.x.abs(), "{hull_up} lags {small_up}");
    }

    /// Over no water a floater rests; on a river it drifts downstream within its tether and sways across.
    #[test]
    fn a_floater_rests_off_the_water_and_drifts_within_its_tether() {
        let twin = twin(1.0);
        assert_eq!(floater(Vec3::new(300.0, 0.0, 0.0), 1.0, 2.0).ride(&twin, 5.0), Pose::REST);
        let tethered = floater(Vec3::new(-100.0, 0.0, 0.0), 1.0, 3.0);
        let mut across = (f32::MAX, f32::MIN);
        for step in 0..80 {
            let pose = tethered.ride(&twin, step as f32 * 0.25);
            let drift = Vec2::new(pose.offset.x, pose.offset.z);
            assert!(drift.length() <= 3.0, "within its tether: {drift}");
            assert!((drift.y - 2.4).abs() < 1e-5, "four fifths downstream at full drift: {drift}");
            assert_eq!(pose.offset.y, 0.0, "a flat river");
            across = (across.0.min(drift.x), across.1.max(drift.x));
        }
        assert!(across.0 < -1.0 && across.1 > 1.0, "it sways across: {across:?}");
        assert_eq!(
            floater(Vec3::new(-100.0, 0.0, 0.0), 1.0, 0.0).ride(&twin, 3.0),
            Pose::REST,
            "no tether, no drift"
        );
    }

    /// On a river falling along its way, a drifted floater stands on the rest surface where it drifted to, below
    /// its anchor's by the fall over its drift.
    #[test]
    fn a_drifted_floater_stands_on_the_rivers_rest_surface_where_it_drifted() {
        let point = |y: f32, z: f32| RiverPoint { at: [0.0, y, z], width: 20.0, speed: 2.0 };
        let river = WaterShape::River { points: vec![point(1.0, -50.0), point(-1.0, 50.0)] };
        let twin = WaterTwin::new(vec![body(river, ResolvedWaves::default())]);
        twin.follow(1.0, MAX_WAVES, MAX_WAVES);
        let (anchor_rest, _) = twin.column(0.0, 0.0).expect("on the river");
        let tethered = floater(Vec3::new(0.0, anchor_rest, 0.0), 1.0, 3.0);
        for step in 0..20 {
            let pose = tethered.ride(&twin, step as f32 * 0.4);
            let (rest, _) = twin.column(pose.offset.x, pose.offset.z).expect("still on the river");
            assert!(
                (pose.offset.y - (rest - anchor_rest)).abs() < 1e-6,
                "{} against {}",
                pose.offset.y,
                rest - anchor_rest
            );
            assert!(pose.offset.y < -0.01, "below its anchor's, downstream: {}", pose.offset.y);
        }
    }

    /// A tethered floater a metre from the river's bank sways toward it, and stops at the water's edge rather than
    /// leaving the water: its pose never jumps back to rest, and every place it takes is over the river.
    #[test]
    fn a_drift_toward_the_bank_stops_at_the_waters_edge() {
        let twin = twin(1.0);
        let at = Vec3::new(-91.0, 0.0, 0.0);
        let tethered = floater(at, 1.0, 3.0);
        let (mut last, mut edged) = (None::<Vec3>, false);
        for step in 0..400 {
            let pose = tethered.ride(&twin, step as f32 * 0.05);
            assert_ne!(pose, Pose::REST, "at {step}");
            let place = Vec2::new(at.x + pose.offset.x, at.z + pose.offset.z);
            assert!(twin.column(place.x, place.y).is_some(), "over the water at {step}: {place}");
            edged |= place.x > -90.05;
            if let Some(last) = last {
                assert!(pose.offset.distance(last) < 0.2, "no jump at {step}: {last} to {}", pose.offset);
            }
            last = Some(pose.offset);
        }
        assert!(edged, "it reached the edge");
    }

    /// Above a river's fall, a tethered floater's drift stops at the fall's lip, on its top's surface, never down its
    /// face nor across it into the pool below: within a hand of the lip and of the top's rest, so within its tether
    /// and its place's cooked reach; it never leaves the water, and never jumps. A fall taller than the tether (6 m
    /// over a metre of its way) and one lower (1 m over a fifth of a metre, the drift's end deep in the pool below).
    #[test]
    fn a_drift_down_a_fall_stops_at_its_lip() {
        let point = |y: f32, z: f32| RiverPoint { at: [0.0, y, z], width: 20.0, speed: 2.0 };
        for (drop, run) in [(6.0, 1.0), (1.0, 0.2)] {
            let fall =
                vec![point(1.0, -50.0), point(1.0, 0.0), point(1.0 - drop, run), point(1.0 - drop, 50.0)];
            let twin =
                WaterTwin::new(vec![body(WaterShape::River { points: fall }, ResolvedWaves::default())]);
            twin.follow(1.0, MAX_WAVES, MAX_WAVES);
            let at = Vec3::new(0.0, 1.0, -1.0);
            let tethered = floater(at, 1.0, 3.0);
            let reach = Floats { size: 1.0, tether: 3.0 }
                .reach(sapphire_zone::Bounds { min: [0.0; 3], max: [0.0; 3] });
            let (mut last, mut lipped) = (None::<Vec3>, false);
            for step in 0..200 {
                let pose = tethered.ride(&twin, step as f32 * 0.05);
                let place = Vec2::new(at.x + pose.offset.x, at.z + pose.offset.z);
                let (rest, _) = twin.column(place.x, place.y).expect("over the water");
                assert!(rest >= 1.0 - 0.15, "{drop} m: on the fall's top, not its face, at {step}: {rest}");
                assert!(place.y <= 0.03, "{drop} m: never past the lip at {step}: {place}");
                assert!(
                    pose.offset.y >= reach.min[1] && pose.offset.y <= reach.max[1],
                    "{drop} m: in its reach: {}",
                    pose.offset
                );
                lipped |= place.y > -0.05;
                if let Some(last) = last {
                    assert!(
                        pose.offset.distance(last) < 0.2,
                        "{drop} m: no jump at {step}: {last} to {}",
                        pose.offset
                    );
                }
                last = Some(pose.offset);
            }
            assert!(lipped, "{drop} m: it reached the lip");
        }
    }

    /// The tier's cap rides the nearest first; past it a floater holds its rest pose, and one crossing the cap's
    /// edge blends to rest over the blend's time with no sample; a calm sea or the arm off moves nothing.
    #[test]
    fn the_caps_nearest_ride_and_the_rest_blend_to_rest() {
        let twin = twin(1.0);
        let mut world = World::new();
        let near = [2.0, 6.0, 10.0].map(|x| {
            let floater = floater(Vec3::new(x, 0.0, 0.0), 1.0, 0.0);
            world.spawn((RenderTransform(floater.transform(Pose::REST)), floater)).id()
        });
        let mut floaters = Floaters { cap: 2, ..Floaters::default() };
        let drawn = |world: &World, entity: Entity| world.get::<RenderTransform>(entity).expect("drawn").0;
        let rest = |world: &World, entity: Entity| {
            world.get::<Floater>(entity).expect("a floater").transform(Pose::REST)
        };
        twin.take_evaluations();
        floaters.pose(&mut world, &twin, Vec3::ZERO, 10.0);
        assert_eq!((floaters.stats.placed, floaters.stats.riding), (3, 2));
        assert_eq!(twin.take_evaluations(), 2, "the cap's two");
        assert_ne!(drawn(&world, near[0]), rest(&world, near[0]), "the nearest rides");
        assert_ne!(drawn(&world, near[1]), rest(&world, near[1]));
        assert_eq!(drawn(&world, near[2]), rest(&world, near[2]), "past the cap: at rest");
        // The eye moves to the far side: the first floater leaves the cap and blends to rest from where it rode.
        let held = drawn(&world, near[0]);
        floaters.pose(&mut world, &twin, Vec3::new(12.0, 0.0, 0.0), 10.1);
        assert_eq!(twin.take_evaluations(), 2);
        let first = drawn(&world, near[0]);
        assert!(first != held && first != rest(&world, near[0]), "on its way, not popped");
        let ride = world.get::<Floater>(near[0]).expect("a floater").ride.expect("posed");
        assert!(
            (ride - (1.0 - 0.1 / 0.5)).abs() < 1e-4,
            "a tenth of a second of the half second's blend: {ride}"
        );
        assert_eq!(BLEND_SECONDS, 0.5);
        let third = drawn(&world, near[2]);
        assert!(third != rest(&world, near[2]), "the newcomer blends in");
        for step in 2..=6 {
            floaters.pose(&mut world, &twin, Vec3::new(12.0, 0.0, 0.0), 10.0 + step as f32 * 0.1);
        }
        assert_eq!(drawn(&world, near[0]), rest(&world, near[0]), "at rest after the blend");
        assert_eq!(floaters.stats.riding, 2);
        // The arm off: every one at rest at once, no sample.
        floaters.on = false;
        twin.take_evaluations();
        floaters.pose(&mut world, &twin, Vec3::ZERO, 11.0);
        assert_eq!((floaters.stats.riding, twin.take_evaluations()), (0, 0));
        for entity in near {
            assert_eq!(drawn(&world, entity), rest(&world, entity));
        }
    }

    /// A world with no floater never registers the component, and its frame counts none.
    #[test]
    fn a_world_without_floaters_registers_nothing() {
        let mut world = World::new();
        let mut floaters = Floaters::default();
        floaters.pose(&mut world, &twin(1.0), Vec3::ZERO, 1.0);
        assert!(world.components().component_id::<Floater>().is_none());
        assert_eq!((floaters.stats.placed, floaters.stats.riding), (0, 0));
    }
}
