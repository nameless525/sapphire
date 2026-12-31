//! The character controller (spec §5.22): a kinematic capsule that walks, runs, jumps, falls, slides,
//! takes steps, comes off ledges and lands, built on `sapphire_physics`' `move_and_collide` and
//! `cast_body`.
//!
//! It has two faces. [`step_controller`] is one character for one tick: plain values in, plain values
//! out and no ECS, which is what the scenario tests drive. [`CharacterController`] is the component
//! every pooled actor carries, and `move_characters` runs it in
//! [`CombatSet::Movement`](crate::CombatSet) on each actor's own clock, in ID order.
//!
//! # A move's root motion: the seam
//!
//! A move's motion for a tick is a world-space delta, which `movement::apply_root_motion` puts in
//! [`CharacterController::drive`] just before `move_characters` runs. The controller moves by it,
//! colliding as usual, so a lunge or a warp stops at a wall, at any speed:
//!
//! ```
//! # use sapphire_simulation::{CharacterController, ControllerDrive};
//! # use sapphire_math::Vec3;
//! # let mut controller = CharacterController::default();
//! # let delta = Vec3::X;
//! controller.drive = ControllerDrive::strike(delta);
//! ```
//!
//! [`ControllerDrive::locomotion`] and [`ControllerDrive::gravity`] say whether the stick and gravity
//! still apply. A drive lasts one tick, so one not renewed hands control back to the stick. Yaw from a
//! table goes straight on [`ActorTransform::yaw`], and the controller turns the body to match.
//!
//! # The combat movement mode
//!
//! [`MovementMode::Combat`] is what a grounded strike runs in, tick by tick, as the move decides:
//!
//! - **No step-ups,** the spec's point: a lunge meeting a curb stops or slides along it, rather than
//!   popping up and back down in mid-swing. A curb low enough for the capsule's round foot to roll
//!   over (under about 12 cm with the default profile) is still rolled over, smoothly.
//! - **No leaving a ledge.** A move that would carry the character off stops where its tick began, so
//!   a strike's active frames can't turn into a fall. Over ground that only drops a little, the feet
//!   still follow. A [`ControllerDrive::flight`] leaves one, since its table owns the height: a vault comes
//!   down off the far side of what it crossed (M6 A15).
//!
//! # Nothing in the air lifts anyone
//!
//! An airborne or sliding character's speed turns along what it meets, and what it meets never makes it
//! rise faster than it was, or rise at all if it wasn't (M3 B4). Turned along a curb's edge or a face too
//! steep to stand on, the speed going across would otherwise go up: a jump into a 60° face rose 2.35 m,
//! over a bank of 2 m that a jump's 1.11 m can't reach, and the numbers alone once had to be held so a
//! curb couldn't throw anyone over the arena's walls. A rise or a fall can still be stopped.
//! A stick that would hold a fall up on an edge is dropped for the tick, so it slides off: with the rise
//! taken away and the push left in, it would hang there for as long as the stick was held.
//!
//! A gap narrower than the capsule, closed on every side, holds a fall up with no ground in reach. That
//! counts as a level slide, like another character's top: the stick has it, and a press jumps out.
//!
//! # Climbing (M6 A16a)
//!
//! A character holding a climbable face ([`ControllerState::climb`], put there by a press of jump in
//! front of one, [`crate::traversal`]) doesn't walk: the stick moves it in the face's plane at the profile's
//! `climb_speed`, read against the face (up the stick climbs up it, its sides go along it), and a ray from
//! its hands keeps it at the face, carries it round the face's outside and inside corners over a few ticks
//! (M6 A16c), and stops it where the tagged face ends. Gravity has no hold on it. It lets go onto the ground
//! its feet climb down to, when a move takes the stick (a top-out's mantle, an attack, a hit's reaction), when
//! its stamina runs out, and on a press, and falls from there as anyone does. The module `climb`'s docs have
//! the rules and what each tick casts.
//!
//! # Gliding (M6 A17)
//!
//! A character in [`TraversalMode::Gliding`] (opened by a press of jump in the air with the ground far enough
//! under it, [`crate::traversal`]) sinks steadily at [`ResolvedProfile::glide_sink_speed`] and flies along its
//! facing at the profile's `glide_speed`, which the stick turns at [`GLIDE_TURN_RATE`]. It casts nothing a fall
//! doesn't, and ends on landing, when a move takes the stick, when its stamina runs out, and on a press, falling
//! from there. The module `glide`'s docs have the rules.
//!
//! # Swimming (M6 A19)
//!
//! A character whose feet stand deep enough in a zone's water ([`ControllerInput::water`]: more than its profile's
//! `swim_depth` of its height, over a floor no shallower) swims, in [`TraversalMode::Swimming`]: its feet hold that
//! line under the flat surface and the stick swims it along at the profile's `swim_speed`. A dive takes it under, in
//! [`TraversalMode::Diving`], toward the floor, and back up on a press or at its stamina's end. It never jumps there,
//! and leaves the water when it's too shallow, when it's out of it, when it's defeated, or when a move owns its
//! height (a mantle over the side, from a press of jump at the surface, [`crate::traversal`]); a hit's reaction
//! swims on. The module `swim`'s docs have the rules.
//!
//! # Teleports
//!
//! [`crate::Simulation::teleport`] puts a character somewhere as a spawn there would: the body, the
//! transform and yaw, and a controller state starting over, airborne until its first tick finds the
//! ground, with nothing it was doing carried (stick, move, intents, slide). A load at a checkpoint and a
//! teleport there walk on to the bit alike (`tests/walks.rs`). [`crate::ActorView::teleports`] counts
//! them, so presentation snaps instead of drawing between.
//!
//! # Time
//!
//! Everything runs on the owner's clock: motion by its last delta, coyote time in its sub-ticks. A
//! frozen owner doesn't move and doesn't accumulate, and velocity integrates exactly, so a jump at half
//! speed reaches the same height. A jump pressed in a freeze waits for the clock, as what's in an intent's
//! ring does.
//!
//! # Where the numbers come from
//!
//! A fighter's document says how it moves, in its `movement` section, and [`MoveLibrary`] holds what its
//! current revision works out to ([`ResolvedProfile`]). A step reads that first, and an actor whose
//! document has no section reads the [`ProfileId`] it spawned with. So a save reaches the next step
//! ([`crate::Simulation::tune_move_set`]): nothing about that actor's state changes for it, so a jump in
//! the air finishes its arc under the new gravity, unless that's so light the arc would leave the world
//! ([`ResolvedProfile::carried`]), and only the capsule is touched, around the same feet. An overlap that
//! leaves it is what a spawn inside a wall gets, a push on its next move. Both real documents write out
//! today's numbers. `sapphire_moves`' `MOVEMENT_LIMITS` says what a document may hold.
//!
//! # Who owns position
//!
//! For an actor with a controller the world's body is the truth, and [`ActorTransform::position`] is
//! written from it each tick: its feet, a skin under the capsule, so they're exactly on flat ground.
//! On a slope of angle θ the capsule's round foot leaves them `radius × (1 / cos θ − 1)` over the
//! surface, which presentation closes from [`ControllerState::ground_normal`] (M2 N3's foot IK).
//!
//! # Doesn't own
//!
//! Animation, the camera, the move system, hit detection, crates and barrels (the `props` module says what a character
//! does to those: a heavy one is ground and a wall here), or pushing other characters: capsules block
//! each other, and that's all. Another capsule underfoot isn't ground, so a character slides off one, or
//! the stick walks it off the gentle top where there's no slope to slide on, or a press jumps from there.

