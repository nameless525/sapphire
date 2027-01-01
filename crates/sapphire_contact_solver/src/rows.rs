//! What has to be met, as rows: a number that should be zero, or not below it, and the push that changes it.
//!
//! A row at a segment is one wrench about its member's pelvis, whichever joints the push goes through on its way. A
//! limit's row turns its own joint and moves nothing above it. Nobody writes down how a row depends on every joint: the
//! [matrix](crate::matrix) gets that from the wrenches.
//!
//! **To add a kind of row:** give it a [`Push`], its error and its softness, say [`Why`] it's there, and add it in
//! [`Rows::write`]. The matrix, the pressed set and the exit take it as it is.

use std::ops::Range;

use sapphire_contact::{ContactFlags, ContactKind};

use crate::arms::gives;
use crate::capsule::{RIDDEN, Roll};
use crate::figure::{Eases, Figure, PATH, SEGMENTS};
use crate::limits::{LimitRow, Limits, SIDES};
use crate::maths::{Motion, Vector, Wrench};
use crate::matrix::TOUCH;
use crate::pairs::{self, Name, Near, PAST, Pairs};
use crate::problem::{Goal, Site};
use crate::real::Real;
use crate::report::{Room, Unsolved};
use crate::slide::{Slides, Stand, may_slide};
use crate::spread::{Spread, spread, spread_below};
use crate::tuning::{
    FACING_ARM, FACING_PULL, FACING_SOFTNESS, HALF_TURN, Hold, KEEP_SOFTNESS, LEAST_GIVE, LEAST_STIFFNESS,
    LIMIT_SOFTNESS, ROOT_LEAN, ROOT_NEAR, ROOT_REACH, SETTLED_ARM, SETTLED_GAP, SETTLED_TURN, hold,
};

/// The most members in a problem.
pub(crate) const MEMBERS: usize = sapphire_contact::MemberKey::SLOTS;

/// How a pull of 1 along a row acts on the bodies.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Push<R> {
    /// At segments, each a different member's or a different part of one.
    Ends([Option<End<R>>; 2]),
    /// On joints of one member, for `side` of the limit that is `on` a segment. The second part is the forearm's of a
    /// hand's twist.
    Joints { on: On, side: u8, parts: [Option<Part<R>>; 2] },
}

/// A segment of a member of the problem. A row has several, so it's kept small.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct On {
    member: u8,
    segment: u8,
}

impl On {
    pub fn new(member: usize, segment: usize) -> Self {
        debug_assert!(member < MEMBERS && segment < SEGMENTS);
        Self { member: member as u8, segment: segment as u8 }
    }

    pub fn member(self) -> usize {
        self.member.into()
    }

    pub fn segment(self) -> usize {
        self.segment.into()
    }
}

impl<R: Real> Push<R> {
    /// The first line of the matrix that a row at `line` has to do with. `touched` is the first that touched each member.
    pub fn first_line(&self, line: usize, touched: &mut [usize; MEMBERS]) -> usize {
        let mut touch = |member: usize| {
            touched[member] = touched[member].min(line);
            touched[member]
        };
        match self {
            Self::Ends(ends) => {
                ends.iter().flatten().fold(line, |first, end| first.min(touch(end.on.member())))
            }
            Self::Joints { on, .. } => touch(on.member()),
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct End<R> {
    /// The segment whose joint moves the one that's pushed: what rides on it moves with it.
    pub on: On,
    pub wrench: Wrench<R>,
    /// Where the force is, from the pelvis. None for a torque, or a force on the pelvis itself: neither swings anything
    /// round as a joint turns.
    pub from: Option<Vector<R>>,
}

impl<R: Real> End<R> {
    /// What `force` at `point` of the group does to a segment of `figure`.
    fn pushed(on: On, figure: &Figure<R>, point: Vector<R>, force: Vector<R>) -> Self {
        let from = point - figure.at[0];
        Self { on, wrench: Wrench { force, torque: from.cross(force) }, from: Some(from) }
    }
}

/// What a row does at one joint.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Part<R> {
    segment: u8,
    /// How the row's number grows with the joint's own [`Moves`](crate::figure::Moves).
    pub slope: Vector<R>,
    /// How everything below the joint moves as it turns along that slope, for a joint that turns with an ease of 1.
    pub spin: Motion<R>,
}

impl<R: Real> Part<R> {
    pub fn new(segment: usize, slope: Vector<R>, spin: Motion<R>) -> Self {
        Self { segment: segment as u8, slope, spin }
    }

    pub fn segment(&self) -> usize {
        self.segment.into()
    }

    pub fn times(self, by: R) -> Self {
        let spin = Motion { moves: self.spin.moves.times(by), turns: self.spin.turns.times(by) };
        Self { slope: self.slope.times(by), spin, ..self }
    }
}

/// What a row's number is measured in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Unit {
    Metres,
    Radians,
}

/// What a row is there for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Why {
    Goal,
    /// It asks for nothing: it holds a step back along a round surface that a goal's end slides on, or along the edge of
    /// its room.
    Round,
    Limit,
    /// Two capsules, or one and an obstacle, keep off each other, there at that one of the pair's places.
    Pair {
        pair: [Name; 2],
        place: u8,
    },
    /// It asks for nothing: it holds a step back in which two that push each other roll.
    Roll,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Row<R> {
    pub push: Push<R>,
    pub why: Why,
    /// The leg that it's on, if that's all it is on.
    leg: Option<u8>,
    pub unit: Unit,
    /// Whether it only pushes: its number may be above zero, and then it does nothing.
    pub only_pushes: bool,
    /// Its number.
    pub error: R,
    /// How far it's left open by a pull of 1.
    pub softness: R,
    /// What it pulls with, from the last step.
    pub pull: R,
    /// How far the pulls of its goal leave it open besides, while that's under way.
    pub loose: R,
    /// Its goal's place in [`Rows::aims`], if that's under way.
    under_way: Option<u16>,
    /// Whether it's in force.
    pub on: bool,
    /// Whether there was no room in the matrix to have it in force.
    pub waits: bool,
}

impl<R: Real> Row<R> {
    const EMPTY: Self = Self {
        push: Push::Ends([None; 2]),
        why: Why::Goal,
        leg: None,
        unit: Unit::Metres,
        only_pushes: false,
        error: R::ZERO,
        softness: R::ZERO,
        pull: R::ZERO,
        loose: R::ZERO,
        under_way: None,
        on: false,
        waits: false,
    };

