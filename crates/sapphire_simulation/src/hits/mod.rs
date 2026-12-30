//! Hit queries (spec §5.14, §5.22's step 5, M2 D4): which hurtboxes a move's hit volumes touch this
//! tick, swept so nothing tunnels, and deduped per hit group.
//!
//! Owns [`HitQuery`], its [`HitEvent`]s and [`DodgedSwing`]s and its records, [`VolumeSweep`] and the
//! sub-step rule ([`VolumeSweep::walk`]), and [`HurtboxId`]. It takes plain inputs and reads no ECS
//! state, so a test can feed it as well as M2 G2's published moves, which [`HitQuery::sweep_published`]
//! and [`published_hurtbox`] turn into those inputs. [`HitQuery`]'s docs say how it behaves.
//!
//! Doesn't own: which volumes are active on a tick, or a move's hurtbox track (M2 G2); damage, poise,
//! reactions, hitstop or cues (the `resolve` module); debug views (M2 T1).

mod book;
mod hurtbox;
mod join;
pub(crate) mod overhead;
mod published;
#[cfg(test)]
mod tests;
mod volume;

use std::cmp::Ordering;

use sapphire_core::Name;
use sapphire_ecs::prelude::*;
use sapphire_math::{Vec3, det};
use sapphire_physics::{Group, GroupMask, HitTarget, PhysicsWorld, Pose, QueryFilter, ShapeHit};
use sapphire_time::SimDuration;

use self::book::Book;
pub(crate) use self::hurtbox::set_dodge_volume;
pub use self::hurtbox::{HurtboxId, MAX_HURTBOXES, dodge_body, dodger_of, remove_hurtboxes};
pub(crate) use self::join::{place_hurtboxes, sweep_hits};
pub use self::published::{PublishedMoves, hit_shape, published_hurtbox};
pub use self::volume::{MAX_SAG, MAX_SUB_STEPS, MIN_TURN_STEP, OwnerStep, SubStep, VolumeSweep, volume_pose};
use crate::actors::ActorId;
use crate::checksum::StateHasher;
use crate::props::{PropId, Props, prop_of};

/// The most hits one step queues.
pub const MAX_HIT_EVENTS: usize = 64;

/// The most contacts one step keeps before applying its hit groups. Only each target's nearest in
/// each group and volley takes room, so this bounds targets touched rather than casts made.
pub const MAX_CONTACTS: usize = 128;

/// The most targets all live move instances remember having hit: a whole crowd's worth, for sixteen
/// attackers at once.
pub const MAX_HIT_RECORDS: usize = 256;

/// The most volumes remembered as stopped at once.
pub const MAX_STOPPED_VOLUMES: usize = 32;

/// How many hurtboxes one cast reports. More count in [`HitStats::results_dropped`]: the farthest go.
pub const MAX_CAST_RESULTS: usize = 32;

/// Which way a volume holding still casts, and how far, in metres: a cast needs a direction and some
/// length, and a tenth of a millimetre is no one's idea of moving.
const STILL_DIRECTION: Vec3 = Vec3::Y;
const STILL_CAST: f32 = 1e-4;

/// A cast shorter than this holds still.
const MIN_CAST: f32 = 1e-5;

/// The most actors one step can note a swing through. More count in [`HitStats::swings_dropped`], and
/// are noted next step if the swing still touches.
pub const MAX_DODGED_SWINGS: usize = 64;

/// A volume touching a target for the first time in a hit group: what G3 turns into damage, and T1's
/// view draws. All in world space, except [`Self::at`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HitEvent {
    pub attacker: ActorId,
    /// Which playing of the attacker's move.
    pub instance: u32,
    pub target: ActorId,
    /// Which of the target's hurtboxes was touched first.
    pub hurtbox: u8,
    pub group: Name,
    /// How many times the group had re-armed: 0 for its first hit.
    pub volley: u32,
    /// The volume's place in what the attacker published this step ([`VolumeSweep::volume`]).
    /// The isolated private overhead source uses the reserved value `u16::MAX`.
    pub volume: u16,
    /// On the hurtbox's surface, or on the exact steel triangle for a private overhead witness.
    pub point: Vec3,
    /// Away from the hurtbox, toward the volume. A box that starts inside a target has no true one:
    /// it's back along the cast, or from the target's center to the volume's if it's holding still.
    /// The private overhead direction goes from its anatomical axis toward the triangle point.
    pub normal: Vec3,
    /// When it touched: time into the move on the attacker's clock, to the sub-tick.
    pub at: SimDuration,
    /// How far the volume had moved this step when it touched, in metres (see [`SubStep::motion`]).
    /// Zero for a volume that starts the step touching or a private event without travel ordering.
    pub travel: f32,
}

impl HitEvent {
    pub(crate) const PRIVATE_VOLUME: u16 = {
        assert!(crate::MAX_ACTIVE_VOLUMES < u16::MAX as usize);
        u16::MAX
    };
}