mod climb;
mod glide;
mod profile;
mod step;
mod swim;

use std::cell::Cell;
use std::time::Duration;

use sapphire_ecs::prelude::*;
use sapphire_math::{Vec2, Vec3};
use sapphire_moves::MoveSet;
use sapphire_physics::{BodyDesc, BodyId, PhysicsWorld, RigidId};
use sapphire_time::{SimDuration, Stopwatch};
use sapphire_zone::{WaterSample, WaterVolumes};

pub use climb::{face as climbable_face, hand_reach, hands, into_face};
pub(crate) use climb::{grab, let_go, wants_up};
pub use glide::TURN_RATE as GLIDE_TURN_RATE;
pub(crate) use glide::{drop as drop_glide, open as open_glide};
pub use profile::ResolvedProfile;
pub use sapphire_moves::{ControllerProfile, ProfileError, TraversalMode};
pub use step::step_controller;
pub use swim::{
    DEEPEST as DIVE_DEEPEST, DIVE_SPEED, FLOOR_CLEARANCE as DIVE_FLOOR_CLEARANCE,
    FLOOR_ROOM as SWIM_FLOOR_ROOM, PLUNGE_BRAKE, PLUNGE_SPEED, SURFACING_SPEED, SceneryFloor,
    enters as enters_water, in_water, stays as stays_in_water, swim_line,
};

use crate::actions::{Buttons, Controls};
use crate::actors::{ActorId, ActorTable};
use crate::checksum::StateHasher;
use crate::encounter::SimZone;
use crate::hits::remove_hurtboxes;
use crate::movement::ActorTransform;
use crate::moves::{MoveLibrary, MoveOutput, MoveRunner};
use crate::party::Party;
use crate::props::{self, Impacts, Props, Push};
use crate::resolve::Fighter;

pub(crate) const STANDING_JUMP_PREPARATION: SimDuration = SimDuration::from_ticks(5);
pub(crate) const MOVING_JUMP_PREPARATION: SimDuration = SimDuration::from_ticks(2);
pub(crate) const REBOUND_JUMP_PREPARATION: SimDuration = SimDuration::from_ticks(3);
pub(crate) const JUMP_REBOUND_WINDOW: SimDuration = SimDuration::from_ticks(6);
pub(crate) const MOVING_JUMP_MIN_SPEED: f32 = 1.2;
pub(crate) const MOVING_JUMP_MIN_ALIGNMENT: f32 = 0.8;
pub(crate) const REBOUND_MIN_LANDING_SPEED: f32 = 2.0;
pub(crate) const STANDING_JUMP_MAX_SPEED: f32 = 0.15;

/// Which [`ControllerProfile`] an actor runs on, handed out in the order they were added.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ProfileId(u32);

impl ProfileId {
    /// This ID's number, as checksums and tools show it.
    #[must_use]
    pub const fn raw(self) -> u32 {
        self.0
    }
}

/// The body an actor's capsule is, in the world. Other bodies an app or a later package adds to the
/// same world, such as hurtboxes, pick IDs clear of these.
#[must_use]
pub const fn actor_body(id: ActorId) -> BodyId {
    BodyId(id.raw())
}

