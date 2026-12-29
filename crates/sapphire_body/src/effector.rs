//! Which part of a body an anchor moves. A hand's palm, back and fingertips are three anchors and one hand, and
//! whatever takes hold by any of them occupies that hand.

use thiserror::Error;

use crate::anchor::AnchorId;

/// The part of a body that an anchor moves, named by the anchor that stands for it. Only [`Self::standard`] and an
/// [`EffectorMap`] give one out, so nothing at run time can make up a hand the body doesn't have.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct EffectorId(AnchorId);

impl EffectorId {
    /// The part a standard anchor moves: a hand by its palm for all three of its anchors, a foot by its heel for
    /// all three of its own, and any other anchor by itself. None for one of a body's own.
    #[must_use]
    pub const fn standard(anchor: AnchorId) -> Option<Self> {
        if !anchor.is_standard() {
            return None;
        }
        match hand_or_foot(anchor) {
            Some(part) => Some(Self(part)),
            None => Some(Self(anchor)),
        }
    }

    /// The anchor that stands for the part.
    #[must_use]
    pub const fn anchor(self) -> AnchorId {
        self.0
    }
}

/// The palm or the heel of the hand or foot that `anchor` is on. Its three anchors come in pairs, left before right:
/// palm, back of the hand and fingertips, or heel, ball and instep.
const fn hand_or_foot(anchor: AnchorId) -> Option<AnchorId> {
    let number = anchor.number();
    match number {
        38..=43 => AnchorId::new(38 + number % 2),
        58..=63 => AnchorId::new(58 + number % 2),
        _ => None,
    }
}

/// Which part each of a body's anchors belongs to. It's the profile's, so it's made once per body and revision, and
/// a group takes a copy with the member.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EffectorMap([Option<EffectorId>; AnchorId::LIMIT]);

impl EffectorMap {
    /// The standard body's parts, with `groups` on top: pairs of an anchor and the anchor that stands for it.
    /// A body's own anchors (72 and up) belong to no part until a pair names one, which may be the anchor
    /// itself. A standard anchor stands for itself unless a pair says otherwise, except on a hand or a foot,
    /// whose anchors are fixed. The pairs' order doesn't matter.
    pub fn new(groups: &[(AnchorId, AnchorId)]) -> Result<Self, EffectorMapError> {
        let mut map = [None; AnchorId::LIMIT];
        let mut named = [false; AnchorId::LIMIT];
        for anchor in AnchorId::standard() {
            map[anchor.index()] = EffectorId::standard(anchor);
        }
        for &(anchor, stands_for) in groups {
            if hand_or_foot(anchor).is_some() {
                return Err(EffectorMapError::Fixed(anchor));
            }
            if std::mem::replace(&mut named[anchor.index()], true) {
                return Err(EffectorMapError::Repeated(anchor));
            }
            map[anchor.index()] = Some(EffectorId(stands_for));
        }
        for &(anchor, stands_for) in groups {
            // One that stands for others stands for itself, so there are no chains and no cycles.
            if map[stands_for.index()] != Some(EffectorId(stands_for)) {
                return Err(EffectorMapError::NotAPart { anchor, stands_for });
            }
        }
        Ok(Self(map))
    }

    /// The part an anchor moves, or none for one of the body's own that the map wasn't told of.
    #[must_use]
    pub fn part(&self, anchor: AnchorId) -> Option<EffectorId> {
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
    use crate::anchor::ANCHORS;

    fn anchor(number: u8) -> AnchorId {
        AnchorId::new(number).expect("an anchor")
    }

    fn part(map: &EffectorMap, number: u8) -> Option<u8> {
        map.part(anchor(number)).map(|part| part.anchor().number())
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

    /// The numbers above are these names', so a name that moved in the list would show here.
    #[test]
    fn a_hands_and_a_foots_anchors_are_its_own_by_name() {
        let part =
            |name: &str| EffectorId::standard(AnchorId::named(name).expect(name)).map(EffectorId::anchor);
        for [stands_for, second, third] in [
            ["palm_l", "hand_back_l", "fingertips_l"],
            ["palm_r", "hand_back_r", "fingertips_r"],
            ["heel_l", "ball_l", "instep_l"],
            ["heel_r", "ball_r", "instep_r"],
        ] {
            for name in [stands_for, second, third] {
                assert_eq!(part(name), AnchorId::named(stands_for), "{name}");
            }
        }
        let grouped = |name: &&&str| part(name) != AnchorId::named(name);
        assert_eq!(ANCHORS.iter().filter(grouped).count(), 8, "every other anchor is a part by itself");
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
