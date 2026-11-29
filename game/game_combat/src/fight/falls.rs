//! Enemies falling as ragdolls when their defeat lands (M6 A11).
//!
//! - **A pool, not a ragdoll each.** A ragdoll is its solver's room and its ground's, about 35 KiB
//!   (`sapphire_anim`'s `a_humanoid_ragdoll_and_its_ground_cost_what_they_say`), so a fight keeps
//!   [`PER_KIND`] (the highest tier's cap) for each kind of enemy it has loaded, made as the kinds load
//!   ([`FightShow::load_kinds`]), whoever comes on: a district's cast of dozens costs four a kind. A
//!   fighter whose defeat lands takes one of its kind's free ones until it comes to rest.
//! - **Asking.** On the frame's thread, before anyone is posed: a defeated enemy's fall is asked for once
//!   ([`ArenaActors::take_fall`]), thrown by the blow that felled it ([`DeathFall::throw`], the shipped
//!   numbers), and takes a slot of the stage's ([`sapphire_stage::ragdolls::RagdollSlots`]). Past the tier's
//!   cap the request is refused and counted, and the fighter plays its graph's authored defeat. The fixed
//!   bodies (the simulation's own pair) never fall: they show the body the fixed step solved.
//! - **Coming to rest.** The tier's cap is of ragdolls moving: a fall that sleeps gives its slot and its
//!   driver back on that frame, counted (`ragdolls rested`), and its fighter lies as it fell
//!   ([`ArenaActors::lie_down`]): its pose held, its graph, springs and IK not run, its detail by its size
//!   on screen, and counted in `AnimStats::held`. Nothing wakes it (ragdolls don't meet, and a defeated
//!   actor takes no hits): a later fall passes through it, and the meeting count sees only falls held
//!   together. It follows its actor's root as every fighter is drawn. So the fight's later defeats fall, the
//!   last among them.
//! - **Giving back.** A fall goes back to the pool when its fighter stands anew (a restart, a swap, a
//!   teleport, a zone trip or a new actor) or leaves the stage; a zone trip also gathers every ragdoll's
//!   ground from the new zone ([`Falls::arrive`]). Standing anew clears lying too, and a new version of a
//!   kind stands its lying fighters up to their graph's defeat end. A drop lost in the air gives its slot back
//!   at once and is counted; its fighter goes back to its graph's defeat end and doesn't fall again until
//!   it stands anew.
//! - **Bursts.** `--defeat-burst <tick>[,<tick>...]` (a dev flag) asks every enemy standing that neither
//!   holds a fall nor lies for its fall at the first frame on or past each tick, defeated or not, again
//!   after each restart: what drops ragdolls at a tier's cap in a fight that plays too few defeats to reach
//!   it, and, by a later tick, what falls once the first have come to rest.
//!
//! [`FightShow::load_kinds`]: super::FightShow::load_kinds
//! [`ArenaActors::take_fall`]: crate::arena::ArenaActors::take_fall
//! [`ArenaActors::lie_down`]: crate::arena::ArenaActors::lie_down
//! [`DeathFall::throw`]: sapphire_anim::DeathFall::throw

use std::sync::Arc;

use sapphire_anim::{DeathFall, RagdollThrow};
use sapphire_ecs::prelude::Entity;
use sapphire_math::Mat4;
use sapphire_physics::PhysicsWorld;
use sapphire_stage::ragdolls::{RagdollDriver, RagdollSlots};

use crate::arena::{ArenaActors, FighterKind};

/// How many falls a fight keeps for each kind of enemy: the most a tier holds at once (a test holds it to
/// [`sapphire_stage::ragdolls::ragdoll_cap`]).
pub(crate) const PER_KIND: usize = 4;

/// One of the pool's ragdolls, and whose it is while it falls.
struct Fall {
    /// The kind of enemy it is made for, by its place in the fight's kinds.
    kind: usize,
    fighter: Option<Entity>,
    driver: RagdollDriver,
}

/// A fight's falls: see the [module docs](self).
#[derive(Default)]
pub(crate) struct Falls {
    pool: Vec<Fall>,
    /// `--defeat-burst`'s ticks, and how many of them this run's have gone.
    bursts: Vec<u64>,
    gone: usize,
    /// The last tick seen, which a restart goes back from.
    last_tick: u64,
    /// How many times a kind's falls were stocked.
    #[cfg(all(test, feature = "dev"))]
    stocked: u32,
}

