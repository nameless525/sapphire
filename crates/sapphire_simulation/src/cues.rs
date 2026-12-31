//! The cue queue: what a step tells presentation happened (spec §5.22, step 8, rule R3).
//!
//! Moves and hits publish here and nothing in the simulation reads it back. M2 E3 drains it into
//! effects, sound, shake, rumble and P3's post presets, which is how the simulation stays headless. It
//! holds one step's events: read it after each [`crate::Simulation::step`], as an app running two
//! steps a frame does twice.
//!
//! Most cues are named by a move's document or an enemy's. The ones that code names are listed in one place, with
//! what presentation fires itself: `sapphire_cues::CODE_CUES`.

use sapphire_core::Name;
use sapphire_ecs::prelude::*;
use sapphire_math::Vec3;
use sapphire_moves::Weight;
use sapphire_time::{SimDuration, SimTime};

use crate::actors::ActorId;
use crate::props::PropId;
use crate::resolve::HitOutcome;

/// Most cues one step can publish: room for every hit a step can land with a second cue each, and a
/// full pool's moves besides. A step's are a handful per actor, so past it they're counted and dropped
/// ([`crate::SimStats::cues_dropped`]), since losing a sound is better than failing a fight. 64 lost a
/// third of `step_bench`'s full pool's.
pub const CUE_QUEUE_LEN: usize = 192;
const _: () = assert!(CUE_QUEUE_LEN >= 2 * crate::hits::MAX_HIT_EVENTS + 64);
const _: () = assert!(CUE_QUEUE_LEN <= u8::MAX as usize);

/// Published after a hit's own cue, when it took the last of its target's poise.
pub const POISE_BROKEN: Name = Name::new("poise_broken");

/// Published after a hit's own cue, when it took the last of its target's health.
pub const DEFEATED: Name = Name::new("defeated");

/// Published when a perfect dodge fires, with the dodger for its actor. It's what E3 hangs a perfect
/// dodge's flash and sound on, in the step the world starts to slow.
pub const PERFECT_DODGE: Name = Name::new("perfect_dodge");

/// Published when a member takes the field, with it for its actor, whether a press or a defeat brought it.
pub const PARTY_SWAP: Name = Name::new("party_swap");

/// Published once, with the last to fall for its actor, when a party has nobody left standing.
pub const PARTY_DEFEATED: Name = Name::new("party_defeated");

/// Published when a character knocks a prop, kicks it aside or shoves it off (M7 D3b), with the prop for who it's from.
pub const PROP_HIT: Name = Name::new("prop_hit");

/// Published when a prop comes down on something, or runs into it.
pub const PROP_LANDED: Name = Name::new("prop_landed");

/// Who published a cue.
///
/// Match on it, so that a reader doesn't compile when something else gets a cue of its own until it says what it does
/// with one. A reader that only compares, as in `cue.from == CueFrom::Actor(player)`, goes on compiling and passes the
/// others by.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CueFrom {
    /// The mover, attacker, dodger, or target whose phase changed at the end of this step.
    Actor(ActorId),
    /// The prop that was knocked, or that landed. It may have fallen out of the world in the same step, and its zone may
    /// be one that isn't on stage yet, so where it happened is in [`About`].
    Prop(PropId),
}

impl CueFrom {
    /// The actor it's from, for who passes every other cue by.
    #[must_use]
    pub const fn actor(self) -> Option<ActorId> {
        match self {
            Self::Actor(actor) => Some(actor),
            Self::Prop(_) => None,
        }
    }
}

/// What a cue is about, beside its name. A new kind of fact is a new variant, with a tag of its own in the
/// checksum.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum About {
    /// Its name says it all: a move's timed cue, a dodge, a swap, a named phase a hit crossed.
    Nothing,
    /// A hit landed. Each hit has one of these, so who counts hits counts these.
    Hit(HitCue),
    /// What that hit broke or ended ([`POISE_BROKEN`], [`DEFEATED`]), after its own cue and with the same hit.
    Outcome(HitCue),
    /// A character knocked a prop ([`PROP_HIT`]).
    PropHit(PropHitCue),
    /// A prop landed ([`PROP_LANDED`]).
    PropLanded(PropLandedCue),
}

impl About {
    /// The hit that landed, once for each: `None` for what one led to.
    #[must_use]
    pub const fn landed(self) -> Option<HitCue> {
        match self {
            Self::Hit(hit) => Some(hit),
            Self::Nothing | Self::Outcome(_) | Self::PropHit(_) | Self::PropLanded(_) => None,
        }
    }

