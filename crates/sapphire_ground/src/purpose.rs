//! What each question is for, and so what it meets.

use sapphire_physics::{BEARS, Group, GroupMask, QueryFilter, UNDERFOOT};

use crate::props::Weights;

/// What someone asks the ground for. Each says what it meets in one place, the `match` in `Purpose::takes`, so a new
/// one doesn't compile until it has said so.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Purpose {
    /// Where a sole stands, and the floor a character's springs lie on: [`UNDERFOOT`], which the simulation's mover and the
    /// bodies it poses stand on too.
    Foot,
    /// Where a hand or a foot goes on a face or a ledge it holds.
    Hold,
    /// What a footstep is heard and prints on, so what a sole stands on.
    Step,
    /// What a falling body lies on.
    Fall,
    /// What stops a camera.
    Camera,
    /// What stands between a sound and who hears it.
    Sound,
    /// What a floating thing runs aground on.
    Raft,
    /// What people who hold each other keep their bodies out of.
    Body,
}

// A foot that's drawn stands on what one that the simulation poses does, and is heard on it.
const _: () = {
    let (foot, step) = (Purpose::Foot.takes(), Purpose::Step.takes());
    assert!(foot.groups().bits() == UNDERFOOT.bits() && foot.but.bits() == GroupMask::NONE.bits());
    assert!(step.groups().bits() == UNDERFOOT.bits() && step.but.bits() == GroupMask::NONE.bits());
};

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
            // Whoever brushes a can knocks it over. They don't step round it.
            Self::Body => Takes { scenery, but, props: Weights::Heavy },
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
        QueryFilter::new(self.groups()).excluding_colliders(self.but)
    }

    const fn groups(&self) -> GroupMask {
        self.scenery.union(match self.props {
            Weights::None => GroupMask::NONE,
            Weights::Heavy => BEARS,
            Weights::All => Group::Prop.mask(),
        })
    }

    /// Whether it meets a collider in these groups.
    pub(crate) const fn meets(&self, memberships: GroupMask) -> bool {
        self.scenery.intersects(memberships) && !self.but.intersects(memberships)
    }
}