/// What's under a character.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum GroundMode {
    /// On ground it can stand on: the feet follow it, and the stick accelerates over it.
    Grounded,
    /// On ground too steep to stand on: gravity takes it down, and the stick only steers it across.
    Sliding,
    /// Nothing under it. What a spawn starts as, and its first tick looks.
    #[default]
    Airborne,
}

impl GroundMode {
    fn code(self) -> u8 {
        match self {
            Self::Grounded => 0,
            Self::Sliding => 1,
            Self::Airborne => 2,
        }
    }
}

/// How a character takes what it meets: the `controller` module's docs say why.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MovementMode {
    /// Takes steps and walks off ledges.
    #[default]
    Free,
    /// Takes no steps, and stays on the ledge it's on.
    Combat,
}

impl MovementMode {
    fn code(self) -> u8 {
        match self {
            Self::Free => 0,
            Self::Combat => 1,
        }
    }
}

/// What a move asks of the controller for one tick: the seam a move system writes to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ControllerDrive {
    /// How far the move carries the character this tick, in world space, colliding as usual: the
    /// difference between two readings of its table, turned by the yaw it started at. While grounded
    /// with gravity on, only its horizontal part counts, because the floor decides the height. With
    /// gravity off, an upward part lifts the character off the ground.
    pub root_motion: Vec3,
    /// Whether the stick still moves and turns the character. Off, what velocity it has is dropped
    /// (except on a slide, which the slope drives), so the table is all the motion and its distance
    /// is exact.
    pub locomotion: bool,
    /// Whether gravity pulls and the feet follow the ground. Off, the character holds its height but
    /// for the table, as a leap or an air move wants.
    pub gravity: bool,
    /// Whether this tick takes steps and leaves ledges.
    pub mode: MovementMode,
    /// Jump this tick if the character can, though no press came: how a buffered intent fires.
    pub jump: bool,
    /// Turn toward this yaw this tick, at the profile's turn rate, instead of toward the stick: walking
    /// one way while facing another, as an enemy circling its target does.
    pub face: Option<f32>,
}

impl ControllerDrive {
    /// No move running: the stick and gravity have it.
    pub const NONE: Self = Self {
        root_motion: Vec3::ZERO,
        locomotion: true,
        gravity: true,
        mode: MovementMode::Free,
        jump: false,
        face: None,
    };

    /// A strike on the ground: the table's motion alone, kept to the floor in the combat mode.
    #[must_use]
    pub const fn strike(root_motion: Vec3) -> Self {
        Self {
            root_motion,
            locomotion: false,
            gravity: true,
            mode: MovementMode::Combat,
            jump: false,
            face: None,
        }
    }

    /// A move that owns the character's height, such as a leap, an air attack, a mantle or a vault (a move whose
    /// `drive` is `Flight`, M6 A15): gravity off, no step-ups, and no ledge held.
    #[must_use]
    pub const fn flight(root_motion: Vec3) -> Self {
        Self {
            root_motion,
            locomotion: false,
            gravity: false,
            mode: MovementMode::Combat,
            jump: false,
            face: None,
        }
    }

    fn write_canonical(&self, hasher: &mut StateHasher) {
        let Self { root_motion, locomotion, gravity, mode, jump, face } = *self;
        hasher.vec3(root_motion);
        hasher.u8(u8::from(locomotion));
        hasher.u8(u8::from(gravity));
        hasher.u8(mode.code());
        hasher.u8(u8::from(jump));
        match face {
            Some(face) => {
                hasher.u8(1);
                hasher.f32(face);
            }
            None => hasher.u8(0),
        }
    }
}

impl Default for ControllerDrive {
    fn default() -> Self {
        Self::NONE
    }
}

/// What [`step_controller`] takes for one tick.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ControllerInput {
    /// World-space: x along world +X, y along world +Z. Longer than 1 counts as 1.
    pub stick: Vec2,
    /// Jump now, if the character can.
    pub jump: bool,
    pub drive: ControllerDrive,
    /// The water at its feet as the tick starts, if it's in any (M6 A19): `sapphire_zone`'s `WaterVolumes::at`, which
    /// `move_characters` asks of the zone's bodies. What it swims in.
    pub water: Option<WaterSample>,
}

/// What happened in a character's latest tick, for presentation and the move system. Cleared each
/// tick, a frozen one too.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ControllerEvents {
    pub landed: bool,
    /// Downward speed at a landing, in m/s. A spawn's first tick lands at about one tick of gravity.
    pub landing_speed: f32,
    pub jumped: bool,
    /// Walked off a ledge, went onto a slope too steep, or a table lifted it.
    pub left_ground: bool,
    pub stepped_up: bool,
    /// How far the feet went this tick by a step-up (up) or by following the ground (down), in metres,
    /// beyond their motion: what presentation may smooth on the pelvis and the camera.
    pub height_pop: f32,
    /// The combat mode stopped a move at a ledge.
    pub ledge_held: bool,
    /// The capsule began inside something and was pushed out: a spawn inside a wall, say.
    pub pushed_out: bool,
}

