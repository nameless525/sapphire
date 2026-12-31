//! The names a body's parts go by, each with a number that never changes: cooked profiles, authored contacts and
//! solvers' tables are all by it.

use serde::{Deserialize, Serialize};

macro_rules! parts {
    ($(#[$meta:meta])* pub enum $name:ident { $($part:ident $mirror:ident,)+ }) => {
        $(#[$meta])*
        #[derive(
            Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, rkyv::Archive,
            rkyv::Serialize, rkyv::Deserialize,
        )]
        #[rkyv(derive(Clone, Copy, Debug, PartialEq, Eq))]
        #[repr(u8)]
        pub enum $name {
            $($part,)+
        }

        impl $name {
            /// Every one, by number.
            pub const ALL: &'static [Self] = &[$(Self::$part,)+];

            /// How many there are.
            pub const COUNT: usize = Self::ALL.len();

            /// The one whose number is `number`: none past the last.
            #[must_use]
            pub const fn new(number: u8) -> Option<Self> {
                if (number as usize) < Self::COUNT { Some(Self::ALL[number as usize]) } else { None }
            }

            #[must_use]
            pub const fn number(self) -> u8 {
                self as u8
            }

            /// Its number, always under [`Self::COUNT`].
            #[must_use]
            pub const fn index(self) -> usize {
                self as usize
            }

            /// The same part of the body's other side, or itself on the middle line.
            #[must_use]
            pub const fn mirror(self) -> Self {
                match self {
                    $(Self::$part => Self::$mirror,)+
                }
            }
        }
    };
}

parts! {
    /// A segment of the solved body, parents before children.
    pub enum SegmentId {
        Pelvis Pelvis,
        Abdomen Abdomen,
        Chest Chest,
        Neck Neck,
        Head Head,
        LeftClavicle RightClavicle,
        RightClavicle LeftClavicle,
        LeftUpperArm RightUpperArm,
        RightUpperArm LeftUpperArm,
        LeftForearm RightForearm,
        RightForearm LeftForearm,
        LeftHand RightHand,
        RightHand LeftHand,
        LeftThigh RightThigh,
        RightThigh LeftThigh,
        LeftShin RightShin,
        RightShin LeftShin,
        LeftFoot RightFoot,
        RightFoot LeftFoot,
    }
}

impl SegmentId {
    /// The segment it hangs from: none for the pelvis.
    #[must_use]
    pub const fn parent(self) -> Option<Self> {
        Some(match self {
            Self::Pelvis => return None,
            Self::Abdomen | Self::LeftThigh | Self::RightThigh => Self::Pelvis,
            Self::Chest => Self::Abdomen,
            Self::Neck | Self::LeftClavicle | Self::RightClavicle => Self::Chest,
            Self::Head => Self::Neck,
            Self::LeftUpperArm => Self::LeftClavicle,
            Self::RightUpperArm => Self::RightClavicle,
            Self::LeftForearm => Self::LeftUpperArm,
            Self::RightForearm => Self::RightUpperArm,
            Self::LeftHand => Self::LeftForearm,
            Self::RightHand => Self::RightForearm,
            Self::LeftShin => Self::LeftThigh,
            Self::RightShin => Self::RightThigh,
            Self::LeftFoot => Self::LeftShin,
            Self::RightFoot => Self::RightShin,
        })
    }

    /// Whether it hangs by a hinge, an elbow or a knee: its limit is
    /// [`JointLimit::Hinge`](crate::JointLimit::Hinge). A hand's is [`JointLimit::Wrist`](crate::JointLimit::Wrist),
    /// the pelvis's [`JointLimit::Free`](crate::JointLimit::Free) and every other joint's
    /// [`JointLimit::SwingTwist`](crate::JointLimit::SwingTwist).
    #[must_use]
    pub const fn is_hinged(self) -> bool {
        matches!(self, Self::LeftForearm | Self::RightForearm | Self::LeftShin | Self::RightShin)
    }

    /// Whether it is a hand, whose twist and its forearm's are bounded as one.
    #[must_use]
    pub const fn is_hand(self) -> bool {
        matches!(self, Self::LeftHand | Self::RightHand)
    }

    /// Whether it is a foot.
    #[must_use]
    pub const fn is_foot(self) -> bool {
        matches!(self, Self::LeftFoot | Self::RightFoot)
    }

    /// Whether a skeleton may lack it, so that it rides its parent.
    #[must_use]
    pub const fn may_ride_parent(self) -> bool {
        matches!(self, Self::Chest | Self::Neck | Self::LeftClavicle | Self::RightClavicle)
    }
}

parts! {
    /// One of the capsules that give the body its thickness, by number.
    pub enum ProxyId {
        Pelvis Pelvis,
        Abdomen Abdomen,
        LowerChest LowerChest,
        UpperChest UpperChest,
        Neck Neck,
        Head Head,
        LeftUpperArm RightUpperArm,
        RightUpperArm LeftUpperArm,
        LeftForearm RightForearm,
        RightForearm LeftForearm,
        LeftHand RightHand,
        RightHand LeftHand,
        LeftThigh RightThigh,
        RightThigh LeftThigh,
        LeftShin RightShin,
        RightShin LeftShin,
        LeftFoot RightFoot,
        RightFoot LeftFoot,
    }
}

impl ProxyId {
    /// The segment it rides.
    #[must_use]
    pub const fn segment(self) -> SegmentId {
        match self {
            Self::Pelvis => SegmentId::Pelvis,
            Self::Abdomen => SegmentId::Abdomen,
            Self::LowerChest | Self::UpperChest => SegmentId::Chest,
            Self::Neck => SegmentId::Neck,
            Self::Head => SegmentId::Head,
            Self::LeftUpperArm => SegmentId::LeftUpperArm,
            Self::RightUpperArm => SegmentId::RightUpperArm,
            Self::LeftForearm => SegmentId::LeftForearm,
            Self::RightForearm => SegmentId::RightForearm,
            Self::LeftHand => SegmentId::LeftHand,
            Self::RightHand => SegmentId::RightHand,
            Self::LeftThigh => SegmentId::LeftThigh,
            Self::RightThigh => SegmentId::RightThigh,
            Self::LeftShin => SegmentId::LeftShin,
            Self::RightShin => SegmentId::RightShin,
            Self::LeftFoot => SegmentId::LeftFoot,
            Self::RightFoot => SegmentId::RightFoot,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_and_sides_agree() {
        assert_eq!((SegmentId::COUNT, ProxyId::COUNT), (19, 18));
        assert_eq!((SegmentId::new(19), ProxyId::new(18)), (None, None));
        for &segment in SegmentId::ALL {
            assert_eq!(SegmentId::new(segment.number()), Some(segment));
            assert!(segment.parent().is_none_or(|parent| parent < segment), "{segment:?}");
            assert_eq!(segment.mirror().mirror(), segment);
            assert_eq!(segment.parent().map(SegmentId::mirror), segment.mirror().parent());
        }
        for &proxy in ProxyId::ALL {
            assert_eq!(ProxyId::new(proxy.number()), Some(proxy));
            assert_eq!(proxy.mirror().segment(), proxy.segment().mirror());
        }
    }
}
