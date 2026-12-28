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
//! - **Collisions (M6 H5b):** the riding floaters push apart where their footprints (circles of half their size)
//!   meet, each by half the overlap, and out of the footprint of a body in the water beside them (a wader's or a
//!   swimmer's, as a show follows it; the body is never pushed); a floater stays within its tether of its anchor, so
//!   within its place's cooked bounds. They run on fixed steps of the presented ticks ([`STEP_SECONDS`], at most
//!   [`MAX_STEPS`] a frame), each step's drift on the shaders' clock at its tick, so where floaters settle among
//!   themselves and against the ground doesn't depend on the frame rate (a body's push reads the body's place in its
//!   frame, which every step of that frame shares); a pushed floater drifts back over [`RETURN_SECONDS`]. Each step
//!   moves a floater on from where the last left it, at most [`LIP_STEP`] (at [`MOST_SPEED`]), with H5's walk's test
//!   on that one move: a move off the water, down a fall's face or past its tether's rise stops at the edge, found
//!   by [`HALVINGS`] halvings, and one into the stage's ground (one read-only overlap query of its footprint where it
//!   would go, on the zone's statics the stage stands on) stops where it was. With ground in its reach the move is
//!   cut into pieces no longer than the floater's size (at most [`MOST_PIECES`]), each tested so, and it stops at the
//!   last clear piece: no thin wall is stepped over, and a small floater keeps up with its drift. **Placing:** H5's
//!   whole walk runs once, where a floater starts (its first frame, a cut, a step back, joining the cap, a new
//!   ground, or a water edit that changed a body's shape); with ground in its reach, where that lands is asked of
//!   the ground too, and if it meets any the place is drawn back toward the anchor (whose footprint meets only its
//!   own colliders) by [`HALVINGS`] halvings to the furthest clear. So a floater is never placed inside the ground,
//!   every move after ends clear of it, and none is drawn inside it, but for a corner a diagonal footprint may graze
//!   between two steps (the plan's Can't yet). A floater whose whole reach meets nothing on the ground but its own
//!   colliders asks nothing more until the ground or its water changes. Pairs are found by a sort over the cap's
//!   places, never all against all, ties by entity.
//!   **Drawing:** the steps run to the tick the frame's ticks reach into, and a floater is drawn between its last
//!   two steps' places by the frame's share of that tick, so it moves smoothly at any frame rate, is drawn at its
//!   last step's place on a whole tick, and between two places that each passed a step's tests. Nothing leaves the
//!   module: no event, nothing written to the simulation, no collider moved. A floater with no tether is moored:
//!   others are pushed off it, and it never moves.
//! - **What moves:** only the instance's drawn transform ([`RenderTransform`]), written when it changes. Its
//!   colliders, if it names any, stay where the simulation put them, and nothing the simulation steps reads it, so no
//!   checksum moves and no zone digest: floaters are the zone's presentation half
//!   ([`sapphire_zone::floaters`]).
//! - **Counters (R9):** [`FloaterStats`], the counts' `floaters`, `floaters riding`, `floater contacts`, `floater
//!   ground stops` and `floater ground queries`, and the CPU table's `water twin`; each sample counts in the twin's
//!   `water twin evaluations`.

use std::sync::Arc;

use sapphire_assets::material::shader_time;
use sapphire_ecs::prelude::*;
use sapphire_math::{Mat4, Quat, Vec2, Vec3};
use sapphire_physics::{Group, HitTarget, PhysicsWorld, QueryFilter, Shape};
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
/// A collision step's length, seconds (M6 H5b): a fixed step of the world's clock (`TICK_HZ`), counted on the
/// presented ticks, so a frame rate doesn't change where floaters settle.
pub const STEP_SECONDS: f32 = 1.0 / sapphire_time::TICK_HZ as f32;
/// The most collision steps a frame runs: a longer frame (a load's, a held clock let go) runs its last ones alone.
pub const MAX_STEPS: u32 = 4;
/// How long a pushed floater takes to drift back to where the current carries it, seconds: its push shrinks by a
/// step's share of this each step.
pub const RETURN_SECONDS: f32 = 1.0;
/// The fastest a floater moves on the water's plane, metres a second, however hard it's pushed: a step's move at
/// most [`LIP_STEP`], so its one move keeps the drift's walk's precision at a fall's lip (a 16 m tether's sway is
/// about 5.03 m/s at its fastest). With ground in its reach a move is cut into [`MOST_PIECES`] at most, each no
/// longer than the floater's size, so it never steps over a rock or a bank's ground between steps.
pub const MOST_SPEED: f32 = 6.0;
const _: () = assert!(MOST_SPEED * STEP_SECONDS <= LIP_STEP + 1e-6, "a step's move is at most a walk's");
/// The halvings of a step's move that leaves the water, finding where it does: to a sixteenth of the move, so
/// within 7 mm of the edge.
pub const HALVINGS: u32 = 4;
/// The most pieces a step's move is cut into with ground in a floater's reach, each no longer than its size: a move
/// is at most [`LIP_STEP`] and a floater at least `MIN_SIZE` (0.05 m), so two, a ground query each.
pub const MOST_PIECES: u32 = 2;
const _: () = assert!(
    LIP_STEP <= MOST_PIECES as f32 * sapphire_zone::floaters::MIN_SIZE + 1e-6,
    "a step's move cut by the smallest floater's size is at most the most pieces"
);
/// A forward jump of the presented ticks longer than this (a cut, a scrub) starts the steps afresh, each floater
/// where its current carries it, rather than crawling there at [`MOST_SPEED`].
const LONGEST_JUMP: i64 = sapphire_time::TICK_HZ as i64;
/// The most bodies in the water followed a frame, waders and swimmers: past it, a body pushes nothing.
pub const MAX_BODIES: usize = 16;
/// What a push keeps each step, its share of [`RETURN_SECONDS`] taken.
const SETTLE: f32 = 1.0 - STEP_SECONDS / RETURN_SECONDS;
/// The collision steps' passes over their pairs, bodies and tethers each step: what one pass leaves (a floater held
/// by its tether pushing back) halves at the next.
const PASSES: usize = 4;
/// The footprint's box that asks the stage's ground where a floater would go: its lowest this far over the water's
/// rest surface, so the bed under the water never stops it, and this half high.
const GROUND_LIFT: f32 = 0.05;
const GROUND_HALF_HEIGHT: f32 = 0.25;
/// The most colliders a floater's footprint may meet where it was placed and still be told apart from others.
const OWN: usize = 4;
/// What may stop a floater: the scenery, never a frozen body's ice (M6 V6b), which lies at its water's surface.
const GROUND: QueryFilter = QueryFilter::new(Group::World.mask()).excluding_colliders(Group::Ice.mask());

/// A placed instance that floats: its rest pose in the world, how it floats, and where it is between its rest and
/// its riding pose.
#[derive(Component, Clone, Debug)]
pub struct Floater {
    translation: Vec3,
    /// Anchor in the water twin's space, before the zone is shifted for drawing.
    water_anchor: Vec2,
    rotation: Quat,
    scale: Vec3,
    floats: Floats,
    /// Its sway's phase, radians, from its anchor.
    phase: f32,
    /// 0 at rest to 1 riding; `None` until its first frame.
    ride: Option<f32>,
    /// Its last riding pose, which it blends to rest from once past the cap.
    held: Pose,
    /// How far collisions hold it off its drift on the water's plane, along X and Z (M6 H5b): zero until something
    /// pushes it.
    push: Vec2,
    /// Where the collision steps placed it and left it (M6 H5b): `None` until they place it.
    stepped: Option<Stepped>,
    /// What its footprint met where it was placed, on the stage's ground: its own colliders, or ground it was laid
    /// against, which never stop it.
    own: Option<Own>,
}

/// Where the collision steps left a floater (M6 H5b): its last two steps' places on the water's plane, each with
/// the rest surface there, which it is drawn between, and its anchor's rest surface when it was placed (a water edit
/// places it afresh).
#[derive(Clone, Copy, Debug)]
struct Stepped {
    anchor_rest: f32,
    before: (Vec2, f32),
    last: (Vec2, f32),
}

impl Stepped {
    /// Placed at `place`, over water resting at `anchor_rest` at its anchor: both steps there.
    fn at(anchor_rest: f32, place: (Vec2, f32)) -> Self {
        Self { anchor_rest, before: place, last: place }
    }

    /// Moved on to `place` by a step.
    fn to(&mut self, place: (Vec2, f32)) {
        (self.before, self.last) = (self.last, place);
    }

    /// `by` of the way from the step before the last to the last (0 to 1): the last's own place at 1.
    fn between(&self, by: f32) -> (Vec2, f32) {
        if by >= 1.0 {
            return self.last;
        }
        let (before, last) = (self.before, self.last);
        (before.0.lerp(last.0, by), before.1 + (last.1 - before.1) * by)
    }
}

/// What a floater's footprint met where it was placed (M6 H5b), on the ground of [`Collisions`]' `stamp` with its
/// anchor's rest surface at `rest`: up to [`OWN`] colliders, or `None` if it met more, when the ground never stops
/// it; and whether its whole reach (its tether across and its rise up and down) meets nothing else, when it needs no
/// query a step.
#[derive(Clone, Copy, Debug)]
struct Own {
    stamp: u32,
    rest: f32,
    met: Option<([HitTarget; OWN], usize)>,
    clear: bool,
}

impl Own {
    /// Whether it was asked of ground `stamp` with the anchor's rest surface at `rest`: a water edit moves that.
    fn current(&self, stamp: u32, rest: f32) -> bool {
        self.stamp == stamp && self.rest.to_bits() == rest.to_bits()
    }

    /// Whether everything a query found (`found`, the first of them written into `written`) is the floater's own.
    fn holds(&self, found: usize, written: &[HitTarget]) -> bool {
        match &self.met {
            None => true,
            Some((met, count)) => {
                found <= *count && written[..found].iter().all(|hit| met[..*count].contains(hit))
            }
        }
    }
}

