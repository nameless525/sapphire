//! An enemy's brain (spec §5.22, "Enemy AI", M2 G6): what presses an enemy's intents and tilts its
//! stick, so nothing past this file knows it isn't a player. Its moves are documents like anyone's, the
//! move system runs them, and its tuning ([`sapphire_moves::BrainDef`]) is one of the brains its kind of
//! enemy's document names (M3 B3), which goes in beside the set its fighters play
//! ([`crate::Simulation::add_enemy`]) and so reaches a replay's `tables_hash`. A fighter fights with one
//! of them at a time ([`Brain::mind`]): the first, until a phase of its health or a script says otherwise.
//!
//! It has two faces, as the controller does. [`step_brain`] is one brain for one tick, plain values in
//! and out with no ECS. [`Brain`] is the component every pooled actor carries, off until
//! [`crate::Simulation::give_brain`], and `think` runs it in [`crate::CombatSet::Intents`], in ID order,
//! after the buttons have gone in.
//!
//! # The rhythm
//!
//! A first guess at Zenless Zone Zero's common enemies, for the maintainer's Feel review 3 to move:
//!
//! 1. **Keep a distance** ([`BrainState::Pacing`]): walk in from past
//!    [`Spacing::far`](sapphire_moves::Spacing), back off from inside `near`, and between them stand or
//!    circle, by a drawn `circle_share`, facing the target throughout.
//! 2. **Pick an attack:** once its drawn `patience` has run out, each attack scores
//!    [`BrainAttack::score`](sapphire_moves::BrainAttack::score), from the distance, what the target is
//!    doing and how lately it was used, and one is drawn in proportion. If nothing scores, it keeps
//!    walking and asks again next tick, drawing nothing.
//! 3. **Commit** ([`BrainState::Attacking`]): the press starts the move on the same step, and the move's
//!    own telegraph and warp do the rest.
//! 4. **Rest** ([`BrainState::Resting`], for a drawn `rest`): the player's opening, with a new patience to
//!    follow.
//!
//! Over all of them, a move it didn't press is a **reaction** ([`BrainState::Reacting`]): it presses
//! nothing and pushes nothing until that's over, but `rise`, drawn when a knockdown starts. Whatever hits
//! it next, a poise break lying down included, is a new reaction, which draws for itself. It then stands
//! for a drawn `recover`, shorter than a rest, and **keeps the patience it had:** a reaction doesn't put
//! off its next attack, or a string of light hits landing every second would hold it off for good, as long
//! as a hit lands before it's ready to try again. **Defeat** ([`BrainState::Defeated`]) ends everything. A
//! target that's gone or defeated, with nobody else to turn on, leaves it standing.
//!
//! # How it gets there (M3 P3)
//!
//! Given a navmesh, a brain that's walking asks [`sapphire_nav::Navigation::way`]. While the line to its
//! foe is clear it steers straight, as a brain on no navmesh always does, and keeps no route. Once a wall's
//! in the way it walks the route round, facing where it's going, and **presses nothing**, however near its
//! foe is, since a swing at a wall is no use. Whoever's on the mesh and has no way to its foe stands.
//! The module `crowd` leans whatever stick comes of that, so a crowd spreads out.
//!
//! # On patrol (M3 P3)
//!
//! A brain given a patrol (the module `patrol`, [`crate::Simulation::give_patrol`]) starts
//! [`BrainState::Watching`]: it walks from point to point, by the same `way`, and has no foe at all until
//! one comes within its [`BrainWatch::sight`](sapphire_moves::BrainWatch::sight) with a clear line. Then
//! it fights as anyone does, and only that foe, until it falls or gets past `lose`, when it goes back to
//! the point it was headed for. Being hit by someone it hasn't noticed gets a reaction out of it, and no
//! more: noticing is by sight.
//!
//! # Who it fights
//!
//! A brain picks its own foe (`choose_foe`): the nearest across the ground of whoever's hostile, up and on
//! the field, by `STAY_ON_FOE` in favour of the one it has. It looks while it's pacing or resting, and
//! otherwise only when its foe has gone, so an attack finishes on who it started on. There's no draw in it
//! and it's no director: who gets to attack when several could is [`crate::encounter`]'s attack tokens, for
//! a brain an encounter spawned ([`Seen::may_attack`]), which hold back the press and leave the rest alone.
//!
//! # What it reads
//!
//! Only what a player reads off a screen: where things stand, what's playing and how far through
//! ([`TargetDoing`]). It reads no hit volume, no ring and no timer of its target's, and it writes
//! nothing but its own actor's ring, stick, aim and facing, so which brain goes first changes nothing
//! but the order of draws, which is ID order.
//!
//! # Time
//!
//! Its clock is its owner's, in whole sub-ticks. A frozen clock (`last_delta` zero) stops it: it decides
//! nothing and no timer runs down, because they're all readings of that clock. So hitstop spends none of
//! its patience and none of its rest.
//!
//! # Why a plain `enum` and not `statig`
//!
//! The spec named `statig`, and it was tried: it runs without allocating and its generated `State` can
//! be `Copy`. What it would bring is a macro, five build-time crates (one, `proc-macro-error2`, with a
//! future-incompatibility warning on every build) and a machine that isn't `Copy`, whose state can be read
//! but not written and has a private `initialized` flag beside it, so the checksum's per-field flip test
//! can't flip it. What it's for, nested states and entry and exit actions, has nothing to do here: what
//! overrides everything is two `if`s ahead of a `match`, and the states are five.

use sapphire_core::Name;
use sapphire_ecs::prelude::*;
use sapphire_math::{Pcg32, Vec3, det};
use sapphire_moves::{BrainDef, BrainWatch, MAX_BRAIN_ATTACKS, MoveSet, Phase, TargetDoing, TickRange};
use sapphire_nav::Way;
use sapphire_time::{SimDuration, SimTime};

