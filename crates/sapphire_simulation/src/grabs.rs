//! Who has hold of whom (M7 I6): an enemy takes somebody by the wrist as a rule of the fight, and presentation draws
//! a hand on a wrist for as long as the rule says so.
//!
//! Owns [`Seizes`], what there is to say of one grab, and [`Grabs`], all there are. That's a resource rather than a
//! component of each actor because a grab is between two and ends with what happens to either: [`Grabs::end`] is the
//! one place where it does, for a teleport, a zone's entry, a swap, a defeat and a despawn alike. A restart empties it.
//!
//! Two things begin one. A move that catches does, by the rule in [`rule`], which also says what whoever is held can't do
//! and what ends it: [`Seizes::until`] is set for as long as that rule has it. [`crate::Simulation::seize`] does too,
//! between steps, and such a grab changes nothing in a step.
//!
//! Doesn't own: which moves catch, which is a kind of enemy's to say ([`sapphire_moves::GrabDocument`]); or how it
//! looks. Nothing in a step reads what's drawn of it.

use sapphire_core::Name;
use sapphire_ecs::prelude::*;

use crate::actors::{ActorId, ActorTable};
use crate::checksum::StateHasher;
use crate::party::Party;
use crate::resolve::Fighter;

pub(crate) mod rule;
#[cfg(test)]
mod rule_tests;

/// Whom an actor has hold of, since when and by what: [`crate::ActorView::seizes`], on whoever holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Seizes {
    pub whom: ActorId,
    /// The simulation's tick as it began. It tells a grab from the next one of the same actor, unless that began in the
    /// same tick, when no step has seen them let go of.
    pub since: u64,
    /// The move that began it, which stays once that move is over.
    pub by: Name,
    /// The simulation's tick on which its time is up, if a move that catches began it: each press of dodge by whoever is
    /// held brings that nearer. `None` for one that only [`crate::Simulation::seize`] began, which has no end of its own
    /// and holds nobody back.
    pub until: Option<u64>,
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

    /// Every one there is, by whoever holds.
    pub(crate) fn iter(&self) -> impl Iterator<Item = &(ActorId, Seizes)> {
        self.0.iter()
    }

    /// Whether a move that caught `actor` has them still, which is what holds them back. Somebody that only
    /// [`crate::Simulation::seize`] has hold of isn't.
    pub(crate) fn is_held(&self, actor: ActorId) -> bool {
        self.0.iter().any(|(_, seizes)| seizes.whom == actor && seizes.until.is_some())
    }

    /// Ends each that `goes_on` says doesn't. It can change them.
    pub(crate) fn retain(&mut self, mut goes_on: impl FnMut(ActorId, &mut Seizes) -> bool) {
        self.0.retain_mut(|(holder, seizes)| goes_on(*holder, seizes));
    }

    /// Begins one, and says whether it did: not of oneself, not if `holder` has one already, and not unless both are
    /// there, which is to say alive, not defeated and on the field.
    ///
    /// It asks whether they're there **as things are at this moment**, and a rule inside a step that decided who
    /// catches whom by how things were before it leaves that to this. What ends a grab acts once, as it happens. One
    /// begun on somebody that this very step has felled or swapped out would have missed its end, and never have
    /// another. `fighter` reads an entity's own.
    pub(crate) fn begin<'a>(
        &mut self,
        holder: ActorId,
        seizes: Seizes,
        (actors, party): (&ActorTable, &Party),
        fighter: impl Fn(Entity) -> Option<&'a Fighter>,
    ) -> bool {
        let is_there = |id| {
            actors.entity(id).and_then(&fighter).is_some_and(|fighter| !fighter.is_defeated())
                && !party.is_off_field(id)
        };
        if holder == seizes.whom || !is_there(holder) || !is_there(seizes.whom) {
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
        hasher.bytes(b"sapphire.grabs.v2");
        hasher.u32(self.0.len() as u32);
        for &(holder, Seizes { whom, since, by, until }) in &self.0 {
            hasher.u32(holder.raw());
            hasher.u32(whom.raw());
            hasher.u64(since);
            hasher.u64(by.as_u64());
            hasher.u8(u8::from(until.is_some()));
            hasher.u64(until.unwrap_or(0));
        }
    }
}

#[cfg(test)]
mod tests {
    use sapphire_math::Vec3;

    use super::*;
    use crate::{
        ActorActions, ActorSpawn, Buttons, CombatSet, PartyTuning, SimConfig, Simulation, Stick, TickActions,
        fixtures,
    };

    /// Somebody is felled or swapped out early in a step, which ends their grab, and later in that step a rule begins
    /// it again: it's refused, or it would never end.
    #[test]
    fn nobody_takes_hold_of_whoever_has_just_fallen_or_left() {
        for (button, holds) in
            [Buttons::LIGHT, Buttons::SWAP].into_iter().flat_map(|b| [(b, true), (b, false)])
        {
            let mut sim = Simulation::new(SimConfig::default());
            let [members, others] = [fixtures::party(1), fixtures::slice()].map(|mut document| {
                document.fighter.as_mut().unwrap().health = 1;
                Some(sim.add_move_set(document.compile().unwrap()))
            });
            let mut spawn = |moves, x, z, yaw| {
                let position = Vec3::new(x, 0.0, z);
                sim.spawn(ActorSpawn { position, yaw, moves, ..ActorSpawn::default() }).unwrap()
            };
            let [hero, second] = [(); 2].map(|()| spawn(members, 0.0, 0.0, 0.0));
            let foe = spawn(others, 0.0, 1.0, std::f32::consts::PI);
            let far = spawn(others, 50.0, 0.0, 0.0);
            sim.form_party(&[hero, second], PartyTuning { swap_cooldown: 0, rest: 0 }).unwrap();
            // The hero's blow fells the foe, or the hero swaps out.
            let ends = if button == Buttons::LIGHT { foe } else { hero };
            let (holder, whom) = if holds { (ends, far) } else { (far, ends) };
            // Late in every step, one takes hold of the other if it can.
            let rule = move |mut grabs: ResMut<'_, Grabs>,
                             clock: Res<'_, WorldClock>,
                             actors: Res<'_, ActorTable>,
                             party: Res<'_, Party>,
                             fighters: Query<'_, '_, &Fighter>| {
                let seizes = Seizes { whom, since: clock.0.ticks(), by: Name::new("seize"), until: None };
                grabs.begin(holder, seizes, (&actors, &party), |entity| fighters.get(entity).ok());
            };
            sim.add_combat_system(CombatSet::TimeScale, rule);

            let holding = |sim: &Simulation| sim.actor(holder).unwrap().seizes.is_some();
            let is_over = |sim: &Simulation| {
                sim.actor(ends).unwrap().fighter.is_defeated() || sim.party().active() == Some(second)
            };
            sim.step(&TickActions::NEUTRAL);
            let mut press = TickActions::NEUTRAL;
            press.set(hero, ActorActions { buttons: button, stick: Stick::CENTER }).unwrap();
            let mut over = 0;
            for tick in 0..60 {
                assert_eq!(holding(&sim), !is_over(&sim), "{button:?}, {holds}, {tick} steps on");
                over += u32::from(is_over(&sim));
                sim.step(if tick == 0 { &press } else { &TickActions::NEUTRAL });
            }
            assert!(over > 20, "{button:?}, {holds}: it was over for {over} steps");
        }
    }
}