impl Floater {
    /// A floater at `rest` (its instance's transform in the world) that floats as `floats` says.
    #[must_use]
    pub fn new(rest: Mat4, floats: Floats) -> Self {
        let (scale, rotation, translation) = rest.to_scale_rotation_translation();
        let phase = std::f32::consts::TAU * (translation.x * 0.37 + translation.z * 0.61).rem_euclid(1.0);
        Self {
            translation,
            water_anchor: Vec2::new(translation.x, translation.z),
            rotation,
            scale,
            floats,
            phase,
            ride: None,
            held: Pose::REST,
            push: Vec2::ZERO,
            stepped: None,
            own: None,
        }
    }

    /// A zone instance samples and collides in zone coordinates. Only its drawn anchor
    /// and the cap's distance to the camera use the scene's origin.
    pub(crate) fn in_zone(rest: Mat4, floats: Floats, offset: Vec3) -> Self {
        let mut floater = Self::new(rest, floats);
        floater.translation += offset;
        floater
    }

    /// Where it rests, in the world.
    #[must_use]
    pub fn anchor(&self) -> Vec3 {
        self.translation
    }

    /// Where it rests on the water's plane, X and Z.
    fn anchor_xz(&self) -> Vec2 {
        self.water_anchor
    }

    /// Its heading about the vertical: its local +Z's turn, as a hull's bow.
    fn heading(&self) -> Vec2 {
        let ahead = self.rotation * Vec3::Z;
        Vec2::new(ahead.x, ahead.z).try_normalize().unwrap_or(Vec2::Y)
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
        let anchor = self.anchor_xz();
        let Some((anchor_rest, flow)) = twin.column(anchor.x, anchor.y) else { return Pose::REST };
        let tether = self.floats.tether;
        let (place, rest) =
            on_water(twin, anchor, anchor_rest, tether, drift(flow, tether, seconds, self.phase));
        self.ride_at(twin, seconds, anchor_rest, place, rest)
    }

    /// Its riding pose on `twin` at `seconds` where the collision steps left it (M6 H5b): `by` of the way from the
    /// step before the last to the last, the frame's share of the tick the last step reached into. Both places passed
    /// a step's tests, so drawing between them asks nothing; no walk and no column read.
    fn ride_stepped(&self, twin: &WaterTwin, seconds: f32, stepped: &Stepped, by: f32) -> Pose {
        let (place, rest) = stepped.between(by);
        self.ride_at(twin, seconds, stepped.anchor_rest, place, rest)
    }

    /// Its riding pose on `twin` at `seconds` at `place` on the water's plane, over the rest surface `rest`, its
    /// anchor's being `anchor_rest`.
    fn ride_at(&self, twin: &WaterTwin, seconds: f32, anchor_rest: f32, place: Vec2, rest: f32) -> Pose {
        let anchor = self.anchor_xz();
        let (height, slope) = if self.floats.size < FOOTPRINT_SIZE {
            let Some(surface) = twin.surface(place.x, place.y, seconds) else { return Pose::REST };
            (surface.height, surface.slope)
        } else {
            // Bow and stern along its heading (the instance's local +Z, turned), either beam across it, each half
            // its footprint out: a square footprint.
            let ahead = self.heading();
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

/// The rest surface at `to`, if a floater anchored over water resting at `anchor_rest` with `tether` may move there
/// from `from` (over water resting at `from_rest`) in one move (M6 H5b): over water, no fall's face between (its rest
/// surface changing faster than a river's fall's slope over the move) and within its tether of its anchor's rest
/// surface, as a step of a drift's walk is tested ([`on_water`]). One column read.
fn open_water(
    twin: &WaterTwin,
    anchor_rest: f32,
    tether: f32,
    (from, from_rest): (Vec2, f32),
    to: Vec2,
) -> Option<f32> {
    let (rest, _) = twin.column(to.x, to.y)?;
    let face = (rest - from_rest).abs() > FALL_SLOPE * to.distance(from);
    (!face && (rest - anchor_rest).abs() <= tether).then_some(rest)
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

/// The shaders' clock at collision step `tick` (M6 H5b): its seconds, wrapped hourly, as the frame's are.
fn step_seconds(tick: i64) -> f32 {
    shader_time(tick as f64 / f64::from(sapphire_time::TICK_HZ))
}

/// How many pieces no longer than `size` a move of `length` is cut into (M6 H5b), at most [`MOST_PIECES`]: a size
/// below the zone's `MIN_SIZE`, which the cook refuses, would cut its pieces longer than itself instead. At the
/// fastest move `MIN_SIZE` is clamped too, since a step's most is a hair over [`LIP_STEP`] in f32: its two pieces
/// come out a few nanometres longer than its size.
fn pieces(length: f32, size: f32) -> u32 {
    let pieces = (length / size).ceil();
    if pieces.is_nan() || pieces <= 1.0 { 1 } else { (pieces as u32).min(MOST_PIECES) }
}

/// `place` held within `tether` of `anchor` on the water's plane (M6 H5b): a pushed floater stays inside its place's
/// cooked bounds, which H5 grows by its tether across.
fn tethered(anchor: Vec2, place: Vec2, tether: f32) -> Vec2 {
    let out = place - anchor;
    let length = out.length();
    if length > tether { anchor + out * (tether / length) } else { place }
}

/// What the floaters did in the last frame (M6 H5, R9).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FloaterStats {
    /// Floaters placed: the zone's floating instances in its active cells.
    pub placed: u32,
    /// Those that rode the twin this frame, at most the tier's cap; a floater blending to rest past it isn't one.
    pub riding: u32,
    /// Pairs the frame's collision steps pushed apart (M6 H5b), summed over its steps: two floaters, or a floater and
    /// a body in the water, meeting on a step's first pass.
    pub contacts: u32,
    /// Moves the water's edge or the stage's ground stopped, summed over the frame's steps, and places the ground
    /// drew back toward a floater's anchor where it was placed.
    pub ground_stops: u32,
    /// The overlap queries of the stage's ground the frame made: at most [`MOST_PIECES`] a floater a step (a piece
    /// of its move each), only for one that moved with ground in its reach; two at its anchor (its footprint and its
    /// reach), once a ground and water; and where it was placed with ground in its reach, one, and [`HALVINGS`] more
    /// if that met the ground.
    pub ground_queries: u32,
    /// The collision steps the frame ran, at most [`MAX_STEPS`]: none while every rider is moored.
    pub steps: u32,
    /// The time their poses took, the twin's samples and the collisions included: the CPU table's `water twin`.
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
    /// How the riding floaters meet each other, the ground and bodies in the water (M6 H5b).
    pub collisions: Collisions,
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
            collisions: Collisions::default(),
            stats: FloaterStats::default(),
        }
    }
}

impl Floaters {
    /// Poses every placed floater in `world` for the frame on `twin` at `ticks` (the world clock's presented ticks,
    /// which the shaders' clock is in seconds, wrapped hourly), the cap's nearest to `eye` riding, and colliding where
    /// they meet (M6 H5b). Forgets the bodies followed this frame.
    pub(crate) fn pose(&mut self, world: &mut World, twin: &WaterTwin, eye: Vec3, ticks: f64) {
        let stopwatch = sapphire_time::Stopwatch::start();
        let seconds = shader_time(ticks / f64::from(sapphire_time::TICK_HZ));
        let step = self.last_seconds.map_or(0.0, |last| (seconds - last).clamp(0.0, LONGEST_STEP));
        self.last_seconds = Some(seconds);
        if self.query.is_none() && world.components().component_id::<Floater>().is_some() {
            self.query = Some(world.query());
        }
        let Some(query) = &mut self.query else {
            self.stats = FloaterStats::default();
            self.collisions.bodies.clear();
            return;
        };
        self.nearest.clear();
        self.nearest.extend(
            query
                .iter_mut(world)
                .map(|(entity, floater, _)| (floater.anchor().distance_squared(eye), entity)),
        );
        self.nearest.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let riders = if self.on { self.nearest.len().min(self.cap) } else { 0 };
        let mut stats = FloaterStats::default();
        let collide = self.collisions.on && riders > 0;
        if collide {
            self.collisions.run(query, world, twin, ticks, &self.nearest[..riders], &mut stats);
        } else {
            (self.collisions.tick, self.collisions.water) = (None, None);
        }
        // The share of the tick the last step reached into that the frame has come: 1 on a whole tick.
        let by = self.collisions.tick.map_or(1.0, |tick| (1.0 - (tick as f64 - ticks)) as f32);
        for (rank, &(_, entity)) in self.nearest.iter().enumerate() {
            let Ok((_, mut floater, mut transform)) = query.get_mut(world, entity) else { continue };
            let rides = rank < riders;
            let wanted = if rides { 1.0 } else { 0.0 };
            let ride = match (floater.ride, self.on) {
                // Placed this frame, or the arm off: nothing drew it otherwise.
                (None, _) | (_, false) => wanted,
                (Some(ride), true) if rides => (ride + step / BLEND_SECONDS).min(1.0),
                (Some(ride), true) => (ride - step / BLEND_SECONDS).max(0.0),
            };
            floater.ride = Some(ride);
            let pose = if rides {
                stats.riding += 1;
                // Between the places the steps left it; with collisions off, or over no water, as M6 H5 rides it.
                let live = match floater.stepped {
                    Some(stepped) if collide => floater.ride_stepped(twin, seconds, &stepped, by),
                    _ => floater.ride(twin, seconds),
                };
                floater.held = live;
                live.from_rest(ride)
            } else {
                // Past the cap it collides no more, and starts afresh if it rides again.
                (floater.push, floater.stepped) = (Vec2::ZERO, None);
                floater.held.from_rest(ride)
            };
            let drawn = RenderTransform(floater.transform(pose));
            transform.set_if_neq(drawn);
        }
        self.collisions.bodies.clear();
        stats.placed = self.nearest.len() as u32;
        stats.time = stopwatch.elapsed();
        self.stats = stats;
    }

