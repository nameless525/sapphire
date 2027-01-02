//! A contact between two people as their bodies have it: a joint that keeps a hand on what it's on, and lets it turn there a
//! little. Through it whoever holds somebody gives way as they do, and comes back with them.

use sapphire_body::SegmentId;
use sapphire_contact::{ContactKey, ContactSet, MemberKey};
use sapphire_math::Vec3;
use sapphire_math::det::{quat_conjugate, quat_mul, quat_rotate};
use sapphire_physics::dynamics::{Joint, JointLimit, PartState};

use crate::person::{LEFT, NONE_LEFT, Person};
use crate::person_of;
use crate::press::Pairs;
use crate::rig::{PARTS, SEGMENTS};

/// How many contacts between people a [`Response`](crate::Response) minds at once: as many as a group has grips.
pub const MAX_TIES: usize = ContactSet::MAX_GRIPS;

/// For so many ticks the pose may have a hand farther off than it holds, by over this many times that. One that sways about the
/// edge would be let go and held again by turns.
const PATIENCE: u32 = 2;
const PLAY: f32 = 1.5;
/// Over this many times that is no swaying: one of the two was put elsewhere, and a joint would tear them together.
const GONE: f32 = 3.0;

/// How far a hand turns on what it's on against how the pose has it, in radians: 10°. Nothing else keeps its fingers out of
/// that, as the two don't meet.
///
/// It stays the same from a blow until all are home, and a palm on a shoulder or a breastbone is the last to be. In 4 of 72
/// shipped cases its turn is back 1 to 6 ticks after the 24 and 30 that a light and a medium blow may take. Letting this shrink
/// as the recoil ages was tried. By 8% a tick from the blow on, all 72 are in time. But hands open by up to 0.4 mm more, the joint
/// catches some with nearly twice the jolt, and made-up people slip by up to 4.7 mm more. By 0.35° a tick from the fifth on, no
/// shipped hold is any worse, but three of the four stay late, and in a crowd of made-up people a hand slips by 1 mm more.
const TURNS: f32 = 0.175;

/// A contact between two people, or between two parts of one.
#[derive(Clone, Copy, Debug)]
pub struct Tie {
    pub key: ContactKey,
    /// What's held and then what holds it: whose it is, which segment, and where on that, in its frame.
    pub ends: [(MemberKey, SegmentId, Vec3); 2],
    /// How far apart the pose may have the two, in metres, and still the one holds the other.
    pub tolerance: f32,
    /// Whether it's at its full weight. Before and after that nothing keeps the two together, but whoever has the one gives way
    /// with whoever has the other.
    pub is_firm: bool,
}

#[derive(Clone, Copy, Debug)]
struct End {
    /// The place in the figure of the part that has it.
    part: usize,
    /// Where it is on that, in its space.
    point: Vec3,
}

/// One that holds.
#[derive(Clone, Copy, Debug)]
struct Grip {
    key: ContactKey,
    /// As in [`Tie::ends`].
    ends: [End; 2],
    tolerance: f32,
    /// How far the hand was from where the pose has it as it took hold, in the space of what's held, and what's left of that.
    slip: Vec3,
    /// For how many ticks the pose has had it too far off.
    apart: u32,
}

/// Where `ends` have the hand, in the space of what's held, with the two parts at `held` and `hand`.
fn on_held(ends: &[End; 2], [held, hand]: [&PartState; 2]) -> Vec3 {
    let at = hand.position + quat_rotate(hand.rotation, ends[1].point);
    quat_rotate(quat_conjugate(held.rotation), at - held.position)
}

/// How far the hand is from its place.
fn gap(ends: &[End; 2], states: [&PartState; 2]) -> f32 {
    on_held(ends, states).distance(ends[0].point)
}

/// The upper arm, the forearm and the hand of which a forearm or a hand is one.
const fn arm_of(segment: SegmentId) -> Option<[SegmentId; 3]> {
    use SegmentId::*;
    match segment {
        LeftForearm | LeftHand => Some([LeftUpperArm, LeftForearm, LeftHand]),
        RightForearm | RightHand => Some([RightUpperArm, RightForearm, RightHand]),
        _ => None,
    }
}

/// Where the pose has a part as the tick begins, and where as it ends.
fn way(people: &[Option<Person>], part: usize) -> Option<[&PartState; 2]> {
    Some(people[part / PARTS].as_ref()?.way(part % PARTS))
}

impl Tie {
    /// Its ends on the bodies of the two, if both have some. None on two places of one part, which stay together anyway.
    fn on(&self, people: &[Option<Person>]) -> Option<[End; 2]> {
        let end = |(key, segment, point): (MemberKey, SegmentId, Vec3)| {
            let place = person_of(people, key)?;
            let person = people[place].as_ref().filter(|person| person.has_bodies())?;
            let (part, point) = person.on_part(segment, point)?;
            Some(End { part: place * PARTS + part, point })
        };
        let [held, hand] = self.ends.map(end);
        let ends = [held?, hand?];
        (ends[0].part != ends[1].part).then_some(ends)
    }
}

