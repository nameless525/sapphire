//! Characters joined together on the stage: who may ask what of the [groups](sapphire_interaction), and when.
//!
//! The game and its scenes make groups, take characters in and say what each holds, between frames. The poses are
//! [`crate::bodies`]' own: a member is posed, drawn and read as anybody is.

use std::sync::Arc;

use sapphire_body::Body;
use sapphire_contact::{GroupKey, MemberKey};
use sapphire_ecs::prelude::*;
use sapphire_interaction::{GroupEvent, Groups, Who};
use sapphire_render::quality::TierId;

use super::Scene;
use crate::bodies::{GraphDriver, JoinError, Joins};
use crate::ragdolls::Blow;

/// Where the stage's groups are.
#[derive(Default)]
pub(super) enum Joined {
    /// Nobody has asked for them yet, so there are none.
    #[default]
    None,
    Here(Box<Joins>),
    /// With the frame that's being posed.
    InAFrame,
}

impl Joined {
    /// Lends them to a frame.
    pub(super) fn lend(&mut self) -> Option<Box<Joins>> {
        match std::mem::replace(self, Self::InAFrame) {
            Self::Here(joins) => Some(joins),
            Self::None | Self::InAFrame => None,
        }
    }

    /// Takes them back once the frame's finished.
    pub(super) fn take_back(&mut self, joins: Option<Box<Joins>>) {
        *self = joins.map_or(Self::None, Self::Here);
    }

    fn here(&mut self, tier: TierId) -> Option<&mut Joins> {
        if matches!(self, Self::None) {
            *self = Self::Here(Box::new(Joins::new(tier)));
        }
        match self {
            Self::Here(joins) => Some(joins),
            Self::None | Self::InAFrame => None,
        }
    }
}

impl Scene {
    /// The groups of characters, to make one and to say what's held in it: made as they're first asked for. None
    /// while a frame has them, from its list to its finish.
    ///
    /// Characters come in by [`Self::join`]. Whoever is taken in here instead is let go of as the next frame begins.
    pub fn groups_mut(&mut self) -> Option<&mut Groups> {
        let tier = self.tier;
        Some(self.joined.here(tier)?.groups_mut(tier))
    }

    /// Takes a character that plays a graph into `group`, given its mesh's `body`
    /// ([`MeshBody::body`](crate::ragdolls::MeshBody::body)). It's drawn with the others from the next frame on.
    pub fn join(
        &mut self,
        group: GroupKey,
        entity: Entity,
        body: &Arc<Body>,
    ) -> Result<MemberKey, JoinError> {
        let joins = self.joined.here(self.tier).ok_or(JoinError::Midway)?;
        joins.join(self.ecs.world_mut(), group, entity, body)
    }

    /// What the groups call `entity`, to let go of it or to ask where it is: None for one that no group has or had
    /// lately.
    #[must_use]
    pub fn who(&self, entity: Entity) -> Option<Who> {
        self.ecs.world().get::<GraphDriver>(entity)?.who()
    }

    /// Somebody in a group is hit, `blow` in the world's space, and from the next frame on they give way to it and come
    /// back, still holding whom they hold. False if no body answers for them: they're in no group, their group isn't
    /// posed yet, the tier has no bodies to spare ([`Groups::strike`]), or a frame has the groups. Then a hit is what
    /// it is for anybody else. So it is after a true one too, for whoever leaves the group before that frame.
    pub fn hit(&mut self, entity: Entity, blow: Blow) -> bool {
        let Some(who) = self.who(entity) else { return false };
        self.groups_mut().is_some_and(|groups| groups.strike(who, blow))
    }

    /// What happened in the groups in the last frame. **For the stage and for scenes: the simulation reads none of it**
    /// ([`GroupEvent`]).
    #[must_use]
    pub fn group_events(&self) -> &[GroupEvent] {
        match &self.joined {
            Joined::Here(joins) => joins.groups().events(),
            Joined::None | Joined::InAFrame => &[],
        }
    }

    /// Ends every group, as everyone in them is somewhere else at once: another zone, or a run that starts over.
    /// Allocates nothing.
    pub(super) fn end_groups(&mut self) {
        if let Joined::Here(joins) = &mut self.joined {
            joins.start_over();
        }
    }
}