/// The face a climbing character holds (M6 A16a): what [`ControllerState::climb`] carries while
/// [`ControllerState::traversal`] is [`TraversalMode::Climbing`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClimbHold {
    /// Out of the face toward the character, from the face's own triangles as the hands' ray last met it:
    /// the plane the stick moves it in, and what it faces. While a corner's [`Self::turn`] carries it, the normal
    /// between the two faces' that it faces then.
    pub normal: Vec3,
    /// Whether its hands have come over the face's top.
    pub lip: Lip,
    /// The face whose plane the stick is read in: the held one's normal, but kept across a corner turn while
    /// the stick holds the way it pointed then ([`Self::latched`]), so a stick held sideways carries round an
    /// outside corner and on along an inside one rather than meaning something else on the new face.
    pub frame: Vec3,
    /// The stick's direction when a corner turn latched [`Self::frame`], or zero while nothing is latched. The
    /// latch lets go when the stick is released or swings more than 45° from this.
    pub latched: Vec2,
    /// The corner it's being carried round, while it is (M6 A16c): then [`Self::normal`] turns with the carry from
    /// the face it left to the one it turns onto, and the stick moves nothing until the turn ends.
    pub turn: Option<ClimbTurn>,
}

impl ClimbHold {
    /// A fresh hold on `normal`'s face, below its top, the stick read in its plane.
    #[must_use]
    pub const fn on(normal: Vec3) -> Self {
        Self { normal, lip: Lip::Below, frame: normal, latched: Vec2::ZERO, turn: None }
    }
}

/// A corner a climber is carried round (M6 A16c): a phase of its [`ClimbHold`], not a move, which the tick that
/// finds the face round an outside corner or across an inside one starts and the ticks after it carry out. The
/// module `climb`'s docs have the path and how long it takes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClimbTurn {
    /// The face it turns from and the one it turns onto, each out of its face toward the climber: the hold's
    /// normal goes from one to the other at an even rate, and the climber's yaw with it.
    pub from: Vec3,
    pub onto: Vec3,
    /// Where the capsule's centre was when the turn began, and where it ends, at the hold's gap off the new face.
    pub start: Vec3,
    pub end: Vec3,
    /// What the carry goes round, at the start's height: an outside corner's edge, or the centre of the arc that
    /// cuts an inside corner. `None` when the climber turns where it is, already in an inside corner.
    pub pivot: Option<Vec3>,
    /// How long the turn takes, in the owner's time, and how much of it has passed.
    pub lasts: SimDuration,
    pub taken: SimDuration,
}

impl ClimbTurn {
    fn write_canonical(&self, hasher: &mut StateHasher) {
        let Self { from, onto, start, end, pivot, lasts, taken } = *self;
        for v in [from, onto, start, end] {
            hasher.vec3(v);
        }
        match pivot {
            Some(pivot) => {
                hasher.u8(1);
                hasher.vec3(pivot);
            }
            None => hasher.u8(0),
        }
        hasher.u64(lasts.as_subticks());
        hasher.u64(taken.as_subticks());
    }
}

/// Where a climber's hands are against the top of its face (M6 A16a).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Lip {
    /// On the face: the stick may take it higher.
    #[default]
    Below,
    /// At the top: a climb higher found no face for its hands, so it stayed, and a stick toward the face
    /// asks for a top-out.
    Reached,
    /// At the top, and the top-out was refused there (no room, or no top a mantle takes): it hangs until it
    /// climbs down from the lip or along it, or on up where the face goes on.
    Refused,
}

impl Lip {
    const fn code(self) -> u8 {
        match self {
            Self::Below => 0,
            Self::Reached => 1,
            Self::Refused => 2,
        }
    }
}

/// All a controller carries from tick to tick.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ControllerState {
    pub mode: GroundMode,
    /// How it's getting about besides its feet (M6 A14). Held from tick to tick and in the checksum. A16a's
    /// climbing enters [`TraversalMode::Climbing`] with [`Self::climb`] and leaves it with it; A17's glide is
    /// [`TraversalMode::Gliding`] alone, whose heading is the facing and whose sink is the velocity, so it holds
    /// nothing more. A teleport, like a spawn, starts it at [`TraversalMode::None`].
    pub traversal: TraversalMode,
    /// The face it climbs, while it climbs (M6 A16a). The climb's tick runs on this, not on the mode, so a
    /// mode set with no face held walks as before.
    pub climb: Option<ClimbHold>,
    /// The stamina its climbs and glides have spent since its feet last stood on the ground, on its own clock
    /// (M6 A16a, A17). It stays zero with the profile's stamina off.
    pub stamina_spent: SimDuration,
    /// In m/s. Horizontal while grounded, whatever the slope: a tick lays it along the ground.
    pub velocity: Vec3,
    /// The surface under the character while grounded or sliding, and otherwise the last one.
    pub ground_normal: Vec3,
    /// The owner's time left in which a jump still works after walking off a ledge.
    pub coyote: SimDuration,
    /// A jump was pressed while the owner's clock stood still, and goes when it moves.
    pub jump_waiting: bool,
    /// Remaining owner time before a supported jump, when this actor opts in.
    pub(crate) jump_preparation: Option<SimDuration>,
    pub(crate) jump_preparation_moving: bool,
    pub(crate) jump_rebound: SimDuration,
    pub events: ControllerEvents,
}

impl Default for ControllerState {
    fn default() -> Self {
        Self {
            mode: GroundMode::default(),
            traversal: TraversalMode::None,
            climb: None,
            stamina_spent: SimDuration::ZERO,
            velocity: Vec3::ZERO,
            ground_normal: Vec3::Y,
            coyote: SimDuration::ZERO,
            jump_waiting: false,
            jump_preparation: None,
            jump_preparation_moving: false,
            jump_rebound: SimDuration::ZERO,
            events: ControllerEvents::default(),
        }
    }
}

