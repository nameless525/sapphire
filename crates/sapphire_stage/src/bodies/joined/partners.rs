//! Who a member's hair and clothes keep out of: the bodies of everybody else in their group, as this frame draws them.
//!
//! [`SpringBones::set_others`] takes them. They're told in every frame, before the springs are asked whether they've anything
//! to do and also while those wait their turn, in the space of the root that the member is drawn at. Whoever is torn out as the
//! group is solved is told of nobody, and so is whoever is in no group at all ([`GraphDriver::body`]), since springs keep to what
//! they were told last.
//!
//! - **Of a body it's the capsules,** but for the hands: where those lie is what the hold decides, and a palm on a shoulder would
//!   throw the hair that lies there. That makes 16 each, as many as the springs take ([`PARTS`]).
//! - **Of several bodies it's those nearest to the member's head and hips,** of equals by their keys. One that was among them in
//!   the last frame stays until another is nearer by [`STAYS`], or hair would be let go and pushed out again with every breath.
//!   Which of them a tail can reach the springs find out by themselves.
//! - **The trunk has the last word,** whoever's it is: the springs take capsules by their keys, and a key begins with which part
//!   it is. It goes on with whose, by group, place and generation, so nobody is taken for who was in their place before.
//! - **One that's somewhere else at once has another key** ([`JUMPS`]), and so begins where it is. Under the same one it would
//!   sweep all the hair between there and here along with it. A member who's cut elsewhere is out of their group, so that's
//!   somebody who turns round within a frame, and everybody is on the other side of them.
//!
//! [`GraphDriver::body`]: crate::bodies::graph::GraphDriver::body
//! [`SpringBones::set_others`]: sapphire_anim::SpringBones::set_others

use std::sync::Arc;

use sapphire_anim::{MAX_OUTSIDE, Outside, SpringBones};
use sapphire_body::{Body, Frame, ProxyId, SegmentId};
use sapphire_contact::{GroupKey, MemberKey};
use sapphire_interaction::Group;
use sapphire_math::Vec3;
use sapphire_math::det::{quat_conjugate, quat_mul, quat_normalize, quat_rotate};

use super::Part;

#[cfg(test)]
mod tests;

/// The parts of a body that hair keeps out of, from the one that gives way to all others.
const PARTS: [ProxyId; MAX_OUTSIDE] = [
    ProxyId::LeftFoot,
    ProxyId::RightFoot,
    ProxyId::LeftShin,
    ProxyId::RightShin,
    ProxyId::LeftForearm,
    ProxyId::RightForearm,
    ProxyId::LeftUpperArm,
    ProxyId::RightUpperArm,
    ProxyId::LeftThigh,
    ProxyId::RightThigh,
    ProxyId::Neck,
    ProxyId::Head,
    ProxyId::Abdomen,
    ProxyId::Pelvis,
    ProxyId::LowerChest,
    ProxyId::UpperChest,
];
/// How much nearer another one has to be to take the place of one that the hair keeps out of already, in metres.
const STAYS: f32 = 0.05;
/// How far one goes between two frames at most, in metres, or it's somewhere else at once: 15 m/s at 60 frames a second. One
/// that does so in a slow frame loses nothing by it but that it comes up gently.
const JUMPS: f32 = 0.25;
/// How many bits at the end of a key count its jumps, over and over.
const COUNTS: u32 = 8;

/// A member as a frame draws them.
struct Shown {
    key: MemberKey,
    body: Arc<Body>,
    /// Where they stand in the world.
    at: Frame,
    /// Their segments, from there.
    model: [Frame; SegmentId::COUNT],
}

/// Tells the springs of each of `parts`, the members of `group`, of the others, once it's solved and everybody's joints are
/// where it has them. Allocates nothing for whoever came with room for it
/// ([`SpringBones::make_room_for_others`](sapphire_anim::SpringBones::make_room_for_others)).
pub(super) fn tell(group: &Group, parts: &mut [Part<'_>]) {
    let mut shown = [const { None }; MemberKey::SLOTS];
    for (shown, part) in shown.iter_mut().zip(&*parts) {
        *shown = part.seat.key.and_then(|key| {
            let (body, at) = part.driver.membership.stands_at(&part.root)?;
            Some(Shown { key, body: Arc::clone(body), at, model: Body::in_model(group.drawn(key)?) })
        });
    }
    for (own, part) in shown.iter().zip(parts) {
        let Some(springs) = &mut part.driver.springs else { continue };
        tell_of(group.key(), own.as_ref(), shown.iter().flatten(), springs);
    }
}

/// Tells `springs`, which are `own`'s, of everybody else of `shown`, the members of `group`, or of nobody if `own` isn't one.
fn tell_of<'a>(
    group: GroupKey,
    own: Option<&'a Shown>,
    shown: impl Iterator<Item = &'a Shown>,
    springs: &mut SpringBones,
) {
    let others = shown.filter(|one| own.is_some_and(|own| one.key != own.key));
    let nearest = Nearest::of(group, own, others, springs.others());
    springs.set_others(&nearest.others[..nearest.count]);
}

