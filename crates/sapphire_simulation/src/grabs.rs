//! Who has hold of whom (M7 I6): an enemy takes somebody by the wrist as a rule of the fight, and presentation draws
//! a hand on a wrist for as long as the rule says so.
//!
//! Owns [`Seizes`], what there is to say of one grab, and [`Grabs`], all there are. That's a resource rather than a
//! component of each actor because a grab is between two and ends with what happens to either: [`Grabs::end`] is the
//! one place where it does, for a teleport, a zone's entry, a swap, a defeat and a despawn alike. A restart empties it.
//!
//! Doesn't own: which moves grab, for how long and what whoever is held can still do, since no move grabs yet and only
//! [`crate::Simulation::seize`] begins one; or how it looks. Nothing in a step reads what's drawn of it.

use sapphire_core::Name;
use sapphire_ecs::prelude::*;

use crate::actors::ActorId;
use crate::checksum::StateHasher;

/// Whom an actor has hold of, since when and by what: [`crate::ActorView::seizes`], on whoever holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Seizes {
    pub whom: ActorId,
    /// The simulation's tick as it began. It tells a grab from the next one of the same actor, unless that began in the
    /// same tick, when no step has seen them let go of.
    pub since: u64,
    /// The move that began it, which stays once that move is over.
    pub by: Name,
}

/// Every grab there is, by whoever holds, in ID order. Each actor holds one at most, and any number can hold the same
/// one or each other.
#[derive(Resource, Debug)]
pub(crate) struct Grabs(Vec<(ActorId, Seizes)>);

impl Grabs {
    /// Room for each actor of a pool to hold one, so that none allocates.
    pub(crate) fn with_capacity(max_actors: u32) -> Self {
        Self(Vec::with_capacity(max_actors as usize))
    }

    /// Whom `holder` has hold of.
    pub(crate) fn of(&self, holder: ActorId) -> Option<Seizes> {
        let at = self.0.binary_search_by_key(&holder, |&(id, _)| id).ok()?;
        Some(self.0[at].1)
    }

    /// Begins one, unless it's of oneself or `holder` has one already, and says whether it did. Whether both are there
    /// to grab and be grabbed is the caller's to ask.
    pub(crate) fn begin(&mut self, holder: ActorId, seizes: Seizes) -> bool {
        if holder == seizes.whom {
            return false;
        }
        let Err(at) = self.0.binary_search_by_key(&holder, |&(id, _)| id) else { return false };
        self.0.insert(at, (holder, seizes));
        true
    }

    /// `holder` lets go, and it says whether there was anything to let go of.
    pub(crate) fn release(&mut self, holder: ActorId) -> bool {
        let Ok(at) = self.0.binary_search_by_key(&holder, |&(id, _)| id) else { return false };
        self.0.remove(at);
        true
    }

    /// Ends every grab that `actor` is in, as who holds or who's held: it has fallen, is gone or is somewhere else.
    pub(crate) fn end(&mut self, actor: ActorId) {
        self.0.retain(|(holder, seizes)| *holder != actor && seizes.whom != actor);
    }

    /// Ends them all: the run starts over.
    pub(crate) fn clear(&mut self) {
        self.0.clear();
    }

    /// Writes nothing while nobody has hold of anybody, which is every run recorded before anyone could: their
    /// checksums stay what they were. The tag is there so that no other state ends in the same bytes.
    pub(crate) fn write_canonical(&self, hasher: &mut StateHasher) {
        if self.0.is_empty() {
            return;
        }
        hasher.bytes(b"sapphire.grabs.v1");
        hasher.u32(self.0.len() as u32);
        for &(holder, Seizes { whom, since, by }) in &self.0 {
            hasher.u32(holder.raw());
            hasher.u32(whom.raw());
            hasher.u64(since);
            hasher.u64(by.as_u64());
        }
    }
}
