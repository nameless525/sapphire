//! A contact that may slide: a room on the surface round the place it's asked at.
//!
//! It isn't a wish to be at that place. The end stays wherever over the surface its clip has it, down on the surface,
//! and stops at the edge of its room. So it takes two rows where a pinned contact takes three: one along the way out of
//! the surface, and one that pulls back at the edge.
//!
//! **On a body the surface is the touched capsule's own,** at the depth that the touched place has in it: a hand that
//! goes round a back stays on the back. Where it goes, the way out turns, and the way the skin faces turns with it.

use sapphire_contact::ContactFlags;

use crate::capsule::{CAPSULES, Capsule, Line, RIDDEN, touched};
use crate::figure::Figure;
use crate::maths::Vector;
use crate::problem::{Goal, Place, Site};
use crate::real::Real;
use crate::tuning::{LEAST_SLIDE, ROUND_ENOUGH, SEAM};

/// Whether a goal with this much room slides, or is pinned.
pub(crate) const fn may_slide(flags: ContactFlags, slide: f32) -> bool {
    slide >= LEAST_SLIDE && !flags.contains(ContactFlags::PIN_TANGENT)
}

/// How a goal's first end may slide over its second.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Slides<R> {
    /// How far from the place it's asked at, in metres.
    room: R,
    surface: Surface<R>,
}

#[derive(Clone, Copy, Debug)]
enum Surface<R> {
    /// Square to the place's normal.
    Flat,
    /// A capsule's, grown by how far off it the place is, with the capsule's own way out at the place, in the segment's
    /// space.
    Round { capsule: u8, off: R, out: Vector<R> },
}

/// Where an end that may slide is, over the surface.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Stand<R> {
    /// Out of the surface, and how far that way the end is from where it should be.
    pub out: Vector<R>,
    pub off: R,
    /// The way back to the place it's asked at, and how much of its room is left: below zero past the edge.
    pub back: Vector<R>,
    pub left: R,
    /// How far it is from that place.
    pub slid: R,
    /// The way the skin faces there, and the place's tangent carried there.
    pub face: Vector<R>,
    pub tangent: Vector<R>,
    bend: Option<Bend<R>>,
}

/// How the way the skin faces turns as the end slides on.
#[derive(Clone, Copy, Debug)]
struct Bend<R> {
    /// One over how far the end is from the capsule's middle.
    curve: R,
    /// The way along the capsule in which it's straight. None on an end's ball, and shorter than 1 near one ([`SEAM`]).
    straight: Vector<R>,
    /// What turns a change of the way out into a turn of [`Stand::face`], for the way it faces.
    carried: Vector<R>,
    /// How much the face turns for the way out's turn: one over the length of what the face is the way of.
    share: R,
}

impl<R: Real> Slides<R> {
    /// None for a goal that's pinned.
    pub fn new(goal: &Goal, figures: &[Figure<R>]) -> Option<Self> {
        if !may_slide(goal.flags, goal.slide) {
            return None;
        }
        let surface = match &goal.ends[1] {
            Site::At(_) => Surface::Flat,
            Site::On { member, segment, place } => {
                round(&figures[usize::from(*member)].capsules, segment.index(), place)
            }
        };
        Some(Self { room: R::of(goal.slide), surface })
    }