/// The nearest of everybody else's capsules, in a member's space.
struct Nearest {
    far: [f32; MAX_OUTSIDE],
    others: [Outside; MAX_OUTSIDE],
    count: usize,
}

impl Nearest {
    /// Those of `others` that are nearest to `own`, who was told of `last` in the last frame.
    fn of<'a>(
        group: GroupKey,
        own: Option<&Shown>,
        others: impl Iterator<Item = &'a Shown>,
        last: &[Outside],
    ) -> Self {
        let mut nearest =
            Self { far: [0.0; MAX_OUTSIDE], others: [Outside::default(); MAX_OUTSIDE], count: 0 };
        let Some(own) = own else { return nearest };
        let size = own.body.size();
        let middle = [SegmentId::Head, SegmentId::Pelvis].map(|id| own.model[id.index()].translation / size);
        let turn = quat_conjugate(own.at.rotation);
        for one in others {
            // From one to the other, and not by way of the world's origin, which may be a kilometre off.
            let there = Frame {
                translation: quat_rotate(turn, one.at.translation - own.at.translation),
                rotation: quat_normalize(quat_mul(turn, one.at.rotation)),
            };
            for (rank, &id) in PARTS.iter().enumerate() {
                let proxy = one.body.proxy(id);
                let segment = one.model[proxy.segment.index()];
                let end = |end: [f32; 3]| there.point(segment.point(Vec3::from_array(end))) / size;
                let mut outside = Outside {
                    key: key(rank, group, one.key),
                    ends: [end(proxy.a), end(proxy.b)],
                    radii: [proxy.radius_a / size, proxy.radius_b / size],
                };
                let before = last.iter().find(|last| last.key >> COUNTS == outside.key >> COUNTS);
                if let Some(before) = before {
                    let went = |end: usize| outside.ends[end].distance(before.ends[end]) * size;
                    let jumps = before.key.wrapping_add((went(0).max(went(1)) > JUMPS).into());
                    outside.key |= jumps & ((1 << COUNTS) - 1);
                }
                let far = middle.map(|point| outside.distance(point) * size);
                let stays = if before.is_some() { STAYS } else { 0.0 };
                nearest.offer(far[0].min(far[1]) - stays, outside);
            }
        }
        nearest
    }

    /// Puts it in its place, and whatever there's no room for any more falls off the end.
    fn offer(&mut self, far: f32, outside: Outside) {
        let goes_before =
            |at: &usize| far.total_cmp(&self.far[*at]).then(outside.key.cmp(&self.others[*at].key)).is_lt();
        let place = (0..self.count).find(goes_before).unwrap_or(self.count);
        if place == MAX_OUTSIDE {
            return;
        }
        self.count = (self.count + 1).min(MAX_OUTSIDE);
        self.far[place..self.count].rotate_right(1);
        self.others[place..self.count].rotate_right(1);
        (self.far[place], self.others[place]) = (far, outside);
    }
}

/// The key of the part `rank` of `member`, who has never jumped.
///
/// The group's run isn't in it. Another tier starts a new one, and if that falls between one hold's end and the next, two keys
/// may be the same: [`JUMPS`] tells most of those apart.
fn key(rank: usize, group: GroupKey, member: MemberKey) -> u64 {
    // Of a generation the lower part, which takes a while to come round.
    let parts = [
        (rank as u64, 4),
        (group.slot.into(), 8),
        (u64::from(group.generation), 20),
        (member.slot() as u64, 4),
        (u64::from(member.generation()), 20),
    ];
    parts.into_iter().fold(0, |key, (part, bits)| key << bits | part & ((1 << bits) - 1)) << COUNTS
}
