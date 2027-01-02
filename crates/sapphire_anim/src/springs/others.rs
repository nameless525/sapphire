//! Other people against the springs (M7 R1): capsules from outside, which a character's tails keep out of as they do out
//! of the rig's own colliders, so that hair lies over the arm that holds it.
//!
//! [`SpringBones::set_others`] takes up to [`MAX_OUTSIDE`] capsules a frame, each with a radius at either end and a key,
//! in the model's space as [`SpringBones::set_floor`] has it. Who they belong to and which are near is the caller's.
//!
//! # Where they were
//!
//! A capsule is paired with where it was by its key: where it was at the last **step,** not at the last frame, so a frame
//! that waits its turn leaves it alone. The share of the character's own motion that its tails don't feel
//! (`SpringTuning::root_inertia`) carries where it was along with them, as it does the rig's colliders, and each sub-step
//! takes its share of the way from there to where it is.
//!
//! A tail's path against it starts where the last sub-step left the tail, before what the chain hangs from takes it along.
//! The rig's own colliders move with that, and somebody else doesn't.
//!
//! Whoever is new begins where they are, and so does everybody after a settling or [`SpringBones::continue_from`]. Somebody
//! who is suddenly somewhere else under the same key has gone all of the way, and takes along whatever hung there: 35 to
//! 100 mm in the first tick. So whoever is cut to another place, or stands across from a character that turned half round
//! in a tick, wants a new key or a frame without them.
//!
//! # Who has the last word
//!
//! For hair, everybody here comes before the chain's own colliders, so one's own body has the last word between the two, and
//! a strand pinned between an arm and a back lies under the arm. For cloth it's the other way round. Its links and what's
//! asked last undo each other with every iteration, and if that was her own leg, a skirt that somebody's thigh pins to it
//! trembled for good, by up to 9 mm a tick. This way it comes to rest, and the price is a tail that's up to 12 mm in her own
//! leg (`a_skirt_pinched_between_two_thighs_comes_to_rest`).
//!
//! Among themselves they're taken in the order of their keys, whatever the order they're told in, and the last key wins all
//! of it: a tail between two partners is as deep in the other as they leave it no room. The swing and bend limits come after
//! everybody, as they do after the rig's colliders, and so does the clothes' clearance, which keeps the heroine's hair off
//! her own skin and clothes, and is told of everybody here too.
//!
//! So a solved tail is out of everybody, but for two cases: caught between two, and where they lean on it further than its
//! bones may bend, which leaves the rest of the way in them, as it would in a collider of the rig's
//! (`the_limits_leave_a_tail_in_an_arm_that_leans_on_it_too_hard`). And hair is drawn a step behind
//! ([`SpringBones`]), where whoever moves into it is drawn as they are: by as far as they go in a step.
//!
//! An arm that goes on through lets a strand slip by. A tail that began a sub-step in it goes out by [`GROWS`] a tick at
//! most, so a slow arm doesn't throw it. A quick one's gone before that tells.
//!
//! # Coming up inside a tail
//!
//! One that appears with a tail in it is thinner at first, by as much as the tail is deep, and grows back by [`GROWS`] a
//! tick: `overrun_give` alone lets a tail out by centimetres in one. One that appears clear of every tail is whole at
//! once. That's how fast the tail goes that was deepest, and not how fast all of a strand does:
//!
//! - Those further down are levered: by 13 mm a tick with a 40 cm strand and an arm 5 cm in, and with a capsule 10 cm thick
//!   by up to 38 at the tip.
//! - On somebody who runs it's 11 to 17 mm, as the depth is taken before what the strand hangs from takes it along.
//! - Under limits a tail right on a capsule's axis stays there, as nothing says which way is out.
//!
//! # Who's asked
//!
//! Whoever isn't where a tail may be in a frame is left out of its sub-steps. That's a box round each chain as far as its
//! bones reach. The cloth finds out once a sub-step who's about each tail, and asks only them as it iterates. Neither
//! changes a bit of what comes out.
//!
//! # Rest
//!
//! Springs at rest wake only for one that comes or goes, moves faster than what counts as still, or has crept
//! [`CREPT`] since they last looked, and only if its path comes within reach of a tail. So somebody who breathes beside
//! a character keeps its hair awake if they touch it, and not from a centimetre off.
//!
//! In two places a tail can tremble beside somebody who stands still, and so it never rests. Where a thigh that lies
//! across it pins a chain to one's own leg further than its limits go, it goes to and fro by a few millimetres with no
//! cloth, and by one with it. And where an arm that isn't straight across a strand leans in further than the limits go, it
//! flips by up to 12 mm in one of a hundred places. The rig's own colliders do that as often.

use sapphire_body_pose::Transform;
use sapphire_math::{Vec3, Vec4};

use super::{
    Bone, Frame, NONE, SPRING_TICK_HZ, STILL_SPEED, SpringBones, Substeps, Sweeps, clear_around, dot4,
    misses, overrun_give, touch,
};

/// The most capsules [`SpringBones::set_others`] takes.
pub const MAX_OUTSIDE: usize = 16;

