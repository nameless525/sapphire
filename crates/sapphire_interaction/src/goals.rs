//! From contacts and feet to what the solver is asked. Nothing else in the crate names an anchor of a body.

use sapphire_body::{AnchorId, Body, EffectorId, Frame, SegmentId};
use sapphire_contact::{
    ContactEnd, ContactFlags, ContactKey, ContactKind, ContactLoad, ContactSpec, Endpoint, MemberKey, Row,
};
use sapphire_contact_solver::{Goal, Place, Site};
use sapphire_math::Vec3;
use sapphire_math::det::{quat_conjugate, quat_rotate};

use crate::approach::{Approaches, out_of};
use crate::leave::Pose;

/// What the feet stand by: the left heel and ball, then the right.
const SOLES: [AnchorId; 4] = [standard(58), standard(60), standard(59), standard(61)];
/// The feet, which their heels stand for.
const FEET: [EffectorId; 2] = [foot(SOLES[0]), foot(SOLES[2])];

const fn standard(number: u8) -> AnchorId {
    AnchorId::new(number).expect("a standard anchor")
}

const fn foot(heel: AnchorId) -> EffectorId {
    EffectorId::standard(heel).expect("a standard anchor")
}

/// Somebody in the solve.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Figure<'a> {
    pub key: MemberKey,
    pub body: &'a Body,
    /// Where each segment is in the group's frame, as the solve's target has them.
    pub segments: &'a Pose,
    /// How much each of [`SOLES`] stands.
    pub stands: [f32; 4],
    /// Which of the solve's members it is.
    pub lane: u8,
}

/// Everybody in the solve, by their place in the group.
pub(crate) type Figures<'a> = [Option<Figure<'a>>; MemberKey::SLOTS];

fn figure<'a, 'b>(figures: &'b Figures<'a>, member: MemberKey) -> Option<&'b Figure<'a>> {
    figures[member.slot()].as_ref().filter(|figure| figure.key == member)
}

/// An anchor on its segment.
pub(crate) fn anchored(body: &Body, anchor: AnchorId) -> Option<(SegmentId, Place)> {
    let anchor = body.anchor(anchor)?;
    let [point, normal, tangent] = [anchor.point, anchor.normal, anchor.tangent].map(Vec3::from_array);
    Some((anchor.segment, Place { point, normal, tangent }))
}

/// Where an anchor is in the group's frame.
fn whereabouts(figure: &Figure<'_>, anchor: AnchorId) -> Option<(SegmentId, Place)> {
    let (segment, place) = anchored(figure.body, anchor)?;
    let frame = figure.segments[segment.index()];
    let turned = |v| quat_rotate(frame.rotation, v);
    let place = Place {
        point: frame.point(place.point),
        normal: turned(place.normal),
        tangent: turned(place.tangent),
    };
    Some((segment, place))
}

/// Whether a contact's bodies have what it names: every anchor, and a part that moves the acting one, which is the first.
pub(crate) fn can_hold(bodies: [&Body; 2], anchors: [AnchorId; 2]) -> bool {
    let has_all = bodies.iter().zip(anchors).all(|(body, anchor)| body.anchor(anchor).is_some());
    has_all && bodies[0].effectors().part(anchors[0]).is_some()
}

/// Whether an end of the contact is on `member`.
pub(crate) fn names(spec: &ContactSpec, member: MemberKey) -> bool {
    [spec.a, spec.b].iter().any(|end| matches!(end, ContactEnd::Anchor { member: m, .. } if *m == member))
}

/// How far a solve can take somebody as a whole toward what they hold, in metres, and a little more on the whole way, so that
/// whoever sways at the edge isn't within reach and out of it by turns.
const LEAN: f32 = 0.25;
const SWAY: f32 = 0.05;