impl Falls {
    /// Whether the kind at `kind` has its falls.
    pub(crate) fn has_kind(&self, kind: usize) -> bool {
        self.pool.iter().any(|fall| fall.kind == kind)
    }

    /// Takes `drivers` as the kind at `kind`'s falls, in place of any it had (a new version of its
    /// skeleton), giving back what those held.
    pub(crate) fn stock(
        &mut self,
        kind: usize,
        drivers: Vec<RagdollDriver>,
        slots: Option<&mut RagdollSlots>,
    ) {
        // Read now, so a defeat's frame allocates nothing.
        let _ = DeathFall::shipped();
        let mut slots = slots;
        for fall in self.pool.iter_mut().filter(|fall| fall.kind == kind) {
            if let Some(slots) = slots.as_deref_mut() {
                fall.driver.release(slots);
            }
        }
        self.pool.retain(|fall| fall.kind != kind);
        self.pool.extend(drivers.into_iter().map(|driver| Fall { kind, fighter: None, driver }));
        #[cfg(all(test, feature = "dev"))]
        {
            self.stocked += 1;
        }
    }

    /// How many times a kind's falls were stocked.
    #[cfg(all(test, feature = "dev"))]
    pub(crate) fn stocked(&self) -> u32 {
        self.stocked
    }

    /// Each of the kind at `kind`'s falls: the joints of the skeleton it was made for and its bodies.
    #[cfg(all(test, feature = "dev"))]
    pub(crate) fn of_kind(&self, kind: usize) -> Vec<(usize, usize)> {
        let falls = self.pool.iter().filter(|fall| fall.kind == kind);
        falls
            .map(|fall| (fall.driver.ragdoll().joint_count(), fall.driver.ragdoll().bodies().len()))
            .collect()
    }

    /// A zone trip: every fall goes back, and every ragdoll gathers its ground from `world` from now on.
    pub(crate) fn arrive(&mut self, slots: &mut RagdollSlots, world: &Arc<PhysicsWorld>) {
        for fall in &mut self.pool {
            fall.driver.release(slots);
            fall.driver.set_world(Arc::clone(world));
            fall.fighter = None;
        }
    }

    /// Asks every enemy standing to fall at the first frame on or past each of `ticks` (`--defeat-burst`),
    /// or, empty, stops.
    pub(crate) fn set_burst(&mut self, ticks: &[u64]) {
        self.bursts = ticks.to_vec();
        self.bursts.sort_unstable();
        self.gone = 0;
    }

    /// Whether this frame, at the simulation's `tick`, is a burst's: true once a run for each (once for
    /// several a frame passes).
    pub(crate) fn take_burst(&mut self, tick: Option<u64>) -> bool {
        let Some(tick) = tick else { return false };
        if tick < self.last_tick {
            self.gone = 0;
        }
        self.last_tick = tick;
        let due =
            self.bursts[self.gone.min(self.bursts.len())..].iter().take_while(|&&at| at <= tick).count();
        self.gone += due;
        due > 0
    }

    /// Gives back each fall whose fighter `keeps` says has stood anew or left.
    pub(crate) fn release_unless(&mut self, slots: &mut RagdollSlots, mut keeps: impl FnMut(Entity) -> bool) {
        for fall in &mut self.pool {
            if fall.fighter.is_some_and(|fighter| !keeps(fighter)) {
                fall.driver.release(slots);
                fall.fighter = None;
            }
        }
    }

    /// Whether `fighter` has a fall.
    pub(crate) fn holds(&self, fighter: Entity) -> bool {
        self.pool.iter().any(|fall| fall.fighter == Some(fighter))
    }

    /// Asks a free fall of `kind` to drop `fighter`, thrown by `throw`, with a slot from `slots`: whether
    /// it holds one. `stood` is where the fighter stood a step before and when, in ticks on its graph's
    /// clock, so the drop carries its travel. With none free, or past the cap, the request is refused and
    /// counted. A kind with no falls stocked (a skeleton with no ragdoll) plays its authored defeat, neither
    /// asking nor counted. Allocates nothing.
    pub(crate) fn ask(
        &mut self,
        kind: usize,
        fighter: Entity,
        (throw, stood): (RagdollThrow, (f64, Mat4)),
        slots: &mut RagdollSlots,
    ) -> bool {
        if !self.has_kind(kind) {
            return false;
        }
        let Some(fall) = self.pool.iter_mut().find(|fall| fall.kind == kind && fall.fighter.is_none()) else {
            // The pool holds the highest cap of each kind, so with none free the stage holds its cap at
            // least: the slots refuse it, and count it.
            let refused = slots.take();
            debug_assert!(refused.is_none(), "a kind's falls hold a tier's cap");
            return false;
        };
        fall.driver.ask(throw);
        if !fall.driver.take_slot(slots) {
            return false;
        }
        fall.driver.note_place(stood.0, &stood.1);
        fall.fighter = Some(fighter);
        true
    }