    /// Where the end `at` stands over the place `[point, normal, tangent]` of the group, which is on `figure` if it's on
    /// a body, `gap` away from it.
    pub fn stand(
        &self,
        at: Vector<R>,
        place: [Vector<R>; 3],
        gap: R,
        figure: Option<&Figure<R>>,
    ) -> Stand<R> {
        let [point, normal, tangent] = place;
        let wanted = point + normal.times(gap);
        let by = at - wanted;
        let far = by.length();
        let back = if far > R::of(NOWHERE) { by.times(-R::ONE / far) } else { tangent };
        let flat = Stand {
            out: normal,
            off: normal.dot(by),
            back,
            left: self.room - far,
            slid: far,
            face: normal,
            tangent,
            bend: None,
        };
        let (Surface::Round { capsule, off, out }, Some(figure)) = (self.surface, figure) else {
            return flat;
        };
        let c = usize::from(capsule);
        let (shape, line) = (&figure.capsules[c], Line::of(figure, c));
        let nearest = shape.nearest(&line, at);
        if nearest.far < R::of(NOWHERE) {
            return flat;
        }
        let curve = R::ONE / nearest.far;
        let way = nearest.way.times(curve);
        // The skin faces as the place does, and turns as the capsule's way out does from there.
        let mean = normal + way - figure.axes[RIDDEN[c]].out(out);
        let share = R::ONE / mean.length().max(R::of(NOWHERE));
        let face = mean.times(share);
        let both = normal + face;
        let carried = both.times(R::ONE / (R::ONE + normal.dot(face)).max(R::of(NOWHERE)));
        let on_the_side = nearest.share > R::ZERO && nearest.share < R::ONE;
        let straight = if on_the_side {
            let along = line.along - way.times(way.dot(line.along));
            let to_end = nearest.share.min(R::ONE - nearest.share) * line.along.length();
            let part = (to_end / R::of(SEAM)).min(R::ONE).sqrt();
            along.times(part / along.length().max(R::of(NOWHERE)))
        } else {
            Vector::default()
        };
        Stand {
            out: way,
            off: nearest.gap - off - gap,
            face,
            tangent: tangent - carried.times(tangent.dot(face)),
            bend: Some(Bend { curve, straight, carried, share }),
            ..flat
        }
    }
}

impl<R: Real> Stand<R> {
    /// The two ways along the surface, and how stiff each is by what the last step's pulls were: `out` along the way out,
    /// `back` along the way back.
    ///
    /// The room's edge is round and so is the surface, and a straight step along either leads off it by the pull over
    /// the radius, as a root's does along its two limits. Without this a hand at the edge of a small room goes to and
    /// fro along it for ever. Pushed out of a round surface it needs none: that way the surface falls off.
    pub fn stiffness(&self, out: R, back: R) -> [(Vector<R>, R); 2] {
        let level = self.back - self.out.times(self.back.dot(self.out));
        let level = if level.squared() > R::of(0.01) { level } else { self.tangent };
        let first = level.times(R::ONE / level.length().max(R::of(NOWHERE)));
        let second = self.out.cross(first);
        let mut ways = [(first, R::ZERO), (second, back.max(R::ZERO) / self.slid.max(R::of(NOWHERE)))];
        if let Some(Bend { curve, straight, .. }) = self.bend {
            let round = (-out).max(R::ZERO) * curve;
            let along = ways.map(|(way, _)| way.dot(straight).abs());
            for (k, (_, stiffness)) in ways.iter_mut().enumerate() {
                // Its row of (1 - straight straight') has this much in it, all together.
                *stiffness = *stiffness + round * (R::ONE - along[k] * along[k] + along[0] * along[1]);
            }
        }
        ways
    }

    /// The nearest place that would do is so far the other way: down to the surface, or back to the edge.
    pub fn way(&self) -> Vector<R> {
        let past = -self.left;
        if past > self.off.abs() { self.back.times(-past) } else { self.out.times(self.off) }
    }

    /// The push at the end that turns what it faces about `arm`: sliding on round the surface does that. None where
    /// it's flat.
    pub fn turning(&self, arm: Vector<R>) -> Option<Vector<R>> {
        let Bend { curve, straight, carried, share } = self.bend?;
        // arm · (carried × the face's change), told for the change, then for the way out's, then for the end's move.
        let turned = arm.cross(carried);
        let turned = (turned - self.face.times(turned.dot(self.face))).times(share);
        let level = turned - self.out.times(turned.dot(self.out));
        Some((level - straight.times(level.dot(straight))).times(curve))
    }
}

/// The surface at `place` of a body's segment: its nearest capsule's. A place whose normal has little to do with a
/// capsule's way out isn't on one, as on what a hand carries, and slides on its own plane.
fn round<R: Real>(capsules: &[Capsule<R>; CAPSULES], segment: usize, place: &Place) -> Surface<R> {
    match touched(capsules, segment, Vector::of(place.point)) {
        Some((c, nearest)) if nearest.far > R::of(NOWHERE) => {
            let out = nearest.way.times(R::ONE / nearest.far);
            let round = out.dot(Vector::of(place.normal)) > R::of(ROUND_ENOUGH);
            if round { Surface::Round { capsule: c as u8, off: nearest.gap, out } } else { Surface::Flat }
        }
        _ => Surface::Flat,
    }
}

/// A way shorter than this has no direction, in metres.
const NOWHERE: f32 = 1e-6;