/// Whether a contact surely can't be met as the clips have everybody stand, with all arms stretched and everybody leaning.
/// Within that nobody knows without a try. False where an end is on nobody in the solve.
pub(crate) fn is_out_of_reach(spec: &ContactSpec, figures: &Figures<'_>) -> bool {
    // Where the limb begins that an end is on, and how far that can reach. A trunk reaches nowhere.
    let limb = |end: &ContactEnd| {
        let ContactEnd::Anchor { member, anchor } = *end else { return None };
        let figure = figure(figures, member)?;
        let (mut segment, place) = whereabouts(figure, anchor)?;
        let (mut from, mut length) = (place.point, 0.0);
        while let Some(parent) = segment.parent().filter(|_| is_of_a_limb(segment)) {
            let joint = figure.segments[segment.index()].translation;
            length += from.distance(joint);
            (from, segment) = (joint, parent);
        }
        Some((member, from, length))
    };
    let (Some((one, a, a_long)), Some((other, b, b_long))) = (limb(&spec.a), limb(&spec.b)) else {
        return false;
    };
    let leans = if one == other { 0.0 } else { 2.0 * LEAN };
    a.distance(b) > a_long + b_long + leans + SWAY
}

/// Whether a segment is of an arm or a leg, from the shoulder and the hip on.
const fn is_of_a_limb(segment: SegmentId) -> bool {
    use SegmentId::*;
    !matches!(segment, Pelvis | Abdomen | Chest | Neck | Head | LeftClavicle | RightClavicle)
}

/// How far the ends of a contact have to go to meet, as the clips have them: half of what's between two hands, as each
/// goes its half. 0 where an end is on nobody in the solve.
pub(crate) fn way(spec: &ContactSpec, figures: &Figures<'_>) -> f32 {
    between(spec, figures).map_or(0.0, |(way, are_hands)| if are_hands { way / 2.0 } else { way })
}

/// How far apart the ends of a contact are in the clips. 0 where an end is on nobody in the solve.
pub(crate) fn far(spec: &ContactSpec, figures: &Figures<'_>) -> f32 {
    between(spec, figures).map_or(0.0, |(way, _)| way)
}

/// How far out from its place a contact comes and goes. Two hands meet in the open, with nothing to get round, and a foot
/// goes down as its clip has it.
pub(crate) fn out(spec: &ContactSpec, figures: &Figures<'_>) -> f32 {
    let goes_round = |&(_, are_hands): &(f32, bool)| !are_hands && spec.kind != ContactKind::Support;
    between(spec, figures).filter(goes_round).map_or(0.0, |(way, _)| out_of(way))
}

/// Where the place of a contact is from the end that comes to it, as the clips have them.
pub(crate) fn apart(spec: &ContactSpec, figures: &Figures<'_>) -> Option<Vec3> {
    let [(from, _), (to, _)] = ends(spec, figures)?;
    Some(to - from)
}

/// How far the ends of a contact are from meeting, and whether both are hands.
fn between(spec: &ContactSpec, figures: &Figures<'_>) -> Option<(f32, bool)> {
    let [(from, one_is_hand), (to, other_is_hand)] = ends(spec, figures)?;
    Some((from.distance(to), one_is_hand && other_is_hand))
}

/// The end of a contact that comes, and the point it comes to, each with whether it's of a hand.
fn ends(spec: &ContactSpec, figures: &Figures<'_>) -> Option<[(Vec3, bool); 2]> {
    let end = |end: &ContactEnd| {
        let ContactEnd::Anchor { member, anchor } = *end else { return None };
        let figure = figure(figures, member)?;
        let (segment, place) = whereabouts(figure, anchor)?;
        Some((place, segment.is_hand()))
    };
    let [a, b] = in_order(spec);
    let ((a, a_is_hand), (b, b_is_hand)) = (end(&a)?, end(&b)?);
    Some([(a.point, a_is_hand), (b.point + b.normal * spec.gap, b_is_hand)])
}

