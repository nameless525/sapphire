//! Several of a body's segments at once.

use crate::id::SegmentId;

/// Some of a body's segments, a bit each.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Segments(u32);

const _: () = assert!(SegmentId::COUNT <= u32::BITS as usize);

impl Segments {
    pub const NONE: Self = Self(0);

    /// These and `id`.
    #[must_use]
    pub const fn with(self, id: SegmentId) -> Self {
        Self(self.0 | 1 << id.number())
    }

    #[must_use]
    pub const fn has(self, id: SegmentId) -> bool {
        self.0 >> id.number() & 1 != 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_has_what_was_put_in_and_nothing_else() {
        let some = [SegmentId::Pelvis, SegmentId::LeftHand, SegmentId::RightFoot];
        let set = some.iter().fold(Segments::NONE, |set, &id| set.with(id));
        assert!(SegmentId::ALL.iter().all(|&id| set.has(id) == some.contains(&id)));
        assert_eq!(set.with(SegmentId::Pelvis), set);
        assert_eq!(Segments::default(), Segments::NONE);
    }
}