use crate::actions::{Controls, Stick};
use crate::actors::{ActorId, ActorTable};
use crate::controller::{CharacterController, ControllerDrive, in_water};
use crate::crowd::Crowd;
use crate::encounter::SimZone;
use crate::faction::Faction;
use crate::intents::IntentRing;
use crate::movement::ActorTransform;
use crate::moves::{MoveLibrary, MoveOutput, MoveRunner, MoveStats, WarpTarget};
use crate::navigation::{SimNavigation, WalkPath};
use crate::party::Party;
use crate::patrol::{PatrolWalk, Patrols};
use crate::resolve::Fighter;
use crate::simulation::SimRng;
use crate::targeting::{LockCandidates, TargetCandidate};

/// Under this many metres across the ground, two roots give no direction: it stands where it is.
const MIN_SEPARATION: f32 = 1e-4;

/// How many metres nearer than its foe another has to be for a brain to turn on them, so two standing
/// about equally far don't have it dithering.
const STAY_ON_FOE: f32 = 1.5;

/// How near a patrol's point it has to come, in metres across the ground, to go on to the next. Enough
/// that two on one patrol, who keep apart, both get past it.
const NEAR_POINT: f32 = 0.6;

/// What a brain is doing. A plain value in the checksum: the [module docs](self) say why it's this.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BrainState {
    /// Keeping its distance, and looking for an attack once its patience has run out.
    Pacing,
    /// Playing the attack it pressed: `serial` says which playing, of the actor's moves.
    Attacking { serial: u32 },
    /// Standing after an attack or a reaction, until `until`.
    Resting { until: SimTime },
    /// Playing a move it didn't press. It presses `rise` at `rise_at` ticks into it, if that's set.
    Reacting { serial: u32, rise_at: Option<u32> },
    /// Out of health. Nothing ends this.
    Defeated,
    /// Walking its patrol, with no foe, and looking for one.
    Watching,
}

impl Default for BrainState {
    /// Resting with nothing to wait for, so its first tick draws its first patience.
    fn default() -> Self {
        Self::Resting { until: SimTime::ZERO }
    }
}

/// An actor's brain: all it carries from tick to tick. Every pooled actor has one, off until
/// [`crate::Simulation::give_brain`]. See the [module docs](self).
#[derive(Component, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Brain {
    pub(crate) on: bool,
    /// The foe it's fighting: [`choose_foe`]'s last answer. It keeps the last one when there's nobody
    /// left to choose, so a brain stands over who it beat rather than losing sight of them.
    pub(crate) target: Option<ActorId>,
    pub(crate) state: BrainState,
    /// When it next looks for an attack, on its own clock. A reaction leaves this where it is.
    pub(crate) patience_until: SimTime,
    /// Which way it's circling: 1 is to its left as it faces its target, −1 its right, and 0 it stands.
    pub(crate) circle: i8,
    /// What it's pushing: frozen steps push it too, so `Controls` doesn't flicker.
    pub(crate) stick: Stick,
    /// When it last chose each attack, in [`BrainDef::attacks`]' order, on its own clock.
    pub(crate) last_used: [Option<SimTime>; MAX_BRAIN_ATTACKS],
    /// Which of the zone's encounters spawned it, whose tokens it has to ask for. None for anyone else.
    pub(crate) encounter: Option<u8>,
    /// Its place on its patrol, if it has one: where it goes back to, once it has lost its foe.
    pub(crate) patrol: Option<PatrolWalk>,
    /// Which of its kind of enemy's brains it fights with, as a place in
    /// [`sapphire_moves::EnemyMind::brains`]: 0, the one each starts with, until a phase or a script changes
    /// it (M3 B3).
    pub(crate) mind: u8,
}

impl Brain {
    /// Whether it's thinking at all.
    #[must_use]
    pub const fn is_on(&self) -> bool {
        self.on
    }

    /// Whether it's on an attack it chose: what a director's token lets it do ([`crate::encounter`]).
    #[must_use]
    pub const fn is_attacking(&self) -> bool {
        matches!(self.state, BrainState::Attacking { .. })
    }

    /// Who it's fighting.
    #[must_use]
    pub const fn target(&self) -> Option<ActorId> {
        self.target
    }

    /// Which of its kind's brains it fights with, as a place in `EnemyMind::brains`: a phase or a script's
    /// `set_brain` changes it.
    #[must_use]
    pub const fn mind(&self) -> u8 {
        self.mind
    }

    /// Fights with the brain at `place` from its next tick. What it's doing carries on, and so does its
    /// patience; what it remembers of its attacks goes, since those were another brain's. One that isn't
    /// thinking keeps none: what it's given is the brain its phase names ([`MoveLibrary::brain_for`]).
    pub(crate) fn change_mind(&mut self, place: u8) {
        if self.on && self.mind != place {
            self.mind = place;
            self.last_used = [None; MAX_BRAIN_ATTACKS];
        }
    }

    /// What it's doing.
    #[must_use]
    pub const fn state(&self) -> BrainState {
        self.state
    }

    /// What it's pushing.
    #[must_use]
    pub const fn stick(&self) -> Stick {
        self.stick
    }

    /// Its place on its patrol, if it has one.
    #[must_use]
    pub const fn patrol(&self) -> Option<PatrolWalk> {
        self.patrol
    }

    /// Whether it might walk this tick, on its clock's `now`, so it has a way to ask for.
    fn may_walk(&self, now: SimTime) -> bool {
        match self.state {
            BrainState::Pacing | BrainState::Watching => true,
            BrainState::Resting { until } => now >= until,
            BrainState::Attacking { .. } | BrainState::Reacting { .. } | BrainState::Defeated => false,
        }
    }