    /// What only pushes, once it has no `room` left.
    /// Its softness is still a share of what its push meets.
    fn limit(push: Push<R>, unit: Unit, room: R, pull: R) -> Self {
        let (on, softness) = (pull > R::ZERO, R::of(LIMIT_SOFTNESS));
        Self {
            push,
            why: Why::Limit,
            softness,
            unit,
            only_pushes: true,
            error: room,
            pull,
            on,
            ..Self::EMPTY
        }
    }

    /// What keeps two capsules off each other at one place.
    fn pair(near: &Near<R>, figures: &[Figure<R>], pull: R) -> Self {
        let Near { pair, place, balls, room, joined, .. } = near;
        let end = |k: usize, force: Vector<R>| {
            if pairs::obstacle(pair[k]).is_some() {
                return None;
            }
            let (member, c) = pairs::whose(pair[k]);
            let by = figures[member].moved_by(RIDDEN[c])?;
            Some(End::pushed(On::new(member, by), &figures[member], balls.at[k], force))
        };
        let push = Push::Ends([end(0, balls.apart), end(1, -balls.apart)]);
        // As firm as a contact doesn't join them.
        let share = R::of(KEEP_SOFTNESS) + *joined / (R::ONE - *joined);
        let why = Why::Pair { pair: *pair, place: *place };
        Self { why, softness: share, ..Self::limit(push, Unit::Metres, *room, pull) }
    }

    /// What holds two back that push each other with `pull` where they are nearest, for one of the ways in which they roll:
    /// as far as that place runs along them, their push finds another lever.
    fn roll(near: &Near<R>, roll: &Roll<R>, figures: &[Figure<R>], pull: R) -> Self {
        let end = |k: usize, force: Vector<R>| {
            if pairs::obstacle(near.pair[k]).is_some() {
                return None;
            }
            let (member, c) = pairs::whose(near.pair[k]);
            let by = figures[member].moved_by(RIDDEN[c])?;
            let mut end = End::pushed(On::new(member, by), &figures[member], near.balls.at[k], force);
            end.wrench.torque = end.wrench.torque + roll.torques[k];
            Some(end)
        };
        let push = Push::Ends([end(0, roll.force), end(1, -roll.force)]);
        let softness = roll.curves / pull;
        let row = Self::limit(push, Unit::Metres, R::ZERO, R::ZERO);
        Self { why: Why::Roll, softness, only_pushes: false, on: true, ..row }
    }

    /// How much room a limit or a pair has left, in metres: what goes first where not all have a place. A roll holds nobody
    /// off, so it goes before them all.
    pub fn room(&self) -> R {
        match (self.why, self.unit) {
            (Why::Roll, _) => R::of(f32::MAX),
            (_, Unit::Metres) => self.error,
            (_, Unit::Radians) => self.error * R::of(SETTLED_ARM),
        }
    }

    /// Whom it's on, a bit each.
    pub fn members(&self) -> u8 {
        match &self.push {
            Push::Ends(ends) => ends.iter().flatten().fold(0, |who, end| who | 1 << end.on.member()),
            Push::Joints { on, .. } => 1 << on.member(),
        }
    }

    /// Whether it keeps those two off each other: at an end that goes past the other, or anywhere.
    fn is_of(&self, two: [Name; 2], at: u8) -> bool {
        matches!(self.why, Why::Pair { pair, place } if pair == two && (at != PAST || place == PAST))
    }

    /// The leg that it can be folded with.
    fn folds(&self) -> Option<u8> {
        self.leg.filter(|_| !self.only_pushes)
    }

    /// Whose root it holds, if it's the limit of a root's reach (in metres) or of its lean (in radians).
    pub fn root_limit(&self) -> Option<usize> {
        match self.push {
            Push::Ends([Some(end), None]) if self.why == Why::Limit => Some(end.on.member()),
            _ => None,
        }
    }

    /// Whether it's of a goal that's under way.
    pub fn is_under_way(&self) -> bool {
        self.under_way.is_some()
    }

    /// Whether anything moves it. A contact that a held body has with itself is as met as it gets.
    pub fn can_change(&self) -> bool {
        self.softness > R::ZERO
    }

    /// How far it is from being met, given what it pulls with.
    pub fn left(&self) -> R {
        let left = self.error + self.softness * self.pull + self.loose;
        if self.only_pushes && self.pull == R::ZERO { (-left).max(R::ZERO) } else { left.abs() }
    }
}

/// An end of a goal, ready to use.
#[derive(Clone, Copy, Debug)]
struct Spot<R> {
    on: Option<On>,
    /// The segment whose joint moves it, if any does.
    mover: Option<On>,
    point: Vector<R>,
    normal: Vector<R>,
    tangent: Vector<R>,
}

impl<R: Real> Spot<R> {
    fn new(site: &Site, figures: &[Figure<R>]) -> Self {
        let (on, place) = match site {
            Site::On { member, segment, place } => {
                (Some(On::new(usize::from(*member), segment.index())), place)
            }
            Site::At(place) => (None, place),
        };
        Self {
            on,
            mover: on.and_then(|on| {
                let by = figures[on.member()].moved_by(on.segment())?;
                Some(On::new(on.member(), by))
            }),
            point: Vector::of(place.point),
            normal: Vector::of(place.normal),
            tangent: Vector::of(place.tangent),
        }
    }

    fn point(&self, figures: &[Figure<R>]) -> Vector<R> {
        self.on.map_or(self.point, |on| figures[on.member()].point(on.segment(), self.point))
    }

    fn direction(&self, figures: &[Figure<R>], v: Vector<R>) -> Vector<R> {
        self.on.map_or(v, |on| figures[on.member()].axes[on.segment()].out(v))
    }

    /// What `force` at `point` of the group does to it, and `torque` besides.
    fn pushed(&self, figures: &[Figure<R>], point: Vector<R>, force: Vector<R>) -> Option<End<R>> {
        let on = self.mover?;
        Some(End::pushed(on, &figures[on.member()], point, force))
    }

    /// What `torque` does to it, on top of a push.
    fn twisted(&self, torque: Vector<R>, pushed: Option<End<R>>) -> Option<End<R>> {
        let none = End { on: self.mover?, wrench: Wrench::default(), from: None };
        let mut end = pushed.unwrap_or(none);
        end.wrench.torque = end.wrench.torque + torque;
        Some(end)
    }
}

/// How two ends should face each other.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Facing {
    Any,
    /// Normal against normal.
    Normals,
    /// The tangents alongside as well.
    Frames,
}