impl ControllerState {
    /// Whether a stationary jump is preparing on a supporting surface.
    #[must_use]
    pub fn preparing_jump(self) -> bool {
        self.mode == GroundMode::Grounded
            && !self.jump_preparation_moving
            && self.jump_preparation.is_some_and(|time| time != SimDuration::ZERO)
    }

    /// Where a traveling jump is between loading the support (0) and pushing off (1).
    #[must_use]
    pub fn moving_jump_preparation(self) -> Option<f32> {
        if self.mode != GroundMode::Grounded || !self.jump_preparation_moving {
            return None;
        }
        self.jump_preparation.filter(|&remaining| remaining != SimDuration::ZERO).map(|remaining| {
            ((MOVING_JUMP_PREPARATION - remaining).as_subticks() as f32
                / SimDuration::from_ticks(1).as_subticks() as f32)
                .min(1.0)
        })
    }

    /// Written field by field, destructured so a new field can't be forgotten.
    fn write_canonical(&self, hasher: &mut StateHasher) {
        let Self {
            mode,
            traversal,
            climb,
            stamina_spent,
            velocity,
            ground_normal,
            coyote,
            jump_waiting,
            jump_preparation,
            jump_preparation_moving,
            jump_rebound,
            events,
        } = *self;
        hasher.u8(mode.code());
        // Always written (`CHECKSUM_LAYOUT` 10): every run has one, and A14 re-recorded every replay for it.
        hasher.u8(traversal.code());
        hasher.vec3(velocity);
        hasher.vec3(ground_normal);
        hasher.u64(coyote.as_subticks());
        // Nothing unless it's set, as a party writes nothing without one: only a run that presses jump in
        // a freeze has this to say, and every other keeps its checksums.
        if jump_waiting {
            hasher.u8(1);
        }
        let ControllerEvents {
            landed,
            landing_speed,
            jumped,
            left_ground,
            stepped_up,
            height_pop,
            ledge_held,
            pushed_out,
        } = events;
        for flag in [landed, jumped, left_ground, stepped_up, ledge_held, pushed_out] {
            hasher.u8(u8::from(flag));
        }
        hasher.f32(landing_speed);
        hasher.f32(height_pop);
        // Only the actors that opt in carry the grounded jump policy.
        if let Some(remaining) = jump_preparation {
            hasher.u8(1);
            hasher.u64(remaining.as_subticks());
            hasher.u8(u8::from(jump_preparation_moving));
            hasher.u64(jump_rebound.as_subticks());
        }
        // A climb's face and its stamina (M6 A16a), each only while it's set, so nothing that never climbs
        // moves a checksum.
        if let Some(ClimbHold { normal, lip, frame, latched, turn }) = climb {
            hasher.u8(2);
            hasher.vec3(normal);
            hasher.u8(lip.code());
            hasher.vec3(frame);
            hasher.f32s(&[latched.x, latched.y]);
            // A corner's turn (M6 A16c) only while it's carried, so a climb that turns none keeps its checksums.
            if let Some(turn) = turn {
                hasher.u8(4);
                turn.write_canonical(hasher);
            }
        }
        if stamina_spent != SimDuration::ZERO {
            hasher.u8(3);
            hasher.u64(stamina_spent.as_subticks());
        }
    }
}

/// An actor's character controller. Every pooled actor carries one, and one with no profile does
/// nothing: its transform is someone else's to move. What it moves by is its set's `movement` section,
/// if its document has one, and otherwise the profile it spawned with.
#[derive(Component, Clone, Copy, Debug, Default, PartialEq)]
pub struct CharacterController {
    profile: Option<ProfileId>,
    /// The state as of its latest tick.
    pub state: ControllerState,
    /// What the running move asks for this tick. `move_characters` takes it, leaving
    /// [`ControllerDrive::NONE`].
    pub drive: ControllerDrive,
}

impl CharacterController {
    /// Whether this actor has a capsule in the world.
    #[must_use]
    pub const fn is_active(&self) -> bool {
        self.profile.is_some()
    }

    /// The profile it runs on.
    #[must_use]
    pub const fn profile(&self) -> Option<ProfileId> {
        self.profile
    }

    pub(crate) fn write_canonical(&self, hasher: &mut StateHasher) {
        let Self { profile, state, drive } = self;
        hasher.u32(profile.map_or(u32::MAX, ProfileId::raw));
        state.write_canonical(hasher);
        drive.write_canonical(hasher);
    }
}