/// Where the two ends of a contact are, the acting one first, and how far past its room that is from its place. How far off the
/// skin one that may slide is within its room, this doesn't say.
pub(crate) fn gap(spec: &ContactSpec, figures: &Figures<'_>) -> Option<([Vec3; 2], f32)> {
    let [acting, surface] = in_order(spec).map(|end| {
        let ContactEnd::Anchor { member, anchor } = end else { return None };
        Some(whereabouts(figure(figures, member)?, anchor)?.1)
    });
    let (acting, surface) = (acting?, surface?);
    let far = acting.point.distance(surface.point + surface.normal * spec.gap);
    Some(([acting.point, surface.point], (far - spec.slide).max(0.0)))
}

/// A contact's ends, the acting one first.
pub(crate) fn in_order(spec: &ContactSpec) -> [ContactEnd; 2] {
    if spec.effector_end == Some(Endpoint::B) { [spec.b, spec.a] } else { [spec.a, spec.b] }
}

/// A contact that the solve was asked for.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Asked {
    pub key: ContactKey,
    pub tolerance: f32,
    /// Whether it's in force at its full weight.
    pub is_full: bool,
}

/// Lists what the solve is asked. The contacts come first, each beside its entry in `asked`, and the feet after them.
///
/// A contact weighs what it does `share` of the way from the tick before, whose rows are `before`, to the last one's,
/// `rows`. Those have every contact that still weighs something: one that lets go is listed at zero before it's gone.
pub(crate) fn list(
    [before, rows]: [&[Row]; 2],
    share: f32,
    approaches: &Approaches,
    figures: &Figures<'_>,
    goals: &mut Vec<Goal>,
    asked: &mut Vec<Asked>,
) {
    goals.clear();
    asked.clear();
    // How much of each foot the contacts have.
    let mut taken = [[0.0_f32; 2]; MemberKey::SLOTS];
    for row in rows {
        let weight = weight(before, row, share);
        if let Some(effector) = row.effector() {
            for (foot, taken) in FEET.iter().zip(&mut taken[effector.member.slot()]) {
                if effector.part == *foot {
                    *taken = taken.max(weight);
                }
            }
        }
        let Some(goal) = contact(row, weight, approaches.out(row, weight), figures) else { continue };
        let spec = row.contact().spec();
        asked.push(Asked {
            key: row.key(),
            tolerance: spec.tolerance,
            is_full: goal.weight == ContactLoad::FULL,
        });
        goals.push(goal);
    }
    for figure in figures.iter().flatten() {
        stand(figure, taken[figure.key.slot()], goals);
    }
}

/// What a contact weighs `share` of the way from the tick before, whose rows are `before`, to the last one's.
fn weight(before: &[Row], row: &Row, share: f32) -> f32 {
    let former = before.iter().find(|former| row.goes_on_from(former));
    let former = former.map_or(0.0, |former| former.weight().share());
    former + (row.weight().share() - former) * share
}

/// The same of the contact that weighs most, of those on people at both ends. Whoever has just left counts until they're let go
/// of, if they left a ghost.
pub(crate) fn most_weight([before, rows]: [&[Row]; 2], share: f32) -> f32 {
    let is_on_people = |row: &&Row| {
        let spec = row.contact().spec();
        [spec.a, spec.b].iter().all(|end| matches!(end, ContactEnd::Anchor { .. }))
    };
    rows.iter().filter(is_on_people).map(|row| weight(before, row, share)).fold(0.0, f32::max)
}