impl Facing {
    const fn of(flags: ContactFlags) -> Self {
        if flags.contains(ContactFlags::ALIGN_FRAME) {
            Self::Frames
        } else if flags.contains(ContactFlags::ALIGN_NORMAL) {
            Self::Normals
        } else {
            Self::Any
        }
    }

    const fn rows(self) -> usize {
        match self {
            Self::Any => 0,
            Self::Normals => 2,
            Self::Frames => 3,
        }
    }
}

/// The turn that would bring a goal's first end round to face its second.
#[derive(Clone, Copy, Debug)]
struct Turn<R> {
    /// The sine of its angle along its axis, and the cosine.
    sine: Vector<R>,
    cosine: R,
    /// Along its axis if it's a half turn, which has no sine to say so.
    half: Vector<R>,
}

impl<R: Real> Turn<R> {
    /// The least that takes `from` to `to`. A half turn is about `other`, which is square to `from`.
    fn of_one(from: Vector<R>, to: Vector<R>, other: Vector<R>) -> Self {
        Self { sine: from.cross(to), cosine: from.dot(to), half: other }
    }

    /// The one that takes three directions at right angles to three others.
    fn of_three(from: [Vector<R>; 3], to: [Vector<R>; 3]) -> Self {
        let half = R::of(0.5);
        let mut turn = Self { sine: Vector::default(), cosine: -R::ONE, half: Vector::default() };
        for (from, to) in from.into_iter().zip(to) {
            turn.sine = turn.sine + from.cross(to);
            turn.cosine = turn.cosine + from.dot(to);
            // A half turn leaves each direction's part along the axis, twice, in the sum of the two.
            let sum = from + to;
            if sum.squared() > turn.half.squared() {
                turn.half = sum;
            }
        }
        Self { sine: turn.sine.times(half), cosine: turn.cosine * half, ..turn }
    }

    /// Twice the sine of half its angle, along its axis. For a small turn that's the angle, and it grows all the way to
    /// a half turn, where the sine alone is nothing again.
    fn whole(&self) -> Vector<R> {
        let short = R::ONE + self.cosine;
        if short > R::of(HALF_TURN) {
            self.sine.times((R::of(2.0) / short).sqrt())
        } else {
            self.half.times(R::of(2.0) / self.half.length())
        }
    }
}

/// A pinned goal's rows for its place: one along each of the group's axes.
const PINNED_ROWS: usize = 3;
/// Those of one that may slide: out of the surface, and back from the edge of its room.
const SLIDING_ROWS: usize = 2;
/// Those that hold it back where these two are round. They come after all the rest of the goal's.
const ROUND_ROWS: usize = 2;

impl Goal {
    /// How many of a [`Room`]'s rows such a goal takes at most, for whoever has to count before there's a problem. One that
    /// weighs nothing takes none.
    #[must_use]
    pub const fn rows(kind: ContactKind, flags: ContactFlags, slide: f32) -> usize {
        if matches!(kind, ContactKind::KeepOut) {
            return 0;
        }
        let place = if may_slide(flags, slide) { SLIDING_ROWS + ROUND_ROWS } else { PINNED_ROWS };
        place + Facing::of(flags).rows()
    }
}

/// A goal, ready to use.
#[derive(Clone, Debug)]
pub(crate) struct Aim<R> {
    /// Its place in the problem's list.
    pub goal: u16,
    ends: [Spot<R>; 2],
    gap: R,
    slides: Option<Slides<R>>,
    facing: Facing,
    hold: Hold,
    weight: R,
    /// Its rows' places in the list, those for its place before those for its facing: empty where nothing can change
    /// it, or it asks nothing.
    rows: Range<usize>,
    /// How soft its place and its facing are before a pull reaches its end.
    softness: [R; 2],
}

/// How far a goal is from being met.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Miss<R> {
    /// From where its first end should be to where it is: for one that may slide, from the nearest place that would do.
    pub way: Vector<R>,
    /// How far it has slid.
    pub slid: R,
}

impl<R: Real> Aim<R> {
    fn new(at: usize, goal: &Goal, figures: &[Figure<R>]) -> Self {
        let mut hold = hold(goal.kind);
        hold.softness /= gives(figures, goal);
        Self {
            goal: at as u16,
            ends: [Spot::new(&goal.ends[0], figures), Spot::new(&goal.ends[1], figures)],
            gap: R::of(goal.gap),
            slides: Slides::new(goal, figures),
            facing: Facing::of(goal.flags),
            hold,
            weight: R::of(goal.weight.share()),
            rows: 0..0,
            softness: [R::ZERO; 2],
        }
    }

    /// Whose joints its two ends hang from.
    pub fn movers(&self) -> [Option<On>; 2] {
        [self.ends[0].mover, self.ends[1].mover]
    }

    /// Whether it's on two people, and not on one and the world or themselves.
    pub fn joins_two(&self) -> bool {
        matches!(self.movers(), [Some(a), Some(b)] if a.member() != b.member())
    }

    /// Whether any joint changes it: its ends aren't one rigid part, nor both held.
    fn can_change(&self) -> bool {
        let [a, b] = self.movers();
        a != b
    }

    /// The first end, and where it should be.
    pub fn places(&self, figures: &[Figure<R>]) -> [Vector<R>; 2] {
        let [a, b] = &self.ends;
        let surface = b.point(figures) + b.direction(figures, b.normal).times(self.gap);
        [a.point(figures), surface]
    }

    pub fn weight(&self) -> R {
        self.weight
    }

    /// How many rows its place takes.
    fn place_rows(&self) -> usize {
        if self.slides.is_some() { SLIDING_ROWS } else { PINNED_ROWS }
    }

    /// Where its first end stands on the surface that it may slide on.
    fn stand(&self, figures: &[Figure<R>]) -> Option<Stand<R>> {
        let [a, b] = &self.ends;
        let [normal, tangent] = [b.normal, b.tangent].map(|v| b.direction(figures, v));
        let on = b.on.map(|on| &figures[on.member()]);
        Some(self.slides?.stand(a.point(figures), [b.point(figures), normal, tangent], self.gap, on))
    }

    pub fn miss(&self, figures: &[Figure<R>]) -> Miss<R> {
        let [at, wanted] = self.places(figures);
        let stand = self.stand(figures);
        let (way, slid) = match stand {
            Some(stand) => (stand.way(), stand.slid),
            None => (at - wanted, R::ZERO),
        };
        Miss { way, slid }
    }

    /// The first end's normal, its tangent and what's square to both.
    fn first_frame(&self, figures: &[Figure<R>]) -> [Vector<R>; 3] {
        let end = &self.ends[0];
        let [normal, along] = [end.normal, end.tangent].map(|v| end.direction(figures, v));
        [normal, along, normal.cross(along)]
    }