/// The world a simulation's characters move in, with their profiles.
#[derive(Resource)]
pub struct CharacterWorld {
    physics: PhysicsWorld,
    profiles: Vec<ResolvedProfile>,
    /// See [`crate::SimStats::controllers_refused`].
    pub(crate) refused: u64,
    /// The casts climbers' ticks have made so far: see [`crate::SimStats::climb_casts`].
    pub(crate) climb_casts: u64,
    /// The rays the water's samples have cast so far: see [`crate::SimStats::swim_casts`].
    pub(crate) swim_casts: u64,
    /// Characters that went into the water so far: see [`crate::SimStats::swims_started`].
    pub(crate) swims_started: u64,
    /// Wall time of the latest step's `move_characters`. Performance only: it never reaches state.
    pub(crate) last_time: Duration,
    /// The cells live edits replaced in its world (M6 W14d, [`crate::zone::edit_terrain`]): what every placement
    /// stands its actor on ([`crate::zone::on_edited_ground`]). Empty in any simulation no live edit reached, so
    /// in every replay; no checksum reads it.
    pub(crate) edited: Vec<crate::zone::EditedCell>,
    /// The untouched statics while the current zone has live terrain. A departure shelves these
    /// with the zone, matching the renderer which drops unsaved brush strokes on departure.
    pub(crate) before_edits: Option<Box<PhysicsWorld>>,
    /// Whose each of [`Self::physics`]' props is, which goes wherever that world's props go.
    props: Props,
    /// Props that fell out of the world so far: see [`crate::SimStats::props_lost`].
    pub(crate) props_lost: u64,
    /// What this step's props felt, until it's published.
    pub(crate) impacts: Impacts,
}

impl CharacterWorld {
    pub(crate) fn new(physics: PhysicsWorld) -> Self {
        Self {
            physics,
            props: Props::default(),
            props_lost: 0,
            impacts: Impacts::NONE,
            profiles: Vec::new(),
            refused: 0,
            climb_casts: 0,
            swim_casts: 0,
            swims_started: 0,
            last_time: Duration::ZERO,
            edited: Vec::new(),
            before_edits: None,
        }
    }

    /// Starts its counts over, for a fight that does, and puts its props back where they were added. Its bodies have gone
    /// with their actors by then.
    pub(crate) fn restart(&mut self) {
        let Self {
            // The ground stays, with what the physics counted since the last step thrown away.
            physics,
            // The game's numbers.
            profiles: _,
            refused,
            climb_casts,
            swim_casts,
            swims_started,
            last_time,
            // A live edit of the ground stays with it.
            edited: _,
            before_edits: _,
            props,
            props_lost,
            impacts,
        } = self;
        debug_assert_eq!(physics.body_count(), 0);
        props.restart(physics);
        *props_lost = 0;
        *impacts = Impacts::NONE;
        let _ = physics.take_stats();
        *refused = 0;
        *climb_casts = 0;
        *swim_casts = 0;
        *swims_started = 0;
        *last_time = Duration::ZERO;
    }

    /// The collision world, for queries: cameras and hit tests read this.
    #[must_use]
    pub const fn physics(&self) -> &PhysicsWorld {
        &self.physics
    }

    /// The collision world, for what else lives in it: hurtboxes, set in
    /// [`CombatSet::Movement`](crate::CombatSet::Movement) after `move_characters`. A character's
    /// capsule ([`actor_body`]) is `move_characters`' to move.
    pub const fn physics_mut(&mut self) -> &mut PhysicsWorld {
        &mut self.physics
    }

    /// The world's props, whose each is and where the last steps left them.
    pub(crate) const fn props(&self) -> &Props {
        &self.props
    }

    /// The same, with what the props have felt this step.
    pub(crate) const fn felt_props(&mut self) -> (&PhysicsWorld, &mut Props, &mut Impacts) {
        (&self.physics, &mut self.props, &mut self.impacts)
    }

    pub(crate) const fn physics_and_props(&mut self) -> (&mut PhysicsWorld, &mut Props) {
        (&mut self.physics, &mut self.props)
    }

    pub(crate) fn add_profile(&mut self, profile: &ControllerProfile) -> Result<ProfileId, ProfileError> {
        let resolved = ResolvedProfile::new(profile)?;
        let id = ProfileId(u32::try_from(self.profiles.len()).expect("fewer than 2³² profiles"));
        self.profiles.push(resolved);
        Ok(id)
    }

    /// The profile behind an ID.
    #[must_use]
    pub fn profile(&self, id: ProfileId) -> Option<&ResolvedProfile> {
        self.profiles.get(id.0 as usize)
    }

    /// Hashes every profile, in ID order, as a replay records move data.
    pub(crate) fn profiles_hash(&self) -> u64 {
        let mut hasher = StateHasher::new();
        hasher.u32(self.profiles.len() as u32);
        for profile in &self.profiles {
            profile::write_canonical(profile.authored(), &mut hasher);
        }
        hasher.finish()
    }

    /// Replaces the collision world and its props, keeping the profiles. Bodies live in it, so this can only come
    /// before any has been added.
    pub(crate) fn replace_physics(
        &mut self,
        physics: PhysicsWorld,
        props: Props,
        needed: usize,
    ) -> Result<(), PhysicsWorldError> {
        if self.physics.body_count() != 0 {
            return Err(PhysicsWorldError::BodiesExist);
        }
        if physics.body_capacity() < needed {
            return Err(PhysicsWorldError::TooSmall { capacity: physics.body_capacity(), needed });
        }
        self.physics = physics;
        self.props = props;
        self.before_edits = None;
        self.edited.clear();
        Ok(())
    }

    /// Trades the world's statics and props for those of a zone, its bodies staying.
    pub(crate) fn swap_statics(&mut self, zone: &mut PhysicsWorld, props: &mut Props) {
        if let Some(original) = self.before_edits.take() {
            let taken = self.physics.retake_statics(&original);
            debug_assert!(taken.is_ok(), "{taken:?}");
            // They lie on ground that's going, and one in a hole that's filled in would fall out of the world.
            self.props.restart(&mut self.physics);
            self.edited.clear();
        }
        self.physics.swap_statics(zone);
        std::mem::swap(&mut self.props, props);
        self.props.arrive(&self.physics);
        self.meet_props();
    }