    /// Names every placed floater, riding or at rest, as casting into the fresh cascades alone
    /// ([`CasterReach::Fresh`]): sent every frame, so a renderer made again, or a floater's cell come back, has
    /// it at once.
    pub(crate) fn cast_near(&self, reaches: &mut Vec<(InstanceId, CasterReach)>) {
        reaches.extend(self.nearest.iter().map(|&(_, entity)| (instance_id(entity), CasterReach::Fresh)));
    }
}

/// A body in the water this frame (M6 H5b), by its id, as a show followed it: where it stands on the water's plane
/// if it's in the water, `None` if it isn't (under it, or on dry ground).
#[derive(Clone, Copy, Debug)]
struct Body {
    id: u64,
    at: Option<Vec2>,
}

/// A riding floater in a frame's collision steps (M6 H5b): what the steps read of it, and where they put it.
#[derive(Clone, Copy, Debug)]
struct Mover {
    entity: Entity,
    anchor: Vec2,
    /// Its anchor's rest surface, and the current there.
    anchor_rest: f32,
    flow: Vec2,
    /// Its footprint's: half its size.
    radius: f32,
    tether: f32,
    phase: f32,
    /// Its heading about the vertical, which turns its footprint's box.
    turn: Quat,
    push: Vec2,
    /// Where the steps placed it and left it.
    stepped: Option<Stepped>,
    own: Option<Own>,
    /// The step's: where the current carries it (its drift, unwalked) and where it's pushed.
    base: Vec2,
    target: Vec2,
}

impl Mover {
    /// Whether it may move: one with no tether is moored.
    fn free(&self) -> bool {
        self.tether > 0.0
    }

    /// Whether nothing on the ground but its own colliders lies in its whole reach, so a move asks nothing.
    fn clear(&self) -> bool {
        self.own.is_some_and(|own| own.clear)
    }

    /// The rest surface at `to`, if it may move there from `from` in one move ([`open_water`]).
    fn open_water(&self, twin: &WaterTwin, from: (Vec2, f32), to: Vec2) -> Option<f32> {
        open_water(twin, self.anchor_rest, self.tether, from, to)
    }

    /// Its footprint's box at `at` on the water whose rest surface there is `rest`, in the world: over the water, so
    /// the bed under it never meets it.
    fn footprint(&self, at: Vec2, rest: f32) -> (Shape, sapphire_physics::Pose) {
        let half_extents = Vec3::new(self.radius, GROUND_HALF_HEIGHT, self.radius);
        let middle = Vec3::new(at.x, rest + GROUND_LIFT + GROUND_HALF_HEIGHT, at.y);
        (Shape::Box { half_extents }, sapphire_physics::Pose::new(middle, self.turn))
    }

    /// The box over its whole reach, in the world: its tether across (and its footprint's turned corners), and from
    /// its tether below its anchor's rest surface to its tether above it, its footprint's box over each.
    fn reach(&self) -> (Shape, sapphire_physics::Pose) {
        let across = self.radius * std::f32::consts::SQRT_2 + self.tether;
        let half_extents = Vec3::new(across, GROUND_HALF_HEIGHT + self.tether, across);
        let middle =
            Vec3::new(self.anchor.x, self.anchor_rest + GROUND_LIFT + GROUND_HALF_HEIGHT, self.anchor.y);
        (Shape::Box { half_extents }, sapphire_physics::Pose::new(middle, Quat::IDENTITY))
    }
}

/// How the riding floaters meet each other, the stage's ground and the bodies in the water (M6 H5b), on fixed steps
/// of the world clock's presented ticks, each step's drift on the shaders' clock (see the [module docs](self)).
pub(crate) struct Collisions {
    /// Whether they collide (`--floater-collisions`, development builds); off, each rides as M6 H5 left it.
    pub on: bool,
    /// The zone's statics as the stage stands on them (`Scene::stand_on`), and their stamp: each ground given takes
    /// the next, so what a floater met where it was placed is asked again.
    ground: Option<Arc<PhysicsWorld>>,
    stamp: u32,
    /// The bodies the frame's shows followed, forgotten after its poses.
    bodies: Vec<Body>,
    /// A body's footprint's radius: the default movement profile's capsule's.
    body_radius: f32,
    /// The last collision step's tick (the world clock's presented ticks, whole), `None` before the first.
    tick: Option<i64>,
    /// The water the last steps ran on, forgotten when no rider collides: a twin whose shapes differ (a water edit)
    /// places every rider afresh.
    water: Option<WaterTwin>,
    /// The frame's movers, their footprints' west edges west to east, and the pairs whose boxes meet: kept, so a
    /// frame allocates nothing.
    movers: Vec<Mover>,
    sweep: Vec<(f32, usize)>,
    pairs: Vec<(usize, usize)>,
}

impl Default for Collisions {
    fn default() -> Self {
        Self {
            on: true,
            ground: None,
            stamp: 0,
            bodies: Vec::with_capacity(MAX_BODIES),
            body_radius: sapphire_moves::ControllerProfile::default().radius,
            tick: None,
            water: None,
            movers: Vec::new(),
            sweep: Vec::new(),
            pairs: Vec::new(),
        }
    }
}

impl Collisions {
    /// Follows body `id` this frame: in the water at `at` (in the world), or out of it with `None`. A body followed
    /// twice keeps the place it was last given; past [`MAX_BODIES`] a body in the water takes the slot of one out of
    /// it, and one out of it isn't followed. Allocates nothing.
    pub(crate) fn follow(&mut self, id: u64, at: Option<Vec3>) {
        let at = at.filter(|at| at.is_finite()).map(|at| Vec2::new(at.x, at.z));
        if let Some(body) = self.bodies.iter_mut().find(|body| body.id == id) {
            body.at = at.or(body.at);
        } else if self.bodies.len() < MAX_BODIES {
            self.bodies.push(Body { id, at });
        } else if at.is_some()
            && let Some(dry) = self.bodies.iter_mut().find(|body| body.at.is_none())
        {
            *dry = Body { id, at };
        }
    }

    /// Whether body `id` was followed this frame.
    pub(crate) fn follows(&self, id: u64) -> bool {
        self.bodies.iter().any(|body| body.id == id)
    }

    /// The ground that stops a floater from the next frame: the zone's statics, presentation's copy, or none
    /// (`Scene::stand_on`, a trip's, and `Scene::ik_on`, a fight's stand's since M6 Z3).
    pub(crate) fn stand_on(&mut self, ground: Option<Arc<PhysicsWorld>>) {
        self.ground = ground;
        self.stamp = self.stamp.wrapping_add(1);
    }

    /// The ground that stops a floater, which the water twin's camera reads its bodies' floors in too (after M6 Z3's
    /// review).
    pub(crate) fn ground(&self) -> Option<&Arc<PhysicsWorld>> {
        self.ground.as_ref()
    }

    /// Runs the collision steps the presented `ticks` reach into for `riders` (the cap's, by entity), at most
    /// [`MAX_STEPS`], counting into `stats`: each step's tick is a whole tick, the last the one the frame's ticks reach
    /// into, so a frame on a whole tick runs its own and is drawn at its place. A rider not yet placed (on the first
    /// frame, the clock gone back or jumped on by more than [`LONGEST_JUMP`], joining the cap, a new ground, or a water
    /// edit that changed a body's shape) is placed first, at the tick before the frame's first step, where its current
    /// carries it, clear of the ground ([`Self::place`]). A twin made anew with the same shapes (a water material or a
    /// coast map loaded) places nothing afresh: a column reads only the shapes.
    fn run(
        &mut self,
        query: &mut QueryState<(Entity, &'static mut Floater, &'static mut RenderTransform)>,
        world: &mut World,
        twin: &WaterTwin,
        ticks: f64,
        riders: &[(f32, Entity)],
        stats: &mut FloaterStats,
    ) {
        let tick = ticks.ceil() as i64;
        let fresh = self.tick.is_none_or(|last| tick < last || tick - last > LONGEST_JUMP);
        // A water edit (a body's shape changed) leaves every place on the old water, under its anchor or not; a twin
        // made anew with the same shapes keeps them, compared only on the frame it changes.
        let same = self.water.as_ref().is_some_and(|water| water.same_bodies(twin));
        let new_water = !same && self.water.as_ref().is_none_or(|water| !water.same_shapes(twin));
        if !same {
            self.water = Some(twin.clone());
        }
        let first = match self.tick {
            Some(last) if !fresh => (last + 1).max(tick + 1 - i64::from(MAX_STEPS)),
            _ => tick + 1,
        };
        self.tick = Some(tick);
        self.movers.clear();
        for &(_, entity) in riders {
            let Ok((_, mut floater, _)) = query.get_mut(world, entity) else { continue };
            let anchor = floater.anchor_xz();
            if fresh || new_water {
                (floater.push, floater.stepped) = (Vec2::ZERO, None);
            }
            let Some((anchor_rest, flow)) = twin.column(anchor.x, anchor.y) else { continue };
            let heading = floater.heading();
            self.movers.push(Mover {
                entity,
                anchor,
                anchor_rest,
                flow,
                radius: floater.floats.size * 0.5,
                tether: floater.floats.tether,
                phase: floater.phase,
                turn: Quat::from_rotation_y(heading.x.atan2(heading.y)),
                push: floater.push,
                stepped: floater.stepped,
                own: floater.own.filter(|own| own.stamp == self.stamp),
                base: anchor,
                target: anchor,
            });
        }
        self.place(twin, step_seconds(first - 1), stats);
        // Moored floaters alone never move, whatever meets them: no step has anything to do.
        if self.movers.iter().any(Mover::free) {
            for tick in first..=tick {
                self.step(twin, step_seconds(tick), stats);
                stats.steps += 1;
            }
        }
        for mover in &self.movers {
            if let Ok((_, mut floater, _)) = query.get_mut(world, mover.entity) {
                (floater.push, floater.stepped, floater.own) = (mover.push, mover.stepped, mover.own);
            }
        }
    }