    /// The turn that's left to make, with the first end's frame as `from`, and as `stand` where it may slide.
    fn turn(&self, from: [Vector<R>; 3], stand: Option<&Stand<R>>, figures: &[Figure<R>]) -> Turn<R> {
        let end = &self.ends[1];
        let [face, along] = match stand {
            Some(stand) => [stand.face, stand.tangent],
            None => [end.normal, end.tangent].map(|v| end.direction(figures, v)),
        };
        let into = -face;
        if self.facing == Facing::Frames {
            Turn::of_three(from, [into, along, into.cross(along)])
        } else {
            Turn::of_one(from[0], into, from[1])
        }
    }

    /// All its rows' places, with those that only hold it back.
    fn all_rows(&self) -> Range<usize> {
        let round = if self.slides.is_some() && !self.rows.is_empty() { ROUND_ROWS } else { 0 };
        self.rows.start..self.rows.end + round
    }

    /// Writes its rows as `figures` stand. Their pulls stay.
    fn write(&self, figures: &[Figure<R>], rows: &mut [Row<R>]) {
        let [at, wanted] = self.places(figures);
        let [a, b] = &self.ends;
        let pulls = [0, 1].map(|row| rows[self.rows.start + row].pull);
        let (rows, round) = rows[self.all_rows()].split_at_mut(self.rows.len());
        let (place, facing) = rows.split_at_mut(self.place_rows());
        let stand = self.stand(figures);
        if let Some(stand) = &stand {
            for (row, (way, stiffness)) in round.iter_mut().zip(stand.stiffness(pulls[0], pulls[1])) {
                row.push = Push::Ends([a.pushed(figures, at, way), b.pushed(figures, at, -way)]);
                row.on = stiffness > R::of(LEAST_STIFFNESS);
                row.softness = if row.on { R::ONE / stiffness } else { R::ZERO };
            }
            for (row, (force, error)) in
                place.iter_mut().zip([(stand.out, stand.off), (stand.back, stand.left)])
            {
                row.push = Push::Ends([a.pushed(figures, at, force), b.pushed(figures, at, -force)]);
                row.error = error;
            }
        } else {
            let way = at - wanted;
            for (k, row) in place.iter_mut().enumerate() {
                let force = Vector::unit(k);
                row.push = Push::Ends([a.pushed(figures, at, force), b.pushed(figures, wanted, -force)]);
                row.error = way.0[k];
            }
        }
        if self.facing == Facing::Any {
            return;
        }
        let from = self.first_frame(figures);
        let off = self.turn(from, stand.as_ref(), figures).whole();
        let axes = if self.facing == Facing::Frames {
            std::array::from_fn(Vector::unit)
        } else {
            // A turn about its own normal changes nothing.
            [from[1], from[2], Vector::default()]
        };
        for (row, axis) in facing.iter_mut().zip(axes) {
            let arm = axis.times(R::of(FACING_ARM));
            // Where the surface is round, sliding on turns what's faced as well.
            let ends = match stand.as_ref().and_then(|stand| stand.turning(arm)) {
                Some(force) => [a.pushed(figures, at, force), b.pushed(figures, at, -force)],
                None => [None; 2],
            };
            row.push = Push::Ends([a.twisted(-arm, ends[0]), b.twisted(arm, ends[1])]);
            row.error = arm.dot(off);
        }
    }

    /// Sets how soft its rows are, by what a pull along them meets. What its weight adds is in the matrix
    /// ([`Rows::under_way`]).
    fn soften(&mut self, free: &[[Spread<R>; SEGMENTS]], rows: &mut [Row<R>]) {
        let (place, facing) = rows[self.rows.clone()].split_at_mut(self.place_rows());
        let ramp = (R::ONE - self.weight) / self.weight;
        let softness =
            [(&*place, self.hold.softness), (&*facing, FACING_SOFTNESS)].map(|(rows, softness)| {
                // All of a contact's directions are as soft as their mean, so that a gap closes straight.
                let [give, alone] = rows.iter().fold([R::ZERO; 2], |[sum, all], row| {
                    let [give, alone] = row.push.give(free);
                    [sum + give, all + alone]
                });
                let give = give * R::of(1.0 / rows.len().max(1) as f32);
                // What nothing moves can't be met by moving it.
                let give = if give > alone * R::of(LEAST_GIVE) { give } else { R::ZERO };
                [R::of(softness), R::of(softness) + ramp].map(|softness| give * softness)
            });
        self.softness = softness.map(|[_, with_weight]| with_weight);
        for ((rows, [softness, _]), most) in [place, facing].into_iter().zip(softness).zip(self.most_pulls())
        {
            // As soft as leaves the whole gap open at the most it pulls.
            let held = if softness > R::ZERO { softness.max(open(rows) / most) } else { softness };
            for row in rows {
                (row.softness, row.on) = (held, held > R::ZERO && (!row.only_pushes || row.pull > R::ZERO));
            }
        }
    }

    /// The most its place pulls, and its facing.
    fn most_pulls(&self) -> [R; 2] {
        [self.hold.pull, FACING_PULL].map(|pull| R::of(pull) * self.weight)
    }

    /// What leaving it as it is costs: as a spring does, up to the most it pulls, and by the metre from there.
    pub fn cost(&self, rows: &[Row<R>]) -> R {
        let (place, facing) = rows[self.rows.clone()].split_at(self.place_rows().min(self.rows.len()));
        let half = R::of(0.5);
        let mut cost = R::ZERO;
        for ((rows, softness), most) in [place, facing].into_iter().zip(self.softness).zip(self.most_pulls())
        {
            if softness > R::ZERO {
                let (open, stretch) = (open(rows), most * softness);
                cost = cost
                    + if open > stretch {
                        most * (open - stretch * half)
                    } else {
                        half * open * open / softness
                    };
            }
        }
        cost
    }
}

/// Which of these rows has the most room left, and how much, by its place among them.
fn farthest<R: Real>(rows: impl Iterator<Item = (usize, R)>) -> Option<(usize, R)> {
    rows.reduce(|most, row| if row.1 > most.1 { row } else { most })
}

/// How far `rows` are off, all together.
fn open<R: Real>(rows: &[Row<R>]) -> R {
    let off = rows.iter().filter(|row| !row.only_pushes || row.error < R::ZERO);
    off.fold(R::ZERO, |sum, row| sum + row.error * row.error).sqrt()
}