/// A swing going through an actor's open perfect-dodge window: a live volume that does something, in a
/// volley that hasn't hit this actor yet, touching its perfect-dodge volume. It lands nothing, and the
/// dodge it fires spends it on this actor ([`HitQuery#perfect-dodges`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DodgedSwing {
    /// Who it went through.
    pub dodger: ActorId,
    pub attacker: ActorId,
    /// Which playing of the attacker's move.
    pub instance: u32,
    /// The hit group it names.
    pub group: Name,
    /// How many times the group had re-armed when it touched: the volley the dodge spends.
    pub volley: u32,
    /// The volume's place in what the attacker published this step.
    pub volume: u16,
    /// When it touched: time into the attacker's move, to the sub-tick.
    pub at: SimDuration,
    /// How far the volume had moved this step when it touched, in metres. The nearest gets the credit.
    pub travel: f32,
}

/// A volume touching a prop for the first time in a hit group's volley (M7 D3b).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PropHit {
    pub attacker: ActorId,
    /// Which playing of the attacker's move.
    pub instance: u32,
    pub prop: PropId,
    pub group: Name,
    /// How many times the group had re-armed when it touched.
    pub volley: u32,
    /// The volume's place in what the attacker published this step.
    pub volume: u16,
    /// On the prop's surface.
    pub point: Vec3,
    /// How far the volume had moved this step when it touched, in metres. The nearest gets the credit.
    pub travel: f32,
}

/// What hit queries have done so far. Counts only, deterministic, and not in the checksum, since
/// nothing reads them back; `sweeps_capped` and the `_dropped` and `_refused` counts are what to watch.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HitStats {
    /// Volumes swept. A frozen one isn't.
    pub sweeps: u64,
    /// Casts those sweeps made.
    pub sub_steps: u64,
    /// Volumes passed over because their owner's clock stood still.
    pub frozen_skips: u64,
    /// Sweeps [`MAX_SUB_STEPS`] cut short.
    pub sweeps_capped: u64,
    /// Volumes refused for an invalid shape, an empty span or a non-finite root.
    pub invalid_volumes: u64,
    /// Hurtboxes and perfect-dodge volumes casts touched, before records and hit groups.
    pub touches: u64,
    /// Of those, the perfect-dodge volumes.
    pub dodge_touches: u64,
    /// Swings through a perfect dodge past [`MAX_DODGED_SWINGS`], noted next step if they still touch.
    pub swings_dropped: u64,
    /// Hits queued.
    pub events: u64,
    /// Hits on props queued.
    pub prop_hits: u64,
    /// Volumes a collider stopped ([`VolumeSweep::blocked_by`]).
    pub volumes_stopped: u64,
    /// Touches of something in the hurtbox group whose ID isn't a [`HurtboxId`]'s, which hits nobody.
    pub unowned_touches: u64,
    /// Touches a cast had no room for ([`MAX_CAST_RESULTS`]). These hits are lost, unless a later
    /// cast finds them.
    pub results_dropped: u64,
    /// Contacts past [`MAX_CONTACTS`], lost the same way.
    pub contacts_dropped: u64,
    /// Hits past [`MAX_HIT_EVENTS`], which land next tick if the volume still touches.
    pub events_dropped: u64,
    /// Hits refused because [`MAX_HIT_RECORDS`] is full.
    pub hits_refused: u64,
    /// Swings a fired perfect dodge couldn't spend because [`MAX_HIT_RECORDS`] is full.
    pub swings_unspent: u64,
    /// Stopped volumes past [`MAX_STOPPED_VOLUMES`], which sweep on from their next step.
    pub stops_dropped: u64,
}