    /// Asks the ground what each free mover's footprint meets at its anchor where that isn't known of this ground and
    /// water (two queries), placing it afresh, and places each mover not yet placed, at `seconds` on the shaders'
    /// clock: H5's walk of its drift ([`on_water`]) once, and where ground lies in its reach, one query of where that
    /// lands; if that meets ground, the place is drawn back toward its anchor, whose footprint meets only its own,
    /// by [`HALVINGS`] halvings, each a query, to the furthest found clear. So a floater is never placed, and so never
    /// drawn, inside the ground, and every later move ends clear of it too.
    fn place(&mut self, twin: &WaterTwin, seconds: f32, stats: &mut FloaterStats) {
        let ground = self.ground.as_deref();
        for mover in &mut self.movers {
            // A moored one never moves, so never asks.
            if let Some(ground) = ground
                && mover.free()
                && mover.own.is_none_or(|own| !own.current(self.stamp, mover.anchor_rest))
            {
                stats.ground_queries += 2;
                mover.own = Some(own_at(ground, mover, self.stamp));
                (mover.stepped, mover.push) = (None, Vec2::ZERO);
            }
            if mover.stepped.is_some() {
                continue;
            }
            let base = mover.anchor + drift(mover.flow, mover.tether, seconds, mover.phase);
            let mut placed =
                on_water(twin, mover.anchor, mover.anchor_rest, mover.tether, base - mover.anchor);
            if placed.0 != mover.anchor
                && !mover.clear()
                && let Some(ground) = ground
            {
                stats.ground_queries += 1;
                if !clear_of(ground, mover, placed.0, placed.1) {
                    stats.ground_stops += 1;
                    let (mut clear, mut off) = ((mover.anchor, mover.anchor_rest), placed.0);
                    for _ in 0..HALVINGS {
                        let middle = 0.5 * (clear.0 + off);
                        stats.ground_queries += 1;
                        match twin.column(middle.x, middle.y) {
                            Some((rest, _)) if clear_of(ground, mover, middle, rest) => {
                                clear = (middle, rest)
                            }
                            _ => off = middle,
                        }
                    }
                    placed = clear;
                }
            }
            (mover.stepped, mover.push) = (Some(Stepped::at(mover.anchor_rest, placed)), placed.0 - base);
        }
    }

    fn find_pairs(&mut self) {
        // The pairs whose footprints' boxes meet, by a sweep west to east (ties by entity, so the eye's ranking never
        // counts), one free at least.
        self.sweep.clear();
        self.sweep.extend(
            self.movers.iter().enumerate().map(|(index, mover)| (mover.target.x - mover.radius, index)),
        );
        let movers = &self.movers;
        self.sweep.sort_unstable_by(|a, b| {
            a.0.total_cmp(&b.0).then_with(|| movers[a.1].entity.cmp(&movers[b.1].entity))
        });
        self.pairs.clear();
        for (at, &(_, first)) in self.sweep.iter().enumerate() {
            let a = &self.movers[first];
            let east = a.target.x + a.radius;
            for &(west, second) in &self.sweep[at + 1..] {
                if west > east {
                    break;
                }
                let b = &self.movers[second];
                if (a.free() || b.free()) && (a.target.y - b.target.y).abs() < a.radius + b.radius {
                    let ordered = a.entity < b.entity;
                    self.pairs.push(if ordered { (first, second) } else { (second, first) });
                }
            }
        }
    }

    /// One collision step at `seconds` on the shaders' clock: each mover where its current carries it (its drift,
    /// unwalked), its push shrunk by the step's share of [`RETURN_SECONDS`]; [`PASSES`] passes pushing apart the
    /// pairs that meet, out of the bodies in the water and back within the tethers; then each moves on from where it
    /// was toward there, no further than [`MOST_SPEED`] allows (with ground in its reach, in pieces no longer than its
    /// size, each tested), unless the water's edge or the stage's ground stops it.
    fn step(&mut self, twin: &WaterTwin, seconds: f32, stats: &mut FloaterStats) {
        for mover in &mut self.movers {
            mover.base = mover.anchor + drift(mover.flow, mover.tether, seconds, mover.phase);
            mover.target = mover.base + mover.push * SETTLE;
        }
        let mut refresh = true;
        for pass in 0..PASSES {
            // A body can push a target into a neighbor outside the previous sweep.
            if refresh {
                self.find_pairs();
                refresh = false;
            }
            let first_pass = u32::from(pass == 0);
            for &(i, j) in &self.pairs {
                let (a, b) = (&self.movers[i], &self.movers[j]);
                let between = b.target - a.target;
                let distance = between.length();
                let overlap = a.radius + b.radius - distance;
                if overlap <= 0.0 {
                    continue;
                }
                stats.contacts += first_pass;
                // Each by half the overlap, or the free one by all of it; at one place, apart along X.
                let way = if distance > 0.0 { between / distance } else { Vec2::X };
                let share = match (a.free(), b.free()) {
                    (true, true) => 0.5,
                    (true, false) => 1.0,
                    _ => 0.0,
                };
                self.movers[i].target -= way * (overlap * share);
                self.movers[j].target += way * (overlap * (1.0 - share));
            }
            for body in self.bodies.iter().filter_map(|body| body.at) {
                for mover in self.movers.iter_mut().filter(|mover| mover.free()) {
                    let out = mover.target - body;
                    let (distance, reach) = (out.length(), mover.radius + self.body_radius);
                    if distance >= reach {
                        continue;
                    }
                    stats.contacts += first_pass;
                    let way = if distance > 0.0 {
                        out / distance
                    } else {
                        (mover.base - body).try_normalize().unwrap_or(Vec2::X)
                    };
                    mover.target = body + way * reach;
                    refresh = true;
                }
            }
            for mover in &mut self.movers {
                mover.target = tethered(mover.anchor, mover.target, mover.tether);
            }
        }
        let ground = self.ground.as_deref();
        for mover in &mut self.movers {
            let Some(mut stepped) = mover.stepped else { continue };
            let from = stepped.last;
            let most = MOST_SPEED * STEP_SECONDS;
            let way = mover.target - from.0;
            let length = way.length();
            let to = if length > most { from.0 + way * (most / length) } else { mover.target };
            if to == from.0 {
                stepped.to(from);
                (mover.stepped, mover.push) = (Some(stepped), from.0 - mover.base);
                continue;
            }
            // With ground in its reach the move is cut into pieces no longer than the floater's own size, so each
            // piece's footprint where it goes meets its footprint where the last left it, and the line between their
            // middles lies within the two: it can't step over a rock thinner than the move, nor into a closed mesh
            // past its surface. A floater is at least `MIN_SIZE`, so that's at most [`MOST_PIECES`].
            let asks = ground.is_some() && !mover.clear();
            let pieces = if asks { pieces(to.distance(from.0), 2.0 * mover.radius) } else { 1 };
            let mut place = from;
            for piece in 1..=pieces {
                let end = if piece == pieces { to } else { from.0.lerp(to, piece as f32 / pieces as f32) };
                // The walk's test on this piece; one that leaves the water is halved to find where it does.
                let start = place;
                let mut next = start;
                match mover.open_water(twin, start, end) {
                    Some(rest) => next = (end, rest),
                    None => {
                        let mut off = end;
                        for _ in 0..HALVINGS {
                            let middle = 0.5 * (next.0 + off);
                            match mover.open_water(twin, start, middle) {
                                Some(rest) => next = (middle, rest),
                                None => off = middle,
                            }
                        }
                    }
                }
                if next.0 == start.0 {
                    break;
                }
                if asks && let Some(ground) = ground {
                    stats.ground_queries += 1;
                    if !clear_of(ground, mover, next.0, next.1) {
                        break;
                    }
                }
                place = next;
                if next.0 != end {
                    break;
                }
            }
            stats.ground_stops += u32::from(place.0 != to);
            stepped.to(place);
            (mover.stepped, mover.push) = (Some(stepped), place.0 - mover.base);
        }
    }
}

/// What `mover`'s footprint meets on `ground` at its anchor, where it was placed, and whether its whole reach meets
/// anything else, as of ground stamp `stamp`: two overlap queries.
fn own_at(ground: &PhysicsWorld, mover: &Mover, stamp: u32) -> Own {
    let (shape, pose) = mover.footprint(mover.anchor, mover.anchor_rest);
    let mut met = [HitTarget::Static(sapphire_physics::ColliderId(0)); OWN];
    let found = ground.uncounted_for_presentation(|ground| ground.overlap(&shape, pose, &GROUND, &mut met));
    let mut own = Own {
        stamp,
        rest: mover.anchor_rest,
        met: (found.found <= OWN).then_some((met, found.found)),
        clear: true,
    };
    let (shape, pose) = mover.reach();
    let mut reached = [HitTarget::Static(sapphire_physics::ColliderId(0)); OWN + 1];
    let found =
        ground.uncounted_for_presentation(|ground| ground.overlap(&shape, pose, &GROUND, &mut reached));
    own.clear = own.holds(found.found, &reached[..found.written]);
    own
}

/// Whether `mover`'s footprint at `to`, over water resting at `rest`, meets nothing on `ground` but its own: one
/// overlap query, kept out of the ground's own counters (presentation's, between fixed steps).
fn clear_of(ground: &PhysicsWorld, mover: &Mover, to: Vec2, rest: f32) -> bool {
    let Some(own) = mover.own else { return true };
    let (shape, pose) = mover.footprint(to, rest);
    let mut met = [HitTarget::Static(sapphire_physics::ColliderId(0)); OWN + 1];
    let found = ground.uncounted_for_presentation(|ground| ground.overlap(&shape, pose, &GROUND, &mut met));
    own.holds(found.found, &met[..found.written])
}

#[cfg(test)]
mod tests {
    use sapphire_look::water::{MAX_AMPLITUDE, MAX_WAVES, ResolvedWaves, Wave, WaveSet};
    use sapphire_zone::water::{RiverPoint, WaterShape};