/// Which leg a segment is of: 0 the left, 1 the right.
pub(crate) fn leg_of(segment: usize) -> Option<u8> {
    // Thighs, shins and feet are the last six, left before right.
    segment.checked_sub(FIRST_THIGH).map(|past| (past % LEGS) as u8)
}

/// A number for each place of each pair, to find it by.
fn order(pair: [Name; 2], place: u8) -> u32 {
    u32::from_be_bytes([0, pair[0], pair[1], place])
}

pub(crate) const LEGS: usize = 2;
const FIRST_THIGH: usize = sapphire_body::SegmentId::LeftThigh.index();

/// What became of the pairs that a step would have taken through each other.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Crossed {
    /// How many limits and pairs went without a row for them, or how many of them did.
    pub left_out: usize,
    /// Whether one went that others stood behind on the list.
    pub moved_up: bool,
    /// Whose they are, a bit each.
    pub members: u8,
}

/// Every row of a solve, in the order they are solved in: goals by member and then key, those between members last,
/// and after them each member's limits and what keeps its own capsules apart, and what keeps two members apart.
#[derive(Clone, Debug, Default)]
pub(crate) struct Rows<R> {
    pub aims: Vec<Aim<R>>,
    pub list: Vec<Row<R>>,
    /// Each member's own goals' rows, and those that join two.
    own: [Range<usize>; MEMBERS],
    shared: Range<usize>,
    limits: [Range<usize>; MEMBERS],
    apart: Range<usize>,
    /// What each limit pulled with in the last step, by joint and side. The root's reach and lean are the pelvis's.
    held: Vec<[[R; SIDES]; SEGMENTS]>,
    /// The same of each pair that pushed, by [`order`] and in it.
    pushed: Vec<(u32, R)>,
    /// Which segments carry a goal's row, with all above them: a bit each. And which carry any.
    asked: [u32; MEMBERS],
    pub carrying: [u32; MEMBERS],
    /// The most rows in the list, and the most numbers they may take in the matrix.
    most: [usize; 2],
}

impl<R: Real> Rows<R> {
    pub fn with_room(room: Room) -> Self {
        Self {
            aims: Vec::with_capacity(room.goals),
            list: Vec::with_capacity(room.rows),
            held: Vec::with_capacity(room.members),
            pushed: Vec::with_capacity(room.rows),
            most: [room.rows, room.numbers],
            ..Self::default()
        }
    }

    /// What [`Self::with_room`] allocates.
    pub const fn bytes(room: Room) -> usize {
        room.goals * size_of::<Aim<R>>()
            + room.rows * (size_of::<Row<R>>() + size_of::<(u32, R)>())
            + room.members * size_of::<[[R; SIDES]; SEGMENTS]>()
    }

    /// Takes the goals of a problem, and lists their rows, still empty.
    pub fn take(&mut self, goals: &[Goal], figures: &[Figure<R>]) -> Result<(), Unsolved> {
        self.aims.clear();
        // A keep-out has no rows of its own: it says how near the pairs of its two segments may come.
        let asked = goals.iter().enumerate().filter(|(_, goal)| goal.kind != ContactKind::KeepOut);
        self.aims.extend(asked.map(|(at, goal)| Aim::new(at, goal, figures)));
        let member_of = |aim: &Aim<R>| match aim.movers() {
            [Some(a), Some(b)] if a.member() != b.member() => MEMBERS,
            [a, b] => a.or(b).map_or(MEMBERS, On::member),
        };
        self.aims.sort_unstable_by_key(|aim| (member_of(aim), goals[usize::from(aim.goal)].key));

        self.list.clear();
        self.pushed.clear();
        self.asked = [0; MEMBERS];
        let (own, shared) = (&mut self.own, &mut self.shared);
        (*own, *shared) = (std::array::from_fn(|_| 0..0), 0..0);
        let mut next = 0;
        for aim in &mut self.aims {
            if !aim.can_change() || aim.weight <= R::ZERO {
                continue;
            }
            let count = aim.place_rows() + aim.facing.rows();
            aim.rows = next..next + count;
            next = aim.all_rows().end;
            let member = member_of(aim);
            let range = own.get_mut(member).unwrap_or(shared);
            *range = if range.start == range.end { aim.all_rows() } else { range.start..next };
            for on in aim.movers().into_iter().flatten() {
                self.asked[on.member()] |= PATH[on.segment()];
            }
        }
        self.carrying = self.asked;
        self.held.clear();
        self.held.resize(figures.len(), [[R::ZERO; SIDES]; SEGMENTS]);
        (self.limits, self.apart) = (std::array::from_fn(|_| next..next), next..next);
        if next > self.most[0] {
            return Err(Unsolved::NoRoom);
        }
        self.list.resize(next, Row::EMPTY);
        for (at, aim) in self.aims.iter().enumerate() {
            let movers = aim.movers();
            let under_way = (aim.weight < R::ONE).then_some(at as u16);
            let leg = match movers {
                [Some(on), None] | [None, Some(on)] => leg_of(on.segment()),
                _ => None,
            };
            // Whose they are is enough to count by. What they push comes with the pose.
            let push =
                Push::Ends(movers.map(|on| Some(End { on: on?, wrench: Wrench::default(), from: None })));
            let (rows, round) = self.list[aim.all_rows()].split_at_mut(aim.rows.len());
            for row in &mut *rows {
                (row.push, row.leg, row.under_way) = (push, leg, under_way);
            }
            // One that asks nothing has none.
            if let (Some(_), Some(edge)) = (&aim.slides, rows.get_mut(1)) {
                edge.only_pushes = true;
            }
            for row in round {
                (row.push, row.leg, row.why) = (push, leg, Why::Round);
            }
        }
        // All of them at once has to fit. What a pose adds waits if it doesn't.
        self.list.iter_mut().for_each(|row| row.on = true);
        let fits = self.numbers() <= self.most[1];
        self.list.iter_mut().for_each(|row| row.on = false);
        if fits { Ok(()) } else { Err(Unsolved::NoRoom) }
    }

    /// Makes ready for a matrix of the rows in force. Where there are more numbers than room, those of limits and pairs that
    /// have the most [room](Row::room) left wait.
    pub fn make_fit(&mut self) {
        while self.numbers() > self.most[1] {
            let rows = self.list.iter().enumerate();
            let may_wait = rows
                .filter(|(_, row)| row.on && matches!(row.why, Why::Limit | Why::Pair { .. } | Why::Roll));
            let Some((at, _)) = farthest(may_wait.map(|(at, row)| (at, row.room()))) else { break };
            (self.list[at].on, self.list[at].waits) = (false, true);
        }
    }