    /// A brain that's pacing, patient until `until`, for timing [`step_brain`] by itself: nothing a step
    /// reaches.
    #[doc(hidden)]
    #[must_use]
    pub fn bench(until: SimTime) -> Self {
        Self { state: BrainState::Pacing, patience_until: until, ..Self::default() }
    }

    /// A brain ready to fight with `def`, at `mind` in its kind of enemy, from its next tick, with its first
    /// patience drawn.
    pub(crate) fn fighting((mind, def): (u8, &BrainDef), now: SimTime, rng: &mut Pcg32) -> Self {
        Self { on: true, mind, patience_until: now + draw_ticks(def.patience, rng), ..Self::default() }
    }
}

/// A move as a brain reads one of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SeenMove {
    pub name: Name,
    /// Which playing this is, of the actor's moves.
    pub serial: u32,
    /// Its start on the owner's clock, including fractional ticks.
    pub started_at: SimTime,
}

/// Its target, as a brain reads it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SeenTarget {
    pub position: Vec3,
    pub doing: TargetDoing,
    pub defeated: bool,
}

/// What a brain reads for one tick. See the [module docs](self).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Seen {
    /// Its clock's reading this step.
    pub now: SimTime,
    /// How far its clock moved this step: zero is frozen.
    pub delta: SimDuration,
    pub position: Vec3,
    pub yaw: f32,
    pub defeated: bool,
    /// Moves it has started, all told: the next to start is one more.
    pub started: u32,
    /// What's playing, as of the last step.
    pub running: Option<SeenMove>,
    /// A reaction starts this step: a hit that froze no one forced it, and it hasn't started yet.
    pub reaction_due: bool,
    /// Its target, if that's alive.
    pub target: Option<SeenTarget>,
    /// Whether it could start an attack: false while its encounter's tokens are all out or resting.
    pub may_attack: bool,
    /// How to get to its target or, with none, to where its patrol's headed: [`Way::Straight`] on no
    /// navmesh, or if it isn't walking this tick.
    pub way: Way,
    /// Where its patrol's headed, if it has no foe and is on one.
    pub point: Option<Vec3>,
}

/// What a brain asks of its actor for one tick.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BrainOutput {
    /// An intent to press, as its place in the set's intents.
    pub press: Option<u32>,
    /// A timed press within this step. Other presses use the current clock reading.
    pub press_at: Option<SimTime>,
    pub stick: Stick,
    /// The yaw to turn toward this tick, already limited to the brain's turn rate.
    pub face: Option<f32>,
    /// It would have looked for an attack, and has no token to start one with.
    pub waiting: bool,
}

/// A length drawn from `range`, from a generator. Draws nothing if it's one length.
fn draw_ticks(range: TickRange, rng: &mut Pcg32) -> SimDuration {
    let extra = if range.max > range.min { rng.below(range.max - range.min + 1) } else { 0 };
    SimDuration::from_ticks(u64::from(range.min + extra))
}

/// The attack to press out of `def`, drawn in proportion to its score, or `None` if none scores, which
/// draws nothing.
fn choose_attack(
    brain: &Brain,
    def: &BrainDef,
    now: SimTime,
    distance: f32,
    doing: TargetDoing,
    rng: &mut Pcg32,
    eligible: &dyn Fn(u32) -> bool,
) -> Option<usize> {
    let mut scores = [0.0_f32; MAX_BRAIN_ATTACKS];
    let mut total = 0.0;
    let mut underflowed = false;
    for (index, (attack, score)) in def.attacks.iter().zip(&mut scores).enumerate() {
        if !eligible(attack.intent()) {
            continue;
        }
        let since = brain.last_used[index].map(|used| now.since(used));
        *score = attack.score(distance, doing, since);
        total += *score;
        underflowed |= *score == 0.0 && attack.score_wide(distance, doing, since) > 0.0;
    }
    // Keep ordinary replay arithmetic unchanged. Exceptional authored magnitudes need a wider
    // product and total: infinity minus infinity would otherwise always fall through to the end,
    // while a subnormal total rounds the random draw to too few distinct positions.
    if !total.is_finite() || total.is_subnormal() || underflowed {
        let mut wide = [0.0_f64; MAX_BRAIN_ATTACKS];
        let mut total_wide = 0.0;
        for (index, attack) in def.attacks.iter().enumerate() {
            if !eligible(attack.intent()) {
                continue;
            }
            let since = brain.last_used[index].map(|used| now.since(used));
            wide[index] = attack.score_wide(distance, doing, since);
            total_wide += wide[index];
        }
        if total_wide <= 0.0 {
            return None;
        }
        let mut left = f64::from(rng.unit_f32()) * total_wide;
        let mut chosen = None;
        for (index, &score) in wide.iter().enumerate().take(def.attacks.len()) {
            if score > 0.0 {
                chosen = Some(index);
                left -= score;
                if left < 0.0 {
                    break;
                }
            }
        }
        return chosen;
    }
    if total <= 0.0 {
        return None;
    }
    let mut left = rng.unit_f32() * total;
    let mut chosen = None;
    for (index, &score) in scores.iter().enumerate().take(def.attacks.len()) {
        if score > 0.0 {
            chosen = Some(index);
            left -= score;
            if left < 0.0 {
                break;
            }
        }
    }
    chosen
}