/// Hit queries: which hurtboxes moves' hit volumes touch each tick, swept so nothing tunnels, and
/// deduped per hit group. Built once with room for everything, so nothing in a step allocates (rule
/// R6), and everything that can change a later result is in the simulation's checksum.
///
/// # A step
///
/// In [`CombatSet::Hits`](crate::CombatSet::Hits), after every actor has moved:
///
/// 1. [`Self::sweep`] for each active volume, by [`ActorId`], then instance, then volume index. Each
///    makes its casts ([`VolumeSweep::walk`] states the rule) and notes what they touched.
///    [`Self::sweep_published`] does this for all an actor's moves published.
/// 2. [`Self::finish_step`] once, even with nothing swept. It puts the contacts in order, applies the
///    hit groups and fills [`Self::events`], which [`CombatSet::Resolve`](crate::CombatSet::Resolve)
///    reads. They stay there until the next step's `finish_step`.
///
/// # Time
///
/// A sweep runs on the owner's clock, in sub-ticks into the move. It covers [`VolumeSweep::from`] to
/// [`VolumeSweep::to`], which whatever publishes the volume clips to the volume's window, so a window
/// opening this tick starts at its first active sub-tick and can't reach back. Each sweep picks up
/// where the last one stopped, however a time scale divides them. A frozen owner
/// ([`OwnerStep::is_frozen`]) makes no casts at all, so it can't hit anything new, even something that
/// walks into it, and can't hit anything again.
///
/// # Hurtboxes
///
/// They're bodies in `Group::Hurtbox`, in the [`PhysicsWorld`], with [`HurtboxId`]s for IDs. A move's
/// hurtbox track sets them with [`HurtboxId::set`], through [`published_hurtbox`], in
/// [`CombatSet::Movement`](crate::CombatSet::Movement), which runs before `Hits`, and the physics world
/// applies a pose at once, so a sweep reads this
/// tick's. A target is tested only where it stands now: a target and a swing crossing each other in
/// one tick meet or miss by the target's end pose. An attacker never touches its own hurtboxes.
///
/// # Order
///
/// Events are nearest first: least [`HitEvent::travel`], how far the volume had moved this step when
/// it touched. Ties go by volume (attacker, then instance, then volume index), then by target, then
/// by hurtbox. Hit groups apply in that order, so when two volumes of a group touch one target, the
/// nearer gets the credit, and when a volume touches two hurtboxes of one target, the nearer does.
///
/// # Hit groups
///
/// A target is hit once per group, per move instance, until the group re-arms. A group re-arms at the
/// ticks its volume lists ([`VolumeSweep::rearm`]), and the number of those a contact has reached is
/// its volley, so a contact counts if its volley is later than the target's last. Records go when a
/// later instance of the same attacker sweeps, or with [`Self::forget_actor`].
///
/// # Perfect dodges
///
/// An invulnerable actor has no hurtboxes to touch, so a dodge can't learn of a swing from hits. While
/// its perfect-dodge window is open it has a perfect-dodge volume instead ([`dodge_body`]), a body in
/// the same group, which the same casts find, so a swing's reach, a wall that stops it, a frozen owner
/// and an attacker's own bodies all count as they do for a hit, at no extra cast. A touch notes a
/// [`DodgedSwing`] ([`Self::dodged`]) if the volume could have landed: it does something
/// ([`VolumeSweep::dodgeable`]), and its group's records don't already have this actor in this volley.
/// The `resolve` module fires the dodge.
///
/// A fired dodge spends the swing it credits: its group has its dodger on record in that volley, as a
/// landed hit would leave it, so it can't land on the dodger or fire another dodge until the group
/// re-arms. A slowdown stretches a swing five times, and one the player perfectly dodged landing anyway
/// would feel like a bug. Nothing else is spent. Plain i-frames write no record, so a swing that outlasts
/// them lands. Nor does a touch that fires nothing, another group, or another attacker's swing on the
/// same step, which didn't get the credit.
///
/// # Props
///
/// In a world with props (M7 D3b), a volume that does something finds those too, by casts of its own, so that a pile of
/// crates takes no room from the fighters among them. A prop is hit once per group and volley as a target is, on a record
/// of its own, and the hits are [`Self::prop_hits`], apart from [`Self::events`]: a prop has no hurtbox, faction or dodge.
/// Only a simulation's own sweeps find them, since it's the one that knows whose each is.
///
/// # Overflow
///
/// Every limit counts in [`HitStats`] and carries on. A full event queue writes no record, so the hit
/// lands next tick if the volume still touches it. A full ledger refuses the hit, since a hit with no
/// record would land again on every tick, and leaves a dodged swing unspent, so it can land when the
/// i-frames end. All of them are far above a fight's needs, so non-zero counts mean they should grow.
///
/// # Example
///
/// ```
/// use sapphire_core::Name;
/// use sapphire_simulation::{ActorId, ActorTransform, Faction, HitQuery, HurtboxId, OwnerStep, VolumeSweep};
/// use sapphire_math::Vec3;
/// use sapphire_moves::{BakedPath, PathSample};
/// use sapphire_physics::{GroupMask, PhysicsWorld, Shape};
/// use sapphire_time::SimDuration;
///
/// let (attacker, target) = (ActorId::from_raw(1).unwrap(), ActorId::from_raw(2).unwrap());
/// let root = ActorTransform::default();
///
/// // A target's chest, a metre up and two metres in front of the attacker.
/// let mut world = PhysicsWorld::new(Vec::new(), 8).unwrap();
/// let chest = HurtboxId::new(target, 0).unwrap();
/// let local = PathSample { translation: [0.0, 1.0, 2.0], ..PathSample::IDENTITY };
/// chest.set(&mut world, Some(Shape::Sphere { radius: 0.25 }), root, local, Faction::NONE).unwrap();
///
/// // A fist that goes three metres forward in a tick, right through it.
/// let samples = [0.0, 3.0].map(|z| PathSample { translation: [0.0, 1.0, z], ..PathSample::IDENTITY });
/// let fist = BakedPath::new(Name::new("fist"), samples.to_vec());
///
/// let mut hits = HitQuery::new();
/// let tick = SimDuration::from_ticks(1);
/// hits.sweep(
///     &world,
///     &VolumeSweep {
///         attacker,
///         faction: Faction::NONE,
///         instance: 1,
///         volume: 0,
///         group: Name::new("jab"),
///         rearm: &[],
///         shape: Shape::Sphere { radius: 0.05 },
///         path: &fist,
///         blocked_by: GroupMask::NONE,
///         dodgeable: true,
///         owner: OwnerStep { delta: tick, reading: tick, root_before: root, root_after: root },
///         from: SimDuration::ZERO,
///         to: tick,
///     },
/// );
/// hits.finish_step();
///
/// let event = hits.events()[0];
/// assert_eq!(event.target, target);
/// // The fist's surface reaches the chest's when its center is 1.7 metres along.
/// assert!((event.travel - 1.7).abs() < 1e-3);
/// assert!(event.point.abs_diff_eq(Vec3::new(0.0, 1.0, 1.75), 1e-3));
/// ```
#[derive(Resource, Debug)]
pub struct HitQuery {
    /// Who each live instance has hit: `(group, target)`, with the latest volley.
    records: Book<(Name, ActorId)>,
    /// Which volumes a collider stopped: `(group, path)`, with the volley it stopped in. A volume's
    /// place in a step's list moves as other windows open and close, and these two don't.
    stopped: Book<(Name, Name)>,
    /// Which props each live instance has hit: `(group, prop)`, with the latest volley.
    knocked: Book<(Name, PropId)>,
    /// This step's touches of props, each prop's nearest per group and volley, emptied by [`Self::finish_step`].
    prop_contacts: Vec<PropHit>,
    /// The latest step's hits on props, in order.
    prop_hits: Vec<PropHit>,
    /// This step's contacts, emptied by [`Self::finish_step`].
    contacts: Vec<HitEvent>,
    /// The latest step's hits, in order.
    events: Vec<HitEvent>,
    /// This step's swings through a perfect dodge so far, one per dodger, the nearest.
    swings: Vec<DodgedSwing>,
    /// The latest step's, by dodger.
    dodged: Vec<DodgedSwing>,
    /// A cast's out buffer. Only ever read back within one cast.
    results: Box<[ShapeHit; MAX_CAST_RESULTS]>,
    stats: HitStats,
    overhead_delivery: Option<overhead::Delivery>,
}