    /// How many limits and pairs wait for room in the matrix.
    pub fn waiting(&self) -> usize {
        self.list.iter().filter(|row| row.waits && row.why != Why::Roll).count()
    }

    /// How many numbers the matrix holds with the rows in force.
    fn numbers(&self) -> usize {
        // Along a line, one for each line before it from the first that has to do with it.
        let mut numbers = 0;
        let mut folded = [[0; LEGS]; MEMBERS];
        for (m, leg) in (0..self.held.len()).flat_map(|m| (0..LEGS).map(move |leg| (m, leg))) {
            let lines = self.in_leg(m, leg).filter(|&row| self.list[row].on).count();
            folded[m][leg] = lines;
            numbers += lines * lines.saturating_sub(1) / 2;
        }
        // And what's kept of an end at a leg with folded rows.
        let kept = |on: On| {
            let leg = usize::from(leg_of(on.segment())?);
            let lines = &folded[on.member()][leg..];
            (lines[0] > 0).then(|| lines.iter().sum::<usize>() + TOUCH)
        };
        let mut touched = [usize::MAX; MEMBERS];
        for (line, row) in self.rest().filter(|&row| self.list[row].on).enumerate() {
            let push = &self.list[row].push;
            numbers += line - push.first_line(line, &mut touched);
            numbers += match push {
                Push::Ends(ends) => ends.iter().flatten().filter_map(|end| kept(end.on)).sum(),
                Push::Joints { on, .. } => kept(*on).unwrap_or(0),
            };
        }
        numbers
    }

    /// For a row of a goal that's under way, at a weight w below 1: all that goal's rows, and 1 / w. So many times over
    /// they meet each other in the matrix. By itself the goal then pulls with w of what would meet it, and its gap and
    /// its turn close evenly, whichever way they lie.
    pub fn under_way(&self, row: usize) -> Option<(Range<usize>, R)> {
        let aim = &self.aims[usize::from(self.list[row].under_way?)];
        Some((aim.rows.clone(), R::ONE / aim.weight))
    }

    /// How many rows the goals make.
    pub fn of_goals(&self) -> usize {
        self.aims.iter().map(|aim| aim.all_rows().len()).sum()
    }

    /// The goals in full force that are within `near` metres of their place, and how far each is off it.
    pub fn holding(&self, near: R) -> impl Iterator<Item = (&Aim<R>, R)> {
        let off = |aim: &Aim<R>| open(&self.list[aim.rows.start..aim.rows.start + aim.place_rows()]);
        let aims = self.aims.iter().filter(|aim| aim.weight >= R::ONE && !aim.rows.is_empty());
        aims.map(move |aim| (aim, off(aim))).filter(move |&(_, off)| off < near)
    }

    /// Leaves of `wanted`, by row, what those [that hold](Self::holding) two people together want, and `with_others` what
    /// the others that hold, the limits and the pairs do.
    pub fn keep_wanted(&self, wanted: &mut [R], near: R, with_others: bool) {
        let mut at = 0;
        for (aim, _) in self.holding(near).filter(|(aim, _)| with_others || aim.joins_two()) {
            wanted[at..aim.all_rows().start].fill(R::ZERO);
            at = aim.all_rows().end;
        }
        let of_goals = self.of_goals();
        wanted[at..of_goals].fill(R::ZERO);
        if !with_others {
            wanted[of_goals..].fill(R::ZERO);
        }
    }

    /// Puts each limit in force that's broken and isn't, if there's room for it, and lists them in `new`.
    pub fn take_up_broken_limits(&mut self, new: &mut Vec<u16>) {
        new.clear();
        for at in 0..self.list.len() {
            let row = &mut self.list[at];
            if row.why != Why::Limit || row.on || row.waits || !row.can_change() || row.error >= R::ZERO {
                continue;
            }
            row.on = true;
            if self.numbers() > self.most[1] {
                self.list[at].on = false;
            } else {
                new.push(at as u16);
            }
        }
    }

    /// The rows of the facing that `row` is one of, and whose joints its two ends hang from.
    #[cfg(test)]
    pub fn facing_of(&self, row: usize) -> Option<(Range<usize>, [Option<On>; 2])> {
        let aim = self.aims.iter().find(|aim| aim.rows.contains(&row))?;
        let facing = aim.rows.start + aim.place_rows()..aim.rows.end;
        facing.contains(&row).then(|| (facing, aim.movers()))
    }

    /// Lists every row as `figures` stand, with the last step's pulls and how soft each is. `free` becomes what a pull
    /// at each segment meets. Gives how many there was no room for.
    pub fn write(
        &mut self,
        figures: &[Figure<R>],
        limits: &mut [Limits<R>],
        pairs: &mut Pairs<R>,
        free: &mut [[Spread<R>; SEGMENTS]],
    ) -> usize {
        let of_goals = self.of_goals();
        self.list.truncate(of_goals);
        self.apart = of_goals..of_goals;
        self.limits = std::array::from_fn(|_| of_goals..of_goals);
        for aim in self.aims.iter().filter(|aim| !aim.rows.is_empty()) {
            aim.write(figures, &mut self.list);
        }
        pairs.begin(figures);
        let mut left_out = 0;
        for (m, figure) in figures.iter().enumerate() {
            self.limits[m] = self.list.len()..self.list.len();
            let mut add = |rows: &mut Self, row: Row<R>| left_out += usize::from(rows.add(row, Some(m)));
            let held = self.held[m];
            let pelvis = |force, torque| {
                let wrench = Wrench { force, torque };
                Push::Ends([Some(End { on: On::new(m, 0), wrench, from: None }), None])
            };
            if figure.root_moves() {
                let moved = figure.root_moved();
                let far = moved.length();
                if far > R::of(ROOT_REACH * ROOT_NEAR) {
                    let back = pelvis(moved.times(-R::ONE / far), Vector::default());
                    add(self, Row::limit(back, Unit::Metres, R::of(ROOT_REACH) - far, held[0][0]));
                }
            }
            if figure.turning & 1 != 0 {
                let (lean, axis) = figure.lean();
                if lean > R::of(ROOT_LEAN * ROOT_NEAR) {
                    let back = pelvis(Vector::default(), -axis);
                    add(self, Row::limit(back, Unit::Radians, R::of(ROOT_LEAN) - lean, held[0][1]));
                }
            }
            limits[m].rows(figure, |limit| {
                let LimitRow { segment, side, room, parts } = limit;
                let push = Push::Joints { on: On::new(m, segment), side: side as u8, parts };
                let row = Row::limit(push, Unit::Radians, room, held[segment][side]);
                add(self, row);
            });
            pairs.near(Some(m), figures, |near| {
                let push = self.last_push(&near);
                add(self, Row::pair(&near, figures, push));
                for roll in near.rolls.iter().flatten().filter(|_| push > R::ZERO) {
                    add(self, Row::roll(&near, roll, figures, push));
                }
            });
        }
        self.apart = self.list.len()..self.list.len();
        pairs.near(None, figures, |near| {
            let push = self.last_push(&near);
            left_out += usize::from(self.add(Row::pair(&near, figures, push), None));
            for roll in near.rolls.iter().flatten().filter(|_| push > R::ZERO) {
                left_out += usize::from(self.add(Row::roll(&near, roll, figures, push), None));
            }
        });
        self.carry(of_goals);
        for (m, figure) in figures.iter().enumerate() {
            spread(figure, &figure.eases, self.carrying[m] | 1, &mut free[m]);
        }
        for aim in self.aims.iter_mut().filter(|aim| !aim.rows.is_empty()) {
            aim.soften(free, &mut self.list);
        }
        self.soften(of_goals, figures, free);
        left_out
    }