/// How fast one that appeared around a tail grows back to its size, in meters a tick, which is how fast it pushes the
/// deepest tail out. It's also the most that a tail of a chain is let out that somebody has overrun.
const GROWS: f32 = 0.005;
/// How far one may creep, in meters, slower than what counts as still, before springs at rest look again.
const CREPT: f32 = 1e-3;
/// How near one's path must come to a tail's reach to wake it, in meters. A tail that lies against somebody is there but
/// for rounding.
const NEAR: f32 = 1e-3;
/// How far the cloth takes a tail from where the springs left it, in meters, before it asks after everybody again.
const STRAYS: f32 = 0.01;
/// A bit for each of a group's four.
const EVERY_LANE: u32 = 0b1111;
/// How many groups of four [`MAX_OUTSIDE`] makes.
const GROUPS: usize = MAX_OUTSIDE.div_ceil(4);

/// Part of somebody else's body: a capsule with a radius at each end, the hull of two balls.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Outside {
    /// Whose it is and which of theirs, the same every frame for the same one. The springs take them in this order, and
    /// where a tail is caught between two the later has the last word.
    pub key: u64,
    /// Its ends, in the model's space of the character whose springs these are.
    pub ends: [Vec3; 2],
    /// How thick it is at each, in the same space.
    pub radii: [f32; 2],
}

impl Outside {
    /// How far `point` is from its surface, negative inside.
    #[must_use]
    pub fn distance(&self, point: Vec3) -> f32 {
        let (center, radius) = Taper::of(&Round { ends: self.ends, radii: self.radii }, 0.0).nearest(point);
        point.distance(center) - radius
    }

    fn is_sound(&self) -> bool {
        self.ends.iter().all(|end| end.is_finite())
            && self.radii.iter().all(|radius| radius.is_finite() && *radius >= 0.0)
    }
}

/// A capsule's two balls, in the simulation's space.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct Round {
    pub(super) ends: [Vec3; 2],
    pub(super) radii: [f32; 2],
}

impl Round {
    fn of(told: &Outside, world: &Frame) -> Self {
        Self {
            ends: told.ends.map(|end| world.rotation * (end * world.scale)),
            radii: told.radii.map(|radius| radius * world.scale),
        }
    }

    fn lerp(&self, other: &Self, u: f32) -> Self {
        Self {
            ends: [self.ends[0].lerp(other.ends[0], u), self.ends[1].lerp(other.ends[1], u)],
            radii: [
                self.radii[0] + (other.radii[0] - self.radii[0]) * u,
                self.radii[1] + (other.radii[1] - self.radii[1]) * u,
            ],
        }
    }

    /// The furthest any of its surface can be from where it is on `other`.
    fn apart(&self, other: &Self) -> f32 {
        let end =
            |at: usize| self.ends[at].distance(other.ends[at]) + (self.radii[at] - other.radii[at]).abs();
        end(0).max(end(1))
    }

    fn thickest(&self) -> f32 {
        self.radii[0].max(self.radii[1])
    }
}

/// A [`Round`] made ready to be measured from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Taper {
    start: Vec3,
    /// From its start to its end: zero where one ball holds the other.
    axis: Vec3,
    square: f32,
    /// One over [`Self::square`], or zero.
    inverse: f32,
    /// How far along the axis, as a share of it, the nearest ball lies from the foot of a point a meter away: toward the
    /// thicker end.
    lean: f32,
    radius: f32,
    /// What the radius grows by from its start to its end.
    widens: f32,
}

impl Taper {
    pub(super) const EMPTY: Self = Self {
        start: Vec3::ZERO,
        axis: Vec3::ZERO,
        square: 0.0,
        inverse: 0.0,
        lean: 0.0,
        radius: 0.0,
        widens: 0.0,
    };

    /// `round`, thinner by `sunk` all along.
    pub(super) fn of(round: &Round, sunk: f32) -> Self {
        let [start, end] = round.ends;
        let [first, last] = round.radii;
        let axis = end - start;
        let square = axis.length_squared();
        let narrows = first - last;
        let slant = square - narrows * narrows;
        // The thicker ball holds the other, or they are one.
        if slant <= 1e-12 {
            let (start, radius) = if narrows >= 0.0 { (start, first) } else { (end, last) };
            return Self { start, radius: radius - sunk, ..Self::EMPTY };
        }
        Self {
            start,
            axis,
            square,
            inverse: 1.0 / square,
            lean: narrows / (square * slant).sqrt(),
            radius: first - sunk,
            widens: last - first,
        }
    }

    /// The middle of the ball nearest `point`, and its radius.
    #[inline]
    pub(super) fn nearest(&self, point: Vec3) -> (Vec3, f32) {
        let from = point - self.start;
        let foot = from.dot(self.axis) * self.inverse;
        let across = (from.length_squared() - foot * foot * self.square).max(0.0).sqrt();
        let along = (foot - across * self.lean).clamp(0.0, 1.0);
        (self.start + self.axis * along, self.radius + self.widens * along)
    }

    fn thickest(&self) -> f32 {
        self.radius.max(self.radius + self.widens)
    }
}

/// Four [`Taper`]s side by side.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Tapers {
    start: [Vec4; 3],
    axis: [Vec4; 3],
    square: Vec4,
    inverse: Vec4,
    lean: Vec4,
}

impl Tapers {
    fn of(shapes: &[Taper; 4]) -> Self {
        let each = |of: fn(&Taper) -> f32| Vec4::from_array([0, 1, 2, 3].map(|at: usize| of(&shapes[at])));
        Self {
            start: [each(|x| x.start.x), each(|x| x.start.y), each(|x| x.start.z)],
            axis: [each(|x| x.axis.x), each(|x| x.axis.y), each(|x| x.axis.z)],
            square: each(|x| x.square),
            inverse: each(|x| x.inverse),
            lean: each(|x| x.lean),
        }
    }