impl Default for HitQuery {
    fn default() -> Self {
        Self::new()
    }
}

impl HitQuery {
    /// Empty, with room reserved for every limit.
    #[must_use]
    pub fn new() -> Self {
        Self {
            records: Book::with_capacity(MAX_HIT_RECORDS),
            stopped: Book::with_capacity(MAX_STOPPED_VOLUMES),
            knocked: Book::with_capacity(MAX_HIT_RECORDS),
            prop_contacts: Vec::with_capacity(MAX_CONTACTS),
            prop_hits: Vec::with_capacity(MAX_CONTACTS),
            contacts: Vec::with_capacity(MAX_CONTACTS),
            events: Vec::with_capacity(MAX_HIT_EVENTS),
            swings: Vec::with_capacity(MAX_DODGED_SWINGS),
            dodged: Vec::with_capacity(MAX_DODGED_SWINGS),
            results: Box::new([ShapeHit::NONE; MAX_CAST_RESULTS]),
            stats: HitStats::default(),
            overhead_delivery: None,
        }
    }

    /// A new fight over retained bounded storage, including delivery history and query scratch.
    pub(crate) fn reset(&mut self) {
        let Self {
            records,
            stopped,
            knocked,
            prop_contacts,
            prop_hits,
            contacts,
            events,
            swings,
            dodged,
            results,
            stats,
            overhead_delivery,
        } = self;
        records.entries.clear();
        stopped.entries.clear();
        knocked.entries.clear();
        prop_contacts.clear();
        prop_hits.clear();
        contacts.clear();
        events.clear();
        swings.clear();
        dodged.clear();
        results.fill(ShapeHit::NONE);
        *stats = HitStats::default();
        *overhead_delivery = None;
    }

    /// After a step that landed a hit, leaves something in what a step empties again or a fight seldom fills, for a
    /// test of [`Self::reset`].
    #[cfg(test)]
    pub(crate) fn leave_something(&mut self, set: crate::MoveSetId) {
        let hit = self.events[0];
        let HitEvent { attacker, instance, group, volley, volume, at, travel, .. } = hit;
        let swing = DodgedSwing { dodger: hit.target, attacker, instance, group, volley, volume, at, travel };
        assert!(self.stopped.write(attacker, instance, (group, group), volley));
        let prop = PropId::for_tests(0, 0);
        assert!(self.knocked.write(attacker, instance, (group, prop), volley));
        let knock = PropHit { attacker, instance, prop, group, volley, volume, point: Vec3::ZERO, travel };
        self.prop_contacts.push(knock);
        self.prop_hits.push(knock);
        self.contacts.push(hit);
        self.swings.push(swing);
        self.dodged.push(swing);
        self.overhead_delivery = Some(overhead::Delivery::unbound([attacker, hit.target], set));
    }

    pub(crate) fn cut_overhead_delivery(&mut self, actor: ActorId) {
        if let Some(delivery) = &mut self.overhead_delivery
            && [delivery.route.attacker, delivery.route.target.actor()].contains(&actor)
        {
            delivery.candidate = None;
            delivery.recorded = None;
        }
    }

    pub(crate) fn private_attack_source(&self, event: &HitEvent) -> Option<overhead::AttackSource> {
        let recorded = self.overhead_delivery?.recorded?;
        (recorded.event == *event).then_some(recorded.source)
    }