    /// Makes every character's capsule meet props while the world has any, and say nothing of them while it has none. For
    /// whatever adds or takes out a prop. Allocates nothing.
    pub(crate) fn meet_props(&mut self) {
        let props = self.has_props();
        self.physics.regroup_bodies(|id, groups| {
            // Capsules are numbered under the props, and hurtboxes over them.
            if id >= RigidId(0).body() {
                groups
            } else if props::is_standing(groups) {
                profile::capsule_groups(props)
            } else {
                profile::fallen_groups(props)
            }
        });
    }

    /// Gives a newly spawned actor its capsule, or leaves it without a controller if it can't have
    /// one, and counts that: a spawn inside a step has nowhere to report to. `movement` is what its
    /// document says it moves by, if it says.
    pub(crate) fn spawned(
        &mut self,
        id: ActorId,
        profile: Option<ProfileId>,
        movement: Option<&ResolvedProfile>,
        transform: &ActorTransform,
    ) -> CharacterController {
        let Some(profile) = profile else { return CharacterController::default() };
        let added = movement
            .or_else(|| self.profile(profile))
            .map(|resolved| resolved.body(actor_body(id), transform.position, transform.yaw))
            .map(|body| BodyDesc { groups: profile::capsule_groups(self.has_props()), ..body });
        if !added.is_some_and(|body| self.physics.add_body(body).is_ok()) {
            self.refused += 1;
            return CharacterController::default();
        }
        CharacterController { profile: Some(profile), ..CharacterController::default() }
    }

    /// Fits an actor's capsule to what a live edit made of its numbers, around feet that stay exactly
    /// where they are. Something it now overlaps pushes it out when it next moves, as a spawn inside a
    /// wall does, by no more than it grew. One with no body, off the field, gets a new one as it comes on.
    pub(crate) fn refit_body(
        &mut self,
        id: ActorId,
        was: &ResolvedProfile,
        now: &ResolvedProfile,
        transform: &ActorTransform,
    ) {
        let body = actor_body(id);
        let groups = self.physics.body_groups(body);
        if now.same_body(was) || !self.physics.remove_body(body) {
            return;
        }
        let mut refitted = now.body(body, transform.position, transform.yaw);
        // What it meets stays what it was: a capsule that [`Self::fell`] stays out of everyone's way.
        refitted.groups = groups.unwrap_or(refitted.groups);
        // It has just made room, and a resolved profile's capsule is one the world takes.
        let added = self.physics.add_body(refitted);
        debug_assert!(added.is_ok(), "{added:?}");
    }

    /// An actor is defeated: its capsule leaves the fight. Nobody meets it from here on, so a corpse holds
    /// up no one's walk and a crowd can close over it. It stays a body, in nobody's group, because what's
    /// falling still has a floor and walls: its defeat plays out on the same controller, on what it was
    /// standing on, and a push still stops at a wall.
    pub(crate) fn fell(&mut self, id: ActorId) {
        // An actor with no capsule has nothing to take out.
        let _ = self.physics.set_body_groups(actor_body(id), profile::fallen_groups(self.has_props()));
        self.physics.unset_character(actor_body(id));
    }

    /// Takes an actor's bodies out of the world: its capsule and any hurtboxes, whose IDs nothing will
    /// use again, so leaving them would fill the world.
    pub(crate) fn despawned(&mut self, id: ActorId) {
        self.physics.remove_body(actor_body(id));
        remove_hurtboxes(&mut self.physics, id);
    }
}

/// A collision world a simulation can't take.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum PhysicsWorldError {
    #[error("actors with controllers already have bodies in the current world")]
    BodiesExist,
    #[error("the world holds {capacity} bodies, and the actor pool needs {needed}")]
    TooSmall { capacity: usize, needed: usize },
    /// A prop goes in by [`crate::Simulation::add_prop`], which gives it its ID.
    #[error("the world has rigid bodies of its own, or room for them")]
    HasRigidBodies,
    /// They'd be lost with the world they're in.
    #[error("the current world has {0} props")]
    PropsExist(usize),
}

/// A vector's horizontal part as a unit vector, if it has one.
fn horizontal(v: Vec3) -> Option<Vec3> {
    let flat = Vec3::new(v.x, 0.0, v.z);
    if flat.length_squared() < 1e-8 { None } else { flat.try_normalize() }
}

/// Whether a traversal tick of `delta` spends the last of the profile's stamina, counting it.
fn tires(state: &mut ControllerState, profile: &ResolvedProfile, delta: SimDuration) -> bool {
    let Some(stamina) = profile.stamina() else { return false };
    state.stamina_spent += delta;
    state.stamina_spent >= stamina
}

pub(crate) fn water_at(
    water: &[sapphire_zone::water::CookedWaterVolume],
    physics: &PhysicsWorld,
    rays: &Cell<u32>,
    Vec3 { x, y, z }: Vec3,
) -> Option<WaterSample> {
    WaterVolumes::over(water, SceneryFloor::new(physics, rays)).at(x, y, z)
}