impl Grip {
    /// It takes hold, if the hand is near enough to its place between the bodies, and in the pose as the tick begins and as it ends.
    fn new(tie: &Tie, people: &[Option<Person>], states: &[PartState]) -> Option<Self> {
        let ends = tie.on(people)?;
        let [held, hand] = ends.map(|end| way(people, end.part));
        let [[held, held_to], [hand, hand_to]] = [held?, hand?];
        let (from, to) = ([held, hand], [held_to, hand_to]);
        let states = ends.map(|end| &states[end.part]);
        let is_near = [from, to, states].iter().all(|two| gap(&ends, *two) <= tie.tolerance);
        let slip = on_held(&ends, states) - on_held(&ends, from);
        is_near.then_some(Self { key: tie.key, ends, tolerance: tie.tolerance, slip, apart: 0 })
    }

    /// It holds for another tick, unless the pose has had the two too far apart for too long.
    fn goes_on(mut self, tie: &Tie, people: &[Option<Person>]) -> Option<Self> {
        self.ends = tie.on(people)?;
        self.tolerance = tie.tolerance;
        let [held, hand] = self.ends.map(|end| way(people, end.part));
        let gap = gap(&self.ends, [held?[1], hand?[1]]);
        self.apart = if gap > PLAY * self.tolerance { self.apart + 1 } else { 0 };
        let is_stopped = |end: End| people[end.part / PARTS].as_ref().is_some_and(|person| person.is_stopped);
        if !self.ends.into_iter().any(is_stopped) {
            self.slip = if self.slip.length() < NONE_LEFT { Vec3::ZERO } else { self.slip * LEFT };
        }
        (self.apart <= PATIENCE && gap <= GONE * self.tolerance).then_some(self)
    }

    /// Its joint in this tick: where the pose has the hand as that ends, and turned as it has it, so nothing tugs at what the pose
    /// has open. But no farther from the contact's own place than the hand holds, so past that it pulls.
    fn joint(&self, people: &[Option<Person>]) -> Option<Joint> {
        let [held, hand] = self.ends;
        let to = [way(people, held.part)?[1], way(people, hand.part)?[1]];
        let off = (on_held(&self.ends, to) - held.point).clamp_length_max(self.tolerance);
        // How the hand is turned, in the space of what's held.
        let turn = quat_mul(quat_conjugate(to[0].rotation), to[1].rotation);
        Some(Joint {
            parent: held.part,
            child: hand.part,
            anchor: [held.point + off + self.slip, hand.point],
            axis: [quat_rotate(turn, Vec3::Y), Vec3::Y],
            reference: [quat_rotate(turn, Vec3::X), Vec3::X],
            limit: JointLimit::Ball { swing: [-TURNS, TURNS, -TURNS, TURNS], twist: [-TURNS, TURNS] },
        })
    }

    /// Puts what it has in each other into `apart`: a hand and what it's on, and of a grip on an arm all of that arm with the
    /// hand that grips it and its forearm. Of two hands that hold each other the arms go on meeting.
    fn let_through(&self, tie: &Tie, apart: &mut Pairs) {
        let [held, hand] = self.ends.map(|end| end.part);
        apart.insert(held, hand);
        if let [Some(held_arm), Some([_, forearm, palm])] = tie.ends.map(|(_, segment, _)| arm_of(segment)) {
            let part = |of: usize, id| Some(of / PARTS * PARTS + SEGMENTS.iter().position(|&it| it == id)?);
            let is_hand = tie.ends[0].1.is_hand();
            let pairs = held_arm.into_iter().flat_map(|id| [(id, forearm), (id, palm)]);
            for (one, other) in pairs.filter(|(one, other)| !is_hand || one.is_hand() || other.is_hand()) {
                if let (Some(one), Some(other)) = (part(held, one), part(hand, other))
                    && one != other
                {
                    apart.insert(one, other);
                }
            }
        }
    }
}

/// All that hold, each in its place for as long as it does.
#[derive(Clone, Debug, Default)]
pub(crate) struct Grips(Box<[Option<Grip>; MAX_TIES]>);

impl Grips {
    /// The pose of the person in this place was cut. Whatever it has too far off by now is let go of at once: that's no swaying
    /// about the edge, and a joint would tear the two together from wherever they are.
    pub fn cut(&mut self, person: usize) {
        for grip in self.0.iter_mut().flatten() {
            if grip.ends.iter().any(|end| end.part / PARTS == person) {
                grip.apart = PATIENCE;
            }
        }
    }