    /// `point` from the middle of each one's nearest ball.
    #[inline]
    fn offset(&self, point: Vec3) -> [Vec4; 3] {
        let from: [Vec4; 3] = std::array::from_fn(|i| Vec4::splat(point[i]) - self.start[i]);
        let foot = dot4(from, self.axis) * self.inverse;
        let across = (dot4(from, from) - foot * foot * self.square).max(Vec4::ZERO).sqrt();
        let along = (foot - across * self.lean).clamp(Vec4::ZERO, Vec4::ONE);
        std::array::from_fn(|i| from[i] - self.axis[i] * along)
    }
}

/// Somebody's capsule as the last step knew it, and this frame's place for it, in the simulation's space.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Other {
    key: u64,
    /// Where it was at the last step's frame, and where it is at this one's.
    was: Round,
    now: Round,
    /// Where the last sub-step had it.
    reached: Round,
    /// How much thinner it still is than it's told, for having appeared around a tail.
    sunk: f32,
    /// Whether this frame brings it where a tail may be.
    near: bool,
}

/// Where the head of a step's bone may be in this frame, whatever its springs do, and the largest it's drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Reach {
    low: Vec3,
    high: Vec3,
    scale: f32,
}

/// Everybody else, as [`SpringBones::set_others`] tells it and as the springs last stepped against it: the room that
/// [`SpringBones::make_room_for_others`] makes.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Others {
    /// By key, in the model's space.
    told: [Outside; MAX_OUTSIDE],
    told_count: usize,
    /// How far each has gone, in the model's space, since the springs' time last went on.
    moved: [f32; MAX_OUTSIDE],
    /// By key too.
    known: [Other; MAX_OUTSIDE],
    known_count: usize,
    /// By the springs' step: scratch for a frame.
    reaches: Vec<Reach>,
    /// A box round wherever a tail may be in this frame.
    bounds: (Vec3, Vec3),
    /// Over the sub-step that runs.
    crossing: Crossing,
}

impl Others {
    fn new(steps: usize) -> Self {
        Self {
            told: [Outside::default(); MAX_OUTSIDE],
            told_count: 0,
            moved: [0.0; MAX_OUTSIDE],
            known: [Other::default(); MAX_OUTSIDE],
            known_count: 0,
            reaches: vec![Reach::default(); steps],
            bounds: (Vec3::MAX, Vec3::MIN),
            crossing: Crossing::EMPTY,
        }
    }

    pub(super) fn told(&self) -> &[Outside] {
        &self.told[..self.told_count]
    }

    fn known(&self) -> &[Other] {
        &self.known[..self.known_count]
    }

    /// How much thinner than it's told the thinnest still is.
    #[cfg(test)]
    pub(super) fn thinner(&self) -> f32 {
        self.known().iter().fold(0.0, |most, other| most.max(other.sunk))
    }

    /// How many are where a tail may be, and the box round that.
    #[cfg(test)]
    pub(super) fn near(&self) -> (usize, (Vec3, Vec3)) {
        (self.known().iter().filter(|other| other.near).count(), self.bounds)
    }

    fn known_as(&self, key: u64) -> Option<&Other> {
        self.known().binary_search_by_key(&key, |other| other.key).ok().map(|at| &self.known[at])
    }

    /// Whether there's nobody, and was nobody.
    fn is_nobody(&self) -> bool {
        self.told_count == 0 && self.known_count == 0
    }

    pub(super) fn forget(&mut self) {
        self.known_count = 0;
    }

    /// Moves everything from before as `carry` moves a point, with the simulation's space.
    pub(super) fn carry(&mut self, carry: impl Fn(Vec3) -> Vec3) {
        for other in &mut self.known[..self.known_count] {
            other.was.ends = other.was.ends.map(&carry);
            other.reached.ends = other.reached.ends.map(&carry);
        }
    }

    /// Done with a step's frame: where they are is where they were.
    pub(super) fn end_frame(&mut self) {
        for other in &mut self.known[..self.known_count] {
            other.was = other.now;
        }
        self.moved = [0.0; MAX_OUTSIDE];
    }

    /// Goes on to a sub-step `between` of the way from the last frame to this one, `stride` sub-steps long. Whether anybody
    /// is where a tail may be.
    fn step(&mut self, between: f32, stride: u32, substeps: Substeps) -> bool {
        let grows = GROWS * stride as f32 / substeps.count() as f32;
        let crossing = &mut self.crossing;
        crossing.begin(grows);
        for other in &mut self.known[..self.known_count] {
            let was = Taper::of(&other.reached, other.sunk);
            other.reached = other.was.lerp(&other.now, between);
            other.sunk = (other.sunk - grows).max(0.0);
            if other.near {
                crossing.add(was, Taper::of(&other.reached, other.sunk));
            }
        }
        crossing.group();
        crossing.count > 0
    }
}

/// Four capsules over a sub-step, for the quick test.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Group {
    was: Tapers,
    now: Tapers,
    /// The thickest each gets.
    radius: Vec4,
    /// A box round each, from where it was to where it is, its thickness included.
    low: [Vec4; 3],
    high: [Vec4; 3],
}

/// Everybody else over one sub-step.
#[derive(Clone, Debug, PartialEq)]
struct Crossing {
    count: usize,
    /// How far this sub-step lets a tail out that somebody has overrun.
    grows: f32,
    /// A box round all of them, as each group has one round each of its own.
    low: Vec3,
    high: Vec3,
    was: [Taper; MAX_OUTSIDE],
    now: [Taper; MAX_OUTSIDE],
    groups: [Option<Group>; GROUPS],
}