    use super::*;
    use crate::water::{TwinBody, UnderLook};

    /// A body of `shape` with `storm`'s waves, and no coast.
    fn body(shape: WaterShape, storm: ResolvedWaves) -> TwinBody {
        TwinBody { shape, storm, coast: None, under: UnderLook::default(), frozen: false }
    }

    /// One long wave along X over a lake 100 m about the origin, and a river along +Z west of it.
    fn twin(share: f32) -> WaterTwin {
        twin_with_lake(share, 0.0)
    }

    /// [`twin`]'s, its lake resting at `lake` metres.
    fn twin_with_lake(share: f32, lake: f32) -> WaterTwin {
        let wave =
            Wave { direction: [1.0, 0.0], wavelength: 20.0, amplitude: 0.3, steepness: 0.5, speed: None };
        let storm = WaveSet::new(&[wave], &[]).expect("valid").resolve();
        let outline = vec![[-50.0, -50.0], [50.0, -50.0], [50.0, 50.0], [-50.0, 50.0]];
        let lake = body(WaterShape::Lake { outline, height: lake }, storm);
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

    /// A floater on ice (M6 V6) keeps its placed transform in a storm (after M6 Z3's review): the ice is flat and
    /// still, so it neither bobs, tilts nor drifts, small or large, tethered or not.
    #[test]
    fn a_floater_on_ice_keeps_its_place_in_a_storm() {
        let wave =
            Wave { direction: [1.0, 0.0], wavelength: 20.0, amplitude: 0.3, steepness: 0.5, speed: None };
        let storm = WaveSet::new(&[wave], &[]).expect("valid").resolve();
        let outline = vec![[-50.0, -50.0], [50.0, -50.0], [50.0, 50.0], [-50.0, 50.0]];
        let ice = TwinBody { frozen: true, ..body(WaterShape::Lake { outline, height: 0.0 }, storm) };
        let point = |z: f32| RiverPoint { at: [-100.0, 0.0, z], width: 20.0, speed: 2.0 };
        let river = TwinBody {
            frozen: true,
            ..body(WaterShape::River { points: vec![point(-50.0), point(50.0)] }, storm)
        };
        let twin = WaterTwin::new(vec![ice, river]);
        twin.follow(1.0, MAX_WAVES, MAX_WAVES);
        let floaters = [
            floater(Vec3::new(3.0, 0.0, -7.0), 1.0, 0.0),
            floater(Vec3::new(-4.0, 0.0, 9.0), 4.0, 2.0),
            floater(Vec3::new(-100.0, 0.0, 0.0), 1.0, 6.0),
        ];
        for step in 0..40 {
            let seconds = step as f32 * 0.37 + 1800.0;
            for floater in &floaters {
                assert_eq!(floater.ride(&twin, seconds), Pose::REST, "{floater:?} at {seconds}");
            }
        }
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
                .reach(sapphire_zone::Bounds { min: [0.0; 3], max: [0.0; 3] }, [0.0; 3]);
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
        floaters.pose(&mut world, &twin, Vec3::ZERO, 600.0);
        assert_eq!((floaters.stats.placed, floaters.stats.riding), (3, 2));
        assert_eq!(twin.take_evaluations(), 2, "the cap's two");
        assert_ne!(drawn(&world, near[0]), rest(&world, near[0]), "the nearest rides");
        assert_ne!(drawn(&world, near[1]), rest(&world, near[1]));
        assert_eq!(drawn(&world, near[2]), rest(&world, near[2]), "past the cap: at rest");
        // The eye moves to the far side: the first floater leaves the cap and blends to rest from where it rode.
        let held = drawn(&world, near[0]);
        floaters.pose(&mut world, &twin, Vec3::new(12.0, 0.0, 0.0), 606.0);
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
            floaters.pose(&mut world, &twin, Vec3::new(12.0, 0.0, 0.0), 600.0 + f64::from(step) * 6.0);
        }
        assert_eq!(drawn(&world, near[0]), rest(&world, near[0]), "at rest after the blend");
        assert_eq!(floaters.stats.riding, 2);
        // The arm off: every one at rest at once, no sample.
        floaters.on = false;
        twin.take_evaluations();
        floaters.pose(&mut world, &twin, Vec3::ZERO, 660.0);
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
        floaters.pose(&mut world, &twin(1.0), Vec3::ZERO, 60.0);
        assert!(world.components().component_id::<Floater>().is_none());
        assert_eq!((floaters.stats.placed, floaters.stats.riding), (0, 0));
    }

    /// The presented ticks a run of collision tests starts at: half an hour in, so the shaders' seconds are as coarse
    /// as a long session's.
    const START: f64 = 1800.0 * 60.0;

    /// Spawns `floaters` in a new world, drawn at rest.
    fn spawned(floaters: &[Floater]) -> (World, Vec<Entity>) {
        let mut world = World::new();
        let entities = floaters
            .iter()
            .map(|floater| {
                world.spawn((RenderTransform(floater.transform(Pose::REST)), floater.clone())).id()
            })
            .collect();
        (world, entities)
    }

    /// Where `entity` is drawn on the water's plane, X and Z.
    fn drawn_place(world: &World, entity: Entity) -> Vec2 {
        let at = world.get::<RenderTransform>(entity).expect("drawn").0.w_axis;
        Vec2::new(at.x, at.z)
    }

    /// Frame `frame` of a run at `hertz` (a divisor of 60) in presented ticks: whole collision steps from [`START`],
    /// so two rates reach the same ticks.
    fn ticks_at(frame: u32, hertz: u32) -> f64 {
        START + f64::from(frame * (60 / hertz))
    }

    /// Two tethered floaters on a river whose drifts carry them into each other (the upstream one on the longer
    /// tether, so its drift reaches the other's place, swaying across by more): they push apart, each by half the
    /// overlap, and end touching, each within its tether; the same at 30 and 60 frames a second, to the bit, since the
    /// steps are the shaders' clock's. Without collisions they overlap.
    #[test]
    fn two_floaters_drifting_into_each_other_end_apart_touching_at_any_frame_rate() {
        let twin = twin(1.0);
        // The same sway's phase for both: their anchors 1/0.61 m apart along the current.
        let pair = [
            floater(Vec3::new(-100.0, 0.0, 0.0), 1.0, 3.0),
            floater(Vec3::new(-100.0, 0.0, 100.0 / 61.0), 1.0, 1.0),
        ];
        let run = |hertz: u32, collide: bool| {
            let (mut world, entities) = spawned(&pair);
            let mut floaters = Floaters::default();
            floaters.collisions.on = collide;
            let (mut contacts, mut steps) = (0, 0);
            for frame in 0..=3 * hertz {
                floaters.pose(&mut world, &twin, Vec3::ZERO, ticks_at(frame, hertz));
                (contacts, steps) = (contacts + floaters.stats.contacts, steps + floaters.stats.steps);
                for (entity, floater) in entities.iter().zip(&pair) {
                    let out =
                        drawn_place(&world, *entity) - Vec2::new(floater.anchor().x, floater.anchor().z);
                    assert!(out.length() <= floater.floats.tether + 1e-4, "within its tether: {out}");
                }
            }
            let transforms = [entities[0], entities[1]]
                .map(|entity| world.get::<RenderTransform>(entity).expect("drawn").0);
            let apart = drawn_place(&world, entities[0]).distance(drawn_place(&world, entities[1]));
            (transforms, apart, contacts, steps)
        };
        let (at_60, apart, contacts, steps) = run(60, true);
        assert_eq!(steps, 180, "a step a frame at 60 Hz, none on the first");
        assert!(contacts > 100, "they met on most steps: {contacts}");
        assert!((apart - 1.0).abs() < 0.01, "touching: {apart} m between footprints of 0.5 m each");
        let (at_30, _, contacts_30, steps_30) = run(30, true);
        assert_eq!((steps_30, contacts_30), (steps, contacts), "two steps a frame at 30 Hz");
        assert_eq!(at_30, at_60, "the same poses at 30 and 60 Hz");
        let (_, through, contacts, _) = run(60, false);
        assert!(through < 0.9 && contacts == 0, "without collisions they overlap: {through} m");
    }

    /// The raft the rock tests sway into a rock standing in the river: its sway carries it 1.2 m west of its anchor at
    /// most; the rock's east face is 1.2 m west of it, so a footprint 0.4 m from its middle meets it 0.8 m out.
    fn raft_and_rock() -> (Floater, Arc<PhysicsWorld>) {
        use sapphire_physics::{ColliderId, StaticCollider, StaticShape};

        let raft = floater(Vec3::new(-100.0, 0.0, 0.0), 0.8, 3.0);
        let rock = StaticCollider {
            id: ColliderId(0),
            shape: StaticShape::Convex(Shape::Box { half_extents: Vec3::new(0.9, 1.0, 2.5) }),
            pose: sapphire_physics::Pose::at(Vec3::new(-102.1, 0.0, 2.5)),
            memberships: Group::World.mask(),
        };
        (raft, Arc::new(PhysicsWorld::new(vec![rock], 0).expect("a rock")))
    }

    /// What a run of the raft showed: the westmost and eastmost it was drawn, the furthest it was drawn from one frame
    /// to the next, its ground stops, queries and steps.
    #[derive(Debug, Default)]
    struct RaftRun {
        west: f32,
        east: f32,
        jump: f32,
        stops: u32,
        queries: u32,
        steps: u32,
    }