/// Which way it goes while it keeps its distance: toward or away from the target past the band, and
/// round it within, leaning back to the band's middle so a circle stays one. `to_target` is unit length.
fn pacing_stick(def: &BrainDef, circle: i8, to_target: Vec3, distance: f32) -> Stick {
    let (near, far) = (def.spacing.near, def.spacing.far);
    let (x, z) = if distance > far {
        (to_target.x * def.pace.approach, to_target.z * def.pace.approach)
    } else if distance < near {
        (-to_target.x * def.pace.retreat, -to_target.z * def.pace.retreat)
    } else if circle != 0 {
        let sum = near + far;
        let middle = if sum.is_finite() { sum * 0.5 } else { near * 0.5 + far * 0.5 };
        let lean = (distance - middle) / (far - near) * 2.0;
        let round = f32::from(circle);
        // To the left of the way to the target, with 0 yaw facing +Z and +X on its left: (z, −x).
        let tangent = Vec3::new(to_target.z * round, 0.0, -to_target.x * round);
        let along = tangent + to_target * lean;
        (along.x * def.pace.circle, along.z * def.pace.circle)
    } else {
        (0.0, 0.0)
    };
    Stick::from_axes(x, z)
}

/// Runs one brain for one tick of its owner's clock: see the [module docs](self). **Frozen is
/// [`Seen::delta`] zero,** which reaches none of this: the caller doesn't call it.
pub fn step_brain(brain: &mut Brain, def: &BrainDef, seen: &Seen, rng: &mut Pcg32) -> BrainOutput {
    decide(brain, def, seen, rng, &|_| true, None)
}

fn decide(
    brain: &mut Brain,
    def: &BrainDef,
    seen: &Seen,
    rng: &mut Pcg32,
    eligible: &dyn Fn(u32) -> bool,
    legacy_cursor: Option<SimTime>,
) -> BrainOutput {
    if seen.defeated {
        brain.state = BrainState::Defeated;
    }
    if let BrainState::Defeated = brain.state {
        brain.stick = Stick::CENTER;
        return BrainOutput::default();
    }
    // Pressing now would read the reaction as the attack it pressed, by its serial.
    if seen.reaction_due {
        brain.stick = Stick::CENTER;
        return BrainOutput::default();
    }

    let pressed = match brain.state {
        BrainState::Attacking { serial } => Some(serial),
        _ => None,
    };
    if let Some(running) = seen.running
        && Some(running.serial) != pressed
    {
        let known = matches!(brain.state, BrainState::Reacting { serial, .. } if serial == running.serial);
        if !known {
            let rise_at = def.rise.filter(|rise| rise.during() == running.name).map(|rise| {
                let span = rise.to - rise.from;
                rise.from + if span > 1 { rng.below(span) } else { 0 }
            });
            brain.state = BrainState::Reacting { serial: running.serial, rise_at };
        }
    }

    let mut output = BrainOutput::default();
    match brain.state {
        BrainState::Defeated => {}
        BrainState::Reacting { serial, rise_at } => {
            let Some(running) = seen.running else {
                return stand_for(brain, def, seen, def.recover, rng);
            };
            let crossing = rise_at.and_then(|at| {
                // Earlier recordings predicted one whole tick and pressed at the reading.
                if let Some(cursor) = legacy_cursor {
                    return (cursor.since(running.started_at).whole_ticks() + 1 >= u64::from(at))
                        .then_some(seen.now);
                }
                let at = running.started_at + SimDuration::from_ticks(u64::from(at));
                (at <= seen.now).then_some(at)
            });
            if let Some(crossing) = crossing {
                output.press = def.rise.map(|rise| rise.intent());
                output.press_at = Some(crossing);
                brain.state = BrainState::Reacting { serial, rise_at: None };
            }
        }
        BrainState::Attacking { .. } => {
            if seen.running.is_none() {
                let output = stand_for(brain, def, seen, def.rest, rng);
                if let BrainState::Resting { until } = brain.state {
                    brain.patience_until = until + draw_ticks(def.patience, rng);
                }
                return output;
            }
        }
        BrainState::Resting { until } => {
            if seen.now >= until {
                start_pacing(brain, def, rng);
                return pace(brain, def, seen, rng, eligible);
            }
            output.face = facing(def, seen);
        }
        BrainState::Pacing => return pace(brain, def, seen, rng, eligible),
        BrainState::Watching => return watch(brain, def, seen, rng, eligible),
    }
    brain.stick = output.stick;
    output
}

/// Starts keeping its distance, drawing which way it circles.
fn start_pacing(brain: &mut Brain, def: &BrainDef, rng: &mut Pcg32) {
    brain.state = BrainState::Pacing;
    brain.circle =
        if rng.unit_f32() < def.pace.circle_share { if rng.below(2) == 0 { 1 } else { -1 } } else { 0 };
}

/// Starts standing for a length drawn from `range`, and says what that asks of this tick.
fn stand_for(
    brain: &mut Brain,
    def: &BrainDef,
    seen: &Seen,
    range: TickRange,
    rng: &mut Pcg32,
) -> BrainOutput {
    brain.state = BrainState::Resting { until: seen.now + draw_ticks(range, rng) };
    brain.stick = Stick::CENTER;
    BrainOutput { face: facing(def, seen), ..BrainOutput::default() }
}

/// Where a target stands from here across the ground, as a unit direction and metres, if it's alive and
/// not on top of this actor.
fn way_to_target(seen: &Seen) -> Option<(Vec3, f32)> {
    let target = seen.target.filter(|target| !target.defeated)?;
    let apart = target.position - seen.position;
    let distance = (apart.x * apart.x + apart.z * apart.z).sqrt();
    (distance > MIN_SEPARATION).then(|| (Vec3::new(apart.x / distance, 0.0, apart.z / distance), distance))
}

/// The yaw to turn toward this tick, to keep facing the target at the brain's own rate.
fn facing(def: &BrainDef, seen: &Seen) -> Option<f32> {
    let (to_target, _) = way_to_target(seen)?;
    let rate = def.pace.turn_rate_degrees.to_radians();
    Some(det::turn_towards(seen.yaw, det::yaw_of_direction(to_target), rate * seen.delta.as_secs_f32()))
}

