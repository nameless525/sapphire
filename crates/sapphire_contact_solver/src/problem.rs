//! What is asked: who may move, from where, and what should meet what.

use sapphire_body::{Body, Frame, SegmentId};
use sapphire_contact::{ContactFlags, ContactKind, ContactLoad};
use sapphire_math::Vec3;

use crate::start::Start;

/// A point with its outward normal and a direction along the surface, in metres. The two directions are unit vectors
/// at right angles.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    pub point: Vec3,
    pub normal: Vec3,
    pub tangent: Vec3,
}

/// Where an end of a [`Goal`] is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Site {
    /// On a member, in that segment's own space, as `sapphire_body::BodyAnchor` has it. A prop that a hand carries is
    /// `On` the hand.
    On { member: u8, segment: SegmentId, place: Place },
    /// On what this solve doesn't move, in the group's frame.
    At(Place),
}

/// What's asked of two ends.
///
/// A goal **pins** its first end to its second, [`Self::gap`] away along the second's normal, or lets it
/// [slide](Self::slide) about there. With
/// [`ContactFlags::ALIGN_NORMAL`] the two normals face each other as well, and with [`ContactFlags::ALIGN_FRAME`] the
/// two tangents run alongside besides, however far round that is: from a half turn off, the first end goes about its own
/// tangent. The place comes first. A facing pulls with a quarter of a grip at most, so one that the joints can't give, or
/// only by turning far from the target, stays open. By then it may have drawn the end some millimetres off its place,
/// seldom centimetres.
///
/// A [`ContactKind::KeepOut`] asks for no place. It says how near any capsule of one segment may come to any of the
/// other: [`Self::gap`] in place of what the two would keep by themselves, as far as its weight goes. Above zero they
/// stay that far apart, below it one may be that deep in the other. Its places, its flags and its room say nothing, and
/// both ends are on members. All other pairs keep out of each other without a goal ([`Problem::keep_out`]).
///
/// [`ContactFlags::REQUIRED`] and [`ContactFlags::LOAD_BEARING`] say what the caller makes of an answer. The solver
/// ignores them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Goal {
    /// `[what acts, the surface]`.
    pub ends: [Site; 2],
    /// How firmly it holds: a support before a grip before a touch.
    pub kind: ContactKind,
    pub flags: ContactFlags,
    /// How far apart the ends should be along the surface's normal, in metres. Negative presses together.
    pub gap: f32,
    /// How far the first end may slide from there over the second's surface, in metres. It's a room, not a wish: the end
    /// stays where in it the clip has it, and stops at the edge. Whoever wants it at the place pins it, as less than a
    /// millimetre and [`ContactFlags::PIN_TANGENT`] do. A place on a member lies on the segment's nearest capsule, as
    /// deep in it as it is, so that a hand which slides round a back stays on it. Any other surface is flat.
    pub slide: f32,
    /// How much it counts, as a hold ramps in and out: at half, about half the way is closed, and half the turn. Two
    /// goals that carry one foot help each other and close more, and a body that others hold back closes less. **Go through
    /// a part weight, don't stay at one:** with a facing, a goal that isn't at full weight has no cost behind it. A few
    /// have two poses at one weight, and one asked from over a metre away and far askew can circle and never settle. At
    /// [`ContactLoad::ZERO`] it asks nothing, and [`Solution::goal`](crate::Solution::goal) still says how far off it is.
    pub weight: ContactLoad,
    /// Unique in its problem. Goals are taken in the order of their keys, whatever order they come in.
    pub key: u64,
}

/// Which of a member's joints may turn, and whether its root may move.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Free(u32);

impl Free {
    /// Everything moves.
    pub const ALL: Self = Self(u32::MAX);

    /// The bit past the segments'.
    const ROOT_MOVES: u32 = 1 << SegmentId::COUNT;

    /// It, with the joint that `segment` hangs from held as the target has it. The pelvis's is the whole body's lean.
    #[must_use]
    pub const fn holding(self, segment: SegmentId) -> Self {
        Self(self.0 & !(1 << segment.index()))
    }

    /// It, with the root held at its place. It may still lean.
    #[must_use]
    pub const fn holding_root(self) -> Self {
        Self(self.0 & !Self::ROOT_MOVES)
    }

    /// Whether the joint that `segment` hangs from may turn.
    #[must_use]
    pub const fn turns(self, segment: SegmentId) -> bool {
        self.0 >> segment.index() & 1 != 0
    }

    #[must_use]
    pub const fn root_moves(self) -> bool {
        self.0 & Self::ROOT_MOVES != 0
    }
}