    /// The raft over `seconds` at `hertz` frames a second from `start` presented ticks, on `ground`.
    fn raft_run(ground: Option<Arc<PhysicsWorld>>, start: f64, hertz: u32, seconds: u32) -> RaftRun {
        let (raft, _) = raft_and_rock();
        let twin = twin(1.0);
        let (mut world, entities) = spawned(std::slice::from_ref(&raft));
        let mut floaters = Floaters::default();
        floaters.collisions.stand_on(ground);
        let mut run = RaftRun { west: f32::MAX, east: f32::MIN, ..RaftRun::default() };
        let mut last = None::<Vec2>;
        for frame in 0..=seconds * hertz {
            floaters.pose(&mut world, &twin, Vec3::ZERO, start + f64::from(frame) * 60.0 / f64::from(hertz));
            let place = drawn_place(&world, entities[0]);
            (run.west, run.east) = (run.west.min(place.x), run.east.max(place.x));
            if let Some(last) = last {
                run.jump = run.jump.max(place.distance(last));
            }
            last = Some(place);
            run.stops += floaters.stats.ground_stops;
            run.queries += floaters.stats.ground_queries;
            run.steps += floaters.stats.steps;
        }
        run
    }

    /// A tethered floater swaying across a river into a rock standing in the water stops at it, its footprint
    /// against the rock's face, and sways back away from it; without the stage's ground it sways through. One query a
    /// step while it moves, and three where it was placed (the rock lies in its reach: its footprint and reach at its
    /// anchor, and where it was placed).
    #[test]
    fn a_floater_drifting_into_a_rock_stops_at_it() {
        let (_, rock) = raft_and_rock();
        let run = raft_run(Some(rock), START, 60, 10);
        assert!(run.west >= -100.8 - 1e-3, "never into the rock: {run:?}");
        assert!(run.west < -100.8 + 0.05, "against it: {run:?}");
        assert!(run.stops > 0, "the rock stopped it");
        assert!(
            run.queries <= run.steps + 3 && run.queries > run.steps / 2,
            "a query a step it moved, three where placed: {run:?}"
        );
        let through = raft_run(None, START, 60, 10);
        assert!(
            through.west < -101.15 && through.stops == 0 && through.queries == 0,
            "no ground: {through:?}"
        );
    }

    /// Started at its sway's westmost (two seconds on from [`START`], a quarter of [`SWAY_SECONDS`]), where its current
    /// would carry it 0.4 m into the rock, the raft is placed drawn back toward its anchor, clear of it, and is never
    /// drawn inside it; as the sway turns it leaves the rock and sways back east. M6 H5's walk alone placed it inside,
    /// where every move had to end clear, so it never moved again.
    #[test]
    fn a_floater_placed_against_a_rock_starts_clear_of_it_and_leaves() {
        let (_, rock) = raft_and_rock();
        let run = raft_run(Some(rock), START + 120.0, 60, 10);
        assert!(run.west >= -100.8 - 1e-3, "never drawn into the rock: {run:?}");
        assert!(run.stops > 0, "placed back, then stopped by the rock: {run:?}");
        assert!(run.east > -99.0, "it sways back east: {run:?}");
    }

    /// With ground in its reach, drawn at 144 frames a second, the raft moves smoothly between its steps, by no more
    /// a frame than its sway's fastest (0.4 of its 3 m tether over [`SWAY_SECONDS`], about 6.5 mm a frame) and a
    /// quarter more, never by a step's jump (about 16 mm at the sway's fastest); and never into the rock.
    #[test]
    fn a_floater_with_ground_in_its_reach_moves_smoothly_at_144_hz() {
        let (_, rock) = raft_and_rock();
        let fastest = 0.4 * 3.0 * std::f32::consts::TAU / SWAY_SECONDS / 144.0;
        for start in [START, START + 120.0] {
            let run = raft_run(Some(Arc::clone(&rock)), start, 144, 10);
            assert!(run.west >= -100.8 - 1e-3, "never drawn into the rock: {run:?}");
            assert!(run.jump <= fastest * 1.25, "no jump: {run:?} against {fastest} a frame");
        }
    }

    #[test]
    fn a_shifted_zone_moves_the_draw_but_keeps_the_water_sample() {
        let water = twin(1.0);
        let anchor = Vec3::new(3.0, 0.0, -7.0);
        let offset = Vec3::new(-100.0, -5.0, 80.0);
        let local = floater(anchor, 1.0, 2.0);
        let moved = Floater::in_zone(Mat4::from_translation(anchor), local.floats, offset);
        let (mut world, entities) = spawned(&[local, moved]);
        let mut riders = Floaters::default();
        riders.collisions.on = false;
        for ticks in [0.0, 10.5, 103.0] {
            riders.pose(&mut world, &water, Vec3::ZERO, ticks);
            let [a, b] = [0, 1].map(|at| world.get::<RenderTransform>(entities[at]).unwrap().0);
            assert!((Mat4::from_translation(offset) * a).abs_diff_eq(b, 1e-5));
        }
    }

    #[test]
    fn a_swimmer_cannot_push_a_free_floater_through_its_neighbor_in_one_step() {
        let water = twin(0.0);
        let (mut world, pair) = spawned(&[floater(Vec3::ZERO, 1.0, 2.0), floater(Vec3::X * 1.02, 1.0, 2.0)]);
        let mut riders = Floaters::default();
        riders.pose(&mut world, &water, Vec3::ZERO, ticks_at(0, 60));
        riders.collisions.follow(7, Some(Vec3::new(-0.5, -0.5, 0.0)));
        riders.pose(&mut world, &water, Vec3::ZERO, ticks_at(1, 60));
        let [a, b] = [0, 1].map(|at| drawn_place(&world, pair[at]));
        assert!(a.x > 0.0 && b.x > 1.02 && a.distance(b) >= 1.0);
    }

    /// A body wading beside a tethered floater on the lake pushes it out of its footprint, while the body is drawn
    /// where it was; gone, the floater drifts back to its anchor over [`RETURN_SECONDS`].
    #[test]
    fn a_wading_body_pushes_a_floater_out_and_stays_where_it_is() {
        let twin = twin(1.0);
        let crate_ = floater(Vec3::new(3.0, 0.0, -7.0), 1.0, 2.0);
        let (mut world, entities) = spawned(std::slice::from_ref(&crate_));
        let feet = Vec3::new(3.4, -0.5, -7.1);
        let body = world.spawn(RenderTransform(Mat4::from_translation(feet))).id();
        let mut floaters = Floaters::default();
        let reach = 0.5 + floaters.collisions.body_radius;
        let wading = Vec2::new(feet.x, feet.z);
        let mut contacts = 0;
        for frame in 0..=60 {
            floaters.collisions.follow(7, Some(feet));
            floaters.pose(&mut world, &twin, Vec3::ZERO, ticks_at(frame, 60));
            contacts += floaters.stats.contacts;
        }
        let place = drawn_place(&world, entities[0]);
        assert!(place.distance(wading) >= reach - 1e-3, "out of its footprint: {place}");
        assert!(place.distance(Vec2::new(3.0, -7.0)) <= 2.0 + 1e-4, "within its tether");
        assert!(contacts > 0);
        assert_eq!(
            world.get::<RenderTransform>(body).expect("drawn").0,
            Mat4::from_translation(feet),
            "not pushed"
        );
        // Out of the water (or followed no more), it pushes nothing, and the floater drifts back.
        for frame in 61..=400 {
            floaters.collisions.follow(7, None);
            floaters.pose(&mut world, &twin, Vec3::ZERO, ticks_at(frame, 60));
            assert_eq!(floaters.stats.contacts, 0);
        }
        let home = drawn_place(&world, entities[0]).distance(Vec2::new(3.0, -7.0));
        assert!(home < 0.02, "back at its anchor: {home} m off");
    }

    /// At most [`MAX_BODIES`] are followed a frame: past it a body in the water takes the slot of one out of it, and
    /// one out of it isn't followed; a body followed twice keeps the place it was given in the water.
    #[test]
    fn a_body_in_the_water_takes_a_dry_ones_slot() {
        let mut collisions = Collisions::default();
        for id in 0..MAX_BODIES as u64 {
            collisions.follow(id, None);
        }
        collisions.follow(100, None);
        assert!(!collisions.follows(100), "no room for another out of the water");
        collisions.follow(101, Some(Vec3::new(1.0, -0.5, 2.0)));
        assert!(
            collisions.follows(101) && collisions.bodies.len() == MAX_BODIES,
            "in the water, in a dry one's slot"
        );
        collisions.follow(101, None);
        let wet = collisions.bodies.iter().find(|body| body.id == 101).expect("followed");
        assert_eq!(wet.at, Some(Vec2::new(1.0, 2.0)), "its place in the water kept");
    }

    /// Every push stays within its floater's tether: a body standing on a short-tethered floater's anchor pushes it
    /// out only as far as its tether, and a moored one (no tether) never moves, though a free one pressed against it
    /// moves off it by the whole overlap.
    #[test]
    fn every_push_stays_within_the_tether() {
        let twin = twin(1.0);
        let short = floater(Vec3::new(3.0, 0.0, -7.0), 1.0, 0.3);
        let moored = floater(Vec3::new(10.0, 0.0, 0.0), 1.0, 0.0);
        let free = floater(Vec3::new(10.6, 0.0, 0.0), 1.0, 2.0);
        let all = [short, moored, free];
        let (mut world, entities) = spawned(&all);
        let mut floaters = Floaters::default();
        for frame in 0..=120 {
            floaters.collisions.follow(1, Some(Vec3::new(3.0, -0.4, -7.0)));
            floaters.pose(&mut world, &twin, Vec3::ZERO, ticks_at(frame, 60));
            for (entity, floater) in entities.iter().zip(&all) {
                let out =
                    drawn_place(&world, *entity).distance(Vec2::new(floater.anchor().x, floater.anchor().z));
                assert!(
                    out <= floater.floats.tether + 1e-5,
                    "{out} m out on a {} m tether",
                    floater.floats.tether
                );
            }
        }
        let short_out = drawn_place(&world, entities[0]).distance(Vec2::new(3.0, -7.0));
        assert!((short_out - 0.3).abs() < 1e-4, "held at its tether: {short_out}");
        assert_eq!(drawn_place(&world, entities[1]), Vec2::new(10.0, 0.0), "moored");
        let apart = drawn_place(&world, entities[2]).distance(Vec2::new(10.0, 0.0));
        assert!((apart - 1.0).abs() < 1e-3, "the free one off the moored one: {apart}");
    }