/// The yaw to turn toward this tick, to face the way it's walking at the brain's own rate.
fn facing_along(def: &BrainDef, seen: &Seen, direction: Vec3) -> f32 {
    let rate = def.pace.turn_rate_degrees.to_radians();
    det::turn_towards(seen.yaw, det::yaw_of_direction(direction), rate * seen.delta.as_secs_f32())
}

/// One tick of [`BrainState::Watching`]: on to its foe if it has noticed one, and otherwise along its
/// patrol.
fn watch(
    brain: &mut Brain,
    def: &BrainDef,
    seen: &Seen,
    rng: &mut Pcg32,
    eligible: &dyn Fn(u32) -> bool,
) -> BrainOutput {
    if seen.target.is_some() {
        brain.patience_until = seen.now + draw_ticks(def.patience, rng);
        start_pacing(brain, def, rng);
        return pace(brain, def, seen, rng, eligible);
    }
    brain.stick = Stick::CENTER;
    let (Some(BrainWatch { walk, .. }), Some(point)) = (def.watch, seen.point) else {
        return BrainOutput::default();
    };
    let apart = point - seen.position;
    let metres = (apart.x * apart.x + apart.z * apart.z).sqrt();
    let direction = match seen.way {
        Way::Along(direction) => direction,
        Way::Arrived | Way::Waiting => return BrainOutput::default(),
        Way::Straight if metres <= NEAR_POINT => return BrainOutput::default(),
        Way::Straight => Vec3::new(apart.x / metres, 0.0, apart.z / metres),
    };
    brain.stick = Stick::from_axes(direction.x * walk, direction.z * walk);
    BrainOutput {
        press: None,
        press_at: None,
        stick: brain.stick,
        face: Some(facing_along(def, seen, direction)),
        waiting: false,
    }
}

/// One tick of [`BrainState::Pacing`]: the attack, if patience has run out and one scores, and otherwise
/// the distance, once it has somewhere it can walk to the target from.
fn pace(
    brain: &mut Brain,
    def: &BrainDef,
    seen: &Seen,
    rng: &mut Pcg32,
    eligible: &dyn Fn(u32) -> bool,
) -> BrainOutput {
    if seen.target.is_none() && brain.patrol.is_some() {
        brain.state = BrainState::Watching;
        return watch(brain, def, seen, rng, eligible);
    }
    match seen.way {
        Way::Straight => {}
        Way::Along(direction) => {
            let (x, z) = (direction.x * def.pace.approach, direction.z * def.pace.approach);
            brain.stick = Stick::from_axes(x, z);
            return BrainOutput {
                press: None,
                press_at: None,
                stick: brain.stick,
                face: Some(facing_along(def, seen, direction)),
                waiting: false,
            };
        }
        Way::Arrived | Way::Waiting => {
            brain.stick = Stick::CENTER;
            return BrainOutput { face: facing(def, seen), ..BrainOutput::default() };
        }
    }
    let way = way_to_target(seen);
    let ready = seen.now >= brain.patience_until;
    if ready
        && seen.may_attack
        && let (Some((_, distance)), Some(target)) = (way, seen.target)
        && let Some(index) = choose_attack(brain, def, seen.now, distance, target.doing, rng, eligible)
    {
        brain.last_used[index] = Some(seen.now);
        brain.state = BrainState::Attacking { serial: seen.started.wrapping_add(1) };
        brain.stick = Stick::CENTER;
        return BrainOutput {
            press: Some(def.attacks[index].intent()),
            press_at: None,
            stick: Stick::CENTER,
            face: None,
            waiting: false,
        };
    }
    brain.stick = way
        .map_or(Stick::CENTER, |(to_target, distance)| pacing_stick(def, brain.circle, to_target, distance));
    let waiting = ready && !seen.may_attack && seen.target.is_some();
    BrainOutput { stick: brain.stick, face: facing(def, seen), waiting, ..BrainOutput::default() }
}

/// What a target is doing, by what a player would read off a screen.
fn what_it_is_doing(runner: &MoveRunner, output: &MoveOutput, library: &MoveLibrary) -> TargetDoing {
    if output.windows.invulnerable {
        return TargetDoing::Untouchable;
    }
    let Some(running) = runner.running else { return TargetDoing::Free };
    let Some(mv) = library.get(running.at) else { return TargetDoing::Free };
    let def = runner.set().and_then(|set| library.current(set)).and_then(MoveSet::fighter);
    if def.is_some_and(|def| def.reactions.contains(mv.name())) {
        return TargetDoing::Reacting;
    }
    match mv.phase_at(runner.cursor.since(running.started_at)) {
        Phase::Startup | Phase::Active => TargetDoing::Swinging,
        Phase::Recovery => TargetDoing::Opening,
    }
}

/// Whether this actor is someone a member of `faction` can fight now.
fn can_fight(id: ActorId, fighter: &Fighter, faction: Faction, party: &Party) -> bool {
    fighter.is_foe_of(faction) && !party.is_off_field(id)
}

/// Metres across the ground.
fn ground_distance(from: Vec3, to: Vec3) -> f32 {
    let apart = to - from;
    (apart.x * apart.x + apart.z * apart.z).sqrt()
}