    /// Sweeps one volume through this step's span and notes what it touches. See the
    /// [type's docs](Self) for the order to call this in.
    pub fn sweep(&mut self, world: &PhysicsWorld, volume: &VolumeSweep<'_>) {
        self.sweep_excluding((world, &Props::default()), volume, None, false);
    }

    fn sweep_excluding(
        &mut self,
        world: (&PhysicsWorld, &Props),
        volume: &VolumeSweep<'_>,
        omit: Option<ActorId>,
        legacy: bool,
    ) {
        profiling::scope!("HitQuery::sweep");
        // Sweeps come in instance order, so an earlier instance's contacts this step were checked
        // against its records as they were made, and nothing still needs what goes here.
        self.records.retire(volume.attacker, volume.instance);
        self.stopped.retire(volume.attacker, volume.instance);
        self.knocked.retire(volume.attacker, volume.instance);

        if volume.owner.is_frozen() {
            self.stats.frozen_skips += 1;
            return;
        }
        if !volume.is_valid() {
            self.stats.invalid_volumes += 1;
            return;
        }
        self.stats.sweeps += 1;

        let hurtboxes = QueryFilter::new(Group::Hurtbox.mask()).excluding_groups(volume.faction.mark());
        let filter = match HurtboxId::bodies_of(volume.attacker) {
            Some((first, last)) => hurtboxes.excluding_bodies(first, last),
            None => hurtboxes,
        };
        let stop = (volume.group, volume.path.name());
        let mut stopped_in = self.stopped.volley_of(volume.attacker, volume.instance, stop);
        let mut travelled = 0.0;
        let capped = volume.walk_timed(legacy, |sub| {
            self.cast(world, volume, (&filter, omit, legacy), sub, travelled, &mut stopped_in);
            travelled += sub.motion;
        });
        self.stats.sweeps_capped += u64::from(capped);
    }

    /// One sub-step's casts: what stops the volume, then what it touches on the way there.
    fn cast(
        &mut self,
        (world, props): (&PhysicsWorld, &Props),
        volume: &VolumeSweep<'_>,
        (filter, omit, legacy): (&QueryFilter, Option<ActorId>, bool),
        sub: &SubStep,
        travelled: f32,
        stopped_in: &mut Option<u32>,
    ) {
        // A stopped volume starts again when its group re-arms.
        if stopped_in.is_some_and(|volley| volume.volley_at(sub.from) <= volley) {
            return;
        }
        self.stats.sub_steps += 1;

        let delta = sub.end.position - sub.start.position;
        let length = delta.length();
        let still = length < MIN_CAST;
        let (direction, mut distance) =
            if still { (STILL_DIRECTION, STILL_CAST) } else { (delta / length, length) };
        // Halfway between the two rotations: the rule's limit on turning bounds the error each way.
        let rotation = det::quat_nlerp(sub.start.rotation, sub.end.rotation, 0.5);
        let pose = Pose::new(sub.start.position, rotation);
        let touch =
            |share: f32| Touch { at: time_along(sub, share, legacy), travel: travelled + sub.motion * share };

        if volume.blocked_by != GroupMask::NONE {
            let walls = QueryFilter { groups: volume.blocked_by, ..*filter }
                .excluding(crate::controller::actor_body(volume.attacker));
            if let Some(wall) = world.cast_shape(&volume.shape, pose, direction, distance, &walls) {
                distance = wall.distance;
                let volley = volume.volley_at(touch(if still { 0.0 } else { distance / length }).at);
                *stopped_in = Some(volley);
                self.stats.volumes_stopped += 1;
                let stop = (volume.group, volume.path.name());
                if !self.stopped.write(volume.attacker, volume.instance, stop, volley) {
                    self.stats.stops_dropped += 1;
                }
            }
        }

        let found =
            world.cast_shape_all(&volume.shape, pose, direction, distance, filter, &mut *self.results);
        self.stats.results_dropped += (found.found - found.written) as u64;
        self.stats.touches += found.written as u64;
        for index in 0..found.written {
            let mut hit = self.results[index];
            let HitTarget::Body(body) = hit.target else {
                self.stats.unowned_touches += 1;
                continue;
            };
            if let Some(dodger) = dodger_of(body) {
                self.stats.dodge_touches += 1;
                let share = if still { 0.0 } else { (hit.distance / length).min(1.0) };
                self.note_swing(volume, dodger, touch(share));
                continue;
            }
            let Some(hurtbox) = HurtboxId::from_body(body) else {
                self.stats.unowned_touches += 1;
                continue;
            };
            if Some(hurtbox.actor()) == omit {
                continue;
            }
            if still && hit.started_overlapping && hit.normal == -direction {
                // Physics' answer for a box with no core to measure from, back along a cast that went
                // nowhere: the line between the centers says more.
                let center = world.body_pose(body).map_or(hit.point, |pose| pose.position);
                hit.normal = (sub.start.position - center).try_normalize().unwrap_or(direction);
            }
            let share = if still { 0.0 } else { (hit.distance / length).min(1.0) };
            self.note_contact(volume, hurtbox, &hit, touch(share));
        }

        if volume.dodgeable && !props.there().is_empty() {
            let filter = QueryFilter::new(Group::Prop.mask());
            let found =
                world.cast_shape_all(&volume.shape, pose, direction, distance, &filter, &mut *self.results);
            self.stats.results_dropped += (found.found - found.written) as u64;
            for index in 0..found.written {
                let hit = self.results[index];
                let Some(prop) = prop_of(hit.target).and_then(|slot| props.holder(slot)) else { continue };
                let share = if still { 0.0 } else { (hit.distance / length).min(1.0) };
                self.note_prop(volume, prop, hit.point, touch(share));
            }
        }
    }