    /// A frame's asks, before anyone is posed: what stood anew or left gives its ragdoll back, then each
    /// enemy whose defeat landed (or every one standing, on a `burst`'s frame) asks for one, thrown by the
    /// blow that felled it as it is drawn at `alpha`, `held` ticks on its graph's clock past the simulation's
    /// (a timeline's hold). Neither of the simulation's own pair (`fixed`) falls: they show the body the
    /// fixed step solved. Allocates nothing.
    pub(crate) fn ask_all(
        &mut self,
        arena: &mut ArenaActors,
        fixed: [bool; 2],
        (burst, alpha, held): (bool, f32, f64),
        slots: &mut RagdollSlots,
    ) {
        self.release_unless(slots, |entity| {
            arena.place_of_entity(entity).is_some_and(|index| arena.has_fallen(index))
        });
        for index in 1..arena.fighter_count() {
            let FighterKind::Enemy(kind) = arena.kind(index) else { continue };
            let entity = arena.entity(index);
            // A kind with none plays its authored defeat, and reads no document on the frame.
            let skip =
                fixed.get(index).copied().unwrap_or(false) || !self.has_kind(kind) || arena.lies(index);
            if skip || self.holds(entity) {
                continue;
            }
            let Some(hit) = arena.take_fall(index, burst) else { continue };
            let Some(ticks) = arena.ticks_at(index, 0.0) else { continue };
            let throw = DeathFall::shipped().throw(hit.as_ref(), &arena.drawn(index, alpha));
            let stood = (ticks + held, arena.drawn(index, 0.0));
            self.ask(kind, entity, (throw, stood), slots);
        }
    }

    /// Each fall held, with its fighter: what a frame lends its fighters' poses.
    pub(crate) fn held(&mut self) -> impl Iterator<Item = (Entity, &mut RagdollDriver)> {
        self.pool.iter_mut().filter_map(|fall| Some((fall.fighter?, &mut fall.driver)))
    }

    /// After a frame's poses: counts each drop lost in the air into `slots` and gives its fighter its graph
    /// back, gives back each fall come to rest, its fighter lying as it fell in `arena`, and returns how many
    /// pairs of held ragdolls' boxes meet (they pass through each other) and how many came to rest.
    pub(crate) fn after_frame(&mut self, arena: &mut ArenaActors, slots: &mut RagdollSlots) -> (u32, u32) {
        let mut rested = 0;
        for fall in &mut self.pool {
            if fall.driver.take_lost() {
                slots.note_lost();
                fall.fighter = None;
            }
            let Some(fighter) = fall.fighter else { continue };
            if fall.driver.is_active() && fall.driver.ragdoll().is_asleep() {
                if let Some(index) = arena.place_of_entity(fighter) {
                    arena.lie_down(index);
                }
                fall.driver.release(slots);
                fall.fighter = None;
                rested += 1;
            }
        }
        let mut meeting = 0;
        for (place, fall) in self.pool.iter().enumerate() {
            if fall.fighter.is_none() || !fall.driver.is_active() {
                continue;
            }
            let (low, high) = fall.driver.ragdoll().bounds();
            for other in &self.pool[place + 1..] {
                if other.fighter.is_none() || !other.driver.is_active() {
                    continue;
                }
                let (other_low, other_high) = other.driver.ragdoll().bounds();
                meeting += u32::from(low.cmple(other_high).all() && other_low.cmple(high).all());
            }
        }
        (meeting, rested)
    }

    /// The world each of its ragdolls gathers its ground from.
    #[cfg(test)]
    pub(crate) fn worlds(&self) -> impl Iterator<Item = &Arc<PhysicsWorld>> {
        self.pool.iter().map(|fall| fall.driver.world())
    }
}
