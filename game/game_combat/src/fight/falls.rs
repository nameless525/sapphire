//! Enemies falling as ragdolls when their defeat lands (M6 A11).
//!
//! - **A pool, not a ragdoll each.** A ragdoll is a physics world of its own and its ground, about 280 kB, so a fight keeps
//!   its tier's cap of them ([`sapphire_stage::ragdolls::ragdoll_cap`]) for each kind of enemy it has loaded, made
//!   as the kinds load ([`FightShow::load_kinds`]), whoever comes on: a district's cast of dozens costs one to four a
//!   kind. A change to a tier with a higher cap makes the rest then ([`Falls::hold`]), under the pause or the wipe it
//!   comes at, and one to a lower keeps those there are. A fighter whose defeat lands takes one of its kind's free ones
//!   until it comes to rest, and with none free is refused as past the cap.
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
//! - **Powered reactions (M6 A12).** An enemy playing its kind's `heavy` or `poise_break` reaction asks a
//!   free fall of its kind for a powered one, once a playing ([`ArenaActors::take_powered`]): struck by the
//!   blow that started it ([`RagdollReactions::strike`], the shipped numbers), the ragdoll's drives pull the
//!   body back to what its graph plays, its hips on the graph's, then hand the pose back (see
//!   `sapphire_stage::ragdolls`). It takes a slot as a fall does, refused and counted past the cap. A
//!   defeat's fall never waits on one: with the slots full it takes the oldest powered reaction's, counted
//!   forced, and a powered reaction never takes a fall's. A defeat while powered falls from where the body
//!   reels. A reaction handed back gives its fall back to the pool on that frame. `--powered-reactions off`
//!   (a dev flag) asks none, A8's path to the bit.
//!
//! [`FightShow::load_kinds`]: super::FightShow::load_kinds
//! [`ArenaActors::take_fall`]: crate::arena::ArenaActors::take_fall
//! [`ArenaActors::lie_down`]: crate::arena::ArenaActors::lie_down
//! [`DeathFall::throw`]: sapphire_stage::ragdolls::DeathFall::throw
//! [`ArenaActors::take_powered`]: crate::arena::ArenaActors::take_powered
//! [`RagdollReactions::strike`]: sapphire_stage::ragdolls::RagdollReactions::strike

use std::sync::Arc;

use sapphire_anim::{AnimStats, CharacterPose};
use sapphire_assets::ragdoll::RagdollProfile;
use sapphire_ecs::prelude::Entity;
use sapphire_gameplay::RunKey;
use sapphire_math::Vec3;
use sapphire_physics::PhysicsWorld;
use sapphire_stage::ragdolls::{
    BodyLimits, DeathFall, PoweredEvents, PoweredReaction, RagdollDriver, RagdollReactions, RagdollSlots,
    RagdollThrow,
};

use crate::LOG_TARGET;
use crate::arena::{ArenaActors, FighterKind};

/// What a kind of enemy's ragdolls are made from.
pub(crate) struct Mold {
    pub(crate) profile: RagdollProfile,
    /// How far their joints go, by the body of the kind's mesh.
    pub(crate) limits: BodyLimits,
    /// A pose of the kind's skeleton.
    pub(crate) pose: CharacterPose,
}

/// What the log says of a kind when only some of its falls could be made.
pub(crate) const FEWER_FALLS: &str = "a kind of enemy has fewer falls than its tier holds";

/// One of the pool's ragdolls, and whose it is while it falls.
struct Fall {
    /// The kind of enemy it is made for, by its place in the fight's kinds.
    kind: usize,
    fighter: Option<Entity>,
    driver: RagdollDriver,
    /// The frame a powered reaction it holds was asked for (M6 A12), which the oldest yields its slot by.
    powered: Option<u64>,
}

/// Makes falls of the kind at `kind` from `mold`, gathering their ground from `ground`, until `pool` has `count` of them
/// or one can't be made.
fn fill(
    pool: &mut Vec<Fall>,
    kind: usize,
    mold: &Mold,
    count: usize,
    ground: &Arc<PhysicsWorld>,
) -> Result<(), String> {
    for _ in pool.iter().filter(|fall| fall.kind == kind).count()..count {
        let limits = mold.limits.clone();
        let driver = RagdollDriver::new(&mold.profile, limits, &mold.pose, Arc::clone(ground))?;
        pool.push(Fall { kind, fighter: None, driver, powered: None });
    }
    Ok(())
}

/// What powered reactions did over a frame (M6 A12), for the counters.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct PoweredCounts {
    started: u32,
    refused: u32,
    late: u32,
    forced: u32,
}

impl PoweredCounts {
    /// Counts what a powered reaction did since its events were last taken.
    fn add(&mut self, events: PoweredEvents) {
        self.started += u32::from(events.started);
        self.late += u32::from(events.late);
        self.forced += u32::from(events.forced);
    }
}