    /// [`Self::note_contact`], for a prop.
    fn note_prop(
        &mut self,
        volume: &VolumeSweep<'_>,
        prop: PropId,
        point: Vec3,
        Touch { at, travel }: Touch,
    ) {
        let VolumeSweep { attacker, instance, group, volume: index, .. } = *volume;
        let volley = volume.volley_at(at);
        if self.knocked.volley_of(attacker, instance, (group, prop)).is_some_and(|last| last >= volley) {
            return;
        }
        let hit = PropHit { attacker, instance, prop, group, volley, volume: index, point, travel };
        let same = |known: &PropHit| {
            (known.attacker, known.instance, known.group, known.volley, known.prop)
                == (attacker, instance, group, volley, prop)
        };
        match self.prop_contacts.iter().position(same) {
            Some(slot) if prop_order(&hit, &self.prop_contacts[slot]) == Ordering::Less => {
                self.prop_contacts[slot] = hit;
            }
            Some(_) => {}
            None if self.prop_contacts.len() >= MAX_CONTACTS => self.stats.contacts_dropped += 1,
            None => self.prop_contacts.push(hit),
        }
    }

    /// Keeps a touch if the records let it through, and only its target's nearest per group and volley.
    fn note_contact(
        &mut self,
        volume: &VolumeSweep<'_>,
        hurtbox: HurtboxId,
        hit: &ShapeHit,
        Touch { at, travel }: Touch,
    ) {
        let volley = volume.volley_at(at);
        let target = hurtbox.actor();
        let contact = HitEvent {
            attacker: volume.attacker,
            instance: volume.instance,
            target,
            hurtbox: hurtbox.index(),
            group: volume.group,
            volley,
            volume: volume.volume,
            point: hit.point,
            normal: hit.normal,
            at,
            travel,
        };
        self.record_contact(contact);
    }

    fn record_contact(&mut self, contact: HitEvent) -> bool {
        let key = (contact.group, contact.target);
        if self
            .records
            .volley_of(contact.attacker, contact.instance, key)
            .is_some_and(|last| last >= contact.volley)
        {
            return false;
        }
        let same = self.contacts.iter().position(|known| {
            known.attacker == contact.attacker
                && known.instance == contact.instance
                && known.group == contact.group
                && known.volley == contact.volley
                && known.target == contact.target
        });
        match same {
            Some(slot) if order(&contact, &self.contacts[slot]) == Ordering::Less => {
                self.contacts[slot] = contact;
                true
            }
            Some(_) => false,
            None if self.contacts.len() >= MAX_CONTACTS => {
                self.stats.contacts_dropped += 1;
                false
            }
            None => {
                self.contacts.push(contact);
                true
            }
        }
    }

    fn stage_overhead_contact(&mut self) {
        let Some(delivery) = &mut self.overhead_delivery else { return };
        let Some(candidate) = delivery.candidate.take() else { return };
        let event = candidate.event;
        let dodged = self.swings.iter().any(|swing| {
            swing.attacker == event.attacker
                && swing.dodger == event.target
                && swing.instance == event.instance
                && swing.group == event.group
                && swing.volley == event.volley
        });
        let pair = [event.attacker, event.target];
        if dodged
            || self
                .contacts
                .iter()
                .any(|other| pair.contains(&other.attacker) || pair.contains(&other.target))
        {
            return;
        }

        self.records.retire(event.attacker, event.instance);
        self.stopped.retire(event.attacker, event.instance);
        if self.record_contact(event) {
            self.overhead_delivery.as_mut().expect("private delivery exists").recorded = Some(candidate);
        }
    }

    /// Keeps a touch of a perfect-dodge volume if the swing could have landed, and only its dodger's
    /// nearest.
    fn note_swing(&mut self, volume: &VolumeSweep<'_>, dodger: ActorId, Touch { at, travel }: Touch) {
        if !volume.dodgeable {
            return;
        }
        let volley = volume.volley_at(at);
        let last = self.records.volley_of(volume.attacker, volume.instance, (volume.group, dodger));
        if last.is_some_and(|last| last >= volley) {
            return;
        }
        let swing = DodgedSwing {
            dodger,
            attacker: volume.attacker,
            instance: volume.instance,
            group: volume.group,
            volley,
            volume: volume.volume,
            at,
            travel,
        };
        match self.swings.iter().position(|known| known.dodger == dodger) {
            // Sweeps come in a fixed order, so among equals the first stays, whatever a sort would do.
            Some(slot) => {
                if swing.travel.total_cmp(&self.swings[slot].travel) == Ordering::Less {
                    self.swings[slot] = swing;
                }
            }
            None if self.swings.len() >= MAX_DODGED_SWINGS => self.stats.swings_dropped += 1,
            None => self.swings.push(swing),
        }
    }

