//! What each question is for, and so what it meets.

use sapphire_physics::{Group, GroupMask, QueryFilter};

use crate::props::{LIGHT, Weights};

/// What someone asks the ground for. Each says what it meets in one place, the `match` in `Purpose::takes`, so a new
/// one doesn't compile until it has said so.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Purpose {
    /// Where a sole stands, and the floor a character's springs lie on.
    Foot,
    /// Where a hand or a foot goes on a face or a ledge it holds.
    Hold,
    /// What a footstep is heard and prints on.
    Step,
    /// What a falling body lies on.
    Fall,
    /// What stops a camera.
    Camera,
    /// What stands between a sound and who hears it.
    Sound,
    /// What a floating thing runs aground on.
    Raft,
}

/// What a purpose meets.
pub(crate) struct Takes {
    /// Colliders in any of these,
    pub(crate) scenery: GroupMask,
    /// but not those that are in any of these too.
    pub(crate) but: GroupMask,
    pub(crate) props: Weights,
}

impl Purpose {
    pub(crate) const fn takes(self) -> Takes {
        let scenery = Group::World.mask();
        let but = GroupMask::NONE;
        match self {
            // A foot would twitch on a tin can, and a can under a sole is kicked away.
            Self::Foot | Self::Step => Takes { scenery, but, props: Weights::Heavy },
            // The simulation climbs scenery and never a prop, so a hand finds what the body is held by.
            Self::Hold => Takes { scenery, but, props: Weights::None },
            Self::Fall => Takes { scenery, but, props: Weights::All },
            // And what only a camera meets.
            Self::Camera => {
                let scenery = scenery.union(Group::CameraBlocker.mask());
                Takes { scenery, but, props: Weights::Heavy }
            }
            Self::Sound => Takes { scenery, but, props: Weights::Heavy },
            // Ice lies at its water's own height, where a raft floats: it would be aground everywhere.
            Self::Raft => Takes { scenery, but: Group::Ice.mask(), props: Weights::None },
        }
    }
}

impl Takes {
    /// The scenery alone.
    pub(crate) const fn scenery(&self) -> QueryFilter {
        QueryFilter::new(self.scenery).excluding_colliders(self.but)
    }

    /// The scenery, and the props it takes.
    pub(crate) const fn both(&self) -> QueryFilter {
        let filter = QueryFilter::new(self.scenery.union(Group::Prop.mask())).excluding_colliders(self.but);
        match self.props {
            Weights::None => self.scenery(),
            Weights::Heavy => filter.excluding_groups(LIGHT),
            Weights::All => filter,
        }
    }

    /// Whether it meets a collider in these groups.
    pub(crate) const fn meets(&self, memberships: GroupMask) -> bool {
        self.scenery.intersects(memberships) && !self.but.intersects(memberships)
    }
}
