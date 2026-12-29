//! Which part of a body an anchor moves. A hand's palm, back and fingertips are three anchors and one hand, and
//! a contact by any of them occupies that hand.

use thiserror::Error;

use crate::keys::{AnchorId, MemberKey};

/// The part of a body that a contact moves, named by the anchor that stands for it. Only an [`EffectorMap`]
/// gives one out, so nothing at run time can make up a hand the body doesn't have.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct EffectorSlot(AnchorId);

impl EffectorSlot {
    /// The anchor that stands for the part.
    #[must_use]
    pub const fn anchor(self) -> AnchorId {
        self.0
    }
}

/// One member's hand, foot or other part: what a grip or a support occupies until it has let go.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Effector {
    pub member: MemberKey,
    pub slot: EffectorSlot,
}

/// Which part each of a body's anchors belongs to. It's the body profile's, so it's made once per body and
/// revision, and a group takes a copy with the member.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EffectorMap([Option<EffectorSlot>; AnchorId::LIMIT]);

/// The standard anchors that share a part, the one that stands for it first. The numbers are the body profile's:
/// its anchors in order through head, neck, torso, pelvis, arms and legs, left before right (M7 D1, section 2.1).
const SHARED: [[u8; 3]; 4] = [
    // Palm, back of the hand, fingertips.
    [38, 40, 42],
    [39, 41, 43],
    // Heel, ball, instep.
    [58, 60, 62],
    [59, 61, 63],
];

impl EffectorMap {
    /// The standard body's parts, with `groups` on top: pairs of an anchor and the anchor that stands for it.
    /// A body's own anchors (72 and up) belong to no part until a pair names one, which may be the anchor
    /// itself. A standard anchor stands for itself unless a pair says otherwise, except on a hand or a foot,
    /// whose anchors are fixed. The pairs' order doesn't matter.
    pub fn new(groups: &[(AnchorId, AnchorId)]) -> Result<Self, EffectorMapError> {
        let mut map = [None; AnchorId::LIMIT];
        let mut fixed = [false; AnchorId::LIMIT];
        let mut named = [false; AnchorId::LIMIT];
        for (number, slot) in (0..AnchorId::FIRST_CUSTOM).zip(&mut map) {
            *slot = AnchorId::new(number).map(EffectorSlot);
        }
        for part in SHARED {
            for anchor in part {
                map[usize::from(anchor)] = AnchorId::new(part[0]).map(EffectorSlot);
                fixed[usize::from(anchor)] = true;
            }
        }
        for &(anchor, stands_for) in groups {
            if fixed[anchor.index()] {
                return Err(EffectorMapError::Fixed(anchor));
            }
            if std::mem::replace(&mut named[anchor.index()], true) {
                return Err(EffectorMapError::Repeated(anchor));
            }
            map[anchor.index()] = Some(EffectorSlot(stands_for));
        }
        for &(anchor, stands_for) in groups {
            // One that stands for others stands for itself, so there are no chains and no cycles.
            if map[stands_for.index()] != Some(EffectorSlot(stands_for)) {
                return Err(EffectorMapError::NotAPart { anchor, stands_for });
            }
        }
        Ok(Self(map))
    }

    /// The part an anchor moves, or none for one of the body's own that the map wasn't told of.
    #[must_use]
    pub fn slot(&self, anchor: AnchorId) -> Option<EffectorSlot> {
        self.0[anchor.index()]
    }
}

/// Why a body's anchors don't divide into parts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Error)]
pub enum EffectorMapError {
    #[error("anchor {} belongs to a hand or a foot, which no body regroups", .0.number())]
    Fixed(AnchorId),
    #[error("anchor {} is given a part twice", .0.number())]
    Repeated(AnchorId),
    #[error("anchor {} is given to anchor {}, which doesn't stand for a part", anchor.number(), stands_for.number())]
    NotAPart { anchor: AnchorId, stands_for: AnchorId },
}

#[cfg(test)]
mod tests {
    use super::*;

    fn anchor(number: u8) -> AnchorId {
        AnchorId::new(number).expect("an anchor")
    }

    fn part(map: &EffectorMap, number: u8) -> Option<u8> {
        map.slot(anchor(number)).map(|slot| slot.anchor().number())
    }

    #[test]
    fn a_standard_body_has_two_hands_two_feet_and_the_rest_alone() {
        let map = EffectorMap::new(&[]).expect("the standard body");
        for (stands_for, others) in [(38, [40, 42]), (39, [41, 43]), (58, [60, 62]), (59, [61, 63])] {
            assert_eq!(part(&map, stands_for), Some(stands_for));
            assert_eq!(others.map(|other| part(&map, other)), [Some(stands_for); 2]);
        }
        let alone = (0..=66).filter(|number| part(&map, *number) == Some(*number)).count();
        assert_eq!(alone, 67 - 8);
        assert!((72..=103).all(|number| part(&map, number).is_none()));
    }

    #[test]
    fn a_body_names_parts_for_its_own_anchors() {
        // A tail's tip and middle, a ring on the left hand, and the knees grouped with the shins.
        let pairs = [(80, 80), (81, 80), (90, 38), (52, 54)].map(|(a, b)| (anchor(a), anchor(b)));
        let map = EffectorMap::new(&pairs).expect("parts");
        assert_eq!(
            [80, 81, 90, 52, 82].map(|a| part(&map, a)),
            [Some(80), Some(80), Some(38), Some(54), None]
        );
        let mut turned = pairs;
        turned.reverse();
        assert_eq!(EffectorMap::new(&turned).as_ref(), Ok(&map));
    }

    #[test]
    fn what_makes_no_part_is_refused() {
        let refused = |pairs: &[(u8, u8)]| {
            let pairs: Vec<_> = pairs.iter().map(|&(a, b)| (anchor(a), anchor(b))).collect();
            EffectorMap::new(&pairs).expect_err("refused")
        };
        assert_eq!(
            refused(&[(40, 39)]),
            EffectorMapError::Fixed(anchor(40)),
            "a hand's back on the other hand"
        );
        assert_eq!(refused(&[(80, 38), (80, 39)]), EffectorMapError::Repeated(anchor(80)));
        let not_a_part = |a, b| EffectorMapError::NotAPart { anchor: anchor(a), stands_for: anchor(b) };
        assert_eq!(refused(&[(80, 81)]), not_a_part(80, 81), "a part no pair names");
        assert_eq!(refused(&[(80, 81), (81, 80)]), not_a_part(80, 81), "a cycle");
        assert_eq!(refused(&[(80, 42)]), not_a_part(80, 42), "fingertips stand for nothing");
    }
}