/// Somebody in the problem.
#[derive(Clone, Copy, Debug)]
pub struct Member<'a> {
    pub body: &'a Body,
    /// The pose to stay near, a frame a segment under its parent as [`Body::segments_from_joints`] gives it, with the
    /// pelvis's in the group's frame.
    pub target: &'a [Frame],
    pub free: Free,
    /// Whether there's a body to keep out of, where the [problem](Problem::keep_out) keeps any apart. False for somebody
    /// who's drawn elsewhere already, while a hand still lets go of where they were: then nobody keeps out of them nor they
    /// of anybody, of an obstacle or of themselves, whatever a keep-out asks. Goals pull at them as at anybody.
    pub solid: bool,
    /// Where the last solve left it, for this one to go on from. None where there was none, and where there's nothing to go
    /// on from: when it has just been moved, or its clip was cut. It's then looked for from the target.
    ///
    /// The solver can't tell a start that's out of date, but for one of another body. The group's origin may have moved
    /// since, and its axes may not have turned. A start also stays with the answer it had: where a hold can't close from
    /// there, a solve of the same problem without it may.
    pub start: Option<&'a Start>,
    /// How far the solve may take anything of it from where it begins, in metres and all its steps together. None for as
    /// far as it has to go. **For people who may not jump:** what the solve adds to the clip then changes by no more than
    /// this, on a way on which no limb goes through another, and the next one goes on from there with the [`Start`]s of this.
    /// What the clip does itself isn't counted. [`Report::held_back`](crate::Report::held_back) says who still has a way
    /// to go.
    ///
    /// Those whom contacts join go together: once one has gone as far as it may, so have the others that may go as far or
    /// less. Whoever may go farther does, so a hand can be left to follow at once where a blow throws what it holds. Where
    /// that would open a hand that holds, what closes it comes before the rest of the step. It can still come open where
    /// somebody is hemmed in and finds no way out.
    ///
    /// An arm that holds nobody, lies against an obstacle and would go over three tenths of this goes slower, if there's a
    /// [`Self::start`] and it's known how it was [`Self::drawn`]: at two to three tenths, or as fast as its clip goes (`swing`).
    pub pace: Option<f32>,
    /// The pose it was drawn in last, as [`Self::target`] has one and without what's laid over it after a solve, as a push, for
    /// what may go only so fast as it's seen to. Of it only the arms count, as the chest sees them. Without one no arm goes
    /// slower, and one that can't be read, as of somebody whose clip was bad, counts as none.
    pub drawn: Option<&'a [Frame]>,
}

/// Something in the world that bodies keep out of. Nothing pushes it.
///
/// What a contact lays on one is told as with a body: a goal whose [`Site::At`] is on its surface or within 2 cm of it
/// joins the capsule that acts with it. All of the body's others still keep out.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Obstacle {
    pub shape: Solid,
    /// Where it is in the group's frame.
    pub at: Frame,
    /// Unique in its problem, such as its collider's. Obstacles are taken in the order of their keys.
    pub key: u64,
}

/// An [`Obstacle`]'s shape, in metres, round its middle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Solid {
    /// Along its own y, `half` each way to the middles of its two ends. A ball has none.
    Capsule { half: f32, radius: f32 },
    /// Half its size along each of its own axes.
    Box { half: Vec3 },
}

/// One tick of one group, whole. Everything is in metres in a frame of the group's own, whose origin stays near its
/// members wherever they are in the world. At 256 m `f32` has hardly room left for
/// [`Report::settled`](crate::Report::settled)'s 0.05 mm, and what's farther is refused.
#[derive(Clone, Copy, Debug)]
pub struct Problem<'a> {
    pub members: &'a [Member<'a>],
    pub goals: &'a [Goal],
    pub obstacles: &'a [Obstacle],
    /// Whether bodies keep out of each other, of themselves and of obstacles, but for how deep their flesh gives. What a
    /// contact joins doesn't, as far as its weight goes: what acts, and the surface with all within 2 cm of its place. One
    /// body's own capsules may be as deep in each other as its target has them. Off only to look for a better start.
    pub keep_out: bool,
    /// The most iterations. With starts eight are enough for one or two members in a tick, and four from three members on.
    /// From the clips take eight for any number: with four, a hand that has a way to go can stop short of what it could
    /// reach. 12 do for a repair, and up to 200 for a cold start that has the time. With none everybody stays where the
    /// solve begins, and it says how far off each goal is there.
    pub iterations: u8,
}
