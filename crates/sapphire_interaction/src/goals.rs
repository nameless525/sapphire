//! From contacts and feet to what the solver is asked. Nothing else in the crate names an anchor of a body.
//!
//! **To come:** a contact's room to slide goes into its goal and into [`rows`] here. Until then each is a pin.

use sapphire_body::{AnchorId, Body, EffectorId, SegmentId};
use sapphire_contact::{
    ContactEnd, ContactFlags, ContactKey, ContactKind, ContactLoad, ContactSpec, Endpoint, MemberKey, Row,
};
use sapphire_contact_solver::{Goal, Place, Site};
use sapphire_math::Vec3;
use sapphire_math::det::quat_rotate;

use crate::approach::{Approaches, is_former, out_of};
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
fn anchored(body: &Body, anchor: AnchorId) -> Option<(SegmentId, Place)> {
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

/// Whether the bodies have what a contact names: every anchor, and a part that moves the one that acts. Whoever isn't
/// here isn't asked.
pub(crate) fn can_hold<'a>(spec: &ContactSpec, body_of: impl Fn(MemberKey) -> Option<&'a Body>) -> bool {
    let acts = |place: usize| place == 0 && spec.effector_end.is_some();
    in_order(spec).iter().enumerate().all(|(place, end)| {
        let ContactEnd::Anchor { member, anchor } = *end else { return true };
        body_of(member).is_none_or(|body| {
            body.anchor(anchor).is_some() && (!acts(place) || body.effectors().part(anchor).is_some())
        })
    })
}

/// How far the ends of a contact have to go to meet, as the clips have them: half of what's between two hands, as each
/// goes its half. 0 where an end is on nobody in the solve.
pub(crate) fn way(spec: &ContactSpec, figures: &Figures<'_>) -> f32 {
    between(spec, figures).map_or(0.0, |(way, are_hands)| if are_hands { way / 2.0 } else { way })
}

/// How far out from its place a contact comes and goes. Two hands meet in the open, with nothing to get round, and a foot goes
/// down as its clip has it.
pub(crate) fn out(spec: &ContactSpec, figures: &Figures<'_>) -> f32 {
    let goes_round = |&(_, are_hands): &(f32, bool)| !are_hands && spec.kind != ContactKind::Support;
    between(spec, figures).filter(goes_round).map_or(0.0, |(way, _)| out_of(way))
}

/// How far the ends of a contact are from meeting, and whether both are hands.
fn between(spec: &ContactSpec, figures: &Figures<'_>) -> Option<(f32, bool)> {
    let end = |end: &ContactEnd| {
        let ContactEnd::Anchor { member, anchor } = *end else { return None };
        let figure = figure(figures, member)?;
        let (segment, place) = whereabouts(figure, anchor)?;
        Some((place, segment.is_hand()))
    };
    let [a, b] = in_order(spec);
    let ((a, a_is_hand), (b, b_is_hand)) = (end(&a)?, end(&b)?);
    Some((a.point.distance(b.point + b.normal * spec.gap), a_is_hand && b_is_hand))
}

/// A contact's ends, the acting one first.
fn in_order(spec: &ContactSpec) -> [ContactEnd; 2] {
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
        let former =
            before.iter().find(|former| is_former(former, row)).map_or(0.0, |former| former.weight().share());
        let weight = former + (row.weight().share() - former) * share;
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

/// How many of a solve's rows a contact takes.
pub(crate) fn rows(spec: &ContactSpec) -> usize {
    Goal::rows(spec.kind, spec.flags, 0.0)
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
        slide: 0.0,
        weight,
        pulls: true,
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
            pulls: true,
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