    /// Whether two have a row that a step heeds: that of an end which the step would take past the other, or any.
    pub fn has(&self, two: [Name; 2], at: u8) -> bool {
        self.list.iter().any(|row| !row.waits && row.is_of(two, at))
    }

    /// Adds the pairs that a step would take through each other, in force: `spreads` is what the pulls of that step meet,
    /// by `eases`. With no room, limits and pairs that aren't in force make way, those with the most room first.
    pub fn add_crossed(
        &mut self,
        figures: &[Figure<R>],
        eases: &[Eases<R>],
        pairs: &Pairs<R>,
        spreads: &mut [[Spread<R>; SEGMENTS]],
    ) -> Crossed {
        let mut crossed = Crossed { left_out: 0, moved_up: false, members: pairs.who_crossed() };
        let mut added = 0;
        for near in pairs.crossed(figures) {
            // One that waited has waited long enough.
            if let Some(row) = self.list.iter_mut().find(|row| row.waits && row.is_of(near.pair, near.place))
            {
                (row.on, row.waits) = (row.can_change(), false);
                continue;
            }
            if self.list.len() == self.most[0] {
                let gone = self.push_out(|row| !row.on || row.why == Why::Roll);
                crossed.moved_up |= gone.is_some();
                crossed.left_out += usize::from(gone != Some(Why::Roll));
                if gone.is_none() {
                    continue;
                }
            }
            self.list.push(Row { on: true, ..Row::pair(&near, figures, R::ZERO) });
            self.apart.end += 1;
            added += 1;
        }
        let listed = self.list.len() - added;
        let carried = self.carrying;
        self.carry(listed);
        for (m, figure) in figures.iter().enumerate() {
            spread_below(figure, &eases[m], self.carrying[m] & !carried[m], &mut spreads[m]);
        }
        self.soften(listed, figures, spreads);
        crossed
    }

    /// Adds a row of `member`'s, or of two. With no room, the one with the most room left goes without. Gives whether that
    /// was a limit or a pair.
    fn add(&mut self, row: Row<R>, member: Option<usize>) -> bool {
        let mut left_out = None;
        if self.list.len() == self.most[0] {
            left_out = self.push_out(|other| other.room() > row.room());
            if left_out.is_none() {
                return row.why != Why::Roll;
            }
        }
        self.list.push(row);
        let range = member.map_or(&mut self.apart, |m| &mut self.limits[m]);
        range.end += 1;
        left_out.is_some_and(|why| why != Why::Roll)
    }

    /// Takes the limit or pair with the most room left off the list, of those that `may` go. Gives what it was, if there's one.
    fn push_out(&mut self, may: impl Fn(&Row<R>) -> bool) -> Option<Why> {
        let others = self.list.iter().enumerate().skip(self.of_goals()).filter(|(_, row)| may(row));
        let (at, _) = farthest(others.map(|(at, row)| (at, row.room())))?;
        for range in self.limits.iter_mut().chain([&mut self.apart]) {
            range.start -= usize::from(range.start > at);
            range.end -= usize::from(range.end > at);
        }
        Some(self.list.remove(at).why)
    }

    /// Notes which segments carry the rows from `first` on, besides those before them.
    fn carry(&mut self, first: usize) {
        if first == self.of_goals() {
            self.carrying = self.asked;
        }
        for row in &self.list[first..] {
            if let Push::Ends(ends) = &row.push {
                for end in ends.iter().flatten() {
                    self.carrying[end.on.member()] |= PATH[end.on.segment()];
                }
            }
        }
    }

    /// Sets how soft the rows from `first` on are, by what their pushes meet: limits and pairs.
    fn soften(&mut self, first: usize, figures: &[Figure<R>], free: &[[Spread<R>; SEGMENTS]]) {
        for row in &mut self.list[first..] {
            if row.why == Why::Roll {
                row.on &= row.can_change();
                continue;
            }
            row.softness = match &row.push {
                Push::Joints { on, parts, .. } => {
                    let eases = &figures[on.member()].eases;
                    let give = parts.iter().flatten().fold(R::ZERO, |give, part| {
                        give + eases.turns[part.segment()] * part.slope.squared()
                    });
                    give * row.softness
                }
                Push::Ends(_) => {
                    let [give, alone] = row.push.give(free);
                    if give > alone * R::of(LEAST_GIVE) {
                        // The matrix knows an end's own move to this much. Any firmer, and rounding would have its say.
                        (give * row.softness).max(alone * R::of(KEEP_SOFTNESS))
                    } else {
                        R::ZERO
                    }
                }
            };
            row.on &= row.can_change();
        }
    }

    /// Whether every row is met.
    pub fn met(&self) -> bool {
        self.list.iter().filter(|row| row.can_change() && !matches!(row.why, Why::Round | Why::Roll)).all(
            |row| {
                let most = match row.unit {
                    Unit::Metres => SETTLED_GAP,
                    Unit::Radians => SETTLED_TURN,
                };
                row.left() < R::of(most)
            },
        )
    }