/// The foe a brain should have: see the [module docs](self#who-it-fights). `None` when there's nobody.
/// Reads no angle and draws nothing, and the lower ID takes a tie. Only someone `in_sight` can be it.
fn choose_foe(
    actor: ActorId,
    position: Vec3,
    current: Option<ActorId>,
    candidates: &[TargetCandidate],
    in_sight: impl Fn(Vec3, f32) -> bool,
) -> Option<ActorId> {
    let mut best: Option<(f32, ActorId)> = None;
    for &TargetCandidate { id, position: there } in candidates {
        // Faction::NONE can fight everyone, including others with no faction.
        if id == actor {
            continue;
        }
        let metres = ground_distance(position, there);
        if !there.is_finite() || !metres.is_finite() || !in_sight(there, metres) {
            continue;
        }
        let score = if current == Some(id) { metres - STAY_ON_FOE } else { metres };
        if best.is_none_or(|(top, _)| score < top) {
            best = Some((score, id));
        }
    }
    best.map(|(_, id)| id)
}

/// The point a brain with no foe is headed for, if it's on a patrol, having gone on from any it has come to.
fn next_point(brain: &mut Brain, patrols: &Patrols, position: Vec3, path: &mut WalkPath) -> Option<Vec3> {
    let walk = brain.patrol.as_mut()?;
    let point = patrols.point(*walk);
    if ground_distance(position, point) > NEAR_POINT {
        return Some(point);
    }
    let was = walk.next;
    patrols.advance(walk);
    if walk.next != was {
        path.0.clear();
    }
    Some(patrols.point(*walk))
}

/// [`crate::CombatSet::Intents`], after the buttons have gone in: each brain, in ID order, on its own
/// clock. Everyone reads where everyone stood at the end of the last step, so the only thing that goes in
/// order is its draws.
#[allow(clippy::too_many_arguments, reason = "a system's parameters read as what it touches")]
pub(crate) fn think(
    table: Res<'_, ActorTable>,
    party: Res<'_, Party>,
    library: Res<'_, MoveLibrary>,
    world_clock: Res<'_, WorldClock>,
    mut zone: Option<ResMut<'_, SimZone>>,
    mut rng: ResMut<'_, SimRng>,
    mut stats: ResMut<'_, MoveStats>,
    patrols: Res<'_, Patrols>,
    legacy: Option<Res<'_, crate::simulation::LegacyTiming>>,
    mut crowd: ResMut<'_, Crowd>,
    mut candidates: ResMut<'_, LockCandidates>,
    mut navigation: Option<ResMut<'_, SimNavigation>>,
    mut minds: Query<
        '_,
        '_,
        (
            &mut Brain,
            &mut IntentRing,
            &mut Controls,
            &mut WarpTarget,
            &mut CharacterController,
            &EntityClock,
            &mut WalkPath,
        ),
    >,
    bodies: Query<'_, '_, (&ActorTransform, &MoveRunner, &MoveOutput, &Fighter)>,
) {
    if let Some(navigation) = navigation.as_deref_mut() {
        navigation.navigation_mut().begin_tick();
        if legacy.is_some() {
            navigation.navigation_mut().use_legacy_lines();
        }
    }
    crowd.clear();
    let mut any_on = false;
    for (id, entity) in table.iter() {
        let Ok((brain, ..)) = minds.get(entity) else { continue };
        if !brain.on {
            continue;
        }
        any_on = true;
        let Ok((transform, _, _, fighter)) = bodies.get(entity) else { continue };
        if !fighter.is_defeated() && !party.is_off_field(id) {
            crowd.add(id, transform.position);
        }
    }
    let candidates = &mut candidates.0;
    // Even off-field brains that did not join the crowd may settle an encounter.
    if !any_on {
        return;
    }

    // Brains change neither bodies nor party membership. Consecutive choices for a faction
    // share its list in ID order, but each brain checks its own position, sight and current foe.
    let mut listed = None;
    for (id, entity) in table.iter() {
        let Ok((mut brain, mut ring, mut controls, mut aim, mut controller, clock, mut path)) =
            minds.get_mut(entity)
        else {
            continue;
        };
        if !brain.on {
            continue;
        }
        if party.is_off_field(id) {
            if let (Some(index), Some(zone)) = (brain.encounter, zone.as_deref_mut()) {
                zone.settle(index, id, false, false, world_clock.0.ticks());
            }
            continue;
        }
        let Ok((transform, runner, _, fighter)) = bodies.get(entity) else { continue };
        let Some(set) = runner.set().and_then(|set| library.current(set)) else { continue };
        let Some(def) = runner.set().and_then(|id| library.brain(id, brain.mind)) else {
            // An edit has taken away what its kind presses. It decides nothing until one gives that back, and
            // keeps no token past the attack it was on, which others may be waiting for.
            if let (Some(index), Some(zone)) = (brain.encounter, zone.as_deref_mut()) {
                let playing = runner.running.map(|running| running.serial);
                let attacking = !fighter.is_defeated()
                    && matches!(brain.state, BrainState::Attacking { serial } if playing == Some(serial));
                zone.settle(index, id, attacking, false, world_clock.0.ticks());
            }
            continue;
        };

        let delta = clock.0.last_delta();
        if delta == SimDuration::ZERO {
            controls.current.stick = brain.stick;
            continue;
        }

        let faction = fighter.faction();
        let foe_is_there = brain.target.is_some_and(|foe| {
            let foe_fighter = table.entity(foe).and_then(|entity| bodies.get(entity).ok());
            foe_fighter.is_some_and(|(.., fighter)| can_fight(foe, fighter, faction, &party))
        });
        let free = matches!(brain.state, BrainState::Pacing | BrainState::Resting { .. });
        let position = transform.position;
        let mut choose = |current, watch: Option<&BrainWatch>| {
            if listed != Some(faction) {
                candidates.clear();
                for (other, entity) in table.iter() {
                    let Ok((there, _, _, fighter)) = bodies.get(entity) else { continue };
                    if can_fight(other, fighter, faction, &party) {
                        candidates.push(TargetCandidate { id: other, position: there.position });
                    }
                }
                listed = Some(faction);
            }
            choose_foe(id, position, current, candidates, |foe, metres| {
                watch.is_none_or(|watch| {
                    metres <= watch.sight
                        && navigation
                            .as_deref()
                            .is_none_or(|nav| nav.navigation().line(position, foe) != Some(false))
                })
            })
        };
        if let (Some(watch), true) = (def.watch.as_ref(), brain.patrol.is_some()) {
            // On patrol it has one foe at a time, whom it notices and may lose.
            let foe_at =
                brain.target.and_then(|foe| table.entity(foe)).and_then(|entity| bodies.get(entity).ok());
            let lost = foe_at.is_some_and(|(foe, ..)| ground_distance(position, foe.position) > watch.lose);
            if brain.target.is_some() && (!foe_is_there || (lost && free)) {
                brain.target = None;
                *aim = WarpTarget::None;
                path.0.clear();
            }
            if !fighter.is_defeated() && brain.target.is_none() && brain.state == BrainState::Watching {
                brain.target = choose(None, Some(watch));
                if brain.target.is_some() {
                    path.0.clear();
                }
            }
        } else if !fighter.is_defeated()
            && (!foe_is_there || free)
            && let Some(foe) = choose(brain.target, None)
        {
            brain.target = Some(foe);
        }

        let seen_target = brain.target.and_then(|foe| table.entity(foe)).and_then(|entity| {
            let (transform, runner, output, fighter) = bodies.get(entity).ok()?;
            Some(SeenTarget {
                position: transform.position,
                doing: what_it_is_doing(runner, output, &library),
                defeated: fighter.is_defeated(),
            })
        });
        let running = runner.running.and_then(|running| {
            Some(SeenMove {
                name: library.get(running.at)?.name(),
                serial: running.serial,
                started_at: running.started_at,
            })
        });
        let tick = world_clock.0.ticks();
        let directed = brain.encounter.filter(|_| zone.is_some());
        let may_attack =
            directed.is_none_or(|index| zone.as_deref().is_some_and(|zone| zone.may_attack(index, id, tick)));
        let mut seen = Seen {
            now: clock.0.now(),
            delta,
            position: transform.position,
            yaw: transform.yaw,
            defeated: fighter.is_defeated(),
            started: runner.started(),
            running,
            reaction_due: runner.forced.is_some(),
            target: seen_target,
            may_attack,
            way: Way::Straight,
            point: None,
        };
        if brain.may_walk(seen.now) {
            let foe = seen_target.filter(|target| !target.defeated).map(|target| target.position);
            seen.point =
                if foe.is_none() { next_point(&mut brain, &patrols, position, &mut path) } else { None };
            if let (Some(going), Some(navigation)) = (foe.or(seen.point), navigation.as_deref_mut()) {
                seen.way = navigation.navigation_mut().way(&mut path.0, position, going);
            }
            if seen.way == Way::Arrived
                && let Some(walk) = brain.patrol.as_mut().filter(|_| foe.is_none())
            {
                // As near as there's a way to get: that'll do.
                patrols.advance(walk);
                path.0.clear();
            }
        }
        let eligible = |at: u32| {
            !in_water(controller.state.traversal)
                && set.intents().get(at as usize).is_some_and(|intent| {
                    crate::moves::would_start(runner, &library, &ring, clock, fighter.energy(), intent)
                })
        };
        let legacy_cursor = legacy.is_some().then_some(runner.cursor);
        let mut output = decide(&mut brain, def, &seen, &mut rng.0, &eligible, legacy_cursor);
        if let (Some(index), Some(zone)) = (directed, zone.as_deref_mut()) {
            let attacking = matches!(brain.state, BrainState::Attacking { .. });
            zone.settle(index, id, attacking, output.waiting, tick);
        }
        if matches!(brain.state, BrainState::Pacing | BrainState::Watching) && output.press.is_none() {
            output.stick = crowd.lean(id, brain.target, position, def.apart, output.stick, def.pace.circle);
            brain.stick = output.stick;
        }

        controls.current.stick = output.stick;
        if let Some(foe) = brain.target {
            *aim = WarpTarget::Actor(foe);
        }
        if let Some(face) = output.face {
            controller.drive = ControllerDrive { face: Some(face), ..ControllerDrive::NONE };
        }
        if let Some(intent) = output.press.and_then(|at| set.intents().get(at as usize)) {
            let at = output.press_at.unwrap_or(seen.now);
            stats.intents_overwritten += u64::from(ring.press_at(intent, &clock.0, at));
            stats.intents_pressed += 1;
        }
    }
}