/// What [`move_characters`] reads and moves of each character: its fighter only to know whether it's defeated, which
/// asks no water (M6 A19); its moves and their output only to end the move it enters water in (M6 A19), unless that
/// move is a hit's reaction, and to take back that move's hit volumes and perfect-dodge window for this step.
type MovedCharacter = (
    &'static Controls,
    &'static EntityClock,
    &'static mut MoveRunner,
    &'static mut MoveOutput,
    Option<&'static Fighter>,
    &'static mut CharacterController,
    &'static mut ActorTransform,
);

/// [`crate::CombatSet::Movement`], after whatever writes [`CharacterController::drive`]: every
/// character in ID order, on its own clock. One moved earlier in the tick is where a later one's casts
/// find it.
#[allow(clippy::too_many_arguments, reason = "a system's parameters read as what it touches")]
pub(crate) fn move_characters(
    table: Res<'_, ActorTable>,
    party: Res<'_, Party>,
    library: Res<'_, MoveLibrary>,
    mut characters: ResMut<'_, CharacterWorld>,
    world_clock: Res<'_, WorldClock>,
    zone: Option<Res<'_, SimZone>>,
    legacy: Option<Res<'_, crate::simulation::LegacyTiming>>,
    mut actors: Query<'_, '_, MovedCharacter>,
) {
    let stopwatch = Stopwatch::start();
    let characters = &mut *characters;
    let water = zone.as_deref().map_or(&[][..], SimZone::water);
    let world_time = world_clock.0.last_delta().as_secs_f32();
    for (id, entity) in table.iter().filter(|&(id, _)| !party.is_off_field(id)) {
        let Ok((controls, clock, mut runner, mut output, fighter, mut controller, mut transform)) =
            actors.get_mut(entity)
        else {
            continue;
        };
        let Some(spawned) = controller.profile.and_then(|id| characters.profiles.get(id.0 as usize)) else {
            continue;
        };
        let profile = runner.set().and_then(|set| library.movement(set)).unwrap_or(spawned);
        let controller = &mut *controller;
        let drive = std::mem::take(&mut controller.drive);
        let pressed_jump = drive.locomotion && controls.pressed().contains(Buttons::JUMP);
        // The defeated have no water: a defeat ends a swim, and the body sinks.
        let own_time = clock.0.last_delta().as_secs_f32();
        let mut context = step::StepContext {
            world_pace: if own_time > 0.0 { world_time / own_time } else { 1.0 },
            water: if fighter.is_some_and(Fighter::is_defeated) { &[] } else { water },
            legacy: legacy.is_some(),
            ..Default::default()
        };
        let input = ControllerInput {
            stick: controls.current.stick.to_vec2(),
            jump: pressed_jump || drive.jump,
            drive,
            water: None,
        };
        let was = controller.state.traversal;
        // A body comes and goes with its actor, and only spheres and capsules move, so this has no
        // way to fail.
        let stepped = step::step_counting(
            &mut characters.physics,
            actor_body(id),
            &mut transform,
            &mut controller.state,
            profile,
            &input,
            clock.0.last_delta(),
            &mut context,
        );
        characters.swim_casts += u64::from(context.rays.get());
        characters.climb_casts += u64::from(context.casts);
        let entered = !in_water(was) && in_water(controller.state.traversal);
        characters.swims_started += u64::from(entered);
        // Nobody fights in the water (M6 A19): a move she comes in on, a swing pressed mid-jump or a dash attack
        // down a bank, ends as she enters, read to this step, and none of its hit volumes or perfect-dodge window
        // from this step's reading sweeps after it. The rest of what it published for this step stands, as a cut
        // move's does: its cues (a swing's whoosh) and its defensive windows, hurtboxes and armour. A hit's reaction
        // plays on, swum. A force made later in this step (a blow's reaction in Resolve, a script's in Commands)
        // begins on the next and plays on in the water.
        if entered && !plays_a_reaction(&library, &runner) {
            runner.running = None;
            output.volumes = Default::default();
            output.perfect_window = None;
        }
        debug_assert!(stepped.is_ok(), "{stepped:?}");
        if characters.has_props() {
            // To the props it goes as fast as they see it go, and never faster than its own numbers: in slow motion it's
            // quicker than the world, and what it kicks would fly off as the world speeds up again.
            let seen = if world_time > 0.0 { (own_time / world_time).min(1.0) } else { 1.0 };
            let step::PropsMet { met, wanted, left } = context.props;
            let push = Push { wanted: wanted * seen, force: profile.push_force(), time: world_time };
            characters.push_props(actor_body(id), &met, &push);
            characters.tell_props(actor_body(id), left * seen);
        }
    }
    characters.last_time = stopwatch.elapsed();
}

/// Whether the move `runner` plays is one of its fighter's reactions: what a hit forces.
fn plays_a_reaction(library: &MoveLibrary, runner: &MoveRunner) -> bool {
    let Some(name) = runner.running_name(library) else { return false };
    runner
        .set()
        .and_then(|set| library.current(set))
        .and_then(MoveSet::fighter)
        .is_some_and(|fighter| fighter.reactions.contains(name))
}

#[cfg(test)]
mod tests;

#[test]
fn a_horizontal_heading_needs_a_usable_projection() {
    assert_eq!(horizontal(Vec3::new(0.00009, 1.0, 0.0)), None);
    let direction = horizontal(Vec3::new(0.00011, 1.0, 0.0)).unwrap();
    assert!(direction.abs_diff_eq(Vec3::X, 1e-6));
}