/// A tail that met somebody.
struct Met {
    /// Where it belongs.
    out: Vec3,
    /// How far out of the capsule it began, as a share of its reach there.
    began: f32,
}

impl Crossing {
    const EMPTY: Self = Self {
        count: 0,
        grows: 0.0,
        low: Vec3::MAX,
        high: Vec3::MIN,
        was: [Taper::EMPTY; MAX_OUTSIDE],
        now: [Taper::EMPTY; MAX_OUTSIDE],
        groups: [None; GROUPS],
    };

    fn begin(&mut self, grows: f32) {
        (self.count, self.grows) = (0, grows);
        (self.low, self.high) = (Vec3::MAX, Vec3::MIN);
        self.groups = [None; GROUPS];
    }

    fn add(&mut self, was: Taper, now: Taper) {
        (self.was[self.count], self.now[self.count]) = (was, now);
        self.count += 1;
    }

    /// Makes the quick tests ready, once everybody is in.
    fn group(&mut self) {
        let Some(last) = self.count.checked_sub(1) else { return };
        for (at, group) in self.groups.iter_mut().enumerate().take(self.count.div_ceil(4)) {
            // Copies of the last fill the group, and nobody asks after them.
            let four = [0, 1, 2, 3].map(|lane| (at * 4 + lane).min(last));
            let (was, now) = (four.map(|i| self.was[i]), four.map(|i| self.now[i]));
            let radius = [0, 1, 2, 3].map(|lane: usize| was[lane].thickest().max(now[lane].thickest()));
            let boxes = [0, 1, 2, 3].map(|lane: usize| {
                let ends = [was[lane], now[lane]].map(|shape| [shape.start, shape.start + shape.axis]);
                let thick = Vec3::splat(radius[lane].max(0.0));
                let low = ends.iter().flatten().fold(Vec3::MAX, |low, &end| low.min(end)) - thick;
                let high = ends.iter().flatten().fold(Vec3::MIN, |high, &end| high.max(end)) + thick;
                (low, high)
            });
            for (low, high) in boxes {
                (self.low, self.high) = (self.low.min(low), self.high.max(high));
            }
            *group = Some(Group {
                was: Tapers::of(&was),
                now: Tapers::of(&now),
                radius: Vec4::from_array(radius),
                low: std::array::from_fn(|i| Vec4::from_array(boxes.map(|(low, _)| low[i]))),
                high: std::array::from_fn(|i| Vec4::from_array(boxes.map(|(_, high)| high[i]))),
            });
        }
    }

    /// Which of `group` a tail going from `from` to `to` may meet, a bit each: each taken as thick as it gets, so that whom
    /// this leaves out `meet` would too. `fixed` has them stand where they are now.
    #[inline]
    fn near(group: &Group, from: Vec3, to: Vec3, hit_radius: f32, fixed: bool) -> u32 {
        let (low, high) = (from.min(to) - hit_radius, from.max(to) + hit_radius);
        let apart =
            |i: usize| group.low[i].cmpgt(Vec4::splat(high[i])) | group.high[i].cmplt(Vec4::splat(low[i]));
        let apart = (apart(0) | apart(1) | apart(2)).bitmask();
        if apart == EVERY_LANE {
            return 0;
        }
        // One thinner than nothing, so far, meets nobody.
        let reach = (group.radius + hit_radius).max(Vec4::ZERO);
        let start = if fixed { &group.now } else { &group.was }.offset(from);
        EVERY_LANE & !(apart | misses(start, group.now.offset(to), reach * reach).bitmask())
    }

    /// Who may meet a tail that the springs left at `sprung` while it goes no further than [`STRAYS`] from there, a bit each.
    /// The cloth asks once a sub-step and not with each of its iterations.
    fn about(&self, sprung: Vec3, hit_radius: f32) -> u16 {
        let wide = hit_radius + 2.0 * STRAYS;
        let bits =
            |(at, group): (usize, &Group)| (Self::near(group, sprung, sprung, wide, true) as u16) << (at * 4);
        self.groups.iter().flatten().enumerate().map(bits).fold(0, |all, bits| all | bits)
    }