    /// Settles which of `ties` hold in the tick that begins with everybody's parts at `states`.
    pub fn settle(
        &mut self,
        ties: &[Tie],
        people: &[Option<Person>],
        states: &[PartState],
        apart: &mut Pairs,
    ) {
        for place in self.0.iter_mut() {
            *place = place.and_then(|grip| {
                let tie = ties.iter().find(|tie| tie.is_firm && tie.key == grip.key)?;
                let grip = grip.goes_on(tie, people)?;
                // Again, since whoever has new bodies after a cut has lost what they had in others.
                grip.let_through(tie, apart);
                Some(grip)
            });
        }
        for tie in ties.iter().filter(|tie| tie.is_firm) {
            let is_there = self.0.iter().flatten().any(|grip| grip.key == tie.key);
            let Some(place) = self.0.iter_mut().find(|place| place.is_none()).filter(|_| !is_there) else {
                continue;
            };
            *place = Grip::new(tie, people, states);
            if let Some(grip) = place {
                grip.let_through(tie, apart);
            }
        }
    }

    /// Whether the part in this place of the figure holds something. Of two hands in each other both do, whichever of them the
    /// hold names first.
    pub fn holds(&self, part: usize) -> bool {
        self.0.iter().flatten().any(|grip| {
            let [held, hand] = grip.ends.map(|end| end.part);
            hand == part || held == part && SEGMENTS[part % PARTS].is_hand()
        })
    }

    /// Their joints, each in its grip's place.
    pub fn joints(&self, people: &[Option<Person>]) -> impl Iterator<Item = Option<Joint>> {
        self.0.iter().map(|grip| grip.as_ref()?.joint(people))
    }
}

#[cfg(test)]
mod tests {
    use sapphire_contact::{ContactId, GroupKey};

    use super::*;

    /// Who's named first in a handshake decides nothing. Of a hand on a chest or a wrist only the hand holds.
    #[test]
    fn both_hands_of_a_handshake_hold() {
        let place = |id| SEGMENTS.iter().position(|&it| it == id).expect("a part");
        let holding = |ends: [usize; 2]| {
            let key = ContactKey {
                group: GroupKey { run: 1, slot: 0, generation: 1 },
                contact: ContactId::new(0).expect("a number"),
                generation: 0,
            };
            let ends = ends.map(|part| End { part, point: Vec3::ZERO });
            let mut grips = Grips::default();
            grips.0[0] = Some(Grip { key, ends, tolerance: 0.02, slip: Vec3::ZERO, apart: 0 });
            (0..2 * PARTS).filter(|&part| grips.holds(part)).collect::<Vec<_>>()
        };
        let (one, other) = (place(SegmentId::LeftHand), PARTS + place(SegmentId::RightHand));
        for ends in [[one, other], [other, one]] {
            assert_eq!(holding(ends), [one, other]);
        }
        for held in [SegmentId::Chest, SegmentId::LeftForearm] {
            assert_eq!(holding([place(held), other]), [other]);
        }
    }

    /// A hand on an arm, and a hand on a trunk, of the second person on the first.
    #[test]
    fn a_hand_that_grips_an_arm_doesnt_meet_it() {
        let place = |id| SEGMENTS.iter().position(|&it| it == id).expect("a part");
        let let_through = |held: SegmentId| {
            let who = |slot| MemberKey::new(slot, 1).expect("a slot");
            let group = GroupKey { run: 1, slot: 0, generation: 1 };
            let tie = Tie {
                key: ContactKey { group, contact: ContactId::new(0).expect("a number"), generation: 0 },
                ends: [(who(0), held, Vec3::ZERO), (who(1), SegmentId::LeftHand, Vec3::ZERO)],
                tolerance: 0.02,
                is_firm: true,
            };
            let ends = [place(held), PARTS + place(SegmentId::LeftHand)];
            let ends = ends.map(|part| End { part, point: Vec3::ZERO });
            let grip = Grip { key: tie.key, ends, tolerance: 0.02, slip: Vec3::ZERO, apart: 0 };
            let mut apart = Pairs::with_room(2);
            grip.let_through(&tie, &mut apart);
            let mut pairs: Vec<_> = apart.iter().collect();
            pairs.sort_unstable();
            pairs
        };
        let grips = [SegmentId::LeftForearm, SegmentId::LeftHand].map(|id| PARTS + place(id));
        assert_eq!(let_through(SegmentId::Chest), [[place(SegmentId::Chest), grips[1]]]);
        assert_eq!(let_through(SegmentId::RightUpperArm), [[place(SegmentId::RightUpperArm), grips[1]]]);
        let arm = [SegmentId::RightUpperArm, SegmentId::RightForearm, SegmentId::RightHand].map(place);
        let mut all: Vec<_> = arm.iter().flat_map(|&held| grips.map(|grips| [held, grips])).collect();
        all.sort_unstable();
        assert_eq!(let_through(SegmentId::RightForearm), all);
        // The arms of two hands that hold each other meet.
        all.retain(|&[held, grips]| held == arm[2] || grips == PARTS + place(SegmentId::LeftHand));
        assert_eq!(let_through(SegmentId::RightHand), all);
    }
}