    /// Keeps what each limit and pair pulled with: the next list has others.
    pub fn keep_pulls(&mut self) {
        for (m, held) in self.held.iter_mut().enumerate() {
            *held = [[R::ZERO; SIDES]; SEGMENTS];
            for row in &self.list[self.limits[m].clone()] {
                match row.push {
                    Push::Joints { on, side, .. } => held[on.segment()][usize::from(side)] = row.pull,
                    Push::Ends(_) if row.why == Why::Limit => {
                        held[0][usize::from(row.unit == Unit::Radians)] = row.pull;
                    }
                    Push::Ends(_) => {}
                }
            }
        }
        self.pushed.clear();
        for row in self.list.iter().filter(|row| row.pull > R::ZERO) {
            if let Why::Pair { pair, place } = row.why {
                self.pushed.push((order(pair, place), row.pull));
            }
        }
        // They come in that order but for the last few, which a step would have crossed.
        self.pushed.sort_unstable_by_key(|&(order, _)| order);
    }

    /// The sides on which each of a member's joints pressed against its limit in the last step, a bit each.
    pub fn pressed(&self, member: usize) -> [u8; SEGMENTS] {
        self.held[member].map(|sides| {
            (0..SIDES).filter(|&side| sides[side] > R::ZERO).fold(0, |bits, side| bits | 1 << side)
        })
    }

    /// The pairs that pushed in the last step, at which place and how hard.
    pub fn pushed(&self) -> impl Iterator<Item = ([Name; 2], u8, R)> + '_ {
        self.pushed.iter().map(|&(order, pull)| {
            let [_, a, b, place] = order.to_be_bytes();
            ([a, b], place, pull)
        })
    }

    /// Goes on from what an earlier solve ended with: `pressed` is what [`Self::pressed`] gave for each member.
    pub fn go_on(
        &mut self,
        pressed: impl Iterator<Item = (usize, [u8; SEGMENTS])>,
        pushed: impl Iterator<Item = ([Name; 2], u8, R)>,
    ) {
        for (member, joints) in pressed {
            // Whether it presses is all that anybody asks of it before it's worked out again.
            self.held[member] = joints
                .map(|bits| std::array::from_fn(|side| if bits >> side & 1 != 0 { R::ONE } else { R::ZERO }));
        }
        // They may be from a larger room.
        let pushed = pushed.take(self.most[0]);
        self.pushed.extend(pushed.map(|(pair, place, pull)| (order(pair, place), pull)));
        self.pushed.sort_unstable_by_key(|&(order, _)| order);
    }

    /// What a pair pushed with there in the last step.
    fn last_push(&self, near: &Near<R>) -> R {
        let found = self.pushed.binary_search_by_key(&order(near.pair, near.place), |&(order, _)| order);
        found.map_or(R::ZERO, |at| self.pushed[at].1)
    }

    /// The rows of one member's leg that are folded into it, by their places: its goals', as long as they're always in force.
    pub fn in_leg(&self, member: usize, leg: usize) -> impl Iterator<Item = usize> + '_ {
        self.own[member].clone().filter(move |&row| self.list[row].folds() == Some(leg as u8))
    }

    /// The rest, in the order they are solved in: by member, and those between two last.
    pub fn rest(&self) -> impl Iterator<Item = usize> + '_ {
        let members = (0..self.held.len()).flat_map(|m| self.of_member(m));
        let members = members.filter(|&row| self.list[row].folds().is_none());
        members.chain(self.shared.clone()).chain(self.apart.clone())
    }

    fn of_member(&self, member: usize) -> impl Iterator<Item = usize> + use<R> {
        self.own[member].clone().chain(self.limits[member].clone())
    }
}

#[cfg(test)]
mod tests {
    use std::f32::consts::PI;

    use sapphire_body::SegmentId;

    use super::*;
    use crate::common::{Dice, Left, Right, Scene, heap};
    use crate::report::Room;
    use crate::solve::Work;
    use crate::tuning::ARM_GIVES;

    /// A hand holds as firmly as its kind says, however easily its arm gives: what the arm gives more is taken out once.
    #[test]
    fn an_easy_arm_holds_no_softer() {
        let mut scene = Scene::standing(&[(0.0, 0.0, 0.0), (0.0, 0.6, PI)]);
        let hand = scene.grip((0, "palm", Right), (1, "shoulder", Left));
        scene.problem(1, |problem| {
            let figures: Vec<Figure<f64>> = (problem.members.iter())
                .map(|member| Figure::new(member, member.target.try_into().expect("a frame a segment")))
                .collect();
            let softness = Aim::new(hand, &problem.goals[hand], &figures).hold.softness;
            let of_its_kind = hold(problem.goals[hand].kind).softness;
            assert!((softness * ARM_GIVES / of_its_kind - 1.0).abs() < 1e-5, "{softness}");
        });
    }

    /// Broken limits are taken up while there's room, also behind one that had none, and never beyond it.
    #[test]
    fn broken_limits_are_taken_up_as_far_as_they_fit() {
        let scene = heap(&mut Dice(4), 3, 0.5, 0.1);
        let mut work = Work::<f64>::new(Room::EIGHT);
        scene.problem(1, |problem| work.solve(problem)).expect("it's solved");
        let rows = &mut work.rows;
        let put_off = |rows: &mut Rows<f64>| {
            for row in &mut rows.list {
                (row.on, row.waits) = (row.why != Why::Limit && row.can_change(), false);
                if row.why == Why::Limit {
                    row.error = -0.1;
                }
            }
        };
        let (mut new, mut left_out) = (Vec::new(), 0);
        put_off(rows);
        let bare = rows.numbers();
        rows.take_up_broken_limits(&mut new);
        let (all, whole) = (new.len(), rows.numbers());
        for room in bare..whole {
            rows.most[1] = room;
            put_off(rows);
            rows.take_up_broken_limits(&mut new);
            assert!(rows.numbers() <= room, "{} numbers in a room of {room}", rows.numbers());
            left_out += all - new.len();
            for at in 0..rows.list.len() {
                if rows.list[at].why == Why::Limit && !rows.list[at].on && rows.list[at].can_change() {
                    rows.list[at].on = true;
                    assert!(rows.numbers() > room, "row {at} would have had room in {room}");
                    rows.list[at].on = false;
                }
            }
        }
        assert!(all > 5 && left_out > 100, "of {all} limits {left_out} were left out in all");
    }

    #[test]
    fn a_leg_is_its_thigh_shin_and_foot() {
        for &id in SegmentId::ALL {
            let leg = match id {
                SegmentId::LeftThigh | SegmentId::LeftShin | SegmentId::LeftFoot => Some(0),
                SegmentId::RightThigh | SegmentId::RightShin | SegmentId::RightFoot => Some(1),
                _ => None,
            };
            assert_eq!(leg_of(id.index()), leg, "{id:?}");
        }
    }
}