/// Has contacts ask for what the `figures` have, however far from its place that is: each end stays as far from the other as it
/// is, and turned to it as it is. They weigh what they did. The soles ask for that already. What grips is asked for its place
/// alone: two hands in each other turn together, and turning them back would take both people along.
pub(crate) fn as_they_are(figures: &Figures<'_>, goals: &mut [Goal]) {
    /// From here on they're held apart along the line between them, in metres. Nearer than that the line says nothing.
    const APART: f32 = 0.01;
    let of = |lane: u8| figures.iter().flatten().find(|figure| figure.lane == lane);
    for goal in goals {
        let [
            Site::On { member: one, segment: hand, place: acting },
            Site::On { member: other, segment, place },
        ] = &mut goal.ends
        else {
            continue;
        };
        let (Some(one), Some(other)) = (of(*one), of(*other)) else { continue };
        let (hand, held) = (&one.segments[hand.index()], &other.segments[segment.index()]);
        let on = |frame: &Frame, v| quat_rotate(quat_conjugate(frame.rotation), v);
        let between = held.inverse().point(hand.point(acting.point)) - place.point;
        let far = between.length();
        if far > APART {
            let way = between / far;
            let back = on(hand, quat_rotate(held.rotation, -way));
            *place = Place { normal: way, tangent: way.any_orthonormal_vector(), ..*place };
            *acting = Place { normal: back, tangent: back.any_orthonormal_vector(), ..*acting };
            goal.gap = far;
        } else {
            let seen = |v| on(held, quat_rotate(hand.rotation, v));
            *place = Place {
                point: place.point + between,
                normal: -seen(acting.normal),
                tangent: seen(acting.tangent),
            };
            goal.gap = 0.0;
        }
        goal.slide = 0.0;
        if goal.kind == ContactKind::Grip {
            goal.flags = ContactFlags::NONE;
        }
    }
}

/// How many of a solve's rows a contact takes.
pub(crate) fn rows(spec: &ContactSpec) -> usize {
    Goal::rows(spec.kind, spec.flags, spec.slide)
}

/// One contact as a goal, so far `out` from its place. None at no weight, and where an end is on nobody in the solve.
fn contact(row: &Row, weight: f32, out: f32, figures: &Figures<'_>) -> Option<Goal> {
    let weight = ContactLoad::from_share(weight).ok().filter(|&weight| weight > ContactLoad::ZERO)?;
    let spec = row.contact().spec();
    let site = |end: ContactEnd| {
        let ContactEnd::Anchor { member, anchor } = end else { return None };
        let figure = figure(figures, member)?;
        let (segment, place) = anchored(figure.body, anchor)?;
        Some(Site::On { member: figure.lane, segment, place })
    };
    let [acting, surface] = in_order(spec);
    let key = row.key();
    Some(Goal {
        ends: [site(acting)?, site(surface)?],
        kind: spec.kind,
        flags: spec.flags,
        gap: spec.gap + out,
        slide: spec.slide,
        weight,
        key: u64::from(key.contact.number()) << 32 | u64::from(key.generation),
    })
}

/// Holds the soles that stand to where the clip has them, each by as much as it stands and as no contact has the foot.
fn stand(figure: &Figure<'_>, taken: [f32; 2], goals: &mut Vec<Goal>) {
    for (place, stands) in figure.stands.into_iter().enumerate() {
        // What isn't a share stands for none.
        let share = stands.clamp(0.0, 1.0) * (1.0 - taken[place / 2]);
        let weight = ContactLoad::from_share(share).unwrap_or(ContactLoad::ZERO);
        if weight == ContactLoad::ZERO {
            continue;
        }
        let anchor = SOLES[place];
        let (Some((segment, on_foot)), Some((_, there))) =
            (anchored(figure.body, anchor), whereabouts(figure, anchor))
        else {
            continue;
        };
        goals.push(Goal {
            ends: [
                Site::On { member: figure.lane, segment, place: on_foot },
                Site::At(Place { normal: -there.normal, ..there }),
            ],
            kind: ContactKind::Support,
            flags: ContactFlags::NONE,
            gap: 0.0,
            slide: 0.0,
            weight,
            // After every contact.
            key: 1 << 63 | (figure.key.slot() * SOLES.len() + place) as u64,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_soles_and_the_feet_are_who_their_names_say() {
        let named = |name| AnchorId::named(name).expect("a standard anchor");
        assert_eq!(SOLES, ["heel_l", "ball_l", "heel_r", "ball_r"].map(named));
        assert_eq!(FEET.map(EffectorId::anchor), ["heel_l", "heel_r"].map(named));
        for (place, sole) in SOLES.into_iter().enumerate() {
            assert_eq!(EffectorId::standard(sole), Some(FEET[place / 2]));
        }
    }
}