/// A fight's falls: see the [module docs](self).
#[derive(Default)]
pub(crate) struct Falls {
    pool: Vec<Fall>,
    /// How many it keeps for each kind: the tier's cap.
    per_kind: usize,
    /// What each kind's are made from, by its place in the fight's kinds, for a tier that holds more or for those that
    /// couldn't be made.
    molds: Vec<(usize, Mold)>,
    /// `--defeat-burst`'s ticks, and how many of them this run's have gone.
    bursts: Vec<u64>,
    gone: usize,
    /// The run `gone` counts in: another has them all to come.
    run: Option<RunKey>,
    /// Frames asked for, which order the powered reactions held (M6 A12).
    frames: u64,
    /// `--powered-reactions off`: no powered reaction is asked for.
    powered_off: bool,
    /// What powered reactions did this frame.
    counts: PoweredCounts,
    /// How many times a kind's falls were stocked.
    #[cfg(all(test, feature = "dev"))]
    stocked: u32,
}

impl Falls {
    /// Whether the kind at `kind` has its falls.
    pub(crate) fn has_kind(&self, kind: usize) -> bool {
        self.pool.iter().any(|fall| fall.kind == kind)
    }

    /// Keeps `per_kind` falls for each kind from now on, making what a kind lacks to gather from `ground`, what the
    /// arena stands on. A kind with more keeps them, and one that can't make them all has those it could. Allocates, so
    /// not on a fight's frame.
    pub(crate) fn hold(&mut self, per_kind: usize, ground: Option<&Arc<PhysicsWorld>>) {
        self.per_kind = per_kind;
        let Some(ground) = ground else { return };
        for (kind, mold) in &self.molds {
            if let Err(error) = fill(&mut self.pool, *kind, mold, per_kind, ground) {
                tracing::warn!(target: LOG_TARGET, %error, "{FEWER_FALLS}");
            }
        }
    }