#[cfg(test)]
mod numeric_tests {
    use super::*;
    use sapphire_moves::{BrainDocument, EnemyMind, Reach};

    #[test]
    fn a_foe_without_a_finite_position_cannot_claim_the_first_score() {
        use crate::{ActorSpawn, Simulation, TickActions, fixtures};
        let mut sim = Simulation::new(Default::default());
        let doc = fixtures::slice();
        let set = sim.add_move_set(doc.compile().unwrap());
        sim.add_enemy(set, fixtures::enemy().compile(&doc).unwrap().mind).unwrap();
        let spawn =
            ActorSpawn { moves: Some(set), faction: Faction::new(1).unwrap(), ..ActorSpawn::default() };
        sim.spawn(ActorSpawn { position: Vec3::new(f32::NAN, 0.0, 0.0), ..spawn }).unwrap();
        let near = sim.spawn(ActorSpawn { position: Vec3::Z, ..spawn }).unwrap();
        let watcher = sim.spawn(ActorSpawn { faction: Faction::new(2).unwrap(), ..spawn }).unwrap();
        assert!(sim.give_brain(watcher));
        sim.step(&TickActions::NEUTRAL);
        assert_eq!(sim.actor(watcher).unwrap().brain.target(), Some(near));
    }

    #[test]
    fn each_brain_picks_its_own_nearest_foe_as_sides_change() {
        use crate::{ActorSpawn, Simulation, TickActions, fixtures};
        let mut sim = Simulation::new(Default::default());
        let doc = fixtures::slice();
        let set = sim.add_move_set(doc.compile().unwrap());
        sim.add_enemy(set, fixtures::enemy().compile(&doc).unwrap().mind).unwrap();
        let (a, b) = (Faction::new(1).unwrap(), Faction::new(2).unwrap());
        let sides = [(Faction::NONE, 0.0), (Faction::NONE, 0.1), (a, 2.0), (a, 2.1), (b, 3.0), (b, 3.1)];
        let actors = sides.map(|(faction, x)| {
            let spawn =
                ActorSpawn { moves: Some(set), faction, position: Vec3::X * x, ..ActorSpawn::default() };
            let id = sim.spawn(spawn).unwrap();
            assert!(sim.give_brain(id));
            id
        });
        sim.step(&TickActions::NEUTRAL);
        for (id, foe) in actors.into_iter().zip([1, 0, 4, 4, 3, 3]) {
            assert_eq!(sim.actor(id).unwrap().brain.target(), Some(actors[foe]), "{id:?}");
        }
    }