    /// Ends the step's sweeps: orders their contacts, applies the hit groups and replaces
    /// [`Self::events`] and [`Self::dodged`]. Call it every step.
    pub fn finish_step(&mut self) {
        profiling::scope!("HitQuery::finish_step");
        self.stage_overhead_contact();
        self.swings.sort_unstable_by_key(|swing| swing.dodger);
        std::mem::swap(&mut self.swings, &mut self.dodged);
        self.swings.clear();
        self.contacts.sort_unstable_by(order);
        self.events.clear();
        for contact in self.contacts.drain(..) {
            let key = (contact.group, contact.target);
            let last = self.records.volley_of(contact.attacker, contact.instance, key);
            if last.is_some_and(|last| last >= contact.volley) {
                continue;
            }
            if self.events.len() >= MAX_HIT_EVENTS {
                self.stats.events_dropped += 1;
                continue;
            }
            if self.records.write(contact.attacker, contact.instance, key, contact.volley) {
                self.events.push(contact);
                self.stats.events += 1;
            } else {
                self.stats.hits_refused += 1;
            }
        }
        self.prop_contacts.sort_unstable_by(prop_order);
        self.prop_hits.clear();
        for hit in self.prop_contacts.drain(..) {
            let key = (hit.group, hit.prop);
            if self.knocked.volley_of(hit.attacker, hit.instance, key).is_some_and(|last| last >= hit.volley)
            {
                continue;
            }
            if self.knocked.write(hit.attacker, hit.instance, key, hit.volley) {
                self.prop_hits.push(hit);
                self.stats.prop_hits += 1;
            } else {
                self.stats.hits_refused += 1;
            }
        }
    }

    /// The latest step's hits on props, nearest first, as [`Self::events`] are.
    #[must_use]
    pub fn prop_hits(&self) -> &[PropHit] {
        &self.prop_hits
    }

    /// Forgets what hit a prop that's been taken out, as [`Self::forget_actor`] does for an actor.
    pub(crate) fn forget_prop(&mut self, prop: PropId) {
        self.knocked.forget(|entry| entry.key.1 == prop);
    }

    /// The latest step's hits, in the order the [type's docs](Self) state.
    #[must_use]
    pub fn events(&self) -> &[HitEvent] {
        &self.events
    }

    /// The latest step's swings through an open perfect-dodge window, by dodger: the
    /// [type's docs](Self#perfect-dodges) say which count.
    #[must_use]
    pub fn dodged(&self) -> &[DodgedSwing] {
        &self.dodged
    }

    /// Spends a swing a fired perfect dodge went through: see the [type's docs](Self#perfect-dodges).
    pub(crate) fn spend_swing(&mut self, swing: &DodgedSwing) {
        let key = (swing.group, swing.dodger);
        if !self.records.write(swing.attacker, swing.instance, key, swing.volley) {
            self.stats.swings_unspent += 1;
        }
    }

    /// Forgets everything about an actor, as attacker and as target, when it despawns. IDs are never
    /// reused, so this only gives the room back. Allocates nothing.
    pub fn forget_actor(&mut self, actor: ActorId) {
        self.cut_overhead_delivery(actor);
        self.records.forget(|entry| entry.attacker == actor || entry.key.1 == actor);
        self.stopped.forget(|entry| entry.attacker == actor);
        self.knocked.forget(|entry| entry.attacker == actor);
    }

    /// Forgets what an actor's own swings have hit, as a teleport cuts them off. Allocates nothing.
    pub(crate) fn forget_swings(&mut self, attacker: ActorId) {
        self.cut_overhead_delivery(attacker);
        self.records.forget(|entry| entry.attacker == attacker);
        self.stopped.forget(|entry| entry.attacker == attacker);
        self.knocked.forget(|entry| entry.attacker == attacker);
    }