    /// Where a tail going from `from` to `next` belongs against everybody of `about` ([`Self::about`]), or everybody if it
    /// strays from `from`. `limited` says the limits may have let one overrun a tail; `fixed` has everybody stand where the
    /// sub-step leaves them, as the cloth sees them.
    fn keep_out(
        &self,
        limited: bool,
        fixed: bool,
        bone: &Bone,
        from: Vec3,
        mut next: Vec3,
        about: Option<u16>,
    ) -> Vec3 {
        let Bone { head, length, hit_radius, fallback } = *bone;
        let asked = |next: Vec3, first: usize| match about {
            Some(about) if from.distance_squared(next) < STRAYS * STRAYS => {
                u32::from(about >> first) & EVERY_LANE
            }
            _ => EVERY_LANE,
        };
        let (low, high) = (from.min(next) - hit_radius, from.max(next) + hit_radius);
        if about == Some(0) && asked(next, 0) == 0 || low.cmpgt(self.high).any() || high.cmplt(self.low).any()
        {
            return next;
        }
        let was = if fixed { &self.now } else { &self.was };
        for (group, first) in self.groups.iter().flatten().zip((0..).step_by(4)) {
            // Clear of one it can have been moved into another, so those after it are asked again.
            let mut left = EVERY_LANE;
            loop {
                left &= asked(next, first);
                if left == 0 {
                    break;
                }
                left &= Self::near(group, from, next, hit_radius, fixed);
                if left == 0 {
                    break;
                }
                let lane = left.trailing_zeros();
                left = EVERY_LANE << (lane + 1);
                let at = first + lane as usize;
                if at >= self.count {
                    break;
                }
                let now = &self.now[at];
                let Some(Met { out, began }) = meet(from, next, &was[at], now, hit_radius) else { continue };
                // How much of its reach it takes: all of it, but where a limit has let it overrun the tail, or the
                // bone's own head.
                let (out, share) = if limited {
                    let (center, radius) = now.nearest(head);
                    let overrun = head.distance(center) / (radius + hit_radius).max(1e-6);
                    let give = overrun_give(began) * overrun_give(overrun);
                    let began = began.min(1.0);
                    // One that began in it goes out by no more than that in a tick, or a slow arm throws it. Not in the
                    // cloth, whose links it would only leave at odds with that.
                    let lets = if fixed { f32::MAX } else { self.grows };
                    let (center, radius) = now.nearest(next);
                    let reach = radius + hit_radius;
                    let share = (began + (1.0 - began) * give).min(began + lets / reach);
                    let most = next.distance(center).max(share * reach);
                    (center + (next.lerp(out, give) - center).clamp_length_max(most), share)
                } else {
                    (out, 1.0)
                };
                next = clear_around(head, length, out, fallback, |point| {
                    let (center, radius) = now.nearest(point);
                    (center, (radius + hit_radius).max(0.0) * share)
                });
            }
        }
        next
    }
}

/// Where a tail going from `from` to `to` belongs against a capsule going from `was` to `now`: `contact`, for one whose
/// reach differs along it and may grow. The path is taken in shares of the reach at either end.
#[inline]
fn meet(from: Vec3, to: Vec3, was: &Taper, now: &Taper, hit_radius: f32) -> Option<Met> {
    let (center, radius) = now.nearest(to);
    let reach = radius + hit_radius;
    if reach <= 0.0 {
        return None;
    }
    let (first, radius) = was.nearest(from);
    let scale = reach / (radius + hit_radius).max(1e-6);
    let start = (from - first) * scale;
    let out = touch(start, to - center, reach)?;
    Some(Met { out: center + out * reach, began: start.length() / reach })
}

/// How near, at the nearest, a point that stays at `point` comes to the surface of a capsule going from `was` to `now`.
fn passes(point: Vec3, was: &Taper, now: &Taper) -> f32 {
    let ((first, was_radius), (last, now_radius)) = (was.nearest(point), now.nearest(point));
    let (start, path) = (point - first, first - last);
    let along = path.length_squared();
    let u = if along > 0.0 { (-start.dot(path) / along).clamp(0.0, 1.0) } else { 0.0 };
    (start + path * u).length() - was_radius.max(now_radius)
}

impl SpringBones {
    /// Keeps its tails out of `others` from the next update, as out of the rig's own colliders, or out of nobody for an
    /// empty list. In the model's space, as the next frame's `world_from_model` places it, so a caller gives them each
    /// frame, before it asks [`Self::is_due`]; each is paired with where it was by its key. Of those whose places and
    /// radii are numbers the first [`MAX_OUTSIDE`] count, and the first of a key. Springs at rest wake only for one that
    /// stirs within reach of a tail.
    ///
    /// Nobody near changes nothing, to the bit. The first time somebody is there this makes room for them, if
    /// [`Self::make_room_for_others`] hasn't; otherwise it allocates nothing.
    pub fn set_others(&mut self, others: &[Outside]) {
        if others.is_empty() && self.others().is_empty() {
            return;
        }
        self.make_room_for_others();
        let Some(old) = &mut self.others else { return };
        let mut told = [Outside::default(); MAX_OUTSIDE];
        let mut moved = [0.0; MAX_OUTSIDE];
        let mut count = 0;
        for outside in others.iter().filter(|outside| outside.is_sound()) {
            if count == MAX_OUTSIDE {
                break;
            }
            let Err(at) = told[..count].binary_search_by_key(&outside.key, |one| one.key) else { continue };
            told.copy_within(at..count, at + 1);
            moved.copy_within(at..count, at + 1);
            told[at] = *outside;
            moved[at] = old.told().binary_search_by_key(&outside.key, |one| one.key).map_or(0.0, |before| {
                let place = |told: &Outside| Round { ends: told.ends, radii: told.radii };
                old.moved[before] + place(&old.told[before]).apart(&place(outside))
            });
            count += 1;
        }
        (old.told, old.told_count, old.moved) = (told, count, moved);
    }

    /// Makes the room that [`Self::set_others`] needs, some kilobytes, so that no frame has to. It's kept.
    pub fn make_room_for_others(&mut self) {
        if self.others.is_none() {
            self.others = Some(Box::new(Others::new(self.steps.len())));
        }
    }

    /// Who it keeps its tails out of, by key.
    #[must_use]
    pub fn others(&self) -> &[Outside] {
        self.others.as_deref().map_or(&[], Others::told)
    }

    /// Goes on from what `other` was told of everybody else, who begin where they are.
    pub(super) fn take_others_from(&mut self, other: &Self) {
        if other.others.is_some() {
            self.make_room_for_others();
        }
        if let Some(own) = &mut self.others {
            let told = other.others();
            own.told[..told.len()].copy_from_slice(told);
            own.told_count = told.len();
            own.moved = [0.0; MAX_OUTSIDE];
            own.forget();
        }
    }