    /// Makes the kind at `kind`'s falls from a mold, as many as [`Self::hold`] last said, gathering their ground from the
    /// world beside it. They take the place of any it had (a new version of its skeleton), giving back what those held.
    /// Without a mold the kind has no falls. If not all can be made it has those that could, and an error says why: the
    /// next [`Self::hold`] tries for the rest.
    pub(crate) fn stock(
        &mut self,
        kind: usize,
        mold: Option<(Mold, Arc<PhysicsWorld>)>,
        slots: Option<&mut RagdollSlots>,
    ) -> Result<(), String> {
        // Read now, so neither a defeat's frame nor a heavy hit's (M6 A12) allocates.
        let _ = (DeathFall::shipped(), RagdollReactions::shipped());
        let mut slots = slots;
        for fall in self.pool.iter_mut().filter(|fall| fall.kind == kind) {
            if let Some(slots) = slots.as_deref_mut() {
                fall.driver.release(slots);
            }
        }
        self.pool.retain(|fall| fall.kind != kind);
        self.molds.retain(|(of, _)| *of != kind);
        #[cfg(all(test, feature = "dev"))]
        {
            self.stocked += 1;
        }
        let Some((mold, ground)) = mold else { return Ok(()) };
        let made = fill(&mut self.pool, kind, &mold, self.per_kind, &ground);
        self.molds.push((kind, mold));
        made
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

    /// How far forward the back of each of the kind at `kind`'s falls bends, by the body that holds it.
    #[cfg(all(test, feature = "dev"))]
    pub(crate) fn bends_of_kind(&self, kind: usize) -> Vec<Option<f32>> {
        use sapphire_body::{JointLimit, SegmentId};
        let bend = |fall: &Fall| match fall.driver.ragdoll().body().segment(SegmentId::Abdomen).limit {
            JointLimit::SwingTwist { swing: [_, forward, ..], .. } => Some(forward),
            _ => None,
        };
        self.pool.iter().filter(|fall| fall.kind == kind).map(bend).collect()
    }

    /// A zone trip: every fall goes back, and every ragdoll gathers its ground from `world` from now on.
    pub(crate) fn arrive(&mut self, slots: &mut RagdollSlots, world: &Arc<PhysicsWorld>) {
        for fall in &mut self.pool {
            fall.driver.release(slots);
            fall.driver.set_world(Arc::clone(world));
            fall.fighter = None;
            fall.powered = None;
        }
    }

    /// A `dev` build's terrain push copied the ground `old` while others held it (M6 W14d): every ragdoll gathering
    /// its ground from `old` gathers it from `ground` from its next step, a fall under way included, which goes on
    /// where it is.
    #[cfg(feature = "dev")]
    pub(crate) fn ground_replaced(&mut self, old: &Arc<PhysicsWorld>, ground: &Arc<PhysicsWorld>) {
        for fall in &mut self.pool {
            if Arc::ptr_eq(fall.driver.world(), old) {
                fall.driver.set_world(Arc::clone(ground));
            }
        }
    }

    /// Asks powered heavy-hit reactions (M6 A12) from now on, or, off, none: the graph plays each as A8 had it.
    pub(crate) fn set_powered(&mut self, on: bool) {
        self.powered_off = !on;
    }

    /// Asks every enemy standing to fall at the first frame on or past each of `ticks` (`--defeat-burst`),
    /// or, empty, stops.
    pub(crate) fn set_burst(&mut self, ticks: &[u64]) {
        self.bursts = ticks.to_vec();
        self.bursts.sort_unstable();
        self.gone = 0;
    }

    /// Whether this frame, with the simulation at the run and tick `followed`, is a burst's: true once a run for
    /// each (once for several a frame passes).
    pub(crate) fn take_burst(&mut self, followed: Option<(RunKey, u64)>) -> bool {
        let Some((run, tick)) = followed else { return false };
        if self.run.replace(run) != Some(run) {
            self.gone = 0;
        }
        let due =
            self.bursts[self.gone.min(self.bursts.len())..].iter().take_while(|&&at| at <= tick).count();
        self.gone += due;
        due > 0
    }

    /// Gives back each fall whose fighter `keeps` says has stood anew or left; `keeps` is told whether the
    /// fall holds a powered reaction.
    pub(crate) fn release_unless(
        &mut self,
        slots: &mut RagdollSlots,
        mut keeps: impl FnMut(Entity, bool) -> bool,
    ) {
        for fall in &mut self.pool {
            if fall.fighter.is_some_and(|fighter| !keeps(fighter, fall.powered.is_some())) {
                if fall.powered.is_some() {
                    fall.driver.yield_powered(slots);
                    self.counts.add(fall.driver.take_powered());
                } else {
                    fall.driver.release(slots);
                }
                fall.fighter = None;
                fall.powered = None;
            }
        }
    }

    /// The fall holding `fighter`'s powered reaction, if one does.
    fn powered_of(&mut self, fighter: Entity) -> Option<&mut Fall> {
        self.pool.iter_mut().find(|fall| fall.fighter == Some(fighter) && fall.powered.is_some())
    }

    /// Hands back the oldest powered reaction (of `kind` when `kind` has no free fall), its slot to `slots`:
    /// what a defeat's fall takes when the slots are full.
    fn yield_oldest(&mut self, kind: usize, slots: &mut RagdollSlots) {
        let free = self.pool.iter().any(|fall| fall.kind == kind && fall.fighter.is_none());
        let oldest = self
            .pool
            .iter_mut()
            .filter(|fall| fall.powered.is_some() && (free || fall.kind == kind))
            .min_by_key(|fall| fall.powered);
        let Some(fall) = oldest else { return };
        fall.driver.yield_powered(slots);
        self.counts.add(fall.driver.take_powered());
        fall.fighter = None;
        fall.powered = None;
    }

    /// Whether `fighter` has a fall.
    pub(crate) fn holds(&self, fighter: Entity) -> bool {
        self.pool.iter().any(|fall| fall.fighter == Some(fighter))
    }

    /// Asks a free fall of `kind` to drop `fighter`, thrown by `throw`, with a slot from `slots`: whether
    /// it holds one. With none free, or past the cap, the request is refused and counted. A kind with no
    /// falls stocked (a skeleton with no ragdoll) plays its authored defeat, neither asking nor counted. Allocates nothing.
    pub(crate) fn ask(
        &mut self,
        kind: usize,
        fighter: Entity,
        throw: RagdollThrow,
        slots: &mut RagdollSlots,
    ) -> bool {
        if !self.has_kind(kind) {
            return false;
        }
        // A defeat's fall never waits on a powered reaction: the oldest gives its slot (M6 A12).
        let free = self.pool.iter().any(|fall| fall.kind == kind && fall.fighter.is_none());
        if !free || slots.held() >= slots.cap() {
            self.yield_oldest(kind, slots);
        }
        let Some(fall) = self.pool.iter_mut().find(|fall| fall.kind == kind && fall.fighter.is_none()) else {
            slots.refuse();
            return false;
        };
        fall.driver.ask(throw);
        if !fall.driver.take_slot(slots) {
            return false;
        }
        fall.fighter = Some(fighter);
        true
    }

    /// A frame's asks, before anyone is posed: what stood anew or left gives its ragdoll back, then each
    /// enemy whose defeat landed (or every one standing, on a `burst`'s frame) asks for one, thrown by the
    /// blow that felled it as it is drawn at `alpha`. Neither of the simulation's own pair (`fixed`) falls:
    /// they show the body the fixed step solved. Allocates nothing.
    /// Returns the number of death falls the burst actually started.
    pub(crate) fn ask_all(
        &mut self,
        arena: &mut ArenaActors,
        fixed: [bool; 2],
        (burst, alpha): (bool, f32),
        slots: &mut RagdollSlots,
    ) -> u32 {
        let mut started = 0;
        self.frames += 1;
        // A powered reaction is kept while its fighter stays: its driver hands back as its move ends.
        self.release_unless(slots, |entity, powered| {
            arena
                .place_of_entity(entity)
                .is_some_and(|index| arena.has_fallen(index) || (powered && !arena.is_cut(index)))
        });
        for index in 1..arena.fighter_count() {
            let FighterKind::Enemy(kind) = arena.kind(index) else { continue };
            let entity = arena.entity(index);
            // A kind with none plays its authored defeat, and reads no document on the frame.
            let skip =
                fixed.get(index).copied().unwrap_or(false) || !self.has_kind(kind) || arena.lies(index);
            let powered = self.powered_of(entity).is_some();
            if skip || (self.holds(entity) && !powered) {
                continue;
            }
            if let Some(hit) = arena.take_fall(index, burst) {
                let throw = DeathFall::shipped().throw(hit.as_ref(), &arena.drawn(index, alpha));
                if let Some(fall) = self.powered_of(entity) {
                    // Defeated as it reels: it falls from where its body is, its slot kept.
                    fall.driver.ask(throw);
                    fall.powered = None;
                    started += 1;
                    continue;
                }
                started += u32::from(self.ask(kind, entity, throw, slots));
                continue;
            }
            if self.powered_off {
                continue;
            }
            let Some((reaction, hit)) = arena.take_powered(index) else { continue };
            let reactions = RagdollReactions::shipped();
            let still = RagdollThrow { velocity: Vec3::ZERO, spin: Vec3::ZERO };
            let strike = hit.map_or(still, |hit| reactions.strike(&hit, &arena.drawn(index, alpha)));
            let reaction = PoweredReaction {
                serial: reaction.serial,
                lands: reaction.lands.map(f64::from),
                strike,
                reactions: *reactions,
            };
            self.ask_powered(kind, entity, reaction, slots);
        }
        if burst { started } else { 0 }
    }

    /// Asks a free fall of `kind` to hold `fighter`'s powered reaction (M6 A12), or strikes the one it holds
    /// again for a new playing, with a slot from `slots`: whether it holds one. Past the cap, or with none
    /// free, it is refused and counted: a powered reaction never takes a fall's slot. Allocates nothing.
    fn ask_powered(
        &mut self,
        kind: usize,
        fighter: Entity,
        reaction: PoweredReaction,
        slots: &mut RagdollSlots,
    ) -> bool {
        let frames = self.frames;
        if let Some(fall) = self.powered_of(fighter) {
            fall.driver.ask_powered(reaction);
            fall.powered = Some(frames);
            return true;
        }
        let Some(fall) = self.pool.iter_mut().find(|fall| fall.kind == kind && fall.fighter.is_none()) else {
            slots.refuse();
            self.counts.refused += 1;
            return false;
        };
        fall.driver.ask_powered(reaction);
        if !fall.driver.take_slot(slots) {
            self.counts.refused += 1;
            return false;
        }
        fall.fighter = Some(fighter);
        fall.powered = Some(frames);
        true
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
            self.counts.add(fall.driver.take_powered());
            if fall.driver.take_lost() {
                slots.note_lost();
                fall.fighter = None;
                fall.powered = None;
            }
            // A powered reaction handed back gives its fall back to the pool.
            if fall.powered.is_some() && !fall.driver.is_powered() && !fall.driver.is_active() {
                fall.fighter = None;
                fall.powered = None;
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

    /// Puts what powered reactions did this frame into `stats`, and how many are held, which starts the
    /// counts again (M6 A12).
    pub(crate) fn count_powered(&mut self, stats: &mut AnimStats) {
        let counts = std::mem::take(&mut self.counts);
        // Held as the stage's look-dev counts them: started and holding a slot, not asked and waiting.
        stats.ragdolls_powered = self
            .pool
            .iter()
            .filter(|fall| fall.powered.is_some() && fall.driver.is_powered() && fall.driver.is_active())
            .count() as u32;
        stats.ragdolls_powered_started = counts.started;
        stats.ragdolls_powered_refused = counts.refused;
        stats.ragdolls_powered_late = counts.late;
        stats.ragdolls_powered_forced = counts.forced;
    }

    /// The world each of its ragdolls gathers its ground from.
    #[cfg(test)]
    pub(crate) fn worlds(&self) -> impl Iterator<Item = &Arc<PhysicsWorld>> {
        self.pool.iter().map(|fall| fall.driver.world())
    }
}