    /// A water edit that raises the lake under a placed floater places it afresh on the new water: drawn as M6 H5
    /// rides it there, not where the old rest surface left it, half a metre under the new one.
    #[test]
    fn a_water_edit_places_a_floater_afresh_on_the_new_water() {
        let low = twin(1.0);
        let crate_ = floater(Vec3::new(3.0, 0.0, -7.0), 1.0, 2.0);
        let (mut world, entities) = spawned(std::slice::from_ref(&crate_));
        let mut floaters = Floaters::default();
        for frame in 0..=30 {
            floaters.pose(&mut world, &low, Vec3::ZERO, ticks_at(frame, 60));
        }
        let raised = low.with_bodies(twin_with_lake(1.0, 0.5).bodies().to_vec());
        for frame in 31..=33 {
            let ticks = ticks_at(frame, 60);
            floaters.pose(&mut world, &raised, Vec3::ZERO, ticks);
            let drawn = world.get::<RenderTransform>(entities[0]).expect("drawn").0;
            let seconds = shader_time(ticks / f64::from(sapphire_time::TICK_HZ));
            let h5 = crate_.transform(crate_.ride(&raised, seconds));
            assert!(drawn.abs_diff_eq(h5, 1e-5), "on the raised lake at {frame}: {drawn} against {h5}");
        }
    }

    /// A water edit that moves the river's surface under a drifted floater's place but not at its anchor (the river
    /// falling 0.24 m more over the 2.4 m it drifts downstream) places it afresh on the new water: drawn as M6 H5 rides
    /// it there, not frozen on the old rest surface, where every move from it would read as a fall's face.
    #[test]
    fn a_water_edit_under_its_place_but_not_its_anchor_places_a_floater_afresh() {
        let point = |y: f32, z: f32| RiverPoint { at: [0.0, y, z], width: 20.0, speed: 2.0 };
        let river = |points: Vec<RiverPoint>| body(WaterShape::River { points }, ResolvedWaves::default());
        let flat = WaterTwin::new(vec![river(vec![point(0.0, -50.0), point(0.0, 0.0), point(0.0, 50.0)])]);
        flat.follow(1.0, MAX_WAVES, MAX_WAVES);
        let falling = flat.with_bodies(vec![river(vec![
            point(0.0, -50.0),
            point(0.0, 0.0),
            point(-1.0, 10.0),
            point(-1.0, 50.0),
        ])]);
        let (before, after) =
            (flat.column(0.0, 0.0).expect("a river"), falling.column(0.0, 0.0).expect("a river"));
        assert_eq!(before.0.to_bits(), after.0.to_bits(), "the anchor's rest surface stays");
        let drifting = floater(Vec3::ZERO, 1.0, 3.0);
        let (mut world, entities) = spawned(std::slice::from_ref(&drifting));
        let mut floaters = Floaters::default();
        for frame in 0..=30 {
            floaters.pose(&mut world, &flat, Vec3::ZERO, ticks_at(frame, 60));
        }
        for frame in 31..=90 {
            let ticks = ticks_at(frame, 60);
            floaters.pose(&mut world, &falling, Vec3::ZERO, ticks);
            let drawn = world.get::<RenderTransform>(entities[0]).expect("drawn").0;
            let seconds = shader_time(ticks / f64::from(sapphire_time::TICK_HZ));
            let h5 = drifting.transform(drifting.ride(&falling, seconds));
            assert!(drawn.abs_diff_eq(h5, 1e-3), "on the edited river at {frame}: {drawn} against {h5}");
        }
    }

    /// A twin made anew with the same shapes (a water material or a coast map loaded, which make the stage's twin
    /// again) places no floater afresh: the raft, pressed against the rock at its sway's westmost when the twin is
    /// made anew, is drawn bitwise where it is drawn on the twin it had, not snapped back to its drift (a fix after
    /// line 45's tidy review).
    #[test]
    fn a_twin_made_anew_with_the_same_shapes_places_no_floater_afresh() {
        let (raft, rock) = raft_and_rock();
        let twin = twin(1.0);
        let anew = twin.with_bodies(twin.bodies().to_vec());
        assert!(!anew.same_bodies(&twin) && anew.same_shapes(&twin), "made anew, its shapes kept");
        let places = |anew_from: Option<u32>| {
            let (mut world, entities) = spawned(std::slice::from_ref(&raft));
            let mut floaters = Floaters::default();
            floaters.collisions.stand_on(Some(Arc::clone(&rock)));
            let mut stops = 0;
            let places = (0..=360)
                .map(|frame| {
                    let water = if anew_from.is_some_and(|from| frame >= from) { &anew } else { &twin };
                    floaters.pose(&mut world, water, Vec3::ZERO, START + f64::from(frame));
                    stops += floaters.stats.ground_stops;
                    drawn_place(&world, entities[0]).to_array().map(f32::to_bits)
                })
                .collect::<Vec<_>>();
            (places, stops)
        };
        let (kept, stops) = places(None);
        assert!(stops > 0, "the rock pressed it");
        assert_eq!(places(Some(120)).0, kept, "drawn where it was, the twin made anew at its westmost");
    }

    /// A floater smaller than a step's move on a long tether, with ground in its reach but never in its way (a 5 cm
    /// chip swaying on a 16 m tether at up to 5.03 m/s, a rock 10 m upstream of its anchor), keeps to H5's pose at 144
    /// frames a second, to within a millimetre (0.37 mm, what open water gives on a 16 m tether): its steps' moves are
    /// cut into pieces no longer than its size, each tested, rather than held to its size, which drew it up to 2.80 m
    /// off its drift (found by the fix's review). At most two queries a step, since a move is at most [`LIP_STEP`] and
    /// a floater at least `MIN_SIZE`.
    #[test]
    fn a_small_floater_on_a_long_tether_keeps_to_its_drift_with_ground_in_reach() {
        use sapphire_physics::{ColliderId, StaticCollider, StaticShape};

        let twin = twin(1.0);
        let chip = floater(Vec3::new(-100.0, 0.0, 0.0), 0.05, 16.0);
        let rock = StaticCollider {
            id: ColliderId(0),
            shape: StaticShape::Convex(Shape::Box { half_extents: Vec3::ONE }),
            pose: sapphire_physics::Pose::at(Vec3::new(-100.0, 0.0, -10.0)),
            memberships: Group::World.mask(),
        };
        let ground = Arc::new(PhysicsWorld::new(vec![rock], 0).expect("a rock"));
        let (mut world, entities) = spawned(std::slice::from_ref(&chip));
        let mut floaters = Floaters::default();
        floaters.collisions.stand_on(Some(ground));
        let (mut worst, mut queries, mut steps, mut stops) = (0.0_f32, 0, 0, 0);
        for frame in 0..=144 * 15 {
            let ticks = START + f64::from(frame) * 60.0 / 144.0;
            floaters.pose(&mut world, &twin, Vec3::ZERO, ticks);
            let drawn = world.get::<RenderTransform>(entities[0]).expect("drawn").0.w_axis.truncate();
            let seconds = shader_time(ticks / f64::from(sapphire_time::TICK_HZ));
            let h5 = chip.transform(chip.ride(&twin, seconds)).w_axis.truncate();
            worst = worst.max(drawn.distance(h5));
            (queries, steps) = (queries + floaters.stats.ground_queries, steps + floaters.stats.steps);
            stops += floaters.stats.ground_stops;
        }
        assert!(worst < 1e-3, "within a millimetre of its drift: {worst} m off");
        assert_eq!(stops, 0, "nothing in its way");
        assert!(queries > steps && queries <= 2 * steps + 3, "{queries} queries over {steps} steps");
    }

    /// With ground in its reach, a step's move is cut into pieces no longer than the floater's size, so one smaller
    /// than a step (5 cm, swaying on a 16 m tether at up to 8 cm a step) never steps over a wall 2 cm thick in its
    /// way: it stops against the wall's face. Each piece's footprint where it goes meets its footprint where it was.
    #[test]
    fn a_floater_smaller_than_a_step_never_steps_over_a_thin_wall() {
        use sapphire_physics::{ColliderId, StaticCollider, StaticShape};

        let twin = twin(1.0);
        let chip = floater(Vec3::new(-100.0, 0.0, 0.0), 0.05, 16.0);
        // The wall's east face 1 m west of the anchor, along the whole of the chip's way downstream.
        let wall = StaticCollider {
            id: ColliderId(0),
            shape: StaticShape::Convex(Shape::Box { half_extents: Vec3::new(0.01, 1.0, 20.0) }),
            pose: sapphire_physics::Pose::at(Vec3::new(-101.01, 0.0, 12.0)),
            memberships: Group::World.mask(),
        };
        let ground = Arc::new(PhysicsWorld::new(vec![wall], 0).expect("a wall"));
        let (mut world, entities) = spawned(std::slice::from_ref(&chip));
        let mut floaters = Floaters::default();
        floaters.collisions.stand_on(Some(ground));
        let (mut west, mut stops) = (f32::MAX, 0);
        for frame in 0..=60 * 24 {
            floaters.pose(&mut world, &twin, Vec3::ZERO, ticks_at(frame, 60));
            west = west.min(drawn_place(&world, entities[0]).x);
            stops += floaters.stats.ground_stops;
        }
        assert!(west >= -101.0 + 0.025 - 1e-3, "never over the wall: {west}");
        assert!(west < -101.0 + 0.025 + 0.06, "against it: {west}");
        assert!(stops > 0);
    }