    /// Goes on to a sub-step `between` of the way from the last frame to this one. Whether anybody is there for a tail to
    /// keep out of.
    pub(super) fn step_others(&mut self, between: f32) -> bool {
        let (stride, substeps) = (self.stride, self.substeps);
        self.others.as_mut().is_some_and(|others| others.step(between, stride, substeps))
    }

    /// Everybody where this frame has them, each with where they were at the last step if they were there, and whether any
    /// of it is where a tail may be. `locals` are the pose's.
    pub(super) fn place_others(&mut self, locals: &[Transform]) {
        let Some(mut others) = self.others.take() else { return };
        if !others.is_nobody() {
            let world = Frame::of(&self.world);
            others.bounds = self.may_be(&mut others.reaches, locals);
            let (low, high) = others.bounds;
            let mut known = [Other::default(); MAX_OUTSIDE];
            for (known, told) in known.iter_mut().zip(others.told()) {
                let now = Round::of(told, &world);
                *known = match others.known_as(told.key) {
                    Some(before) => Other { now, ..*before },
                    None => {
                        let sunk = self.depth_in(&now);
                        Other { key: told.key, was: now, now, reached: now, sunk, near: false }
                    }
                };
                let (least, most) = around(&[known.was, known.reached, known.now]);
                known.near = !(least.cmpgt(high).any() || most.cmplt(low).any());
            }
            others.known = known;
            others.known_count = others.told_count;
        }
        self.others = Some(others);
    }

    /// A box round wherever a tail may be from the last step to the end of this frame, its hit radius included. A bone goes
    /// round its head, wherever its springs, limits, colliders or cloth have it, so a tail's as far from its chain's anchor
    /// as the bones on the way are long.
    fn may_be(&self, reaches: &mut [Reach], locals: &[Transform]) -> (Vec3, Vec3) {
        let anchors = self.anchors.len();
        let tails = self.reaches().fold((Vec3::MAX, Vec3::MIN), |(low, high), (tail, hit_radius)| {
            (low.min(tail - hit_radius), high.max(tail + hit_radius))
        });
        let mut all = tails;
        for (index, step) in self.steps.iter().enumerate() {
            let parent = usize::from(step.parent);
            let from = if parent < anchors {
                let (was, now) = (&self.anchors_was[parent], &self.anchors_now[parent]);
                Reach {
                    low: was.position.min(now.position),
                    high: was.position.max(now.position),
                    scale: was.scale.abs().max(now.scale.abs()),
                }
            } else {
                reaches[parent - anchors]
            };
            let local = &locals[usize::from(step.joint)];
            let along = local.translation.length() * from.scale;
            let head = Reach {
                low: from.low - along,
                high: from.high + along,
                scale: from.scale * local.scale.x.abs(),
            };
            reaches[index] = head;
            if step.swing != NONE {
                let swing = &self.swings[usize::from(step.swing)];
                let far = (swing.length + swing.hit_radius) * head.scale + NEAR;
                all = (all.0.min(head.low - far), all.1.max(head.high + far));
            }
        }
        all
    }

    /// How deep the deepest tail is in `round`, its hit radius included, or 0.
    fn depth_in(&self, round: &Round) -> f32 {
        let taper = Taper::of(round, 0.0);
        self.reaches().fold(0.0, |deepest: f32, (tail, hit_radius)| {
            let (center, radius) = taper.nearest(tail);
            deepest.max(radius + hit_radius - tail.distance(center))
        })
    }

    /// Each tail and its hit radius, at the scale the last step had it.
    fn reaches(&self) -> impl Iterator<Item = (Vec3, f32)> + '_ {
        let anchors = self.anchors.len();
        self.steps.iter().zip(&self.slots[anchors..]).filter(|(step, _)| step.swing != NONE).map(
            |(step, slot)| {
                let at = usize::from(step.swing);
                (self.tails[at].now, self.swings[at].hit_radius * slot.scale)
            },
        )
    }

    /// Whether, by `ticks`, anybody has stirred near enough to move a tail that stands still. For a character that hasn't
    /// moved since its last step.
    pub(super) fn others_stir(&self, ticks: f64) -> bool {
        let Some(others) = self.others.as_ref().filter(|others| !others.is_nobody()) else { return false };
        if ticks <= self.drawn_at {
            return false;
        }
        let still = STILL_SPEED * (ticks - self.drawn_at) as f32 / SPRING_TICK_HZ as f32;
        let world = Frame::of(&self.world);
        // Where every tail is, its reach and `NEAR` about it. Worked out once somebody has moved.
        let mut tails = None;
        let mut near = |was: &Round, now: &Round| {
            let (low, high) = *tails.get_or_insert_with(|| {
                self.reaches().fold((Vec3::MAX, Vec3::MIN), |(low, high), (tail, hit_radius)| {
                    let reach = Vec3::splat(hit_radius + NEAR);
                    (low.min(tail - reach), high.max(tail + reach))
                })
            });
            let (least, most) = around(&[*was, *now]);
            if least.cmpgt(high).any() || most.cmplt(low).any() {
                return false;
            }
            let (was, now) = (Taper::of(was, 0.0), Taper::of(now, 0.0));
            self.reaches().any(|(tail, hit_radius)| passes(tail, &was, &now) < hit_radius + NEAR)
        };
        let stirs = others.told().iter().zip(&others.moved).any(|(told, moved)| {
            let now = Round::of(told, &world);
            match others.known_as(told.key) {
                Some(known) => {
                    (moved * world.scale > still || known.was.apart(&now) > CREPT) && near(&known.was, &now)
                }
                None => near(&now, &now),
            }
        });
        stirs
            || others.known().iter().any(|known| {
                let is_gone = others.told().binary_search_by_key(&known.key, |told| told.key).is_err();
                is_gone && near(&known.was, &known.was)
            })
    }

    /// The springs' time goes on with nothing stepped, since nobody stirred near a tail: whoever went somewhere else
    /// went there clear of them all, and is there from now on.
    pub(super) fn leave_others(&mut self) {
        let Some(others) = self.others.as_mut().filter(|others| !others.is_nobody()) else { return };
        let world = Frame::of(&self.world);
        let mut known = [Other::default(); MAX_OUTSIDE];
        for (known, told) in known.iter_mut().zip(others.told()) {
            let now = Round::of(told, &world);
            *known = match others.known_as(told.key) {
                // It may be creeping up on one.
                Some(before) if before.was.apart(&now) <= CREPT => *before,
                _ => Other { key: told.key, was: now, now, reached: now, sunk: 0.0, near: false },
            };
        }
        others.known = known;
        others.known_count = others.told_count;
        others.moved = [0.0; MAX_OUTSIDE];
    }
}