    /// The swings on record as having hit `target`, or been dodged by it: each attacker and instance.
    pub(crate) fn swings_on(&self, target: ActorId) -> impl Iterator<Item = (ActorId, u32)> + '_ {
        let on = self.records.entries.iter().filter(move |entry| entry.key.1 == target);
        on.map(|entry| (entry.attacker, entry.instance))
    }

    /// Forgets what one swing did to `target`. Allocates nothing.
    pub(crate) fn forget_swing_on(&mut self, target: ActorId, (attacker, instance): (ActorId, u32)) {
        self.records.forget(|entry| {
            entry.key.1 == target && entry.attacker == attacker && entry.instance == instance
        });
    }

    /// How many targets are on record now.
    #[must_use]
    pub fn record_count(&self) -> usize {
        self.records.entries.len()
    }

    /// The counters so far (rule R9).
    #[must_use]
    pub fn stats(&self) -> HitStats {
        self.stats
    }

    /// Writes everything that can change a later result, as canonical bytes. The books are sorted and
    /// the events in their stated order, so none of this depends on the order things happened in
    /// memory.
    pub(crate) fn write_canonical(&self, hasher: &mut StateHasher) {
        self.records.write_canonical(hasher, |hasher, (group, target)| {
            hasher.u64(group.as_u64());
            hasher.u32(target.raw());
        });
        self.stopped.write_canonical(hasher, |hasher, (group, path)| {
            hasher.u64(group.as_u64());
            hasher.u64(path.as_u64());
        });
        hasher.u32(self.contacts.len() as u32);
        for event in self.contacts.iter().chain(&self.events) {
            write_event(hasher, event);
        }
        hasher.u32(self.events.len() as u32);
        hasher.u32(self.swings.len() as u32);
        for swing in self.swings.iter().chain(&self.dodged) {
            write_swing(hasher, swing);
        }
        hasher.u32(self.dodged.len() as u32);
        // Nothing until a prop is hit, so a run without any keeps its checksums.
        if !(self.knocked.entries.is_empty() && self.prop_contacts.is_empty() && self.prop_hits.is_empty()) {
            hasher.bytes(b"props");
            self.knocked.write_canonical(hasher, |hasher, (group, prop)| {
                hasher.u64(group.as_u64());
                hasher.u32(prop.slot().0);
            });
            hasher.u32(self.prop_contacts.len() as u32);
            for hit in self.prop_contacts.iter().chain(&self.prop_hits) {
                write_prop_hit(hasher, hit);
            }
            hasher.u32(self.prop_hits.len() as u32);
        }
    }
}

fn write_event(hasher: &mut StateHasher, event: &HitEvent) {
    hasher.u32(event.attacker.raw());
    hasher.u32(event.instance);
    hasher.u32(event.target.raw());
    hasher.u8(event.hurtbox);
    hasher.u64(event.group.as_u64());
    hasher.u32(event.volley);
    hasher.u16(event.volume);
    hasher.vec3(event.point);
    hasher.vec3(event.normal);
    hasher.u64(event.at.as_subticks());
    hasher.f32(event.travel);
}

fn write_prop_hit(hasher: &mut StateHasher, hit: &PropHit) {
    hasher.u32(hit.attacker.raw());
    hasher.u32(hit.instance);
    // Its number says which it is among those there now. How many were ever made before it is nobody's state.
    hasher.u32(hit.prop.slot().0);
    hasher.u64(hit.group.as_u64());
    hasher.u32(hit.volley);
    hasher.u16(hit.volume);
    hasher.vec3(hit.point);
    hasher.f32(hit.travel);
}

fn write_swing(hasher: &mut StateHasher, swing: &DodgedSwing) {
    hasher.u32(swing.dodger.raw());
    hasher.u32(swing.attacker.raw());
    hasher.u32(swing.instance);
    hasher.u64(swing.group.as_u64());
    hasher.u32(swing.volley);
    hasher.u16(swing.volume);
    hasher.u64(swing.at.as_subticks());
    hasher.f32(swing.travel);
}

/// Where along its step's sweep a volume touched something.
#[derive(Clone, Copy)]
struct Touch {
    /// Time into the move, to the sub-tick.
    at: SimDuration,
    /// How far the volume had moved this step, in metres.
    travel: f32,
}

/// The time a share of the way through a sub-step, to the sub-tick. A re-arm ends a sub-step, so only a
/// touch at its very end has that time: one short of it is still in the volley before. Replay files from
/// before exact timing have that one rounded to the end too.
fn time_along(sub: &SubStep, share: f32, legacy: bool) -> SimDuration {
    let (from, to) = (sub.from.as_subticks(), sub.to.as_subticks());
    let span = to - from;
    let last = if share < 1.0 && !legacy { span.saturating_sub(1) } else { span };
    SimDuration::from_subticks(from + ((span as f32 * share).round() as u64).min(last))
}

/// The stated order, total so sorting needs no stability: nearest, then the volume (attacker, instance,
/// index), then target, then hurtbox. What follows only separates contacts that can't both matter.
fn order(a: &HitEvent, b: &HitEvent) -> Ordering {
    a.travel
        .total_cmp(&b.travel)
        .then_with(|| a.attacker.cmp(&b.attacker))
        .then_with(|| a.instance.cmp(&b.instance))
        .then_with(|| a.volume.cmp(&b.volume))
        .then_with(|| a.target.cmp(&b.target))
        .then_with(|| a.hurtbox.cmp(&b.hurtbox))
        .then_with(|| a.at.cmp(&b.at))
        .then_with(|| a.group.cmp(&b.group))
        .then_with(|| a.volley.cmp(&b.volley))
}

/// The same order, among hits on props.
fn prop_order(a: &PropHit, b: &PropHit) -> Ordering {
    let place = |hit: &PropHit| (hit.attacker, hit.instance, hit.volume, hit.prop, hit.group, hit.volley);
    a.travel.total_cmp(&b.travel).then_with(|| place(a).cmp(&place(b)))
}