    /// The cap's worst crowd at each tier's cap (`tiers.ron`'s 64, 64, 32 and 16): that many free floaters packed
    /// together, each overlapping its neighbours, eight bodies wading among them and a rock beside them, on a river
    /// and on a lake, at 60 frames a second (a step a frame) and at 30 (two): each frame's queries stay within
    /// [`MOST_PIECES`] a floater a step and three and [`HALVINGS`] where each was placed, and every floater within its
    /// tether. Four steps a frame come only below 15 frames a second, where the water's 0.05 ms isn't the cost that
    /// binds. Prints the frames' times
    /// (the CPU table's `water twin`, the poses with their collisions), and at 60 with collisions off, H5's poses
    /// alone: the kill line's second reading, with `--release -- --nocapture` in a quiet window, the orchestrator's
    /// (the probe's on real content is the first).
    #[test]
    #[allow(clippy::print_stdout, reason = "the timed reading the plan's note reports")]
    fn the_caps_worst_crowd_stays_within_its_counts() {
        use sapphire_physics::{ColliderId, StaticCollider, StaticShape};

        let twin = twin(1.0);
        let tiers = [("Desktop-High and Desktop-Low", 64), ("Mobile-High", 32), ("Mobile-Low", 16)];
        for (water, origin) in [("a river", Vec2::new(-103.15, 0.0)), ("a lake", Vec2::new(10.0, 10.0))] {
            let at = |x: f32, z: f32| Vec3::new(origin.x + x, 0.0, origin.y + z);
            let rock = StaticCollider {
                id: ColliderId(0),
                shape: StaticShape::Convex(Shape::Box { half_extents: Vec3::new(1.0, 1.0, 4.0) }),
                pose: sapphire_physics::Pose::at(at(-3.35, 3.0)),
                memberships: Group::World.mask(),
            };
            let ground = Arc::new(PhysicsWorld::new(vec![rock], 0).expect("a rock"));
            for (tier, cap) in tiers {
                let crowd: Vec<Floater> = (0..cap)
                    .map(|index| floater(at((index % 8) as f32 * 0.9, (index / 8) as f32 * 0.9), 1.0, 2.0))
                    .collect();
                // At 60 Hz with collisions off too: H5's poses alone, what the collisions add to.
                for (hertz, collide) in [(60, true), (30, true), (60, false)] {
                    let (mut world, entities) = spawned(&crowd);
                    let mut floaters = Floaters { cap: cap as usize, ..Floaters::default() };
                    floaters.collisions.on = collide;
                    floaters.collisions.stand_on(Some(Arc::clone(&ground)));
                    let (mut times, mut contacts) = (Vec::new(), 0);
                    for frame in 0..=5 * hertz {
                        for body in 0..8 {
                            let feet =
                                at(1.15 + body as f32 * 0.6, 1.0 + (body % 3) as f32 * 2.0) - Vec3::Y * 0.5;
                            floaters.collisions.follow(body, Some(feet));
                        }
                        floaters.pose(&mut world, &twin, Vec3::ZERO, ticks_at(frame, hertz));
                        let stats = floaters.stats;
                        assert_eq!(stats.riding, cap);
                        assert!(stats.steps <= 60 / hertz);
                        assert!(
                            stats.ground_queries <= MOST_PIECES * cap * stats.steps + (3 + HALVINGS) * cap,
                            "{} queries",
                            stats.ground_queries
                        );
                        contacts += stats.contacts;
                        times.push(stats.time);
                        for (entity, floater) in entities.iter().zip(&crowd) {
                            let anchor = Vec2::new(floater.anchor().x, floater.anchor().z);
                            let out = drawn_place(&world, *entity).distance(anchor);
                            assert!(out <= 2.0 + 1e-4, "within its tether: {out}");
                        }
                    }
                    assert_eq!(contacts > cap, collide, "{cap} on {water}: {contacts}");
                    times.sort_unstable();
                    let steps = if collide { 60 / hertz } else { 0 };
                    println!(
                        "{tier}: {cap} free floaters on {water}, 8 bodies, {hertz} Hz, steps a frame {steps}: \
                         median {:?}, p95 {:?}, worst {:?}",
                        times[times.len() / 2],
                        times[times.len() * 95 / 100],
                        times[times.len() - 1]
                    );
                }
            }
        }
    }

    /// The steps count the presented ticks: none on the first frame, one a tick reached into, at most [`MAX_STEPS`] a
    /// frame however long, none while the ticks stay within the tick reached; a jump forward of more than a second, or
    /// back, starts afresh; the shaders' hour wrapping changes nothing. With nothing meeting, a drifting floater is
    /// drawn as M6 H5 draws it, between steps too, to within 0.1 mm on this 3 m tether: its steps follow its own path
    /// rather than walking its drift from the anchor each frame, and it is drawn between its last two, so the two
    /// differ by rounding and the sway's bend over a tick (under 0.03 mm here) alone in open water. Both grow with the
    /// tether, the sway being a share of it: about 0.4 mm on the 16 m most (0.37 mm measured at 144 frames a second,
    /// [`a_small_floater_on_a_long_tether_keeps_to_its_drift_with_ground_in_reach`]). Off, it is H5's to the bit. In
    /// open water a floater asks the ground nothing after where it was placed.
    #[test]
    fn the_steps_count_the_presented_ticks_and_nothing_meeting_rides_as_before() {
        use sapphire_physics::{ColliderId, StaticCollider, StaticShape};

        let twin = twin(1.0);
        let drifting = floater(Vec3::new(-100.0, 0.0, 0.0), 1.0, 3.0);
        // A rock 40 m down the river: on the ground, out of its reach.
        let rock = StaticCollider {
            id: ColliderId(0),
            shape: StaticShape::Convex(Shape::Box { half_extents: Vec3::ONE }),
            pose: sapphire_physics::Pose::at(Vec3::new(-100.0, 0.0, 40.0)),
            memberships: Group::World.mask(),
        };
        let ground = Arc::new(PhysicsWorld::new(vec![rock], 0).expect("a rock"));
        let (mut world, entities) = spawned(std::slice::from_ref(&drifting));
        let mut floaters = Floaters::default();
        floaters.collisions.stand_on(Some(ground));
        let mut queries = 0;
        let mut steps = |ticks: f64, world: &mut World| {
            floaters.pose(world, &twin, Vec3::ZERO, ticks);
            queries += floaters.stats.ground_queries;
            floaters.stats.steps
        };
        assert_eq!(steps(START, &mut world), 0, "the first frame");
        assert_eq!(steps(START + 2.0, &mut world), 2);
        assert_eq!(steps(START + 2.5, &mut world), 1, "the tick it reaches into");
        assert_eq!(steps(START + 2.75, &mut world), 0, "within that tick");
        assert_eq!(steps(START + 32.0, &mut world), MAX_STEPS, "a long frame");
        assert_eq!(steps(START + 32.0 + 61.0, &mut world), 0, "a cut: afresh");
        assert_eq!(steps(START - 600.0, &mut world), 0, "back: afresh");
        let hour = 3600.0 * 60.0;
        assert_eq!(steps(hour - 3.0, &mut world), 0, "a cut to the end of the shaders' hour");
        assert_eq!(steps(hour - 2.0, &mut world), 1, "placed");
        assert_eq!(steps(hour + 1.0, &mut world), 3, "across the hour's wrap, nothing afresh");
        let placed = world.get::<Floater>(entities[0]).expect("a floater").stepped;
        assert!(placed.is_some(), "kept across the wrap");
        for ticks in [hour + 1.5, hour + 2.25, hour + 3.75] {
            steps(ticks, &mut world);
            let drawn = world.get::<RenderTransform>(entities[0]).expect("drawn").0;
            let seconds = shader_time(ticks / f64::from(sapphire_time::TICK_HZ));
            let h5 = drifting.transform(drifting.ride(&twin, seconds));
            assert!(drawn.abs_diff_eq(h5, 1e-4), "as M6 H5 rides it at {ticks}: {drawn} against {h5}");
        }
        assert_eq!(queries, 2, "two where it was placed, none a step in open water");
        // Off, M6 H5's own, to the bit.
        let (mut world, entities) = spawned(std::slice::from_ref(&drifting));
        let mut floaters = Floaters::default();
        floaters.collisions.on = false;
        for ticks in [START, START + 1.0, START + 1.5] {
            floaters.pose(&mut world, &twin, Vec3::ZERO, ticks);
            let drawn = world.get::<RenderTransform>(entities[0]).expect("drawn").0;
            let seconds = shader_time(ticks / f64::from(sapphire_time::TICK_HZ));
            assert_eq!(drawn, drifting.transform(drifting.ride(&twin, seconds)));
        }
    }

    /// With collisions, a tethered floater a metre from the river's bank sways toward it and stops within a
    /// centimetre of the water's edge, never off the water: its steps' moves halved to the edge, and between steps
    /// (drawn at 144 frames a second) its drift since the last step held there too.
    #[test]
    fn a_stepped_drift_toward_the_bank_stops_at_its_edge() {
        let twin = twin(1.0);
        let tethered = floater(Vec3::new(-91.0, 0.0, 0.0), 1.0, 3.0);
        let (mut world, entities) = spawned(std::slice::from_ref(&tethered));
        let mut floaters = Floaters::default();
        let (mut east, mut stops) = (f32::MIN, 0);
        for frame in 0..=144 * 20 {
            floaters.pose(&mut world, &twin, Vec3::ZERO, START + f64::from(frame) * 60.0 / 144.0);
            stops += floaters.stats.ground_stops;
            let place = drawn_place(&world, entities[0]);
            assert!(twin.column(place.x, place.y).is_some(), "over the water at {frame}: {place}");
            east = east.max(place.x);
        }
        assert!(stops > 0, "the edge stopped it");
        assert!(east > -90.01, "within a centimetre of the edge: {east}");
    }
}