    /// The hit behind it, its own or the one it's an outcome of: where the cue happened and how hard. Counting these
    /// counts some hits twice.
    #[must_use]
    pub const fn hit_behind(self) -> Option<HitCue> {
        match self {
            Self::Hit(hit) | Self::Outcome(hit) => Some(hit),
            Self::Nothing | Self::PropHit(_) | Self::PropLanded(_) => None,
        }
    }
}

/// What a hit's cues carry: everything it landed with, for what presentation hangs on it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HitCue {
    /// Who it landed on. The cue's [`CueEvent::from`] is who landed it.
    pub target: ActorId,
    /// Which of the target's hurtboxes.
    pub hurtbox: u8,
    /// On the hurtbox's surface, in the world.
    pub point: Vec3,
    /// Away from the hurtbox, toward the volume.
    pub normal: Vec3,
    pub weight: Weight,
    pub damage: u32,
    pub poise: u32,
    /// How long it freezes its owners, for impact frames as long as the freeze (spec §5.21's P3 note).
    pub hitstop: u16,
    pub outcome: HitOutcome,
}

/// What a prop's being knocked carries: by a hit, by who walked into it or by a push that sent it off.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PropHitCue {
    pub by: ActorId,
    /// Where, in the world.
    pub point: Vec3,
    /// How hard, in kg·m/s.
    pub impulse: f32,
}

/// What a prop's landing carries.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PropLandedCue {
    /// Where, in the world.
    pub point: Vec3,
    /// How hard, in kg·m/s: its mass times how much its velocity changed.
    pub impulse: f32,
}

/// A presentation event, with exactly when it happened.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CueEvent {
    pub from: CueFrom,
    /// What it is: E3's table says what that means.
    pub cue: Name,
    /// The world's tick on the step that published it.
    pub tick: u64,
    /// When on its actor's own clock, or on the world's for a prop, in exact sub-ticks: under a time scale, this can lie anywhere
    /// in the step, and a big step can publish several, in the order they happened.
    pub local_time: SimTime,
    /// How far into its move.
    pub move_time: SimDuration,
    pub about: About,
}

/// One step's cues: a swap's first, then its moves' in the order they fired, each actor's in time order, then
/// its perfect dodges' by dodger, then its hits' in the order they applied, each with the phases it crossed, then its props', the blows
/// before the landings and the hardest of each first. So the first to go for want of room are the props'.
/// Nothing in the simulation reads it back.
#[derive(Resource, Debug)]
pub struct CueQueue {
    events: [Option<CueEvent>; CUE_QUEUE_LEN],
    /// The occurrence that triggered each cue. A named phase belongs to the struck actor
    /// but shares its triggering hit's instant in the replay format.
    origins: [u8; CUE_QUEUE_LEN],
    len: usize,
    published: u64,
    dropped: u64,
}

impl Default for CueQueue {
    fn default() -> Self {
        Self { events: [None; CUE_QUEUE_LEN], origins: [0; CUE_QUEUE_LEN], len: 0, published: 0, dropped: 0 }
    }
}

impl CueQueue {
    /// Publishes a cue, or counts it if this step has no room left.
    pub fn push(&mut self, event: CueEvent) {
        self.push_from(event, self.len);
    }

    pub(crate) fn push_from(&mut self, event: CueEvent, origin: usize) {
        match self.events.get_mut(self.len) {
            Some(slot) => {
                debug_assert!(origin <= self.len);
                self.origins[self.len] = origin as u8;
                *slot = Some(event);
                self.len += 1;
                self.published += 1;
            }
            None => self.dropped += 1,
        }
    }

    /// This step's cues.
    pub fn iter(&self) -> impl ExactSizeIterator<Item = CueEvent> + '_ {
        self.events[..self.len].iter().map(|event| event.expect("the first `len` are filled"))
    }

    /// Layout 10 timestamps every cue from a hit relative to the attacking move, including
    /// phase changes. The target's current clock and running move are hashed on the actor.
    pub(crate) fn replay_events(&self) -> impl Iterator<Item = CueEvent> + '_ {
        self.iter().enumerate().map(|(index, mut event)| {
            let origin = usize::from(self.origins[index]);
            if origin != index {
                let hit = self.events[origin].expect("a phase follows the hit that triggered it");
                event.local_time = hit.local_time;
                event.move_time = hit.move_time;
            }
            event
        })
    }

    /// How many this step published.
    #[must_use]
    pub const fn len(&self) -> usize {
        self.len
    }

    /// Whether this step published none.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Cues published so far.
    #[must_use]
    pub const fn published(&self) -> u64 {
        self.published
    }

    /// Cues dropped so far, for want of room.
    #[must_use]
    pub const fn dropped(&self) -> u64 {
        self.dropped
    }

    /// Starts a new step's queue.
    pub(crate) fn clear(&mut self) {
        self.events[..self.len].fill(None);
        self.len = 0;
    }
}