impl Sweeps {
    /// Where a tail going from `from` to `next` over a sub-step belongs against everybody else, before its own colliders
    /// have their say.
    #[inline]
    pub(super) fn keep_out(&self, springs: &SpringBones, bone: &Bone, from: Vec3, next: Vec3) -> Vec3 {
        match &self.others {
            Some(others) => others.crossing.keep_out(springs.limited, false, bone, from, next, None),
            None => next,
        }
    }

    /// [`Self::keep_out`] for the cloth, which takes a tail from where the springs left it, `sprung`, against everybody as
    /// they stand. `about` is who's about that tail, for as long as the sub-step runs: found out with the `first` iteration.
    #[inline]
    pub(super) fn keep_cloth_out(
        &self,
        springs: &SpringBones,
        bone: &Bone,
        (sprung, next): (Vec3, Vec3),
        about: &mut u16,
        first: bool,
    ) -> Vec3 {
        let Some(others) = &self.others else { return next };
        if first {
            *about = others.crossing.about(sprung, bone.hit_radius);
        }
        others.crossing.keep_out(springs.limited, true, bone, sprung, next, Some(*about))
    }
}

/// A box round all of `places`.
fn around(places: &[Round]) -> (Vec3, Vec3) {
    places.iter().fold((Vec3::MAX, Vec3::MIN), |(low, high), round| {
        let (thick, [start, end]) = (Vec3::splat(round.thickest()), round.ends);
        (low.min(start.min(end) - thick), high.max(start.max(end) + thick))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn outside(ends: [[f32; 3]; 2], radii: [f32; 2]) -> Outside {
        Outside { key: 0, ends: ends.map(Vec3::from), radii }
    }

    fn taper(told: &Outside) -> Taper {
        Taper::of(&Round { ends: told.ends, radii: told.radii }, 0.0)
    }

    /// Numbers from 0 to 1, the same every run.
    fn numbers() -> impl FnMut() -> f32 {
        let mut state = 7_u32;
        move || {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 8) as f32 / (1 << 24) as f32
        }
    }

    /// A tapered capsule is every ball between its ends', so that's how far from it a point is: also where one end's ball
    /// holds the other's, and where it has no length.
    #[test]
    fn the_nearest_ball_is_the_nearest_of_them_all() {
        let shapes = [
            outside([[0.0, 0.4, 0.0], [0.05, 0.0, 0.02]], [0.09, 0.055]),
            outside([[0.0, 0.1, 0.0], [0.0, 0.0, 0.0]], [0.05, 0.12]),
            outside([[0.0, 0.3, 0.0], [0.0, 0.0, 0.0]], [0.06, 0.06]),
            outside([[0.0, 0.02, 0.0], [0.0, 0.0, 0.0]], [0.05, 0.12]),
            outside([[0.1, 0.0, 0.0]; 2], [0.05, 0.05]),
        ];
        let mut next = numbers();
        for shape in &shapes {
            for _ in 0..200 {
                let point = Vec3::new(next() - 0.5, next() - 0.3, next() - 0.5);
                let every = (0..=4_000).fold(f32::MAX, |least, at| {
                    let u = at as f32 / 4_000.0;
                    let radius = shape.radii[0] + (shape.radii[1] - shape.radii[0]) * u;
                    least.min(point.distance(shape.ends[0].lerp(shape.ends[1], u)) - radius)
                });
                let distance = shape.distance(point);
                assert!((distance - every).abs() < 2e-5, "{distance} and {every} from {point} to {shape:?}");
            }
        }
    }

    /// The quick test passes over nobody whom `meet` would meet, whatever they're like at either end of the sub-step, and
    /// does pass over most who are clear.
    #[test]
    fn a_group_passed_over_meets_no_tail() {
        let mut next = numbers();
        let mut place = |size: f32| Vec3::new(next() - 0.5, next() - 0.5, next() - 0.5) * size;
        let (mut passed, mut met, mut kept) = (0, 0, 0);
        for round in 0..20_000 {
            let mut crossing = Crossing::EMPTY;
            for _ in 0..4 {
                let (start, axis, radii) = (place(0.5), place(0.5), place(0.1).abs());
                let moved = place([0.02, 0.4][round % 2]);
                let was = Round { ends: [start, start + axis], radii: [radii.x + 0.02, radii.y + 0.02] };
                let now = Round {
                    ends: [start + moved, start + axis + moved + place(0.1)],
                    radii: [was.radii[0], was.radii[1] + radii.z * 0.2],
                };
                // Some still growing, some from nothing.
                let sunk = [0.0, 0.03, 0.2][round % 3];
                crossing.add(Taper::of(&was, sunk), Taper::of(&now, (sunk - 0.005).max(0.0)));
            }
            crossing.group();
            let from = place(0.5);
            let to = from + place([0.01, 0.5][round / 2 % 2]);
            for fixed in [false, true] {
                let group = crossing.groups[0].as_ref().expect("four");
                let was = if fixed { &crossing.now } else { &crossing.was };
                let near = Crossing::near(group, from, to, 0.01, fixed);
                for (at, (was, now)) in was.iter().zip(&crossing.now).take(4).enumerate() {
                    let meets = meet(from, to, was, now, 0.01).is_some();
                    let clear = near & (1 << at) == 0;
                    assert!(!(clear && meets), "round {round}, fixed {fixed}, {at}");
                    passed += u32::from(clear);
                    met += u32::from(meets);
                    kept += u32::from(!clear && !meets);
                }
            }
        }
        assert!(passed > 10_000 && met > 1_000 && kept < 2_000, "{passed} passed, {met} met, {kept} kept");
    }

    /// Who the cloth leaves out for a sub-step meets no tail that stays by where the springs left it, also one who widens
    /// like a funnel. And wherever the cloth takes one, it ends up where it would with everybody asked.
    #[test]
    fn who_is_not_about_meets_no_tail() {
        let mut next = numbers();
        let mut place = |size: f32| Vec3::new(next() - 0.5, next() - 0.5, next() - 0.5) * size;
        let (mut out, mut met) = (0, 0);
        for _ in 0..20_000 {
            let mut crossing = Crossing::EMPTY;
            for at in 0..7 {
                let (start, axis, mut radii) = (place(0.5), place(0.3), place(0.3).abs());
                if at % 2 == 0 {
                    radii.y = radii.x * 0.1 + axis.length() * 0.999_9;
                    radii.x *= 0.1;
                }
                let taper = Taper::of(&Round { ends: [start, start + axis], radii: [radii.x, radii.y] }, 0.0);
                crossing.add(taper, taper);
            }
            crossing.group();
            let sprung = place(0.5);
            let about = crossing.about(sprung, 0.01);
            let to = sprung + place(2.0).clamp_length_max(STRAYS);
            for at in 0..7 {
                let meets = meet(sprung, to, &crossing.now[at], &crossing.now[at], 0.01).is_some();
                let is_about = about & (1 << at) != 0;
                assert!(is_about || !meets, "{at} of {crossing:?}, from {sprung} to {to}");
                out += u32::from(!is_about);
                met += u32::from(meets);
            }
        }
        assert!(out > 20_000 && met > 1_000, "{out} left out, {met} met");
        let mut moved = 0;
        for _ in 0..20_000 {
            let mut crossing = Crossing::EMPTY;
            for _ in 0..7 {
                let (start, axis, radii) = (place(0.5), place(0.3), place(0.1).abs());
                let taper = Taper::of(&Round { ends: [start, start + axis], radii: [radii.x, radii.y] }, 0.0);
                crossing.add(taper, taper);
            }
            crossing.group();
            let bone = Bone { head: place(0.3), length: 0.1, hit_radius: 0.01, fallback: Vec3::NEG_Y };
            let sprung = bone.head + place(1.0).normalize_or(Vec3::Y) * bone.length;
            let wanted = bone.head + (sprung - bone.head + place(0.1)).normalize_or(Vec3::Y) * bone.length;
            let about = crossing.about(sprung, bone.hit_radius);
            let asked = crossing.keep_out(true, true, &bone, sprung, wanted, None);
            assert_eq!(crossing.keep_out(true, true, &bone, sprung, wanted, Some(about)), asked);
            moved += u32::from(asked != wanted);
        }
        assert!(moved > 500, "{moved} were moved");
    }

    /// The cloth sees everybody where they stand. Somebody who has gone by a tail that a limit let slip isn't taken for
    /// coming from the other side.
    #[test]
    fn the_cloth_sees_them_where_they_stand() {
        let at = |x: f32| taper(&outside([[x, -0.2, 0.0], [x, 0.2, 0.0]], [0.05; 2]));
        let mut crossing = Crossing::EMPTY;
        crossing.add(at(0.3), at(0.0));
        crossing.group();
        let bone = Bone { head: Vec3::Y * 0.1, length: 0.1, hit_radius: 0.01, fallback: Vec3::NEG_Y };
        let (from, next) = (Vec3::X * 0.06, Vec3::X * 0.055);
        let about = crossing.about(from, 0.01);
        let cloth = crossing.keep_out(false, true, &bone, from, next, Some(about));
        let springs = crossing.keep_out(false, false, &bone, from, next, None);
        assert!(cloth.x > 0.05 && springs.x < -0.05, "{cloth} and {springs}");
    }

    /// What isn't round at all is measured as a bulge at one end.
    #[test]
    fn one_ball_in_the_other_is_the_bigger() {
        let shape = outside([[0.0; 3], [0.0, 0.05, 0.0]], [0.02, 0.1]);
        let (center, radius) = taper(&shape).nearest(Vec3::X);
        assert_eq!((center, radius), (Vec3::Y * 0.05, 0.1));
    }
}