    #[test]
    fn a_benched_brain_makes_no_decisions_or_random_draws() {
        use crate::{ActorSpawn, PartyTuning, Simulation, TickActions, fixtures};
        let mut sim = Simulation::new(Default::default());
        let doc = fixtures::party(0);
        let mind = fixtures::enemy().compile(&doc).unwrap().mind;
        let set = sim.add_move_set(doc.compile().unwrap());
        sim.add_enemy(set, mind).unwrap();
        let spawn =
            ActorSpawn { moves: Some(set), faction: Faction::new(1).unwrap(), ..ActorSpawn::default() };
        let active = sim.spawn(spawn).unwrap();
        let bench = sim.spawn(spawn).unwrap();
        sim.spawn(ActorSpawn { position: Vec3::Z * 1.5, faction: Faction::new(2).unwrap(), ..spawn })
            .unwrap();
        assert!(sim.give_brain(bench));
        sim.form_party(&[active, bench], PartyTuning { swap_cooldown: 10, rest: 10 }).unwrap();
        let initial = sim.actor(bench).unwrap().brain;
        let seed = sim.world().resource::<SimRng>().0.state();
        for _ in 0..60 {
            sim.step(&TickActions::NEUTRAL);
        }
        assert!(sim.party().is_off_field(bench));
        assert_eq!(sim.actor(bench).unwrap().brain, initial);
        assert_eq!(sim.world().resource::<SimRng>().0.state(), seed);
        assert_eq!(sim.stats().intents_pressed, 0);
    }

    /// A brain with a choice between two attacks.
    fn warrior_with(edit: impl FnOnce(&mut BrainDocument)) -> EnemyMind {
        let moves = crate::fixtures::slice();
        let mut enemy = crate::fixtures::enemy();
        let brain = enemy.brains.get_mut(&enemy.brain).unwrap();
        let mut heavy = brain.attacks[0].clone();
        heavy.intent = "heavy".to_owned();
        brain.attacks.push(heavy);
        edit(brain);
        enemy.compile(&moves).expect("compiles").mind
    }

    #[test]
    fn a_finite_spacing_band_keeps_its_circling_midpoint_finite() {
        let mind =
            warrior_with(|brain| brain.spacing = sapphire_moves::Spacing { near: 1.0e38, far: 3.0e38 });
        let def = mind.brain(0).expect("brain");
        assert_eq!(pacing_stick(def, 1, Vec3::Z, 2.0e38), Stick::from_axes(def.pace.circle, 0.0));
    }

    #[test]
    fn extreme_finite_weights_sample_in_proportion_with_the_same_rng_draw() {
        let two_alike = |brain: &mut BrainDocument| {
            brain.attacks.truncate(2);
            for attack in &mut brain.attacks {
                attack.weight = 1.0;
                attack.reach = Reach { near: 0.0, best: 2.0, far: 4.0 };
                attack.against = sapphire_moves::Against::default();
            }
        };
        let ordinary = warrior_with(two_alike);
        for (weight, multiplier) in [
            (f32::MAX, 1.0),           // finite scores overflow only when summed
            (f32::MAX, f32::MAX),      // individual score products overflow
            (f32::from_bits(1), 0.25), // individual products underflow
            (f32::from_bits(1), 1.0),  // positive subnormal total quantizes the draw
        ] {
            let extreme = warrior_with(|brain| {
                two_alike(brain);
                for attack in &mut brain.attacks {
                    attack.weight = weight;
                    attack.against.free = multiplier;
                }
            });
            let mut selected = [false; 2];
            for seed in 0..64 {
                let mut a = Pcg32::new(seed, 7);
                let mut b = a;
                let mut one_draw = a;
                one_draw.unit_f32();
                let choose = |def, rng: &mut Pcg32| {
                    let brain = Brain::default();
                    choose_attack(&brain, def, SimTime::ZERO, 2.0, TargetDoing::Free, rng, &|_| true)
                };
                let expected = choose(ordinary.brain(0).expect("brain"), &mut a);
                if seed == 1 {
                    assert_eq!(expected, Some(0), "fixed replayable selection");
                }
                assert_eq!(a.state(), one_draw.state(), "ordinary selection draws once");
                let actual = choose(extreme.brain(0).expect("brain"), &mut b);
                assert_eq!(actual, expected, "weight={weight}, multiplier={multiplier}, seed={seed}");
                assert_eq!(a.state(), b.state(), "exactly one draw");
                selected[actual.expect("both score")] = true;
            }
            assert_eq!(selected, [true, true]);
        }
    }
}
