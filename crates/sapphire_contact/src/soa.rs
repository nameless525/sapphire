//! The buffer a group's poses are solved in: eight members side by side, so one instruction moves the same
//! segment of all eight.
//!
//! Only the layout is here. What samples clips into it and what solves on it agree on this, and neither copies
//! its poses into a layout of the other's.

use sapphire_math::{Quat, Vec3};

use crate::keys::MemberKey;

/// One number of each member, a member's in the lane of its slot. As wide and as aligned as a 256-bit register,
/// or two of 128 bits.
#[derive(Clone, Copy, Debug, PartialEq)]
#[repr(C, align(32))]
pub struct Lanes(pub [f32; MemberKey::SLOTS]);

/// One segment's place under its physical parent, for all eight members: metres, and a unit quaternion.
#[derive(Clone, Copy, Debug, PartialEq)]
#[repr(C)]
pub struct SegmentLanes {
    /// x, y, z.
    pub translation: [Lanes; 3],
    /// x, y, z, w.
    pub rotation: [Lanes; 4],
}

impl SegmentLanes {
    const REST: Self = Self {
        translation: [Lanes([0.0; MemberKey::SLOTS]); 3],
        rotation: [
            Lanes([0.0; MemberKey::SLOTS]),
            Lanes([0.0; MemberKey::SLOTS]),
            Lanes([0.0; MemberKey::SLOTS]),
            Lanes([1.0; MemberKey::SLOTS]),
        ],
    };
}

/// A segment of the solved body, by its number in the body profile: 0 (the pelvis) to 18.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SegmentId(u8);

impl SegmentId {
    /// How many segments a solved body has.
    pub const COUNT: u8 = 19;

    /// None past the last segment.
    #[must_use]
    pub const fn new(number: u8) -> Option<Self> {
        if number < Self::COUNT { Some(Self(number)) } else { None }
    }

    #[must_use]
    pub const fn number(self) -> u8 {
        self.0
    }
}

/// A group's poses, segment by segment, each for all eight members: 4,480 bytes, starting on a cache line.
/// Every lane starts at rest, so arithmetic across all eight meets no bad number in one nobody has written. One
/// whose member has left keeps its last pose until somebody writes it.
#[derive(Clone, Debug, PartialEq)]
#[repr(C, align(64))]
pub struct MemberSoA8 {
    segments: [SegmentLanes; Self::SEGMENT_SLOTS],
}

impl MemberSoA8 {
    /// Places for segments. The one after the last segment stays at rest: a member's tables step by 20.
    pub const SEGMENT_SLOTS: usize = 20;

    /// Every member at rest: no offset, no turn.
    pub const REST: Self = Self { segments: [SegmentLanes::REST; Self::SEGMENT_SLOTS] };

    /// One segment of all eight members.
    #[must_use]
    pub fn segment(&self, segment: SegmentId) -> &SegmentLanes {
        &self.segments[usize::from(segment.0)]
    }

    /// One segment of all eight members, to write whole lanes at a time.
    pub fn segment_mut(&mut self, segment: SegmentId) -> &mut SegmentLanes {
        &mut self.segments[usize::from(segment.0)]
    }

    /// One member's segment.
    #[must_use]
    pub fn get(&self, segment: SegmentId, member: MemberKey) -> (Vec3, Quat) {
        let SegmentLanes { translation, rotation } = self.segment(segment);
        let lane = member.slot();
        let [x, y, z] = translation.each_ref().map(|lanes| lanes.0[lane]);
        (Vec3::new(x, y, z), Quat::from_array(rotation.each_ref().map(|lanes| lanes.0[lane])))
    }

    /// Writes one member's segment, and no other lane.
    pub fn set(&mut self, segment: SegmentId, member: MemberKey, translation: Vec3, rotation: Quat) {
        let lanes = self.segment_mut(segment);
        for (to, from) in lanes.translation.iter_mut().zip(translation.to_array()) {
            to.0[member.slot()] = from;
        }
        for (to, from) in lanes.rotation.iter_mut().zip(rotation.to_array()) {
            to.0[member.slot()] = from;
        }
    }
}

// The layout is what its two sides agree on, so a change to it doesn't compile unnoticed.
const _: () = {
    assert!(size_of::<Lanes>() == 32 && align_of::<Lanes>() == 32);
    assert!(size_of::<SegmentLanes>() == 224 && align_of::<SegmentLanes>() == 32);
    assert!(std::mem::offset_of!(SegmentLanes, translation) == 0);
    assert!(std::mem::offset_of!(SegmentLanes, rotation) == 96);
    assert!(size_of::<MemberSoA8>() == 4480 && align_of::<MemberSoA8>() == 64);
    assert!(std::mem::offset_of!(MemberSoA8, segments) == 0);
    assert!((SegmentId::COUNT as usize) < MemberSoA8::SEGMENT_SLOTS);
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_number_has_one_place_and_only_its_own() {
        let member = |slot| MemberKey::new(slot, 1).expect("a slot");
        let segment = |number| SegmentId::new(number).expect("a segment");
        let value = |s: u8, m: u8, part: u8| f32::from(s) * 100.0 + f32::from(m) * 10.0 + f32::from(part);
        let mut buffer = MemberSoA8::REST;
        for s in 0..SegmentId::COUNT {
            for m in 0..8 {
                assert_eq!(buffer.get(segment(s), member(m)), (Vec3::ZERO, Quat::IDENTITY));
                let [x, y, z, a, b, c, d] = [0, 1, 2, 3, 4, 5, 6].map(|part| value(s, m, part));
                buffer.set(segment(s), member(m), Vec3::new(x, y, z), Quat::from_xyzw(a, b, c, d));
            }
        }
        for s in 0..SegmentId::COUNT {
            let SegmentLanes { translation, rotation } = buffer.segment(segment(s));
            for (part, lanes) in (0..).zip(translation.iter().chain(rotation)) {
                for m in 0..8 {
                    assert_eq!(lanes.0[usize::from(m)], value(s, m, part));
                }
            }
            for m in 0..8 {
                let (at, turn) = buffer.get(segment(s), member(m));
                assert_eq!((at.y, turn.w), (value(s, m, 1), value(s, m, 6)));
            }
        }
        assert_eq!(buffer.segments[19], SegmentLanes::REST, "the place after the last segment");
        assert_eq!(SegmentId::new(19), None);
    }
}
