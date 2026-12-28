//! The animation graph (spec §5.13, `docs/m2-plan.md`'s N3): one character's layered state machine,
//! plain and allocation-free once built, evaluated on its owner's clock.
//!
//! [`GraphBinding`] is a [graph](sapphire_pose_formats::graph)'s compiled
//! [`GraphProgram`](sapphire_pose_formats::graph::v2::GraphProgram) resolved for one skeleton and rig
//! ([`GraphBinding::from_program`]): indices where the program has names and masks. [`GraphPlayer`]
//! plays a binding: each frame the app hands it a plain [`GraphInput`] and it writes a [`CharacterPose`].
//!
//! **Graph v2 (M6 A5).** The player acts on each transition's `rules` and on the program's layer ops. A
//! graph converted from version 1 plays version 1's poses bit for bit (`v2_tests` holds what each shipped
//! graph played before the switch, M6 A5c). A program has nested machines, 1D blends and 2D blends over
//! any value registers, machine layers by mask (an additive one against each clip's first tick), sync
//! groups by foot marker, game slots ([`GraphPlayer::set_game_slot`]) and events
//! ([`GraphPlayer::events`]). One compiled for the fixed step (`compile_for(Target::Simulation)`, what the
//! cook writes) runs there; [`FixedGraphHistory::try_new`] refuses one compiled for presentation.
//!
//! # The layers, bottom to top
//!
//! 1. **Locomotion:** a state machine, each state one clip or a blend space, moved by
//!    [`LocomotionInput`]. A blend space's synced clips share one phase, so legs don't cross, and their
//!    playback scales to match the feet to the speed.
//! 2. **Combat:** [`CombatInput`] names the move playing and how far into it, and a table in the
//!    document names the clip. A move with no mask replaces everything below, which isn't sampled.
//!    `sapphire_anim` can't see the simulation (spec §5.13), so the app fills this from
//!    `ActorView::moves`.
//! 3. **Additive:** always-on layers such as breathing, and reactions the game starts, each the
//!    difference between a clip and its own first tick.
//! 4. **Morph weights:** whatever the playing clip keys, and a procedural blink.
//! 5. **Eyes** (M6 A22, the `eyes` module): saccades between gaze holds through the rig's look-at, eye
//!    bones or look expressions, on top of whatever the layers left them, a large jump sometimes with a
//!    blink.
//!    Presentation only: the fixed step never turns them.
//! 6. **Impact** (M6 A8, the `impact` module): the latest hits' damped swing of a few joints up the spine,
//!    about the horizontal axis across each blow, from the hits presentation hands the player
//!    ([`GraphPlayer::set_hits`]). Presentation only, as the eyes are.
//! 7. **Fit** (M6 A7, the `fit` module): the ground blend's legs turned and their stride scaled so a
//!    planted foot keeps pace with the controller, before foot IK, over a blend that gave the idle's share
//!    of its pose to its gaits as it was weighed. Presentation only, as the eyes are.
//!
//! # Hits from a side
//!
//! A move a hit started plays its row's clip from the hit's side (a `variants` table, M6 A8) when the row
//! has one: [`HitTaken::serial`] names the playing. Presentation chooses it ([`GraphPlayer::set_hits`]), so
//! the fixed step, which hands its player no hits and binds a program without variants, plays the row's
//! clip, the one the move's tables are baked from.
//!
//! # Transitions
//!
//! A state's start, a move's start or end and a reaction's restart are all one thing: an
//! [inertialized](crate::inertia) transition. The new pose plays at full weight from that frame, with
//! the old pose's offset and velocity decaying out per joint, so nothing fades in. A transition is
//! taken from the pose last drawn, at the time it was drawn, so the first frame after one has already
//! decayed by that frame's time, and a transition inside a decay needs no special case.
//!
//! # Time
//!
//! Everything runs on the owner's clock, read as presented ticks ([`GraphInput::ticks`]), the same
//! number transforms draw at. A frozen clock with the same input is skipped outright ([`GraphPlayer::evaluate`]
//! returns `false`), so hitstop holds a pose at no cost and bit for bit. The key covers every input,
//! so a parameter changed on a frozen clock still shows, in full at once since no time passes to
//! smooth it over, and a transition on a frozen clock records itself, draws nothing different and
//! decays once the clock moves.
//!
//! **A pose and a hit volume agree on the same tick** because a move's clip position is the move's
//! own `elapsed`, tick for tick: the same number that reads its baked tables. [`CombatInput::position`]
//! says how to fill it. During a transition's decay the visible pose is off from them by what's left
//! of the offset, as `docs/m2-plan.md` §3 accepts; [`GraphPlayer::target`] is the pose without it.
//!
//! # A defeat
//!
//! A defeated actor's move ends and nothing more starts, so without more a character would get up when
//! it did. [`GraphInput::defeated`] keeps the last move: it plays on to its clip's end and stays there,
//! breathing and blink stopped, a cut or not. Past the end, with nothing decaying, it's a frozen clock's
//! case, so a body on the floor costs nothing.
//!
//! # Replacing a graph
//!
//! [`GraphPlayer::replace`] takes a new binding for live tuning (T2) and takes effect at the next
//! state's start, as a replaced move set does at the next move's: what's playing goes on as it was, and
//! the next start reads the new one, by name. A move that's playing keeps its clip to its end, so a
//! locomotion state's start under it doesn't take the new graph. A move the graph has no row for isn't
//! playing, so it doesn't keep anything waiting: the new graph comes in before its table's read, which
//! is how a graph that adds a row plays that move at all.
//!
//! # Signals
//!
//! [`GraphPlayer::teleports`] counts the frames the pose jumped on purpose: [`GraphInput::cut`], or a
//! clock that ran backwards. Secondary motion (N5) resets when it changes, whatever frames it missed.
//! Root motion stays with the simulation, so no loop of a graph moves the character.
//!
//! # Cost
//!
//! One frame samples the clips that weigh in, usually one or two and an additive, about 3 µs each at
//! 155 joints on an M5; a transition frame samples the whole target twice more. Nothing allocates once
//! a player exists (`tests/allocations.rs`).

pub(crate) mod canonical;
mod debug;
mod eyes;
mod fit;
mod fixed;
mod fixed_body;
pub(crate) mod ground_footwork;
mod impact;
mod program;

pub use fixed_body::{
    BodyMotionBound, BodyMotionError, BodyReadSpan, BodyRoot, BodySample, BodyStep, BodyStepError, FixedBody,
    FixedBodyPolicy,
};

pub use debug::{GraphSnapshot, LayerTrace, OverrideError, ParameterTrace};
pub use fixed::{FixedGraphHistory, GraphHistoryError, GraphStepStamp};
pub use impact::{HitTaken, MAX_HITS};

use std::sync::Arc;

use sapphire_core::Name;
use sapphire_math::{Transform, Vec2, Vec3};
use sapphire_pose_formats::clip::{ArchivedClip, ClipError, DEFAULT_RATE};
use sapphire_pose_formats::graph::v2::program::{ConditionOp, Span, Target};
use sapphire_pose_formats::graph::v2::{
    self, MAX_GAME_SLOTS, MAX_LAYERS, MAX_MACHINE_DEPTH, MAX_PARAMETERS, TransitionRules, TraversalMode,
};
use sapphire_pose_formats::graph::{GraphMask, MAX_ADDITIVE_LAYERS, MAX_BLEND_SAMPLES};
use sapphire_pose_formats::rig::{ArchivedCharacterRig, HumanBone};
use sapphire_pose_formats::skeleton::ArchivedSkeleton;
use sapphire_serialize::AssetId;

use crate::blend::{JointMask, add_with_math, blend_with_math, make_delta_with_math};
use crate::blend_space::{BlendPoint, blend_weights_with_math};
use crate::character::CharacterPose;
use crate::inertia::{Inertia, PoseRef, Transition};
use crate::pose_math::PoseMath;
use crate::sample::{self, overlay_weights};
use debug::Overrides;
use ground_footwork::{FootworkClips, GroundFootwork};

/// A tick of the owner's clock, in the units [`ArchivedClip::rate`] counts in.
const CLOCK_RATE: f64 = DEFAULT_RATE as f64;

/// How far on a new pose is sampled to find its velocity at a transition, in ticks.
const VELOCITY_STEP: f32 = 1.0;

/// Metres per second at which the last braking step travels less than 5 mm per tick.
const GATHER_STOP_SPEED: f32 = 0.25;

/// Residual gait speed needed to make a separate recovery step worthwhile.
const GATHER_MIN_SPEED: f32 = 0.45;

/// How long the stop's weight transfer and recovery step take on the owner's clock.
const GATHER_TICKS: f32 = 11.0;

/// Where clips come from: the asset server, in an app, read in place with no copy. Looked up by ID so
/// two revisions of a graph can share the clips they share.
pub trait ClipSource: Sync {
    /// The clip with this ID, if it's loaded.
    fn clip(&self, id: AssetId) -> Option<&ArchivedClip>;
}

impl<T: ClipSource + ?Sized> ClipSource for &T {
    fn clip(&self, id: AssetId) -> Option<&ArchivedClip> {
        (**self).clip(id)
    }
}

impl ClipSource for [(AssetId, &ArchivedClip)] {
    fn clip(&self, id: AssetId) -> Option<&ArchivedClip> {
        self.iter().find(|(candidate, _)| *candidate == id).map(|(_, clip)| *clip)
    }
}

/// What a character's feet are doing, in plain numbers the app fills: from a controller's state, or
/// from positions when there is none.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LocomotionInput {
    /// Metres a second over the ground.
    pub speed: f32,
    /// Which way, relative to where the character faces, in radians about +Y: 0 is straight ahead and
    /// a quarter turn is toward +X, the character's left, as yaw turns. It can be whole turns off: a
    /// heading less a yaw isn't wrapped.
    pub direction: f32,
    /// Whether it's on the ground, not in the air.
    pub grounded: bool,
    /// Whether it landed since the last frame.
    pub landed: bool,
    /// The controller is preparing to jump while still grounded.
    pub preparing_jump: bool,
    /// A traveling jump is loading (0) or extending (1) on the incoming support.
    pub moving_jump_preparation: Option<f32>,
    /// Horizontal controller speed on the fixed step that began the flight.
    pub departure_speed: Option<f32>,
    /// Forward controller speed on the fixed step that touched down, when available.
    pub touchdown_forward_speed: Option<f32>,
    /// How it's getting about, the controller's own mode (M6 A16b): what a `Traversal(Mode)` parameter
    /// reads. While it climbs, [`Self::speed`] and [`Self::direction`] are its velocity in the held face's
    /// plane, a quarter turn toward its left and none straight up the face ([`crate::MotionObservation`]).
    pub traversal: TraversalMode,
}

impl Default for LocomotionInput {
    fn default() -> Self {
        Self {
            speed: 0.0,
            direction: 0.0,
            grounded: true,
            landed: false,
            preparing_jump: false,
            moving_jump_preparation: None,
            departure_speed: None,
            touchdown_forward_speed: None,
            traversal: TraversalMode::None,
        }
    }
}

/// The move a character is playing, from the simulation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CombatInput {
    /// The move's name.
    pub name: Name,
    /// Which playing this is, of all the character's. A change of this or the name is a transition: a
    /// party's next member counts its own.
    pub serial: u32,
    /// How far into the move, at the time [`GraphInput::ticks`] says, in the owner clock's ticks: the
    /// move's `elapsed` at the latest step less how far behind that step this frame draws. Below 0
    /// reads as 0: the frame draws the instant before a move the simulation has already started.
    pub position: f64,
}

/// A reaction the game has asked for: a count that goes up by one each time, since a frame can miss
/// a step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ReactionInput {
    /// The reaction asked for last.
    pub name: Name,
    /// How many have been asked for, all told.
    pub count: u32,
}

impl Default for ReactionInput {
    fn default() -> Self {
        Self { name: Name::new(""), count: 0 }
    }
}

/// Everything a frame asks of a graph. Plain data, compared whole to tell whether anything changed.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GraphInput {
    /// The owner clock's presented time, in ticks with a fraction.
    pub ticks: f64,
    pub locomotion: LocomotionInput,
    pub combat: Option<CombatInput>,
    pub reaction: ReactionInput,
    /// The character jumped, so this frame's pose stands alone: no decay from what was drawn, and
    /// secondary motion starts over. For a frame: a respawn, a camera cut.
    pub cut: bool,
    /// The character is out of the fight for good (`Fighter::is_defeated` in `sapphire_gameplay`).
    /// Nothing more will start, so the move it last played goes on to the end of its clip and stays
    /// there rather than locomotion taking over when the move ends, and the breathing and the blink
    /// stop. Back to false, for a new round, and locomotion takes over as it does after any move.
    pub defeated: bool,
}

impl GraphInput {
    /// With nothing that could poison a comparison or a pose. A clock that isn't a number stands at
    /// `drawn`.
    fn sanitized(self, drawn: f64) -> Self {
        let finite = |value: f32| if value.is_finite() { value } else { 0.0 };
        let mut input = self;
        if !input.ticks.is_finite() {
            input.ticks = drawn;
        }
        input.locomotion.speed = finite(input.locomotion.speed).max(0.0);
        input.locomotion.direction = finite(input.locomotion.direction);
        input.locomotion.moving_jump_preparation = input
            .locomotion
            .moving_jump_preparation
            .filter(|phase| input.locomotion.grounded && phase.is_finite())
            .map(|phase| phase.clamp(0.0, 1.0));
        input.locomotion.departure_speed =
            input.locomotion.departure_speed.filter(|speed| speed.is_finite() && *speed >= 0.0);
        input.locomotion.touchdown_forward_speed =
            input.locomotion.touchdown_forward_speed.filter(|speed| speed.is_finite());
        if let Some(combat) = &mut input.combat
            && !combat.position.is_finite()
        {
            combat.position = 0.0;
        }
        input
    }
}

/// What can't be bound.
#[derive(Debug, thiserror::Error)]
pub enum GraphBindError {
    #[error("clip `{name}` ({id}) isn't loaded")]
    MissingClip { name: String, id: AssetId },
    #[error("clip `{name}` ({id}) doesn't fit this skeleton")]
    WrongSkeleton {
        name: String,
        id: AssetId,
        #[source]
        source: ClipError,
    },
    #[error("mask `{mask}` names {bone:?}, which this character's rig doesn't have")]
    NoSuchBone { mask: String, bone: HumanBone },
    #[error("blink's expression `{0}` isn't in this character's rig")]
    NoSuchExpression(String),
    #[error("the eyes need a look-at in the character's rig with eye bones or look expressions to move")]
    NoLookAt,
    #[error("the impact swings {0:?}, which this character's rig doesn't have")]
    NoImpactBone(HumanBone),
    #[error("the fit turns and reaches {0:?}, which this character's rig doesn't have")]
    NoFitBone(HumanBone),
    #[error("{0} refers to a name its document doesn't hold: it didn't pass its check")]
    Unchecked(&'static str),
    #[error("two blends name different footwork: a graph's starts and stops are one set")]
    Footworks,
    #[error(
        "a program compiled for presentation can't run in the fixed step: compile it with \
         `compile_for(Target::Simulation)`"
    )]
    PresentationProgram,
    #[error("the program is malformed: {0}")]
    InvalidProgram(&'static str),
}

/// A state, resolved.
#[derive(Clone, Debug)]
struct State {
    name: Name,
    /// Its machine, in [`GraphBinding::machines`].
    machine: u16,
    motion: Motion,
}

#[derive(Clone, Debug)]
enum Motion {
    /// From its state's start, or at a sync group's phase.
    Clip {
        clip: u16,
        looping: bool,
        sync: Option<u8>,
    },
    Blend(Space),
    Takeoff(OneShot),
    Touchdown(OneShot),
    /// A nested machine, by index: never a leaf, since entering it enters its start.
    Machine(u16),
}

/// A state machine, resolved. A graph converted from version 1 has one, its locomotion.
#[derive(Clone, Debug)]
struct BoundMachine {
    name: Name,
    /// Its start, in [`GraphBinding::states`].
    start: u16,
    /// The state of another machine that plays it, for a nested one.
    played_by: Option<u16>,
}

/// One step of a frame's layers, bottom first: what [`GraphProgram`](v2::GraphProgram)'s layer ops
/// resolve to. A graph converted from version 1 has its locomotion, combat, additive layers and
/// reactions.
#[derive(Clone, Copy, Debug)]
enum LayerOp {
    /// The first layer's machine, over the whole body, with the footwork and a landing's catch.
    Base,
    /// Another layer's machine, onto what's below.
    Machine(MachineLayer),
    Combat,
    /// An additive layer, by its slot in [`GraphBinding::additive`].
    Additive(u16),
    Reactions,
}

#[derive(Clone, Copy, Debug)]
struct MachineLayer {
    machine: u16,
    /// Its place in [`Layers::layer_states`].
    slot: u8,
    mask: Option<u16>,
    additive: bool,
    weight: f32,
}

/// Where a parameter's value comes from, resolved.
#[derive(Clone, Copy, Debug)]
enum Value {
    Locomotion(v2::LocomotionValue),
    /// The traversal mode: 0, `None`, until the controller's traversal reaches the graph's input.
    Mode,
    /// A game slot, in [`GraphPlayer::set_game_slot`]'s order.
    Slot(u8),
}

/// An event the graph sends to presentation, resolved.
#[derive(Clone, Debug, PartialEq)]
struct BoundEvent {
    name: Name,
    from: EventFrom,
    min_weight: f32,
}

#[derive(Clone, Debug, PartialEq)]
enum EventFrom {
    /// A contact marker of a foot's track, and the foot's joint in the rig, if it maps one.
    Foot { foot: HumanBone, marker: sapphire_pose_formats::clip::Marker, joint: Option<u16> },
    /// A clip's own event of this name.
    Clip(String),
}

/// The most events a frame keeps for presentation to read; past it they're counted.
pub const MAX_FIRED_EVENTS: usize = 16;

/// An event the last evaluation sent (M6 A6): its name, and for a foot's contact marker which foot and its
/// joint, whose pose after [`GraphPlayer::finish`] (and IK, which plants it) says where the foot stands and
/// which way it points. Plain data of a fixed size, so a frame's events are a fixed array and reading them
/// allocates nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FiredEvent {
    pub name: Name,
    /// The foot whose marker sent it: `None` for a clip's own event.
    pub foot: Option<FiredFoot>,
}

/// The foot a [`FiredEvent`] came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FiredFoot {
    pub foot: v2::Foot,
    pub contact: v2::Contact,
    /// The foot's joint in the pose: `None` for a rig whose humanoid map names no such foot.
    pub joint: Option<u16>,
}

impl FiredEvent {
    const NONE: Self = Self { name: Name::new(""), foot: None };
}

#[derive(Clone, Copy, Debug)]
struct OneShot {
    clips: [u16; 4],
    departure: [f32; 2],
    touchdown: Option<[f32; 2]>,
    accelerating: Option<AcceleratingCatch>,
    anticipate: bool,
}

#[derive(Clone, Copy, Debug)]
struct AcceleratingCatch {
    departure: [f32; 2],
    touchdown: [f32; 2],
}

impl OneShot {
    fn weights(self, departure: f32, touchdown: f32, elapsed: f64, run_ticks: f64) -> [f32; 3] {
        let [low, high] = self.departure;
        let moving = Self::fade(departure, low, high);
        self.weights_from_moving(moving, touchdown, elapsed, run_ticks)
    }

    fn weights_from_moving(self, moving: f32, touchdown: f32, elapsed: f64, run_ticks: f64) -> [f32; 3] {
        let running = self.running(touchdown);
        // Keep the airborne carry on contact. Once the foot is taking load, let a faster
        // arrival use the longer running catch. Limit the change so a standing jump that
        // accelerated in air doesn't swing the sword through the full running arc in six ticks.
        let loaded = Self::fade(elapsed as f32, 1.0, (run_ticks as f32).max(2.0));
        let moving = moving + (1.0 - moving).min(0.44) * running * loaded;
        [1.0 - moving, moving * (1.0 - running), moving * running]
    }

    // A1 begins after the first displayed contact, on its own authored clock.
    const CONTACT_TICK: f64 = 1.0;

    fn time(index: usize, elapsed: f64) -> f64 {
        if index == 3 { elapsed - Self::CONTACT_TICK } else { elapsed }
    }

    fn acceleration(self, departure: f32, touchdown: f32) -> f32 {
        self.accelerating.map_or(0.0, |catch| {
            let [short, long] = catch.departure;
            let [slow, fast] = catch.touchdown;
            (1.0 - Self::fade(departure, short, long)) * Self::fade(touchdown, slow, fast)
        })
    }

    fn running(self, touchdown: f32) -> f32 {
        self.touchdown.map_or(0.0, |[low, high]| Self::fade(touchdown, low, high))
    }

    fn fade(speed: f32, low: f32, high: f32) -> f32 {
        let t = ((speed - low) / (high - low)).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    }
}

#[derive(Clone, Debug)]
struct Space {
    points: Vec<BlendPoint>,
    samples: Vec<Sample>,
    rate: [f32; 2],
    axes: Axes,
    /// The sync group its synced samples' phase is counted in, by foot marker.
    group: Option<u8>,
    /// Whether the graph's footwork plays over it.
    footwork: bool,
}

/// What places a blend.
#[derive(Clone, Copy, Debug)]
enum Axes {
    /// The smoothed velocity: a 2D blend over `velocity_x` and `velocity_z`.
    Velocity,
    /// Two value registers, by gradient bands.
    Two(u8, u8),
    /// One value register, linear between neighbours.
    One(u8),
}

#[derive(Clone, Copy, Debug)]
struct Sample {
    clip: u16,
    /// Where it's authored: a 1D sample's place is `x`.
    at: BlendPoint,
    speed: f32,
    phase: f32,
    sync: bool,
}

#[derive(Clone, Copy, Debug)]
struct StateChange {
    /// Its machine, in [`GraphBinding::machines`].
    machine: u16,
    /// `None` for any of its machine's states.
    from: Option<u16>,
    to: u16,
    /// Its postfix condition over the value registers, in [`GraphBinding::conditions`].
    condition: Span,
    /// Whether the condition reads `finished`.
    finished: bool,
    decay: f32,
    /// What it does beyond its condition.
    rules: TransitionRules,
    /// Where the next gait starts (`finished_at`).
    phase: Option<f32>,
}

#[derive(Clone, Copy, Debug)]
struct MoveEntry {
    name: Name,
    clip: u16,
    mask: Option<u16>,
    decay: f32,
    /// Its clips for a hit from a side, by side, presentation's alone (M6 A8).
    variants: [Option<u16>; 4],
}

#[derive(Clone, Debug)]
struct Added {
    name: Name,
    clip: u16,
    mask: Option<u16>,
    weight: f32,
    fade_out: f32,
    restart: f32,
}

#[derive(Clone, Debug)]
struct BoundBlink {
    /// Which morph targets, and how far.
    targets: Vec<(u16, f32)>,
    period: f64,
    jitter: f64,
    close: f32,
    hold: f32,
    open: f32,
}

/// A graph resolved for one skeleton and rig. Immutable; players share it. Built when a graph loads or
/// is replaced, and allocating then, never after.
#[derive(Clone, Debug)]
pub struct GraphBinding {
    clips: Vec<AssetId>,
    /// Their names in the graph, in the same order: what a timeline's face clip names one by (M6 A23).
    clip_names: Vec<Name>,
    masks: Vec<JointMask>,
    machines: Vec<BoundMachine>,
    /// Every machine's states, each machine's together.
    states: Vec<State>,
    /// Every machine's transitions, in the order they're tried.
    changes: Vec<StateChange>,
    /// A program's condition ops.
    conditions: Vec<ConditionOp>,
    /// A program's value registers.
    parameters: Vec<Value>,
    /// Their names, in the same order: what a snapshot shows and an override names.
    parameter_names: Vec<Name>,
    /// The text of each name a snapshot shows (machines, states, moves, parameters): a name prints as text
    /// only in a debug build, and live link's trace is read from any (M6 A9).
    labels: Vec<(Name, Box<str>)>,
    /// A program's game slots, by name, in their registers' order.
    slots: Vec<Name>,
    /// A program's sync groups: a foot and the marker its phase counts from.
    sync: Vec<(HumanBone, sapphire_pose_formats::clip::Marker)>,
    events: Vec<BoundEvent>,
    ops: Vec<LayerOp>,
    /// The base machine's start, entered to its leaf.
    start: u16,
    smoothing: f32,
    /// Where its program was compiled to run.
    target: Target,
    takeoff: Option<u16>,
    resume_joints: [Option<usize>; 4],
    resume_hips: Option<usize>,
    takeoff_carry: Option<[usize; 3]>,
    footwork: Option<FootworkClips>,
    /// Sorted by name.
    moves: Vec<MoveEntry>,
    combat_exit: f32,
    additive: Vec<Added>,
    reactions: Vec<Added>,
    blink: Option<BoundBlink>,
    eyes: Option<eyes::BoundEyes>,
    impact: Option<impact::BoundImpact>,
    fit: Option<fit::BoundFit>,
}

impl GraphBinding {
    /// The clip the graph's clip block `name` binds, if it has one (M6 A23): what a timeline's face clip plays,
    /// loaded and checked against the skeleton with the rest of the graph's.
    #[must_use]
    pub fn clip_named(&self, name: Name) -> Option<AssetId> {
        self.clip_names.iter().position(|&found| found == name).map(|index| self.clips[index])
    }

    fn move_entry(&self, name: Name) -> Option<u16> {
        self.moves.binary_search_by_key(&name, |entry| entry.name).ok().map(|index| index as u16)
    }

    fn reaction(&self, name: Name) -> Option<u16> {
        self.reactions.iter().position(|entry| entry.name == name).map(|index| index as u16)
    }

    /// The state of `old` (another binding, or this one) by its machine's name and its own, entered
    /// to its leaf.
    fn state_like(&self, old: &Self, state: u16) -> Option<u16> {
        let (before, depth) = old.chain(state);
        let same = |previous: u16, current: u16| {
            let a = &old.states[usize::from(previous)];
            let b = &self.states[usize::from(current)];
            a.name == b.name
                && old.machines[usize::from(a.machine)].name == self.machines[usize::from(b.machine)].name
        };
        let found = (0..self.states.len() as u16).find(|&index| same(state, index))?;
        let (after, new_depth) = self.chain(found);
        (depth == new_depth && (0..depth).all(|i| same(before[i], after[i]))).then(|| self.leaf(found))
    }

    fn root(&self, state: u16) -> u16 {
        let (chain, _) = self.chain(state);
        self.states[usize::from(chain[0])].machine
    }

    fn base_like(&self, old: &Self, state: u16) -> Option<u16> {
        self.state_like(old, state).filter(|&found| self.root(found) == self.root(self.start))
    }

    /// `state`, or if it plays a machine that machine's start, until a state that plays motion.
    fn leaf(&self, mut state: u16) -> u16 {
        for _ in 0..MAX_MACHINE_DEPTH {
            let Motion::Machine(machine) = self.states[usize::from(state)].motion else { break };
            state = self.machines[usize::from(machine)].start;
        }
        state
    }

    /// The active state of each machine from the outermost to `leaf`'s own, and how many.
    fn chain(&self, leaf: u16) -> ([u16; MAX_MACHINE_DEPTH], usize) {
        let mut chain = [leaf; MAX_MACHINE_DEPTH];
        let mut depth = 1;
        let mut machine = self.states[usize::from(leaf)].machine;
        while depth < MAX_MACHINE_DEPTH
            && let Some(outer) = self.machines[usize::from(machine)].played_by
        {
            chain[depth] = outer;
            depth += 1;
            machine = self.states[usize::from(outer)].machine;
        }
        chain[..depth].reverse();
        (chain, depth)
    }

    /// The clips' motion the footwork reads, if the graph has footwork and `state` plays it.
    fn footwork_over(&self, state: u16) -> bool {
        self.footwork.is_some()
            && matches!(&self.states[usize::from(state)].motion, Motion::Blend(space) if space.footwork)
    }

    /// Where its program was compiled to run.
    #[must_use]
    pub fn target(&self) -> Target {
        self.target
    }

    /// Each layer machine's start, entered to its leaf, by its slot, with its clock starting at `now`.
    fn layer_starts(&self, now: f64) -> [LayerState; MAX_LAYERS] {
        let mut starts = [LayerState::default(); MAX_LAYERS];
        for op in &self.ops {
            if let LayerOp::Machine(layer) = *op {
                let start = self.machines[usize::from(layer.machine)].start;
                starts[usize::from(layer.slot)] = LayerState { state: self.leaf(start), started: now };
            }
        }
        starts
    }

    /// The first layer op the pose shows: a whole-body move replaces the layers below it, which aren't
    /// sampled.
    fn first_shown(&self, entry: Option<MoveEntry>) -> usize {
        match entry {
            Some(MoveEntry { mask: None, .. }) => {
                self.ops.iter().position(|op| matches!(op, LayerOp::Combat)).unwrap_or(0)
            }
            _ => 0,
        }
    }

    /// Whether a layer above the base plays a machine in `slot`.
    fn has_layer(&self, slot: usize) -> bool {
        self.ops.iter().any(|op| matches!(op, LayerOp::Machine(layer) if usize::from(layer.slot) == slot))
    }

    /// Whether it has machine layers above the base, whose states the fixed step's history keeps.
    fn has_machine_layers(&self) -> bool {
        self.ops.iter().any(|op| matches!(op, LayerOp::Machine(_)))
    }

    /// A synced clip's position at `phase` of a cycle: counted from the first tick its sync group's
    /// foot makes the group's marker, or from its start with no group or no such marker. The fixed
    /// step reads contacts only through a sync group, including for turn reentry.
    fn synced_position(&self, clip: &ArchivedClip, group: Option<u8>, phase: f32) -> f32 {
        let ticks = f32::from(clip.ticks.to_native());
        let position = phase * ticks;
        let Some(&(foot, marker)) = group.and_then(|group| self.sync.get(usize::from(group))) else {
            return position;
        };
        let first = clip
            .contacts
            .iter()
            .find(|track| track.foot == foot)
            .and_then(|track| track.markers.iter().find(|found| is_marker(&found.marker, marker)))
            .map(|found| f32::from(found.tick.to_native()));
        match first {
            Some(offset) if ticks > 0.0 => (position + offset).rem_euclid(ticks),
            _ => position,
        }
    }

    /// Where `synced_position` plays `tick` of `clip`, as the phase it takes there.
    fn synced_phase(&self, clip: &ArchivedClip, group: Option<u8>, tick: f32) -> f32 {
        let ticks = f32::from(clip.ticks.to_native());
        if ticks <= 0.0 {
            return 0.0;
        }
        let offset = group
            .and_then(|group| self.sync.get(usize::from(group)))
            .and_then(|&(foot, marker)| {
                let track = clip.contacts.iter().find(|track| track.foot == foot)?;
                track.markers.iter().find(|found| is_marker(&found.marker, marker))
            })
            .map_or(0.0, |found| f32::from(found.tick.to_native()));
        ((tick - offset) / ticks).rem_euclid(1.0)
    }

    fn clip<'a, C: ClipSource + ?Sized>(&self, clips: &'a C, index: u16) -> Option<&'a ArchivedClip> {
        clips.clip(self.clips[usize::from(index)])
    }
}

fn bind_mask(
    mask: &GraphMask,
    skeleton: &ArchivedSkeleton,
    rig: Option<&ArchivedCharacterRig>,
) -> Result<JointMask, GraphBindError> {
    let mut joints = JointMask::nothing(skeleton.len());
    for bone in &mask.bones {
        let joint = rig
            .and_then(|rig| rig.humanoid.iter().find(|entry| entry.bone == bone.bone))
            .map(|entry| usize::from(entry.joint.to_native()))
            .ok_or_else(|| GraphBindError::NoSuchBone { mask: mask.name.clone(), bone: bone.bone })?;
        joints.set_subtree(skeleton, joint, bone.weight);
    }
    Ok(joints)
}

fn bind_blink(
    blink: &sapphire_pose_formats::graph::Blink,
    rig: Option<&ArchivedCharacterRig>,
    morph_targets: usize,
) -> Result<BoundBlink, GraphBindError> {
    let expression = rig
        .and_then(|rig| {
            rig.expressions.iter().find(|expression| expression.name.as_str() == blink.expression)
        })
        .ok_or_else(|| GraphBindError::NoSuchExpression(blink.expression.clone()))?;
    let targets = expression
        .morph_targets
        .iter()
        .map(|target| (target.target.to_native() as usize, target.weight.to_native()))
        .filter(|(target, _)| *target < morph_targets)
        .map(|(target, weight)| (target as u16, weight))
        .collect();
    let [least, most] = blink.every.map(f64::from);
    Ok(BoundBlink {
        targets,
        period: (least + most) * 0.5,
        jitter: (most - least) * 0.5,
        close: blink.close as f32,
        hold: blink.hold as f32,
        open: blink.open as f32,
    })
}

impl BoundBlink {
    /// How shut the eyes are at `ticks`: a pure function of the clock and `seed`, so a frozen clock
    /// holds it and a jump lands where it should. Blinks start `period` apart, each up to `jitter` late,
    /// so the time from one's start to the next's stays within the document's `every`.
    fn amount(&self, ticks: f64, seed: u32) -> f32 {
        if self.period <= 0.0 {
            return 0.0;
        }
        let cell = (ticks / self.period).floor();
        // The cell's own blink, or the last one's running on into it.
        for cell in [cell, cell - 1.0] {
            let start = cell * self.period + self.jitter * jitter_of(cell as i64, seed);
            let amount = self.shape((ticks - start) as f32);
            if amount > 0.0 {
                return amount;
            }
        }
        0.0
    }

    /// How shut, `t` ticks from a blink's start: quick to close, held, slower to open.
    fn shape(&self, t: f32) -> f32 {
        if t < 0.0 {
            return 0.0;
        }
        let ease = |u: f32| u * u * (3.0 - 2.0 * u);
        if t < self.close {
            ease(t / self.close)
        } else if t <= self.close + self.hold {
            1.0
        } else if t < self.close + self.hold + self.open {
            1.0 - ease((t - self.close - self.hold) / self.open)
        } else {
            0.0
        }
    }
}

/// A number from 0 to 1 for this blink of this character. Stateless, so a blink's time doesn't depend
/// on when anyone looked.
fn jitter_of(cell: i64, seed: u32) -> f64 {
    let mut value = (cell as u64) ^ (u64::from(seed) << 32 | u64::from(seed));
    value = value.wrapping_add(0x9e37_79b9_7f4a_7c15);
    value = (value ^ (value >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    value = (value ^ (value >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    value ^= value >> 31;
    (value >> 11) as f64 / (1_u64 << 53) as f64
}

/// A move being played.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Playing {
    entry: u16,
    serial: u32,
    position: f64,
    /// The clip it shows: its row's, or the row's variant from the side of the hit that started it
    /// ([`GraphPlayer::choose_move_clip`]).
    clip: u16,
}

impl Playing {
    fn new(graph: &GraphBinding, entry: u16, serial: u32, position: f64) -> Self {
        Self { entry, serial, position, clip: graph.moves[usize::from(entry)].clip }
    }

    /// Its row, showing the clip it plays.
    fn shown(&self, graph: &GraphBinding) -> MoveEntry {
        MoveEntry { clip: self.clip, ..graph.moves[usize::from(self.entry)] }
    }
}

/// A reaction being played.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Reacting {
    entry: u16,
    started: f64,
}

/// A landing's grounded clip and the first pose at which speed may take it back into a gait.
#[derive(Clone, Copy, Debug)]
struct Landing {
    ready: f64,
    serial: u32,
    /// The lowest drawn toe (or ankle) as this catch starts.
    support: Option<usize>,
}

#[derive(Clone, Copy, Debug)]
struct LandingStep {
    side: usize,
    ends: f64,
}

/// What every layer is doing: everything a graph knows between frames but the poses.
#[derive(Clone, Debug)]
struct Layers {
    math: PoseMath,
    /// The locomotion state, and when it started on the clock.
    state: u16,
    started: f64,
    landing: Option<Landing>,
    /// Entry samples stay fixed through flight and touchdown, including hidden locomotion.
    departure: Option<f32>,
    touchdown: f32,
    /// Displayed flight mix, kept as the incoming contact mix.
    pose_entry: Option<f32>,
    pose_mix: Option<f32>,
    descent_mix: f32,
    descent_rate: f32,
    /// Where the synced clips are, 0 to 1.
    phase: f32,
    /// The blend space's position and how fast it's moving, following the input by a spring.
    velocity: Vec2,
    velocity_rate: Vec2,
    /// Each blend sample's weight now.
    blend: [f32; MAX_BLEND_SAMPLES],
    combat: Option<Playing>,
    reaction: Option<Reacting>,
    reaction_count: u32,
    /// [`GraphInput::defeated`], as of the last frame: no breathing and no blink.
    defeated: bool,
    /// Each machine layer's active state, entered to its leaf, and when it started.
    layer_states: [LayerState; MAX_LAYERS],
    /// The value registers, as of the last time anything read them this frame.
    values: [f32; MAX_PARAMETERS],
}

/// A machine layer's active state.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct LayerState {
    state: u16,
    started: f64,
}

/// Where in time a target is wanted.
#[derive(Clone, Copy)]
struct Moment {
    ticks: f64,
    phase: f32,
    /// How far into the playing move.
    combat: f64,
    /// Every clip at its own first tick: an additive machine layer's reference.
    reference: bool,
}

impl Moment {
    fn at(ticks: f64, phase: f32, combat: f64) -> Self {
        Self { ticks, phase, combat, reference: false }
    }

    /// A sliver past this moment, on toward `next`: where a state left at this moment is judged to, so its window
    /// takes in the exit's own tick (M6 A6's third review).
    fn just_past(self, next: Self) -> Self {
        const SLIVER: f64 = 1.0e-3;
        let span = next.ticks - self.ticks;
        let share = if span > 0.0 { (SLIVER / span) as f32 } else { 0.0 };
        let turned = (next.phase - self.phase).rem_euclid(1.0) * share;
        Self::at(self.ticks + SLIVER, (self.phase + turned).rem_euclid(1.0), self.combat + SLIVER)
    }
}

/// A pose and its morph weights.
#[derive(Clone, Debug)]
struct Frame {
    joints: Vec<Transform>,
    weights: Vec<f32>,
    landing_shift: Vec3,
}

impl Frame {
    fn of(joints: &[Transform], weights: &[f32]) -> Self {
        Self { joints: joints.to_vec(), weights: weights.to_vec(), landing_shift: Vec3::ZERO }
    }

    fn view(&self) -> PoseRef<'_> {
        PoseRef { joints: &self.joints, weights: &self.weights }
    }

    fn copy(&mut self, other: &Self) {
        self.joints.copy_from_slice(&other.joints);
        self.weights.copy_from_slice(&other.weights);
        self.landing_shift = other.landing_shift;
    }
}

/// The compared key: a frame with the same one has nothing to do.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Key {
    input: GraphInput,
    /// The clips' version: a new clip under a frozen clock still shows.
    clips: u64,
    /// How many replacements it's adopted.
    revision: u32,
    /// The game slots' values.
    slots: [f32; MAX_GAME_SLOTS],
    /// The live overrides of its parameters.
    overrides: Overrides,
    /// [`GraphPlayer::set_eyes_share`]'s, as bits.
    eyes_share: u32,
    /// [`GraphPlayer::set_hits`]'s.
    hits: [Option<HitTaken>; MAX_HITS],
}

/// What a player has done, all told (rule R9).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct GraphStats {
    /// Inertialized transitions.
    pub transitions: u32,
    /// Frames a move was playing that the table has no clip for: locomotion plays on.
    pub unmapped_moves: u32,
    /// Frames a clip the graph wanted wasn't loaded: it counts for nothing.
    pub missing_clips: u32,
    /// Reactions asked for that the graph's reactions layer has no clip for: nothing plays (M6 A8).
    pub unmapped_reactions: u32,
}

/// Plays a [`GraphBinding`] on one character. See the [module docs](self).
#[derive(Clone, Debug)]
pub struct GraphPlayer {
    graph: Arc<GraphBinding>,
    replacement: Option<Arc<GraphBinding>>,
    revision: u32,
    pose: CharacterPose,
    layers: Layers,
    inertia: Inertia,
    references: LayerReferences,
    /// The pose drawn last, with no blink: at `drawn`.
    output: Frame,
    /// The pose drawn before it, `earlier_step` ticks earlier: what the drawn pose's velocity comes from.
    earlier: Frame,
    earlier_step: f32,
    /// The target this frame, and a new target's neighbours at a transition.
    target: Frame,
    then: Frame,
    later: Frame,
    /// Scratch for a layer's clip and its delta.
    sampled: Vec<Transform>,
    delta: Vec<Transform>,
    /// A machine layer's pose and its reference: the pose registers above the output.
    registers: [Frame; 2],
    /// The game slots' values, by [`GraphBinding`]'s slot order.
    slots: [f32; MAX_GAME_SLOTS],
    /// Parameters a person has set by hand over live link (M6 A9): presentation only, see
    /// [`Self::set_override`].
    overrides: Overrides,
    /// The events this frame sent, and how many didn't fit.
    fired: [FiredEvent; MAX_FIRED_EVENTS],
    fired_count: usize,
    dropped_events: u32,
    /// For each layer and event, how far ahead of the clip a placed foot's marker last lay (M6 A6): a
    /// blend's or a landing's, in cycles or clip lengths, `NaN` where none was. It fires as that goes from ahead
    /// to behind. Presentation's alone, as the events are.
    placed: [[f32; v2::MAX_EVENTS]; MAX_LAYERS],
    /// Where each of `placed` was judged (M6 A6's third review): a place from another layer op, state or start (a
    /// landing's in clip lengths, the gait's after it in cycles) says nothing about this one.
    placed_in: [[PlacedIn; v2::MAX_EVENTS]; MAX_LAYERS],
    /// The layers as the base's last change left them, its state, start, blend and a landing's shots as they
    /// were, until the next frame that sends events judges that state up to and including its exit (M6 A6's third
    /// review). Plain data, so a change copies it and allocates nothing.
    left: Option<Layers>,
    /// Whether the last frame that sent events judged a foot's markers for them (M6 A6's third review).
    judged_feet: bool,
    /// When the pose was last drawn, on the clock. `None` before the first frame.
    drawn: Option<f64>,
    /// What it drew was on other joints ([`Self::continue_from`]), so `output` and `earlier` hold the rest pose
    /// until the next frame: nothing for a transition to leave.
    unposed: bool,
    key: Option<Key>,
    gather_requested: bool,
    gather_started: Option<f64>,
    footwork: Option<GroundFootwork>,
    landing_step: Option<LandingStep>,
    teleports: u32,
    seed: u32,
    /// How far the eyes turn, of what the gaze says, on a look-at of eye bones ([`Self::set_eyes_share`]).
    eyes_share: f32,
    /// The latest hits the character took, latest first ([`Self::set_hits`]): presentation only.
    hits: [Option<HitTaken>; MAX_HITS],
    /// The feet's fit to the controller this frame ([`fit`]): presentation only.
    fit: fit::FitFrame,
    /// The character's facing as presentation last set it ([`Self::set_facing`]), and as of the last frame
    /// the fit leaned by: what the lean reads a turn from.
    facing: Option<f32>,
    facing_seen: Option<f32>,
    stats: GraphStats,
    /// What a test's script reached ([`Reached`]).
    #[cfg(test)]
    reached: u64,
}

/// What a test's script reached, a bit each: each transition by its index in [`GraphBinding::changes`],
/// and each of the smoothed velocity's resets.
struct Reached;

impl Reached {
    const GATHER: u64 = 1 << 48;
    const FROZEN: u64 = 1 << 49;
    const HANDOFF: u64 = 1 << 50;
    const TURN: u64 = 1 << 51;
    const START_OVER: u64 = 1 << 52;
    const LAUNCH: u64 = 1 << 53;

    fn change(index: usize) -> u64 {
        if index < 48 { 1 << index } else { 0 }
    }
}

impl GraphPlayer {
    /// A player of `graph` on `pose`, which it owns from now on. `seed` makes this character's blinks and
    /// eyes its own. Allocates; nothing after does.
    #[must_use]
    pub fn new(graph: Arc<GraphBinding>, pose: CharacterPose, seed: u32) -> Self {
        let frame = Frame::of(pose.rest(), pose.rest_weights());
        let joints = pose.joint_count();
        let layers = Layers {
            math: PoseMath::Legacy,
            state: graph.start,
            started: 0.0,
            landing: None,
            departure: None,
            touchdown: 0.0,
            pose_entry: None,
            pose_mix: None,
            descent_mix: 0.0,
            descent_rate: 0.0,
            phase: 0.0,
            velocity: Vec2::ZERO,
            velocity_rate: Vec2::ZERO,
            blend: [0.0; MAX_BLEND_SAMPLES],
            combat: None,
            reaction: None,
            reaction_count: 0,
            defeated: false,
            layer_states: graph.layer_starts(0.0),
            values: [0.0; MAX_PARAMETERS],
        };
        Self {
            inertia: Inertia::new(joints, frame.weights.len()),
            references: LayerReferences::new(joints),
            output: frame.clone(),
            earlier: frame.clone(),
            earlier_step: 0.0,
            target: frame.clone(),
            then: frame.clone(),
            later: frame.clone(),
            registers: [frame.clone(), frame],
            slots: [0.0; MAX_GAME_SLOTS],
            overrides: Overrides::NONE,
            fired: [FiredEvent::NONE; MAX_FIRED_EVENTS],
            fired_count: 0,
            dropped_events: 0,
            placed: [[f32::NAN; v2::MAX_EVENTS]; MAX_LAYERS],
            placed_in: [[NOWHERE; v2::MAX_EVENTS]; MAX_LAYERS],
            left: None,
            judged_feet: false,
            sampled: pose.rest().to_vec(),
            delta: pose.rest().to_vec(),
            graph,
            replacement: None,
            revision: 0,
            pose,
            layers,
            drawn: None,
            unposed: false,
            key: None,
            gather_requested: false,
            gather_started: None,
            footwork: None,
            landing_step: None,
            teleports: 0,
            seed,
            eyes_share: 1.0,
            hits: [None; MAX_HITS],
            fit: fit::FitFrame::default(),
            facing: None,
            facing_seen: None,
            stats: GraphStats::default(),
            #[cfg(test)]
            reached: 0,
        }
    }

    /// Notes what a test's script reached; nothing outside tests.
    #[allow(clippy::unused_self, clippy::needless_pass_by_ref_mut, reason = "a test's bookkeeping")]
    fn note(&mut self, _reached: u64) {
        #[cfg(test)]
        {
            self.reached |= _reached;
        }
    }

    /// Evaluates a frame. Returns whether the pose changed: `false` means the character holds what it
    /// has, bit for bit, so there's nothing to [`Self::finish`] or hand over. `clips_version` must
    /// change when clip data, membership or availability in the source view changes. It is an owner
    /// revision of that view; summing independent asset generations can cancel changes. Allocates nothing.
    pub fn evaluate(
        &mut self,
        input: &GraphInput,
        clips: &(impl ClipSource + ?Sized),
        clips_version: u64,
    ) -> bool {
        self.evaluate_with_turn(input, clips, clips_version, None)
    }

    /// Evaluates a frame, optionally matching the next gait to the foot receiving a turn step.
    pub fn evaluate_with_turn(
        &mut self,
        input: &GraphInput,
        clips: &(impl ClipSource + ?Sized),
        clips_version: u64,
        turn_support: Option<usize>,
    ) -> bool {
        self.evaluate_with_support(input, clips, clips_version, turn_support, None)
    }

    /// Evaluates a frame with the prior solved support side for an authored start or brake.
    pub fn evaluate_with_support(
        &mut self,
        input: &GraphInput,
        clips: &(impl ClipSource + ?Sized),
        clips_version: u64,
        turn_support: Option<usize>,
        ground_support: Option<usize>,
    ) -> bool {
        let input = self.overrides.onto_input(&self.graph, *input).sanitized(self.drawn.unwrap_or(0.0));
        let key = Key {
            input,
            clips: clips_version,
            revision: self.revision,
            slots: self.slots,
            overrides: self.overrides,
            eyes_share: self.eyes_share.to_bits(),
            hits: self.hits,
        };
        // What a frame sent is that frame's: a frame with nothing to do sends nothing.
        self.fired_count = 0;
        if self.key == Some(key) {
            return false;
        }
        // Only the face's share of the eyes moved, as a face blends on a frozen clock: the layers have
        // nothing new, so the same output is handed over again with the eyes turned by it.
        if self.drawn.is_some()
            && self.key == Some(Key { eyes_share: self.key.map_or(0, |key| key.eyes_share), ..key })
        {
            self.key = Some(key);
            self.hand_over(input.ticks);
            return true;
        }
        self.landing_step = self.landing_step.filter(|step| {
            input.locomotion.grounded && input.combat.is_none() && !input.defeated && input.ticks < step.ends
        });
        if self.key.is_none_or(|previous| previous.clips != clips_version) {
            self.references.keys.fill(None);
        }
        let now = input.ticks;
        let Some(drawn) = self.drawn.filter(|&drawn| !input.cut && now >= drawn) else {
            let jumped = self.drawn.is_some();
            self.start_over(&input, clips);
            self.teleports += u32::from(jumped);
            self.key = Some(Key { revision: self.revision, ..key });
            return true;
        };
        if self.lies_still(&input, clips, clips_version) {
            self.drawn = Some(now);
            self.key = Some(key);
            return false;
        }
        let dt = (now - drawn) as f32;
        let began_footwork = self.update_ground_footwork(&input, drawn, ground_support);
        let began_gather = self.footwork.is_none() && self.update_grounded_gather(&input, drawn);
        if self.gather_started.is_some() {
            self.note(Reached::GATHER);
            self.landing_step = None;
            self.layers.velocity = Vec2::ZERO;
            self.layers.velocity_rate = Vec2::ZERO;
        } else {
            if dt <= 0.0 {
                self.note(Reached::FROZEN);
            }
            self.layers.follow(&input.locomotion, self.graph.smoothing, dt);
        }
        self.layers.prepare_descent(&input, drawn, &self.graph);
        // The combat cursor follows the move, which can hold or advance faster than its owner.
        let previous_move = self.layers.combat.map(|playing| {
            (self.graph.moves[usize::from(playing.entry)].name, playing.serial, playing.position)
        });
        let (decay, landing_handoff, takeoff_handoff) = self.settle(&input, drawn, clips);
        self.choose_move_clip();
        let turn_support = turn_support.filter(|&side| {
            side < 2
                && decay.is_none()
                && dt > 0.0
                && input.locomotion.grounded
                && input.combat.is_none()
                && !input.defeated
                && self.gather_started.is_none()
                && self.footwork.is_none()
                && self.layers.landing.is_none()
                && self.landing_step.is_none()
                && matches!(self.graph.states[usize::from(self.layers.state)].motion, Motion::Blend(_))
        });
        let decay = decay.or(began_gather.then_some(GATHER_TICKS)).or(began_footwork.then_some(4.0));
        if landing_handoff || turn_support.is_some() {
            self.note(if landing_handoff { Reached::HANDOFF } else { Reached::TURN });
            // The receiving gait has to travel at the speed the planted foot is experiencing.
            // Inertia bridges the pose while the blend begins following from that velocity.
            self.layers.velocity = velocity_of(&input.locomotion, self.layers.math);
            self.layers.velocity_rate = Vec2::ZERO;
        }
        let launch_catch = self.launch_phase(&input, drawn);
        self.layers.update_blend(&self.graph, &input, &self.slots, &self.overrides);
        self.warp_blend(&input, dt);
        let speed = self.layers.velocity.length();
        let rate = if self.gather_started.is_some()
            || self.footwork.is_some_and(|step| step.waiting_for_heel(now))
        {
            0.0
        } else {
            self.layers.phase_rate(&self.graph, speed, clips)
        };
        if landing_handoff && rate > 0.0 {
            self.landing_step = self
                .match_gait_phase(drawn, clips, None)
                .zip(decay.filter(|&decay| decay > 0.0))
                .map(|(side, decay)| LandingStep { side, ends: drawn + f64::from(decay) });
        }
        let turn_handoff = rate > 0.0
            && turn_support.is_some()
            && self.match_gait_phase(drawn, clips, turn_support).is_some();
        let decay = decay.or(turn_handoff.then_some(5.0));
        self.fit_feet(&input, speed, dt, clips);
        let phase_then = self.layers.phase;
        let phase_dt = launch_catch.map_or(dt, |catch| (now - catch) as f32);
        self.layers.phase = (phase_then + rate * phase_dt).rem_euclid(1.0);
        let combat = self.layers.combat.map_or(0.0, |playing| playing.position);
        let now_moment = Moment::at(now, self.layers.phase, combat);
        let missing = self.layers.write_target(
            &self.graph,
            clips,
            &self.pose,
            now_moment,
            self.footwork,
            Scratch {
                sampled: &mut self.sampled,
                delta: &mut self.delta,
                references: &mut self.references,
                registers: &mut self.registers,
                out: &mut self.target,
            },
        );
        self.stats.missing_clips += u32::from(missing);
        let unposed = std::mem::take(&mut self.unposed);
        if let Some(decay) = decay.filter(|_| !unposed) {
            // The new pose where the pose was drawn, and a tick on from there, for its velocity.
            let at_drawn = Moment::at(drawn, phase_then, combat - f64::from(dt));
            self.layers.write_target(
                &self.graph,
                clips,
                &self.pose,
                at_drawn,
                self.footwork,
                Scratch {
                    sampled: &mut self.sampled,
                    delta: &mut self.delta,
                    references: &mut self.references,
                    registers: &mut self.registers,
                    out: &mut self.then,
                },
            );
            let later = Moment::at(
                drawn + f64::from(VELOCITY_STEP),
                (phase_then + rate * VELOCITY_STEP).rem_euclid(1.0),
                // Keep pre-start time in the lookahead. The sampler holds the first key until
                // time reaches zero, so its velocity cannot contribute early.
                at_drawn.combat + f64::from(VELOCITY_STEP),
            );
            self.layers.write_target(
                &self.graph,
                clips,
                &self.pose,
                later,
                self.footwork,
                Scratch {
                    sampled: &mut self.sampled,
                    delta: &mut self.delta,
                    references: &mut self.references,
                    registers: &mut self.registers,
                    out: &mut self.later,
                },
            );
            let transition = Transition {
                at: drawn,
                decay,
                drawn: self.output.view(),
                earlier: self.earlier.view(),
                drawn_step: self.earlier_step,
                target: self.then.view(),
                later: self.later.view(),
                target_step: VELOCITY_STEP,
            };
            if began_gather || began_footwork || landing_handoff || turn_handoff || takeoff_handoff {
                self.inertia.begin_support_transfer(&transition);
            } else {
                self.inertia.begin(&transition);
            }
            self.stats.transitions += 1;
            if dt <= 0.0 {
                // On a frozen clock the pose is the pose drawn: it keeps its bits, and the decay
                // starts when the clock does.
                self.key = Some(Key { revision: self.revision, ..key });
                return false;
            }
        }
        if dt > 0.0 {
            std::mem::swap(&mut self.output, &mut self.earlier);
            self.earlier_step = dt;
        }
        self.output.copy(&self.target);
        self.inertia.apply(now, &mut self.output.joints, &mut self.output.weights);
        self.steer_takeoff_arm(now);
        if unposed {
            // It has no pose before this one, so no velocity either.
            self.earlier.copy(&self.output);
            self.earlier_step = 0.0;
        }
        self.hand_over(now);
        if dt > 0.0 {
            let from = match (previous_move, self.layers.combat) {
                (Some((name, serial, position)), Some(current))
                    if current.serial == serial
                        && self.graph.moves[usize::from(current.entry)].name == name =>
                {
                    position
                }
                _ => combat - f64::from(dt),
            };
            // Only the event visitor needs to know whether this frame spanned entire cycles.
            let until = Moment::at(now, phase_then + rate * phase_dt, combat);
            self.fire_events(Moment::at(drawn, phase_then, from), until, clips);
        }
        self.key = Some(Key { revision: self.revision, ..key });
        true
    }

    /// The free upper arm stays outside the shirt as a moving departure inherits the outgoing
    /// gait. The authored endpoints and the pose after the short carry keep their original turns.
    fn steer_takeoff_arm(&mut self, now: f64) {
        let Some([chest, shoulder, arm]) = self.graph.takeoff_carry else { return };
        let Motion::Takeoff(shots) = self.graph.states[usize::from(self.layers.state)].motion else {
            return;
        };
        if self.layers.combat.is_some()
            || self.layers.reaction.is_some()
            || self.pose.parent(arm) != Some(shoulder)
            || self.pose.parent(shoulder) != Some(chest)
        {
            return;
        }
        let elapsed = (now - self.layers.started) as f32;
        if !(0.0..7.0).contains(&elapsed) {
            return;
        }
        let [stand, moving, _] = shots.weights(
            self.layers.pose_entry.or(self.layers.departure).unwrap_or(0.0),
            0.0,
            f64::from(elapsed),
            0.0,
        );
        let middle = 4.0 * stand * moving;
        let window = OneShot::fade(elapsed, 0.0, 1.0) * (1.0 - OneShot::fade(elapsed, 1.0, 7.0));
        let angle = 8.0_f32.to_radians() * middle * middle * window;
        if angle <= 0.0 {
            return;
        }
        let math = self.layers.math;
        let axis = math.rotate(
            math.multiply(
                self.output.joints[shoulder].rotation.inverse(),
                self.pose.rest_rotation(chest).inverse(),
            ),
            Vec3::new(0.0, -0.6, 0.8),
        );
        let local = &mut self.output.joints[arm].rotation;
        *local = math.normalize(math.multiply(math.axis_angle(axis.normalize(), angle), *local));
    }

    /// Whether a defeated character has nothing left to move: a whole-body move has played to the end
    /// of its clip, and nothing's decaying or waiting. Its clock runs on, but no frame of it can change
    /// a bit, so it costs what a frozen clock costs.
    fn lies_still(&self, input: &GraphInput, clips: &(impl ClipSource + ?Sized), clips_version: u64) -> bool {
        let Some(playing) = self.layers.combat else { return false };
        let entry = playing.shown(&self.graph);
        input.defeated
            && self.layers.defeated
            && input.combat.is_none()
            && !input.cut
            && entry.mask.is_none()
            && self.layers.reaction.is_none()
            && self.replacement.is_none()
            && !self.is_decaying()
            && !self.swinging(input.ticks)
            && self.key.is_some_and(|key| key.clips == clips_version)
            && self.graph.clip(clips, entry.clip).is_some_and(|clip| playing.position >= clip_ticks(clip))
    }

    /// This frame stands alone: the layers take what `input` says at once, with nothing decaying.
    fn start_over(&mut self, input: &GraphInput, clips: &(impl ClipSource + ?Sized)) {
        // A cut or a teleport sends nothing for the jump, and a place from before it says nothing after.
        self.placed = [[f32::NAN; v2::MAX_EVENTS]; MAX_LAYERS];
        self.placed_in = [[NOWHERE; v2::MAX_EVENTS]; MAX_LAYERS];
        self.left = None;
        self.judged_feet = false;
        self.adopt_replacement();
        self.gather_started = None;
        self.footwork = None;
        self.landing_step = None;
        let now = input.ticks;
        self.note(Reached::START_OVER);
        self.layers.velocity = velocity_of(&input.locomotion, self.layers.math);
        self.layers.velocity_rate = Vec2::ZERO;
        self.layers.started = now;
        // Each layer keeps its state and its clock starts again with the base's. The base keeps its
        // own too, except in a graph with a takeoff, below, where it starts at its start or, in the
        // air, its takeoff: a seek back there leaves a layer in a later state than the base.
        for (slot, active) in self.layers.layer_states.iter_mut().enumerate() {
            if self.graph.has_layer(slot) {
                active.started = now;
            }
        }
        self.layers.landing = None;
        self.layers.departure = None;
        self.layers.touchdown = 0.0;
        self.layers.pose_entry = None;
        self.layers.pose_mix = None;
        self.layers.descent_mix = 0.0;
        self.layers.descent_rate = 0.0;
        if let Some(takeoff) = self.graph.takeoff {
            // A discontinuous seek has no previous pose or stride to keep. A fixed-step owner
            // can still tell us how this flight began.
            self.layers.state = if input.locomotion.grounded { self.graph.start } else { takeoff };
            self.layers.phase = 0.0;
            // A climber or swimmer can be off the ground without being in flight.
            // Resolve the mode transition before sampling, with no outgoing pose
            // or events to carry across the discontinuity.
            if input.locomotion.traversal != TraversalMode::None
                && self.graph.parameters.iter().any(|value| matches!(value, Value::Mode))
            {
                self.layers.refresh_values(&self.graph, input, &self.slots, &self.overrides);
                if let Some((_, change)) = self.next_change(self.layers.state, now, true, input, now, clips) {
                    self.layers.state = self.graph.leaf(change.to);
                }
            }
            if !input.locomotion.grounded && self.layers.state == takeoff {
                self.layers.departure =
                    Some(input.locomotion.departure_speed.unwrap_or(input.locomotion.speed));
                self.layers.pose_entry = self.layers.departure;
                if let Motion::Takeoff(shots) = self.graph.states[usize::from(takeoff)].motion
                    && shots.anticipate
                {
                    let [low, high] = shots.departure;
                    let mix = OneShot::fade(self.layers.departure.unwrap_or(0.0), low, high);
                    self.layers.descent_mix = mix;
                    self.layers.pose_mix = Some(mix);
                }
            }
        }
        self.layers.reaction = None;
        self.layers.reaction_count = input.reaction.count;
        // A cut changes where it's seen from: it doesn't get a defeated character up.
        let lying = self
            .layers
            .combat
            .filter(|_| self.layers.defeated && input.defeated && input.combat.is_none())
            .map(|mut playing| {
                // During a fall the graph can miss the rest of the defeat. Sample the
                // same instant as uninterrupted playback without firing skipped events.
                playing.position += (now - self.drawn.unwrap_or(now)).max(0.0);
                playing
            });
        self.layers.combat = input
            .combat
            .and_then(|combat| {
                let entry = self.graph.move_entry(combat.name);
                self.stats.unmapped_moves += u32::from(entry.is_none());
                Some(Playing::new(&self.graph, entry?, combat.serial, combat.position))
            })
            .or(lying);
        self.choose_move_clip();
        self.layers.defeated = input.defeated;
        self.layers.update_blend(&self.graph, input, &self.slots, &self.overrides);
        self.warp_blend(input, f32::INFINITY);
        self.fit_feet(input, self.layers.velocity.length(), f32::INFINITY, clips);
        let combat = self.layers.combat.map_or(0.0, |playing| playing.position);
        let moment = Moment::at(now, self.layers.phase, combat);
        self.layers.write_target(
            &self.graph,
            clips,
            &self.pose,
            moment,
            None,
            Scratch {
                sampled: &mut self.sampled,
                delta: &mut self.delta,
                references: &mut self.references,
                registers: &mut self.registers,
                out: &mut self.target,
            },
        );
        self.inertia.clear();
        self.unposed = false;
        self.output.copy(&self.target);
        self.earlier.copy(&self.target);
        self.earlier_step = 0.0;
        self.hand_over(now);
    }

    /// A genuine stop hands over to idle from the gait's current phase and velocity. The foot solver
    /// uses the same interval to move the unloaded foot once while the support remains planted.
    fn update_grounded_gather(&mut self, input: &GraphInput, drawn: f64) -> bool {
        if !self.gather_requested
            || !input.locomotion.grounded
            || input.locomotion.speed > GATHER_STOP_SPEED
            || input.combat.is_some()
            || input.defeated
        {
            self.gather_started = None;
            return false;
        }
        let from_gait = self.key.is_some_and(|key| {
            key.input.locomotion.grounded
                && key.input.locomotion.speed > GATHER_STOP_SPEED
                && key.input.combat.is_none()
        });
        if !from_gait || self.layers.velocity.length() < GATHER_MIN_SPEED {
            return false;
        }
        let has_idle = matches!(
            &self.graph.states[usize::from(self.layers.state)].motion,
            Motion::Blend(space) if space.samples.iter().any(|sample| !sample.sync && sample.speed == 0.0)
        );
        if has_idle {
            self.gather_started = Some(drawn);
        }
        has_idle
    }

    /// The transition's decay and whether a landing or takeoff needs to carry its motion across.
    fn settle(
        &mut self,
        input: &GraphInput,
        drawn: f64,
        clips: &(impl ClipSource + ?Sized),
    ) -> (Option<f32>, bool, bool) {
        let mut decay: Option<f32> = None;
        let mut landing_handoff = false;
        let mut takeoff_handoff = false;
        let shortest =
            |decay: &mut Option<f32>, new: f32| *decay = Some(decay.map_or(new, |old| old.min(new)));
        let was_defeated = self.layers.defeated;
        self.layers.defeated = input.defeated;
        // Combat first: a move's start or end is where a replaced graph comes in. It comes in before its
        // table's asked for a clip, since the row that's wanted may be why it was replaced. Nothing plays a
        // move with no row, so that counts as starting for as long as it runs.
        let had = self.layers.combat;
        let is_playing = |combat: &CombatInput| {
            had.is_some_and(|playing| {
                let name = self.graph.moves[usize::from(playing.entry)].name;
                playing.serial == combat.serial && name == combat.name
            })
        };
        match input.combat {
            Some(combat) if is_playing(&combat) => {
                if let Some(playing) = &mut self.layers.combat {
                    playing.position = combat.position;
                }
            }
            Some(combat) => {
                let adopted = self.adopt_replacement();
                match self.graph.move_entry(combat.name) {
                    Some(entry) => {
                        self.layers.combat =
                            Some(Playing::new(&self.graph, entry, combat.serial, combat.position));
                        shortest(&mut decay, self.graph.moves[usize::from(entry)].decay);
                    }
                    // Locomotion takes over from the move, or plays on in what the new graph has it play.
                    None => {
                        self.stats.unmapped_moves += 1;
                        self.layers.combat = None;
                        if had.is_some() || adopted {
                            shortest(&mut decay, self.graph.combat_exit);
                        }
                    }
                }
            }
            None if had.is_none() => {}
            // The last move of a defeated character: it goes on to its clip's end, and stays.
            None if input.defeated && was_defeated => {
                let adopted = self.adopt_replacement();
                match &mut self.layers.combat {
                    Some(playing) => {
                        playing.position += input.ticks - drawn;
                        if adopted {
                            shortest(&mut decay, self.graph.combat_exit);
                        }
                    }
                    // The new graph has no clip for it.
                    None => shortest(&mut decay, self.graph.combat_exit),
                }
            }
            None => {
                self.adopt_replacement();
                self.layers.combat = None;
                shortest(&mut decay, self.graph.combat_exit);
            }
        }
        // Locomotion, whether it shows or not, so it's where it should be when a move ends.
        self.layers.refresh_values(&self.graph, input, &self.slots, &self.overrides);
        let change = self.next_change(self.layers.state, self.layers.started, true, input, drawn, clips);
        if let Some((index, change)) = change {
            self.note(Reached::change(index));
            let rebound = change.rules.rebound
                && matches!(self.graph.states[usize::from(self.layers.state)].motion, Motion::Touchdown(_))
                && drawn - self.layers.started <= 6.0;
            let was_landing = self.layers.landing.is_some();
            self.landing_step = None;
            let before = Arc::clone(&self.graph);
            let left = self.layers.clone();
            // A move that's playing keeps its clip to its end: no new graph under it.
            let adopted = self.layers.combat.is_none() && self.adopt_replacement();
            if adopted {
                // Upper transitions below read the replacement's register layout.
                self.layers.refresh_values(&self.graph, input, &self.slots, &self.overrides);
            }
            // The state left, for its exit: a replaced graph's states aren't this one's.
            self.left = (!adopted).then_some(left);
            self.layers.state = self.graph.base_like(&before, change.to).unwrap_or(self.graph.start);
            // The catch already supplies the load. Pick up the preparation as the heels roll
            // so a repeated jump rises from the drawn pose instead of going back through guard.
            self.layers.started = if rebound { drawn - 2.0 } else { drawn };
            let incoming = &self.graph.states[usize::from(self.layers.state)].motion;
            let flight = matches!(incoming, Motion::Takeoff(_));
            if flight {
                self.layers.departure =
                    Some(input.locomotion.departure_speed.unwrap_or(input.locomotion.speed));
                self.layers.touchdown = 0.0;
                self.layers.pose_entry = self.layers.departure;
                self.layers.pose_mix = None;
                if let Motion::Takeoff(shots) = incoming
                    && shots.anticipate
                {
                    let [low, high] = shots.departure;
                    let mix = OneShot::fade(self.layers.departure.unwrap_or(0.0), low, high);
                    self.layers.descent_mix = mix;
                    self.layers.pose_mix = Some(mix);
                }
                self.layers.descent_rate = 0.0;
            } else if matches!(incoming, Motion::Touchdown(_)) {
                self.layers.departure = self.layers.departure.or(input.locomotion.departure_speed);
                self.layers.touchdown = input.locomotion.touchdown_forward_speed.unwrap_or_else(|| {
                    input.locomotion.speed * self.layers.math.cos(input.locomotion.direction)
                });
            } else {
                self.layers.departure = None;
                self.layers.touchdown = 0.0;
                self.layers.pose_entry = None;
                self.layers.pose_mix = None;
            }
            let ready = if let Motion::Touchdown(shots) = incoming {
                // A jump that gained speed still needs enough time to accept its actual
                // touchdown load, even while preserving some of the airborne standing carry.
                let run = shots.running(self.layers.touchdown);
                let ticks = graph_clip_ticks(&self.graph, clips, shots.clips[2]);
                let decay = f64::from(change.decay);
                let ordinary = decay + f64::from(run) * (ticks - decay).max(0.0);
                let accelerating = self.layers.acceleration(*shots);
                if accelerating == 0.0 {
                    ordinary
                } else {
                    let end = graph_clip_ticks(&self.graph, clips, shots.clips[3]) + OneShot::CONTACT_TICK;
                    ordinary + f64::from(accelerating) * (end - ordinary)
                }
            } else {
                f64::from(change.decay)
            };
            self.layers.landing = change.rules.lands.then_some(Landing {
                ready: drawn + ready,
                // Keep the landing's authored contact distinct from gameplay's move serials.
                serial: self.stats.transitions | (1 << 31),
                support: if matches!(incoming, Motion::Touchdown(_)) { self.catch_joint() } else { None },
            });
            if let Some(phase) = change.phase {
                self.layers.phase = phase;
            } else if change.rules.starts_cycle {
                // The entered state's own cycles from their start (M6 A19), not the gait's left-off phase.
                self.layers.phase = 0.0;
            }
            let hidden = self
                .layers
                .combat
                .is_some_and(|playing| self.graph.moves[usize::from(playing.entry)].mask.is_none());
            if !hidden {
                takeoff_handoff = (flight || change.rules.hands_off)
                    && self.key.is_some_and(|key| key.input.combat.is_none())
                    && self.layers.combat.is_none();
                landing_handoff = was_landing
                    && change.phase.is_none()
                    && !change.rules.starts_cycle
                    && matches!(&self.graph.states[usize::from(self.layers.state)].motion, Motion::Blend(_))
                    && self.key.is_some_and(|key| key.input.combat.is_none())
                    && self.layers.combat.is_none();
                shortest(&mut decay, change.decay);
            }
        }
        // What a whole-body move hides changes with nothing to carry across, as the base does.
        let first_shown =
            self.graph.first_shown(self.layers.combat.map(|playing| playing.shown(&self.graph)));
        // Finish all upper transitions against the same program before adopting a pending edit.
        let mut changed_layer = false;
        for op in 0..self.graph.ops.len() {
            let LayerOp::Machine(layer) = self.graph.ops[op] else { continue };
            let active = self.layers.layer_states[usize::from(layer.slot)];
            if let Some((index, change)) =
                self.next_change(active.state, active.started, false, input, drawn, clips)
            {
                self.note(Reached::change(index));
                changed_layer = true;
                let state = self.graph.leaf(change.to);
                self.layers.layer_states[usize::from(layer.slot)] = LayerState { state, started: drawn };
                if op >= first_shown {
                    shortest(&mut decay, change.decay);
                }
            }
        }
        if changed_layer && self.layers.combat.is_none() {
            self.adopt_replacement();
        }
        // Reactions: the first has nothing to fade in, but one starting over another jumps.
        let reactions_shown =
            self.graph.ops.iter().skip(first_shown).any(|op| matches!(op, LayerOp::Reactions));
        if input.reaction.count != self.layers.reaction_count {
            self.layers.reaction_count = input.reaction.count;
            if let Some(entry) = self.graph.reaction(input.reaction.name) {
                if let Some(playing) = self.layers.reaction.filter(|_| reactions_shown) {
                    shortest(&mut decay, self.graph.reactions[usize::from(playing.entry)].restart);
                }
                self.layers.reaction = Some(Reacting { entry, started: drawn });
            } else {
                self.stats.unmapped_reactions += 1;
            }
        } else if let Some(playing) = self.layers.reaction {
            let entry = &self.graph.reactions[usize::from(playing.entry)];
            let length = self.graph.clip(clips, entry.clip).map_or(0.0, clip_ticks);
            if input.ticks - playing.started >= length {
                self.layers.reaction = None;
                if entry.fade_out <= 0.0 && reactions_shown {
                    shortest(&mut decay, entry.restart);
                }
            }
        }
        (decay, landing_handoff, takeoff_handoff)
    }

    /// The first transition that holds out of the machines active down to `leaf`, outermost first and
    /// each machine's in order: one change a frame. A transition from any state doesn't enter the
    /// state already active. `base` for the first layer's machine, whose rules apply.
    #[allow(clippy::too_many_arguments, reason = "one frame's clocks and inputs")]
    fn next_change(
        &self,
        leaf: u16,
        started: f64,
        base: bool,
        input: &GraphInput,
        drawn: f64,
        clips: &(impl ClipSource + ?Sized),
    ) -> Option<(usize, StateChange)> {
        let graph = &self.graph;
        let (chain, depth) = graph.chain(leaf);
        for &active in &chain[..depth] {
            let machine = graph.states[usize::from(active)].machine;
            let found = graph
                .changes
                .iter()
                .enumerate()
                .filter(|(_, change)| {
                    change.machine == machine
                        && change.from.map_or(change.to != active, |from| from == active)
                })
                .find(|(_, change)| {
                    if base
                        && change.rules.waits_for_landing
                        && self.layers.landing.is_some_and(|landing| drawn < landing.ready)
                        && !self.layers.accelerating_brake(&input.locomotion, drawn, graph)
                    {
                        return false;
                    }
                    let at = if change.rules.at_drawn { drawn } else { input.ticks };
                    // Only a leaf can finish: a state playing a machine never does.
                    let finished = change.finished
                        && active == leaf
                        && self.layers.finished(
                            leaf,
                            started,
                            base && change.rules.catch,
                            &input.locomotion,
                            at,
                            graph,
                            clips,
                        );
                    v2::program::evaluate(
                        &graph.conditions[change.condition.range()],
                        &self.layers.values,
                        finished,
                    )
                })
                .map(|(index, change)| (index, *change));
            if found.is_some() {
                return found;
            }
        }
        None
    }

    fn catch_joint(&self) -> Option<usize> {
        let [left_ankle, left_toe, right_ankle, right_toe] = self.graph.resume_joints;
        let height = |joint| {
            let point = model_point(self.layers.math, &self.pose, self.pose.locals(), joint);
            let rest = model_point(self.layers.math, &self.pose, self.pose.rest(), joint);
            point.y - rest.y
        };
        [left_toe.or(left_ankle), right_toe.or(right_ankle)]
            .into_iter()
            .flatten()
            .min_by(|&left, &right| height(left).total_cmp(&height(right)))
    }

    /// Where the receiving heel lands, in the base layer's shared phase.
    /// A fixed graph opts into contact data only by joining a sync group.
    fn heel_phase(&self, side: usize, clips: &(impl ClipSource + ?Sized)) -> f32 {
        let nominal = 0.5 * side as f32;
        let foot = if side == 0 { HumanBone::LeftFoot } else { HumanBone::RightFoot };
        let marker = sapphire_pose_formats::clip::Marker::Down;
        let down = |clip: u16, group: Option<u8>, phase: f32| {
            if self.graph.target() == Target::Simulation && group.is_none() {
                return None;
            }
            let clip = self.graph.clip(clips, clip)?;
            nearest_marker(
                clip,
                foot,
                marker,
                Reads::Loop,
                |tick| self.graph.synced_phase(clip, group, tick) - phase,
                nominal,
            )
        };
        match &self.graph.states[usize::from(self.layers.state)].motion {
            Motion::Blend(space) => {
                let marked = || {
                    space.samples.iter().zip(&self.layers.blend).filter_map(|(sample, &weight)| {
                        if !sample.sync || weight <= 0.0 {
                            return None;
                        }
                        Some((weight, down(sample.clip, space.group, sample.phase)?))
                    })
                };
                // Resolve the seam relative to the heaviest stepping clip.
                let Some((_, base)) = marked().max_by(|a, b| a.0.total_cmp(&b.0)) else { return nominal };
                blended(marked(), base, true).rem_euclid(1.0)
            }
            Motion::Clip { clip, sync: Some(group), .. } => down(*clip, Some(*group), 0.0).unwrap_or(nominal),
            _ => nominal,
        }
    }

    /// Compare both shoes from the drawn pose against the receiving gait. A turn specifies which
    /// shoe is stepping into support. A landing infers that support from the drawn pose.
    fn match_gait_phase(
        &mut self,
        drawn: f64,
        clips: &(impl ClipSource + ?Sized),
        receiving: Option<usize>,
    ) -> Option<usize> {
        let joints = self.graph.resume_joints;
        if joints.iter().all(Option::is_none) {
            return None;
        }
        let feet = joints.map(|joint| {
            joint.map(|joint| model_point(self.layers.math, &self.pose, self.pose.locals(), joint))
        });
        let support = receiving.or_else(|| {
            self.graph.resume_hips.and_then(|joint| {
                let hips = model_point(self.layers.math, &self.pose, self.pose.locals(), joint);
                let support_cost = |side: usize| {
                    let joint = joints[side * 2 + 1].or(joints[side * 2])?;
                    let sole = model_point(self.layers.math, &self.pose, self.pose.locals(), joint);
                    let rest = model_point(self.layers.math, &self.pose, self.pose.rest(), joint);
                    let lift = (sole.y - rest.y).max(0.0);
                    Some((sole - hips).with_y(0.0).length() + 2.0 * lift)
                };
                Some(usize::from(support_cost(1)? < support_cost(0)?))
            })
        });
        // Give the receiving heel time to load after its authored contact.
        let load = receiving.map(|side| 0.04 + self.heel_phase(side, clips));
        let mut score = |phase: f32| {
            let phase_from_load = load.map_or(0.0, |load| wrap_half(phase - load));
            if phase_from_load.abs() > 0.095 {
                return f32::INFINITY;
            }
            let moment = Moment::at(drawn, phase, 0.0);
            self.layers.write_locomotion(
                &self.graph,
                clips,
                &self.pose,
                moment,
                &mut self.sampled,
                &mut self.target,
            );
            let error = joints
                .iter()
                .zip(feet)
                .enumerate()
                .filter_map(|(index, (&joint, point))| {
                    let joint = joint?;
                    let target = model_point(self.layers.math, &self.pose, &self.target.joints, joint);
                    let error = target - point?;
                    let cost = match support {
                        Some(side) if side == index / 2 => {
                            let low = receiving.map_or(0.0, |_| {
                                let rest = model_point(self.layers.math, &self.pose, self.pose.rest(), joint);
                                self.layers.math.square((target.y - rest.y).max(0.0)) * 24.0
                            });
                            error.length_squared() * 3.0
                                + self.layers.math.square(error.y.max(0.0)) * 8.0
                                + low
                        }
                        Some(_) => {
                            let departure = if receiving.is_some() {
                                error.with_y(0.0).length_squared() * 3.0
                            } else {
                                0.0
                            };
                            error.length_squared()
                                + self.layers.math.square((0.08 - error.y).max(0.0)) * 1.5
                                + departure
                        }
                        None => error.length_squared(),
                    };
                    Some(cost)
                })
                .sum::<f32>();
            let Some(side) = receiving else {
                return error;
            };
            let Some(sole) = joints[side * 2 + 1].or(joints[side * 2]) else { return error };
            // Prefer a catch that can accept weight through the next part of the step. A low
            // forefoot just before toe-off otherwise looks as close as an incoming heel strike.
            self.layers.write_locomotion(
                &self.graph,
                clips,
                &self.pose,
                Moment { phase: (phase + 0.16).rem_euclid(1.0), ..moment },
                &mut self.sampled,
                &mut self.target,
            );
            let rest = model_point(self.layers.math, &self.pose, self.pose.rest(), sole);
            let later = model_point(self.layers.math, &self.pose, &self.target.joints, sole);
            error
                + self.layers.math.square((later.y - rest.y).max(0.0)) * 40.0
                + self.layers.math.square(phase_from_load) * 9.0
        };
        let mut best = (self.layers.phase, score(self.layers.phase));
        for step in 0..16 {
            let phase = step as f32 / 16.0;
            let error = score(phase);
            if error < best.1 {
                best = (phase, error);
            }
        }
        let center = best.0;
        for step in [-3, -2, -1, 1, 2, 3] {
            let phase = (center + step as f32 / 96.0).rem_euclid(1.0);
            let error = score(phase);
            if error < best.1 {
                best = (phase, error);
            }
        }
        self.layers.phase = best.0;
        support
    }

    /// Takes the waiting replacement, if any: what's playing finds its place in it by name. Returns
    /// whether there was one, so the caller can decay what it may have changed. Allocates nothing.
    fn adopt_replacement(&mut self) -> bool {
        let Some(new) = self.replacement.take() else { return false };
        let old = std::mem::replace(&mut self.graph, new);
        // A state left and a place judged are the old graph's indices, which say nothing in this one: a state
        // left on a frozen clock and not yet judged is never judged against the new graph's states.
        self.left = None;
        self.placed = [[f32::NAN; v2::MAX_EVENTS]; MAX_LAYERS];
        self.placed_in = [[NOWHERE; v2::MAX_EVENTS]; MAX_LAYERS];
        let drawn = self.drawn.unwrap_or(0.0);
        if let Some(state) = self.graph.base_like(&old, self.layers.state) {
            self.layers.state = state;
        } else {
            self.layers.state = self.graph.start;
            self.layers.started = drawn;
            self.layers.landing = None;
        }
        if self.footwork.is_some() && (self.graph.footwork != old.footwork || self.graph.clips != old.clips) {
            self.footwork = None;
        }
        // Numeric slots belong to a single program. Read the entire old layout before reordering.
        let previous = self.layers.layer_states;
        self.layers.layer_states = self.graph.layer_starts(drawn);
        for op in &self.graph.ops {
            let LayerOp::Machine(layer) = *op else { continue };
            let name = self.graph.machines[usize::from(layer.machine)].name;
            let active = old.ops.iter().find_map(|op| match *op {
                LayerOp::Machine(old_layer) if old.machines[usize::from(old_layer.machine)].name == name => {
                    Some(previous[usize::from(old_layer.slot)])
                }
                _ => None,
            });
            if let Some(active) = active
                && let Some(state) = self.graph.state_like(&old, active.state)
                && self.graph.root(state) == layer.machine
            {
                self.layers.layer_states[usize::from(layer.slot)] =
                    LayerState { state, started: active.started };
            }
        }
        let slots = self.slots;
        self.slots.fill(0.0);
        for (index, name) in self.graph.slots.iter().enumerate() {
            if let Some(previous) = old.slots.iter().position(|found| found == name) {
                self.slots[index] = slots[previous];
            }
        }
        self.layers.combat = self.layers.combat.and_then(|playing| {
            let name = old.moves[usize::from(playing.entry)].name;
            let entry = self.graph.move_entry(name)?;
            Some(Playing::new(&self.graph, entry, playing.serial, playing.position))
        });
        self.layers.reaction = self.layers.reaction.and_then(|playing| {
            let name = old.reactions[usize::from(playing.entry)].name;
            Some(Reacting { entry: self.graph.reaction(name)?, ..playing })
        });
        self.revision += 1;
        true
    }

    /// Writes the drawn pose into the character, with the blink and the eyes on top.
    fn hand_over(&mut self, now: f64) {
        self.pose.locals_mut().copy_from_slice(&self.output.joints);
        let weights = self.pose.weights_mut();
        weights.copy_from_slice(&self.output.weights);
        let eyes = (self.graph.eyes.as_ref())
            .filter(|_| !self.layers.defeated && self.layers.math != PoseMath::Pinned);
        if let Some(blink) = self.graph.blink.as_ref().filter(|_| !self.layers.defeated) {
            let mut amount = blink.amount(now, self.seed);
            for start in eyes.map_or([None; 2], |eyes| eyes.blinks(now, self.seed)).into_iter().flatten() {
                amount = amount.max(blink.shape((now - start) as f32));
            }
            if amount > 0.0 {
                for &(target, share) in &blink.targets {
                    let weight = &mut weights[usize::from(target)];
                    *weight = (*weight + amount * share).min(1.0);
                }
            }
        }
        if let Some(eyes) = eyes {
            eyes.apply(eyes.gaze(now, self.seed), self.eyes_share, &mut self.pose, self.layers.math);
        }
        if let Some(impact) = self.graph.impact.as_ref().filter(|_| self.layers.math != PoseMath::Pinned) {
            impact.apply(&self.hits, now, &mut self.pose, self.layers.math);
        }
        if let Some(fit) = self.graph.fit.as_ref().filter(|_| self.layers.math != PoseMath::Pinned) {
            fit.apply(self.fit, &mut self.pose, self.layers.math);
        }
        self.drawn = Some(now);
    }

    /// Reads the ground's velocity blend turned by the fit's warp ([`fit::warp_for`]), `dt` ticks on from the
    /// last: toward the nearer sample where the motion falls in a gap of more than a quarter turn, eased on
    /// the owner's clock over [`fit::EASE_TICKS`] as the fit's turn is, so the weights never jump, and back to
    /// none out of the fit. Then, moving on the ground (no traversal), the samples far off that reading give
    /// the shown fit's share of their weight to the nearer ones ([`fit::take_the_crossing_share`], M6 A7c).
    /// Before the gait's rate, which plays the samples it reads: taken after it, with the idle's share, the
    /// rate still played the walk's cycle under a pose with none of the walk in it, and a strafe's ball
    /// dragged 5 cm. Nothing for a graph without a fit, or the fixed step.
    fn warp_blend(&mut self, input: &GraphInput, dt: f32) {
        let Some(bound) = self.graph.fit.as_ref().filter(|_| self.layers.math != PoseMath::Pinned) else {
            return;
        };
        let space = match &self.graph.states[usize::from(self.layers.state)].motion {
            Motion::Blend(space) if matches!(space.axes, Axes::Velocity) => Some(space),
            _ => None,
        };
        let wanted = space.filter(|_| self.fit_wanted(input));
        let target = wanted.map_or(0.0, |space| {
            fit::warp_for(&space.samples, self.layers.velocity, bound.orient(), self.fit.warp)
        });
        // A quarter of the way a tick, and no further than a quarter of the most: a change of side swings
        // the hips over eight ticks rather than half the way in one.
        let step = if dt.is_finite() { (dt.max(0.0) / fit::EASE_TICKS).min(1.0) } else { 1.0 };
        let most = if dt.is_finite() { bound.orient() * step } else { f32::INFINITY };
        self.fit.warp += ((target - self.fit.warp) * step).clamp(-most, most);
        if self.fit.warp.abs() < fit::LEAN_STILL {
            self.fit.warp = 0.0;
        }
        if let Some(space) = space.filter(|_| self.fit.warp != 0.0) {
            let (sin, cos) = sapphire_math::det::sin_cos(self.fit.warp);
            let velocity = self.layers.velocity;
            // The velocity turned by the warp the other way, toward the sample it reads. After a grab this
            // re-reads the climb's blend too while the warp eases out, by design until A20 (A7b's warp).
            let at =
                BlendPoint::new(velocity.x * cos - velocity.y * sin, velocity.y * cos + velocity.x * sin);
            blend_weights_with_math(&space.points, at, &mut self.layers.blend, self.layers.math);
        }
        let velocity = self.layers.velocity;
        // Only the ground's blend: a climb's blend reads velocity too, and the fit fades over it after a grab.
        let on_ground = input.locomotion.traversal == TraversalMode::None;
        if let Some(space) = space.filter(|_| on_ground && velocity.length() >= fit::STILL) {
            // The way the blend is read: the smoothed velocity turned by the warp, as above. The share is the
            // idle's: as much of the fit as this frame shows, up to the idle's speed.
            let (sin, cos) = sapphire_math::det::sin_cos(self.fit.warp);
            let heading = sapphire_math::det::atan2(
                velocity.x * cos - velocity.y * sin,
                velocity.y * cos + velocity.x * sin,
            );
            let share =
                self.shown_after(self.fit_wanted(input), dt) * (velocity.length() / fit::IDLE_SPEED).min(1.0);
            fit::take_the_crossing_share(&space.samples, &mut self.layers.blend, heading, share);
        }
    }

    /// This frame's fit of the feet to the controller ([`fit`]), `dt` ticks on from the last: in over the
    /// ground's blend at `speed` (the smoothed velocity's), with no move, reaction or footwork playing, and
    /// out over anything else. Over the blend, moving, it takes the unsynced samples' share (the idle's) of its
    /// pose for the gaits', by as much of the fit as shows and up to [`fit::IDLE_SPEED`] of the blend's own
    /// speed: its rate already plays them at that speed alone, and the idle between shrinks the stride and
    /// the lift into a shuffle. Nothing for a graph without a fit, or the fixed step.
    fn fit_feet(&mut self, input: &GraphInput, speed: f32, dt: f32, clips: &(impl ClipSource + ?Sized)) {
        let Some(bound) = self.graph.fit.as_ref().filter(|_| self.layers.math != PoseMath::Pinned) else {
            self.fit = fit::FitFrame::default();
            return;
        };
        let wanted = self.fit_wanted(input);
        let space = match &self.graph.states[usize::from(self.layers.state)].motion {
            Motion::Blend(space) if matches!(space.axes, Axes::Velocity) => Some(space),
            _ => None,
        };
        let ticks = |span: f32| if dt.is_finite() { (dt.max(0.0) / span).min(1.0) } else { 1.0 };
        let shown = self.shown_after(wanted, dt);
        // Any velocity blend: after a grab the idle's share moves the climb's hang onto its cycles while what
        // shows fades, over its 8 ticks, by design until A20 (A7's share); only the crossing share is the
        // ground's alone.
        if let Some(space) = space {
            let share = shown * (speed / fit::IDLE_SPEED).min(1.0);
            fit::take_the_idles_share(&space.samples, &mut self.layers.blend, share);
        }
        // The stride and the turn ease toward what the frame asks on the owner's clock, so neither jumps
        // where a speed crosses the fit's still or the heading swings; going out, toward none, while what
        // shows falls, so it eases off rather than jumping.
        let target = if wanted {
            let moving = velocity_of(&input.locomotion, self.layers.math);
            let feet =
                self.layers.feet_velocity(&self.graph, &bound.travel, speed, clips).unwrap_or(Vec2::ZERO);
            bound.frame(feet, moving)
        } else {
            None
        };
        self.fit = self.fit.ease(target, ticks(fit::EASE_TICKS), shown);
        // The lean, from the smoothed velocity's rate and a turn's centripetal acceleration, over the ground's
        // blend on the ground with no move, reaction, defeat or takeoff playing (a start's, a stop's, a
        // gather's or a turn's step too, since it moves nothing below the spine), toward none otherwise; held
        // where the clock is. Once a move, reaction, defeat or takeoff starts, it fades out over the fit's
        // fade, so it's gone as the rest of the fit is.
        let quiet = !input.locomotion.grounded
            || input.locomotion.preparing_jump
            || self.layers.combat.is_some()
            || self.layers.reaction.is_some()
            || self.layers.defeated;
        let leaning = space.is_some() && !quiet;
        let seconds = |ticks: f32| ticks / CLOCK_RATE as f32;
        let turning = match (self.facing, self.facing_seen) {
            (Some(now), Some(then)) if dt.is_finite() && dt > 0.0 => {
                let rate = sapphire_math::det::wrap_angle(now - then) / seconds(dt);
                // A snap isn't a turn.
                if rate.abs() > fit::FACING_SNAP { 0.0 } else { rate }
            }
            _ => 0.0,
        };
        if dt != 0.0 {
            self.facing_seen = self.facing;
        }
        let wanted = if leaning {
            let accel = self.layers.velocity_rate / seconds(1.0);
            bound.lean_toward(accel, self.layers.velocity.length() * turning)
        } else {
            Vec2::ZERO
        };
        let fade = ticks(fit::FADE_TICKS);
        self.fit.lean_shown =
            if quiet { (self.fit.lean_shown - fade).max(0.0) } else { (self.fit.lean_shown + fade).min(1.0) };
        let step = if dt.is_finite() {
            1.0 - sapphire_math::det::exp2(-dt.max(0.0) / fit::LEAN_HALF_LIFE)
        } else {
            1.0
        };
        self.fit.lean += (wanted - self.fit.lean) * step;
        if self.fit.lean.length() < fit::LEAN_STILL || self.fit.lean_shown == 0.0 {
            self.fit.lean = Vec2::ZERO;
        }
    }

    /// How much of the fit shows this frame, `dt` ticks on from the last: up toward all where it's
    /// `wanted`, down toward none where not, over [`fit::FADE_TICKS`], and at once over a cut. `warp_blend`
    /// reads it before `fit_feet` sets it (M6 A7c), so a cut frame's crossing share and idle's share agree.
    fn shown_after(&self, wanted: bool, dt: f32) -> f32 {
        let step = if dt.is_finite() { (dt.max(0.0) / fit::FADE_TICKS).min(1.0) } else { 1.0 };
        if wanted { (self.fit.shown + step).min(1.0) } else { (self.fit.shown - step).max(0.0) }
    }

    /// Whether the layers ask for the fit ([`fit`]): over the ground's velocity blend on the ground, with no
    /// move, reaction, defeat, gather or footwork playing.
    fn fit_wanted(&self, input: &GraphInput) -> bool {
        matches!(
            &self.graph.states[usize::from(self.layers.state)].motion,
            Motion::Blend(space) if matches!(space.axes, Axes::Velocity)
        ) && input.locomotion.grounded
            && self.layers.combat.is_none()
            && self.layers.reaction.is_none()
            && !self.layers.defeated
            && self.gather_started.is_none()
            && self.footwork.is_none()
    }

    /// The clip its combat slot shows while a move plays (M6 A8): the move's row's, or the row's variant from
    /// the side of the hit that started it. What a tool or a test asks to tell which.
    #[must_use]
    pub fn move_clip(&self) -> Option<AssetId> {
        self.layers.combat.as_ref().map(|playing| self.graph.clips[usize::from(playing.clip)])
    }

    /// The latest hits the character took, latest first, at most [`MAX_HITS`] (M6 A8): what presentation
    /// reads of each hit's cue, set before each evaluation. A move a hit started plays its row's clip from
    /// the hit's side, and the graph's impact swings the body by the hits. A later hit replaces an earlier
    /// one for a side, since it names a later move. Presentation only: the fixed step's player is never
    /// handed any ([`FixedGraphHistory`] hands out no player to set), and its program has neither table. A
    /// hit whose push or tick isn't a number is left out. A change on a frozen clock shows at the next
    /// evaluation, in full, as a parameter's does. Allocates nothing.
    pub fn set_hits(&mut self, hits: [Option<HitTaken>; MAX_HITS]) {
        self.hits = hits.map(|hit| hit.filter(|hit| hit.tick.is_finite() && hit.push.is_finite()));
    }

    /// The clip the playing move shows: its row's variant from the side of the latest hit that started it,
    /// or its row's own. Never a variant in the fixed step.
    fn choose_move_clip(&mut self) {
        let Some(playing) = &mut self.layers.combat else { return };
        let side = (self.layers.math != PoseMath::Pinned)
            .then(|| self.hits.iter().flatten().find(|hit| hit.serial == Some(playing.serial)))
            .flatten()
            .map(|hit| hit.side);
        let entry = &self.graph.moves[usize::from(playing.entry)];
        playing.clip = side.and_then(|side| entry.variants[side as usize]).unwrap_or(entry.clip);
    }

    /// Whether the graph's impact is still swinging the body at `ticks`.
    fn swinging(&self, ticks: f64) -> bool {
        self.graph.impact.as_ref().is_some_and(|impact| impact.swinging(&self.hits, ticks))
    }

    /// Runs the rig's constraints and local-to-model over what [`Self::evaluate`] wrote, after whatever
    /// else solved it ([`Self::pose_mut`]). Allocates nothing.
    pub fn finish(&mut self) {
        self.pose.finish();
    }

    /// The character's pose.
    #[must_use]
    pub fn pose(&self) -> &CharacterPose {
        &self.pose
    }

    /// The character's pose, for what solves on it between [`Self::evaluate`] and [`Self::finish`].
    /// What it writes doesn't count as drawn: the graph's transitions start from what the graph made.
    pub fn pose_mut(&mut self) -> &mut CharacterPose {
        &mut self.pose
    }

    /// The layers' pose this frame, before any decay: what a move's tables were baked from, where a
    /// transition has left the visible pose off them.
    #[must_use]
    pub fn target(&self) -> &[Transform] {
        &self.target.joints
    }

    /// Whether a transition's decay is still running at the time last drawn.
    #[must_use]
    pub fn is_decaying(&self) -> bool {
        self.drawn.is_some_and(|drawn| self.inertia.is_running(drawn))
    }

    /// How many times the pose has jumped on purpose. See the [module docs](self).
    #[must_use]
    pub fn teleports(&self) -> u32 {
        self.teleports
    }

    /// What it's done, all told.
    #[must_use]
    pub fn stats(&self) -> GraphStats {
        self.stats
    }

    /// The character's facing in the world, radians about +Y (+Z ahead at 0, turning toward +X), as the
    /// controller turns it (M6 A7b): what a graph's fit leans into a turn by, set before each evaluation.
    /// Presentation only: the fixed step's player is never handed one, and its program has no fit. A facing
    /// that isn't a number is left out. With none set, the lean sees no turn. Allocates nothing.
    pub fn set_facing(&mut self, yaw: f32) {
        self.facing = yaw.is_finite().then_some(yaw);
    }

    /// How far its eyes turn, 0 to 1 of what their gaze says, on a rig whose look-at turns eye bones: what
    /// the face layer's look overrides leave (`FaceLayer::look_kept`), set before each evaluation. A
    /// look-at of expressions is turned down by the face layer itself, over the morphs, so this leaves it
    /// be, as it leaves a graph with no eyes. A change on a frozen clock shows at the next evaluation.
    /// Allocates nothing.
    pub fn set_eyes_share(&mut self, share: f32) {
        let turns_bones = self.graph.eyes.as_ref().is_some_and(eyes::BoundEyes::turns_bones);
        self.eyes_share = if !turns_bones || share.is_nan() { 1.0 } else { share.clamp(0.0, 1.0) };
    }

    /// What the eyes would show at `ticks` on the owner's clock over a pose the fixed step published, as
    /// bits (gaze and share): when it changes, [`Self::turn_published_eyes`] has something new to draw.
    /// `None` without bone gaze or when fully suppressed. Allocates nothing.
    #[must_use]
    pub fn published_eyes(&self, ticks: f64) -> Option<[u32; 3]> {
        let eyes = self.graph.eyes.as_ref()?;
        if self.eyes_share == 0.0 || !eyes.turns_bones() {
            return None;
        }
        let [yaw, pitch] = eyes.gaze(ticks, self.seed);
        Some([yaw.to_bits(), pitch.to_bits(), self.eyes_share.to_bits()])
    }

    /// Turns the eyes at `ticks` on the owner's clock over the pose the fixed step just published into
    /// [`Self::pose_mut`] ([`BodySample::publish_to`]), where this player plays nothing: the simulation
    /// poses the body and its blink, and the eyes go over them as the face does, presentation only. Eye
    /// bones only (the published morphs are the simulation's), and only where the body leaves them to
    /// presentation, their model transforms refreshed. Whether it turned them. Allocates nothing.
    pub fn turn_published_eyes(&mut self, ticks: f64) -> bool {
        let Some(eyes) = self.graph.eyes.as_ref() else { return false };
        if self.eyes_share == 0.0 {
            return false;
        }
        eyes.apply_published(eyes.gaze(ticks, self.seed), self.eyes_share, &mut self.pose)
    }

    /// Sets a program's game slot by name, 0 until set. Returns whether the graph has the slot. A
    /// value that isn't a number reads 0. Allocates nothing.
    pub fn set_game_slot(&mut self, name: Name, value: f32) -> bool {
        let Some(slot) = self.graph.slots.iter().position(|&found| found == name) else { return false };
        self.slots[slot] = if value.is_finite() { value } else { 0.0 };
        true
    }

    /// The events the last evaluation sent, in the order the graph names them, each once: none from a
    /// frame with nothing to do, none on a pinned player (a fixed step's), and none from a program compiled
    /// for the fixed step as a fixed body binds it (`GraphProgram::for_fixed_step` leaves them out).
    ///
    /// **Once a contact, at any speed and through any hold.** An evaluation sends what the clips it shows
    /// passed from the last pose drawn to this one: each clip's ticks in `[then, now)` on the owner's clock,
    /// half open (combat uses the move's own interval), and only when that clock moved (`dt > 0`).
    /// So the windows of successive frames tile the clock
    /// with no gap and no overlap: at 0.5× a contact falls in exactly one of twice as many frames; a frozen
    /// clock (hitstop's `EntityClock` held) evaluates nothing new and sends nothing, and the first frame after
    /// the thaw takes the window from where the hold began, so a contact the hold stood on fires once, then. A
    /// cut or a teleport starts over and sends nothing for the jump. Which clips count is the pose shown, so a
    /// layer's fade can move a marker over or under an event's `min_weight` between frames, never send it twice.
    /// A blend's and a landing's feet step from their heaviest stepping clip, placed by the clips stepping together
    /// and fired as the clock passes that place, exactly once each time it does, wherever the weights move it
    /// (`Layers::passes`), and a place is judged only against the last one in the same layer op, state and start. A
    /// state begun as the frame began places its markers at its start first, so its first frame fires what it passes:
    /// a landing's foot that its shots start planted on lands on its first tick. A state the base left as the frame
    /// began is judged up to and including its exit, so a plant on the hand-over tick fires once, and a plant still
    /// ahead in it that the state it went to already has behind it fires then, at the hand-over, if the state left
    /// would itself have passed it within the frame. **The limits:** a place the weights swing back past the clock,
    /// faster than the clock moves, is passed again; a loop's place isn't passed by a frame from half its cycle to
    /// a whole one, so such a hitch drops that plant (a landing's place doesn't wrap, and any frame passes it); only
    /// the base layer's exit is judged, so a machine layer's state left on a frame, or the base's left as a replaced
    /// graph comes in, judges nothing past its last frame; a state's first frame places its markers at its start by
    /// this frame's weights; and an unsynced heaviest sample keeps its clip's own window. A landing that gains speed
    /// from a slow departure can hand over to a gait whose phase has a foot still to land that the landing already
    /// landed, which then sounds again: her catch from 0.6 m/s to 5.0 sends her right on its fourth tick and again 14
    /// ticks on, as the hand-over's phase match (no receiving foot, held to v1's by A5b's and A5c's pins) starts the
    /// gait with it in swing. A landing into a stop, the stick let go at the touchdown, plays a different pose at
    /// each rate: the hand-over's `smoothed_speed >= 1.0` is read at the first drawn tick at or after `ready`, so at
    /// one tick a frame she hands over at tick 3 to the idle, which has no foot track, before `land_move`'s right
    /// comes down, and her stops from 3 and 5 m/s sound their touchdown alone; at two the speed is under 1.0 by then,
    /// the landing plays out, and they sound L0 R6 L14 and L0 R8 L14. The footsteps follow each pose; the event rule
    /// is the same at both rates, and the stop is left as a limit, the landing's hand-over's. A plant still ahead in
    /// the state left is carried only if that state would pass it within the frame, so a frame of 10 ticks or more
    /// across a landing's hand-over carries a plant that many ticks off (round 5's double at 4.4 m/s, the left still
    /// planted), and one under a frame off but over a tick is carried at two ticks a frame and not at one; and the
    /// frame's end is read in whichever shot is heaviest then, so a heaviest shot changing within the hand-over's
    /// frame reads another shot's plant. A turn's hand-off re-phases a blend within its own state, and the place's
    /// jump reads as a crossing, so a plant can sound at the jump, or again when the phase steps back past one just
    /// sent. A rebound's state starts two ticks before its frame, so it gets no start placement and its first frame
    /// fires only a carry.
    #[must_use]
    pub fn events(&self) -> &[FiredEvent] {
        &self.fired[..self.fired_count]
    }

    /// Whether the last frame that sent events judged a foot's contact markers for them (M6 A6's third review):
    /// the clip it shows a foot's events from has markers, heavy enough. A fighter whose pose did hears its plants
    /// from them, not from a move's `step`, which still plays while a move clip with no markers shows.
    #[must_use]
    pub fn judged_feet(&self) -> bool {
        self.judged_feet
    }

    /// Whether the last evaluation sent an event of this name.
    #[must_use]
    pub fn sent(&self, name: Name) -> bool {
        self.events().iter().any(|event| event.name == name)
    }

    /// Events that fired past [`MAX_FIRED_EVENTS`] in one frame, all told.
    #[must_use]
    pub fn dropped_events(&self) -> u32 {
        self.dropped_events
    }

    /// The graph's events whose foot markers or clip ticks the clips playing passed from `then` to
    /// `now`, each at most once, from a clip weighing at least the event's `min_weight`.
    fn fire_events(&mut self, then: Moment, now: Moment, clips: &(impl ClipSource + ?Sized)) {
        let left = self.left.take();
        let graph = &*self.graph;
        // Events are presentation's: a pinned player runs a fixed step's history and sends none.
        if graph.events.is_empty() || self.layers.math == PoseMath::Pinned {
            self.judged_feet = false;
            return;
        }
        let mut sent = 0_u64;
        // The events a placed marker was judged for this frame: the others' places are forgotten.
        let mut seen = [0_u64; MAX_LAYERS];
        let mut judged = false;
        let placed = &mut self.placed;
        let placed_in = &mut self.placed_in;
        // The layer op, state and start whose places are judged, and the state the base left, whose places a
        // state begun in its place takes over.
        let judging = std::cell::Cell::new(NOWHERE);
        let handed = std::cell::Cell::new(None::<PlacedIn>);
        // The marker each placed event followed, and where the state the base left puts it as this frame ends
        // (M6 A6's fifth review): a plant still ahead at the hand-over is carried only if that state would have
        // passed it within the frame, so at two ticks a frame a plant several ticks off isn't. `probing` marks the
        // pass that reads it, which sends and judges nothing.
        let mut followed = [f32::NAN; v2::MAX_EVENTS];
        let mut beyond = [f32::NAN; v2::MAX_EVENTS];
        let probing = std::cell::Cell::new(false);
        let layers = &self.layers;
        let entry = layers.combat.map(|playing| playing.shown(graph));
        // The op whose clips are visited: the override ops above it hide its feet.
        let visiting = std::cell::Cell::new(0_usize);
        // How much of `joint` the override ops above `op` leave showing, as `write_target` lays them
        // on: a machine layer over it by its weight times its mask, a masked move by its mask.
        let showing = |op: usize, joint: usize| {
            let hidden = |weight: f32, mask: Option<u16>| {
                1.0 - weight * mask.map_or(1.0, |mask| graph.masks[usize::from(mask)].weight(joint))
            };
            graph.ops[op + 1..].iter().fold(1.0, |left, above| match *above {
                LayerOp::Machine(layer) if !layer.additive => left * hidden(layer.weight, layer.mask),
                LayerOp::Combat => entry.map_or(left, |entry| left * hidden(1.0, entry.mask)),
                _ => left,
            })
        };
        // A clip under its layer's mask, its own events at `events` (its weight in the layer) and its feet's
        // markers at `feet`, `None` for a visit that sends none of that kind: a foot's marker weighs what the
        // mask and the override ops above leave of `feet` at the foot, a clip's own event its whole weight.
        // A blend's or a landing's feet are its heaviest stepping clip's, at the stepping clips' share of the
        // state, and where they're placed together `feet_at` says how far ahead a foot's marker lies, judged
        // against where it lay last frame in place of the clip's own window ([`Layers::passes`]).
        let mut visit = |clip: &ArchivedClip,
                         (events, feet): (Option<f32>, Option<f32>),
                         mask: Option<&JointMask>,
                         from: f32,
                         to: f32,
                         reads: Reads,
                         feet_at: FeetAt<'_>| {
            for (index, event) in graph.events.iter().enumerate() {
                if probing.get() {
                    if let (EventFrom::Foot { foot, marker, .. }, Some(feet_at)) = (&event.from, feet_at)
                        && !followed[index].is_nan()
                    {
                        beyond[index] = feet_at(*foot, *marker, followed[index]);
                    }
                    continue;
                }
                // A whole cycle passes everything in it, wherever it ends.
                let lap = reads == Reads::FullLoop;
                // Deduplicate emission, never the next layer's or incoming state's history.
                let passed = match &event.from {
                    EventFrom::Foot { foot, marker, .. } => {
                        let Some(feet) = feet.filter(|&feet| feet >= event.min_weight) else { continue };
                        let mut markers = clip
                            .contacts
                            .iter()
                            .filter(|track| {
                                let joint = usize::from(track.joint.to_native());
                                let at_foot = mask.map_or(1.0, |mask| mask.weight(joint))
                                    * showing(visiting.get(), joint);
                                track.foot == *foot && feet * at_foot >= event.min_weight
                            })
                            .flat_map(|track| read_markers(track, reads))
                            .filter(|&(_, kind)| kind == *marker)
                            .map(|(tick, _)| tick)
                            .peekable();
                        judged |= markers.peek().is_some();
                        match feet_at {
                            None => markers.any(|tick| lap || crossed(tick, from, to, reads.loops())),
                            Some(feet_at) => {
                                let ahead = markers
                                    .map(|tick| (feet_at(*foot, *marker, tick), tick))
                                    .min_by(|a, b| a.0.abs().total_cmp(&b.0.abs()));
                                let Some((ahead, tick)) = ahead else { continue };
                                followed[index] = tick;
                                let layer = visiting.get();
                                seen[layer] |= 1 << index;
                                let here = judging.get();
                                let before = std::mem::replace(&mut placed[layer][index], ahead);
                                let was = std::mem::replace(&mut placed_in[layer][index], here);
                                let before = place_before(before, was, here, (handed.get(), beyond[index]));
                                lap || passed_place(before, ahead, reads.loops())
                            }
                        }
                    }
                    EventFrom::Clip(name) => {
                        events.is_some_and(|weight| weight >= event.min_weight)
                            && clip.events.iter().any(|found| {
                                let tick = f32::from(found.tick.to_native());
                                found.name.as_str() == name && (lap || crossed(tick, from, to, reads.loops()))
                            })
                    }
                };
                if passed {
                    sent |= 1 << index;
                }
            }
        };
        // What the pose shows, as `write_target` walks it: a whole-body move hides the layers below it,
        // and an override layer or a masked move what it lays over, by `showing`.
        let first = graph.first_shown(entry);
        for (index, op) in graph.ops.iter().enumerate().skip(first) {
            visiting.set(index);
            match *op {
                LayerOp::Base => {
                    // The state the base left as this frame began, up to and including its exit.
                    if let Some(left) = &left {
                        judging.set((index, left.state, left.started.to_bits()));
                        handed.set(Some(judging.get()));
                        let state = (left.state, left.started, &left.blend);
                        left.passes(graph, clips, state, (1.0, None), then, then.just_past(now), &mut visit);
                        probing.set(true);
                        left.passes(graph, clips, state, (1.0, None), then, now, &mut visit);
                        probing.set(false);
                    }
                    let base = (layers.state, layers.started, &layers.blend);
                    judging.set((index, layers.state, layers.started.to_bits()));
                    // A state begun as this frame began places its markers there first, so its first frame fires
                    // what it passes: a landing's touchdown on its first tick.
                    if layers.started >= then.ticks {
                        layers.passes(graph, clips, base, (1.0, None), then, then, &mut visit);
                    }
                    layers.passes(graph, clips, base, (1.0, None), then, now, &mut visit);
                    handed.set(None);
                }
                LayerOp::Machine(layer) => {
                    let active = layers.layer_states[usize::from(layer.slot)];
                    let mut weights = [0.0; MAX_BLEND_SAMPLES];
                    layers.blend_weights(graph, active.state, &mut weights);
                    let mask = layer.mask.map(|mask| &graph.masks[usize::from(mask)]);
                    let state = (active.state, active.started, &weights);
                    judging.set((index, active.state, active.started.to_bits()));
                    if active.started >= then.ticks {
                        layers.passes(graph, clips, state, (layer.weight, mask), then, then, &mut visit);
                    }
                    layers.passes(graph, clips, state, (layer.weight, mask), then, now, &mut visit);
                }
                LayerOp::Combat => {
                    let Some(entry) = entry else { continue };
                    let Some(clip) = graph.clip(clips, entry.clip) else { continue };
                    let at = |moment: Moment| clip_position(clip, moment.combat) as f32;
                    let mask = entry.mask.map(|mask| &graph.masks[usize::from(mask)]);
                    visit(clip, (Some(1.0), Some(1.0)), mask, at(then), at(now), Reads::Once, None);
                }
                LayerOp::Additive(slot) => {
                    if layers.defeated {
                        continue;
                    }
                    let layer = &graph.additive[usize::from(slot)];
                    let Some(clip) = graph.clip(clips, layer.clip) else { continue };
                    let at = |moment: Moment| looped_position(clip, moment.ticks);
                    let mask = layer.mask.map(|mask| &graph.masks[usize::from(mask)]);
                    let weight = Some(layer.weight);
                    let reads = Reads::cycle(clip, false, then, now);
                    visit(clip, (weight, weight), mask, at(then), at(now), reads, None);
                }
                LayerOp::Reactions => {
                    let Some(playing) = layers.reaction else { continue };
                    let layer = &graph.reactions[usize::from(playing.entry)];
                    let Some(clip) = graph.clip(clips, layer.clip) else { continue };
                    let at = |moment: Moment| clip_position(clip, moment.ticks - playing.started) as f32;
                    let weight = reaction_weight(layer, clip, now.ticks - playing.started);
                    let mask = layer.mask.map(|mask| &graph.masks[usize::from(mask)]);
                    visit(clip, (Some(weight), Some(weight)), mask, at(then), at(now), Reads::Once, None);
                }
            }
        }
        for (places, seen) in self.placed.iter_mut().zip(seen).take(graph.ops.len()) {
            for (index, place) in places.iter_mut().enumerate() {
                if seen & (1 << index) == 0 {
                    *place = f32::NAN;
                }
            }
        }
        self.judged_feet = judged;
        for (_, event) in graph.events.iter().enumerate().filter(|&(index, _)| sent & (1 << index) != 0) {
            if self.fired_count < MAX_FIRED_EVENTS {
                let foot = match event.from {
                    EventFrom::Foot { foot, marker, joint } => Some(FiredFoot {
                        foot: if foot == HumanBone::LeftFoot { v2::Foot::Left } else { v2::Foot::Right },
                        contact: match marker {
                            sapphire_pose_formats::clip::Marker::Down => v2::Contact::Down,
                            sapphire_pose_formats::clip::Marker::Up => v2::Contact::Up,
                        },
                        joint,
                    }),
                    EventFrom::Clip(_) => None,
                };
                self.fired[self.fired_count] = FiredEvent { name: event.name, foot };
                self.fired_count += 1;
            } else {
                self.dropped_events = self.dropped_events.saturating_add(1);
            }
        }
    }

    /// The locomotion state playing, by name.
    #[must_use]
    pub fn state(&self) -> Name {
        self.graph.states[usize::from(self.layers.state)].name
    }

    /// The active whole-body move's serial and the position of its loaded clip, in source ticks.
    /// Read after an evaluation so callers follow the same sample as the pose, including clip rates.
    #[must_use]
    pub fn whole_body_combat_position(
        &self,
        name: Name,
        clips: &(impl ClipSource + ?Sized),
    ) -> Option<(u32, f32)> {
        let playing = self.layers.combat?;
        let entry = playing.shown(&self.graph);
        if self.layers.defeated || entry.name != name || entry.mask.is_some() {
            return None;
        }
        let clip = self.graph.clip(clips, entry.clip)?;
        let position = (clip_position(clip, playing.position) as f32).min(f32::from(clip.ticks.to_native()));
        Some((playing.serial, position))
    }

    /// Allows a grounded recovery step while the controller's movement input is released.
    pub fn request_grounded_gather(&mut self, released: bool) {
        self.gather_requested = released;
        if !released {
            self.gather_started = None;
        }
    }

    /// Recovery step progress. Holds at one while stopped so the planted foot can keep its support.
    #[must_use]
    pub fn grounded_gather(&self) -> Option<f32> {
        let elapsed = (self.drawn? - self.gather_started?) as f32;
        Some((elapsed / GATHER_TICKS).clamp(0.0, 1.0))
    }

    /// The visible landing clip's authored root at the drawn time, for world-space foot support.
    #[must_use]
    pub fn landing_root(&self, clips: &(impl ClipSource + ?Sized)) -> Option<(u32, Transform)> {
        let landing = self.layers.landing?;
        if self.layers.combat.is_some() {
            return None;
        }
        let elapsed = self.drawn? - self.layers.started;
        let root = match self.graph.states[usize::from(self.layers.state)].motion {
            Motion::Clip { clip, .. } => {
                let clip = self.graph.clip(clips, clip)?;
                sample::root_motion(clip, clip_position(clip, elapsed) as f32).unwrap_or(Transform::IDENTITY)
            }
            Motion::Touchdown(shots) => {
                let weights = self.layers.shot_weights(shots, &self.graph, clips, elapsed);
                let mut root = shot_root(shots, weights, &self.graph, clips, elapsed, self.layers.math)?;
                root.translation += self.target.landing_shift;
                root
            }
            _ => return None,
        };
        Some((landing.serial, root))
    }

    /// Contribution of the accelerating catch to the displayed landing.
    #[must_use]
    pub fn accelerating_landing_weight(&self) -> f32 {
        let Motion::Touchdown(shots) = self.graph.states[usize::from(self.layers.state)].motion else {
            return 0.0;
        };
        let elapsed = self.drawn.unwrap_or(self.layers.started) - self.layers.started;
        self.layers.acceleration(shots) * OneShot::fade(elapsed as f32, OneShot::CONTACT_TICK as f32, 2.0)
    }

    /// The shoe taking the load during the landing-to-gait transfer.
    #[must_use]
    pub fn landing_support(&self) -> Option<usize> {
        self.landing_step.map(|step| step.side)
    }

    /// The graph playing.
    #[must_use]
    pub fn graph(&self) -> &Arc<GraphBinding> {
        &self.graph
    }

    /// Replaces the graph, from the next state's start. See the [module docs](self). A graph waiting
    /// already is dropped for this one.
    pub fn replace(&mut self, graph: Arc<GraphBinding>) {
        self.replacement = Some(graph);
    }

    /// Whether a replacement is waiting for a state to start.
    #[must_use]
    pub fn has_replacement(&self) -> bool {
        self.replacement.is_some()
    }

    /// The clips this player may still read: its graph's, and from the next state's start the waiting
    /// one's. A clip source has to keep these, or what's playing draws the rest pose in their place.
    pub fn clips_in_use(&self) -> impl Iterator<Item = AssetId> + '_ {
        let waiting = self.replacement.iter().flat_map(|graph| graph.clips.iter());
        self.graph.clips.iter().chain(waiting).copied()
    }

    /// Preserve a marker crossing through a compatible reload, even when indices have moved.
    fn continue_places(&mut self, other: &Self) {
        for (op, layer) in self.graph.ops.iter().enumerate() {
            let active = match *layer {
                LayerOp::Base => LayerState { state: self.layers.state, started: self.layers.started },
                LayerOp::Machine(machine) => self.layers.layer_states[usize::from(machine.slot)],
                _ => continue,
            };
            for (index, event) in self.graph.events.iter().enumerate() {
                let Some(previous) = other.graph.events.iter().position(|old| old == event) else { continue };
                for (places, contexts) in other.placed.iter().zip(&other.placed_in) {
                    let (_, state, start) = contexts[previous];
                    if places[previous].is_finite()
                        && start == active.started.to_bits()
                        && self.graph.state_like(&other.graph, state) == Some(active.state)
                    {
                        self.placed[op][index] = places[previous];
                        self.placed_in[op][index] = (op, active.state, start);
                        self.judged_feet = true;
                        break;
                    }
                }
            }
        }
    }

    /// Takes over another player's place, for a new version of the character under a graph that keeps
    /// playing: what its layers are doing, and if the joints are the same ones, its pose and decay.
    pub fn continue_from(&mut self, other: &Self) {
        self.layers = other.layers.clone();
        self.slots = other.slots;
        // Its indices are its graph's, so they find their places in this one's by name, at once: the
        // joints may be others.
        self.replacement = Some(std::mem::replace(&mut self.graph, other.graph.clone()));
        self.drawn = other.drawn;
        self.adopt_replacement();
        self.teleports = other.teleports;
        self.stats = other.stats;
        // What a person pinned holds for the new version, by name, as through a replacement (M6 A9).
        self.overrides = other.overrides;
        // The fit goes on as it was, rather than dropping for a frame and fading back in (M6 A7), and so do
        // its warp and lean (M6 A7b).
        self.fit = other.fit;
        self.facing = other.facing;
        self.facing_seen = other.facing_seen;
        self.key = None;
        let same = self.pose.compatible_with(&other.pose);
        self.unposed = other.unposed || (!same && other.drawn.is_some());
        self.footwork = None;
        self.judged_feet = false;
        if same {
            self.output.copy(&other.output);
            self.earlier.copy(&other.earlier);
            self.earlier_step = other.earlier_step;
            self.inertia = other.inertia.clone();
            self.footwork = other.footwork.filter(|_| {
                self.graph.footwork_over(self.layers.state)
                    && self.graph.footwork == other.graph.footwork
                    && self.graph.clips == other.graph.clips
            });
            self.continue_places(other);
        } else {
            self.inertia.clear();
            self.earlier_step = 0.0;
        }
    }
}

fn velocity_of(locomotion: &LocomotionInput, math: PoseMath) -> Vec2 {
    let (sine, cosine) = math.sin_cos(locomotion.direction);
    Vec2::new(sine, cosine) * locomotion.speed
}

fn model_point(math: PoseMath, pose: &CharacterPose, locals: &[Transform], joint: usize) -> Vec3 {
    let mut point = locals[joint].translation;
    let mut parent = pose.parent(joint);
    while let Some(joint) = parent {
        let local = locals[joint];
        point = local.translation + math.rotate(local.rotation, local.scale * point);
        parent = pose.parent(joint);
    }
    point
}

/// How long `clip` is on the owner's clock, in ticks.
fn clip_ticks(clip: &ArchivedClip) -> f64 {
    let rate = f64::from(clip.rate.to_native());
    if rate > 0.0 { f64::from(clip.ticks.to_native()) * CLOCK_RATE / rate } else { 0.0 }
}

fn graph_clip_ticks(graph: &GraphBinding, clips: &(impl ClipSource + ?Sized), clip: u16) -> f64 {
    graph.clip(clips, clip).map_or(0.0, clip_ticks)
}

fn shot_root(
    shots: OneShot,
    weights: [f32; 4],
    graph: &GraphBinding,
    clips: &(impl ClipSource + ?Sized),
    elapsed: f64,
    math: PoseMath,
) -> Option<Transform> {
    let mut root = [Transform::IDENTITY];
    let mut sum = 0.0;
    for (index, (id, weight)) in
        shots.clips.into_iter().zip(weights).enumerate().filter(|&(_, (_, w))| w > 0.0)
    {
        let Some(clip) = graph.clip(clips, id) else { continue };
        let position = clip_position(clip, OneShot::time(index, elapsed)) as f32;
        let sample = sample::root_motion(clip, position).unwrap_or(Transform::IDENTITY);
        if sum == 0.0 {
            root[0] = sample;
        } else {
            blend_with_math(&mut root, &[sample], weight / (sum + weight), None, math);
        }
        sum += weight;
    }
    (sum > 0.0).then_some(root[0])
}

/// `clip`'s position `ticks` of the owner's clock from its start, in its own ticks.
fn clip_position(clip: &ArchivedClip, ticks: f64) -> f64 {
    ticks.max(0.0) * f64::from(clip.rate.to_native()) / CLOCK_RATE
}

/// [`clip_position`], wrapping at the clip's end. A clip of no ticks is a held pose.
fn looped_position(clip: &ArchivedClip, ticks: f64) -> f32 {
    let end = f64::from(clip.ticks.to_native());
    if end <= 0.0 {
        return 0.0;
    }
    clip_position(clip, ticks).rem_euclid(end) as f32
}

/// Four additive slots and the one reaction that can be active. The fixed per-player budget is
/// `(MAX_ADDITIVE_LAYERS + 1) * joints * size_of::<Transform>()` bytes, plus keys. All storage is
/// allocated at construction so even replacement graphs cannot allocate during evaluation.
#[derive(Clone, Debug)]
struct LayerReferences {
    joints: usize,
    poses: Vec<Transform>,
    keys: [Option<AssetId>; MAX_ADDITIVE_LAYERS + 1],
}

impl LayerReferences {
    fn new(joints: usize) -> Self {
        Self {
            joints,
            poses: vec![Transform::IDENTITY; joints * (MAX_ADDITIVE_LAYERS + 1)],
            keys: [None; MAX_ADDITIVE_LAYERS + 1],
        }
    }

    fn get(&mut self, slot: usize, id: AssetId, clip: &ArchivedClip, rest: &[Transform]) -> &[Transform] {
        let range = slot * self.joints..(slot + 1) * self.joints;
        let reference = &mut self.poses[range];
        if self.keys[slot] != Some(id) {
            sample::sample(clip, 0.0, rest, reference);
            self.keys[slot] = Some(id);
        }
        reference
    }
}

/// The buffers a target writes into.
struct Scratch<'a> {
    references: &'a mut LayerReferences,
    sampled: &'a mut [Transform],
    delta: &'a mut [Transform],
    /// A machine layer's pose and its reference.
    registers: &'a mut [Frame; 2],
    out: &'a mut Frame,
}

impl Layers {
    fn prepare_descent(&mut self, input: &GraphInput, drawn: f64, graph: &GraphBinding) {
        let Motion::Takeoff(shots) = graph.states[usize::from(self.state)].motion else { return };
        if !shots.anticipate || input.locomotion.grounded {
            return;
        }
        const APEX_TICK: f64 = 20.0;
        const MIX_HALF_LIFE: f32 = 6.0;
        let elapsed = input.ticks - self.started;
        let before = drawn - self.started;
        let step = ((elapsed - APEX_TICK).max(0.0) - (before - APEX_TICK).max(0.0)).max(0.0) as f32;
        if step == 0.0 {
            return;
        }
        let [low, high] = shots.departure;
        let departure = self.departure.unwrap_or(input.locomotion.speed);
        let initial = OneShot::fade(departure, low, high);
        // Prepare a longer lead when the fighter gains speed. Braking cannot
        // retract a lead that was already shown or change a running departure.
        let target = OneShot::fade(input.locomotion.speed, low, high).max(initial);
        let next = self.math.damp_f32(self.descent_mix, target, &mut self.descent_rate, MIX_HALF_LIFE, step);
        let prepared = next.clamp(self.descent_mix, 1.0);
        if prepared != next {
            self.descent_rate = 0.0;
        }
        self.descent_mix = prepared;
        self.pose_mix = Some(prepared);
        self.pose_entry =
            Some(if self.descent_mix == initial { departure } else { low + self.descent_mix * (high - low) });
    }

    fn accelerating_brake(&self, input: &LocomotionInput, drawn: f64, graph: &GraphBinding) -> bool {
        let Motion::Touchdown(shots) = graph.states[usize::from(self.state)].motion else {
            return false;
        };
        let Some(catch) = shots.accelerating else { return false };
        // After the receiving heel has been drawn, a slowing or turning controller can
        // rejoin its actual gait rather than finishing a straight running catch.
        const RECEIVING_HEEL_TICK: f64 = 6.0;
        drawn - self.started >= OneShot::CONTACT_TICK + RECEIVING_HEEL_TICK
            && self.acceleration(shots) > 0.0
            && input.speed * self.math.cos(input.direction) < catch.touchdown[0]
    }

    fn acceleration(&self, blend: OneShot) -> f32 {
        blend.acceleration(self.pose_entry.or(self.departure).unwrap_or(0.0), self.touchdown)
    }

    fn shot_weights(
        &self,
        blend: OneShot,
        graph: &GraphBinding,
        clips: &(impl ClipSource + ?Sized),
        elapsed: f64,
    ) -> [f32; 4] {
        self.landing_weights(blend, graph, clips, elapsed, elapsed)
    }

    fn landing_weights(
        &self,
        blend: OneShot,
        graph: &GraphBinding,
        clips: &(impl ClipSource + ?Sized),
        elapsed: f64,
        load: f64,
    ) -> [f32; 4] {
        let run_ticks = blend.touchdown.map_or(0.0, |_| graph_clip_ticks(graph, clips, blend.clips[2]));
        let [still, moving, running] = if let Some(mix) = self.pose_mix {
            blend.weights_from_moving(mix, self.touchdown, load, run_ticks)
        } else {
            blend.weights(self.pose_entry.or(self.departure).unwrap_or(0.0), self.touchdown, load, run_ticks)
        };
        let accel =
            self.acceleration(blend) * OneShot::fade(elapsed as f32, OneShot::CONTACT_TICK as f32, 2.0);
        let ordinary = 1.0 - accel;
        [ordinary * still, ordinary * moving, ordinary * running, accel]
    }

    fn shots<'a, C: ClipSource + ?Sized>(
        &self,
        blend: OneShot,
        graph: &GraphBinding,
        clips: &'a C,
        elapsed: f64,
    ) -> impl Iterator<Item = (Option<&'a ArchivedClip>, f32, f64)> + use<'a, C> {
        blend
            .clips
            .map(|clip| graph.clip(clips, clip))
            .into_iter()
            .zip(self.shot_weights(blend, graph, clips, elapsed))
            .enumerate()
            .filter(|&(_, (_, w))| w > 0.0)
            .map(move |(index, (clip, weight))| (clip, weight, OneShot::time(index, elapsed)))
    }

    /// The blend space's position goes after `input`'s. A frozen clock has no time to smooth over, so
    /// it takes the value at once, or a parameter changed under it wouldn't show.
    fn follow(&mut self, input: &LocomotionInput, half_life: f32, dt: f32) {
        let target = velocity_of(input, self.math);
        if dt <= 0.0 {
            self.velocity = target;
            self.velocity_rate = Vec2::ZERO;
        } else {
            self.velocity =
                self.math.damp_vec2(self.velocity, target, &mut self.velocity_rate, half_life, dt);
        }
    }

    /// Each blend sample's weight at the position, if the state's a blend.
    fn update_blend(
        &mut self,
        graph: &GraphBinding,
        input: &GraphInput,
        slots: &[f32; MAX_GAME_SLOTS],
        overrides: &Overrides,
    ) {
        self.refresh_values(graph, input, slots, overrides);
        let mut blend = self.blend;
        self.blend_weights(graph, self.state, &mut blend);
        self.blend = blend;
    }

    /// `state`'s blend weights where its axes stand, if it's a blend; `weights` as they were if not.
    fn blend_weights(&self, graph: &GraphBinding, state: u16, weights: &mut [f32; MAX_BLEND_SAMPLES]) {
        let Motion::Blend(space) = &graph.states[usize::from(state)].motion else { return };
        let value = |register: u8| self.values[usize::from(register)];
        match space.axes {
            Axes::Velocity => {
                let at = BlendPoint::new(self.velocity.x, self.velocity.y);
                blend_weights_with_math(&space.points, at, weights, self.math);
            }
            Axes::Two(x, y) => {
                blend_weights_with_math(
                    &space.points,
                    BlendPoint::new(value(x), value(y)),
                    weights,
                    self.math,
                );
            }
            Axes::One(axis) => line_weights(&space.samples, value(axis), weights),
        }
    }

    /// The value registers from this frame's input, the smoothed velocity, the game's slots and what's
    /// overridden ([`GraphPlayer::set_override`]).
    fn refresh_values(
        &mut self,
        graph: &GraphBinding,
        input: &GraphInput,
        slots: &[f32; MAX_GAME_SLOTS],
        overrides: &Overrides,
    ) {
        use v2::LocomotionValue as L;
        let locomotion = &input.locomotion;
        let truth = |value: bool| if value { 1.0 } else { 0.0 };
        for (register, value) in self.values.iter_mut().zip(&graph.parameters) {
            *register = match *value {
                Value::Locomotion(L::Speed) => locomotion.speed,
                // Within half a turn, or a condition or blend on it would depend on where in the world
                // the character faces.
                Value::Locomotion(L::Direction) => sapphire_math::det::wrap_angle(locomotion.direction),
                Value::Locomotion(L::Forward) => locomotion.speed * self.math.cos(locomotion.direction),
                Value::Locomotion(L::SmoothedSpeed) => self.velocity.length(),
                Value::Locomotion(L::SmoothedX) => self.velocity.x,
                Value::Locomotion(L::SmoothedZ) => self.velocity.y,
                Value::Locomotion(L::Grounded) => truth(locomotion.grounded),
                Value::Locomotion(L::Landed) => truth(locomotion.landed),
                Value::Locomotion(L::PreparingJump) => truth(locomotion.preparing_jump),
                Value::Mode => f32::from(locomotion.traversal.code()),
                Value::Slot(slot) => slots[usize::from(slot)],
            };
        }
        overrides.onto_registers(graph, &mut self.values);
    }

    /// How fast the shared phase moves at this speed, in cycles a tick: a blend's synced clips' at the
    /// speed it matches its feet to, or a synced clip's own.
    fn phase_rate(&self, graph: &GraphBinding, speed: f32, clips: &(impl ClipSource + ?Sized)) -> f32 {
        let space = match &graph.states[usize::from(self.state)].motion {
            Motion::Blend(space) => space,
            Motion::Clip { clip, sync: Some(_), .. } => {
                let length = graph.clip(clips, *clip).map_or(0.0, clip_ticks) as f32;
                return if length > 0.0 { 1.0 / length } else { 0.0 };
            }
            _ => return 0.0,
        };
        let (mut total, mut cycles, mut authored) = (0.0, 0.0, 0.0);
        for (sample, &weight) in space.samples.iter().zip(&self.blend) {
            if weight <= 0.0 || !sample.sync {
                continue;
            }
            let Some(clip) = graph.clip(clips, sample.clip) else { continue };
            let length = clip_ticks(clip) as f32;
            if length > 0.0 {
                total += weight;
                cycles += weight / length;
                authored += weight * sample.speed;
            }
        }
        if total <= 0.0 {
            return 0.0;
        }
        let [least, most] = space.rate;
        let scale = if authored > 0.0 { (speed * total / authored).clamp(least, most) } else { 1.0 };
        cycles / total * scale
    }

    /// How fast the ground blend's feet travel at this speed, metres a second across the ground in the
    /// character's space: each synced sample's travel a cycle ([`fit::travel_of`], or its place's speed over
    /// its length where that's unmeasured) by its weight, over every sample's weight (an unsynced one, the
    /// idle, travels nowhere), at the cycles a second [`Self::phase_rate`] plays them. `None` outside a blend
    /// over the smoothed velocity.
    fn feet_velocity(
        &self,
        graph: &GraphBinding,
        travel: &[Option<Vec2>],
        speed: f32,
        clips: &(impl ClipSource + ?Sized),
    ) -> Option<Vec2> {
        let Motion::Blend(space) = &graph.states[usize::from(self.state)].motion else { return None };
        if !matches!(space.axes, Axes::Velocity) {
            return None;
        }
        let (mut weights, mut cycle) = (0.0, Vec2::ZERO);
        for (sample, &weight) in space.samples.iter().zip(&self.blend) {
            if weight <= 0.0 {
                continue;
            }
            weights += weight;
            let Some(clip) = graph.clip(clips, sample.clip).filter(|_| sample.sync) else { continue };
            let seconds = clip_ticks(clip) as f32 / CLOCK_RATE as f32;
            let carried = travel.get(usize::from(sample.clip)).copied().flatten();
            cycle += carried.unwrap_or(sample.at.position() * seconds) * weight;
        }
        let rate = self.phase_rate(graph, speed, clips) * CLOCK_RATE as f32;
        Some(if weights > 0.0 { cycle * (rate / weights) } else { Vec2::ZERO })
    }

    /// Whether `state`, started at `started`, has played to its end at `now`: a clip that holds, or an
    /// entry's weighted clips. `catch` holds an accelerating catch by its own rule.
    #[allow(clippy::too_many_arguments, reason = "a state, its clock and the frame's input")]
    fn finished(
        &self,
        state: u16,
        started: f64,
        catch: bool,
        input: &LocomotionInput,
        now: f64,
        graph: &GraphBinding,
        clips: &(impl ClipSource + ?Sized),
    ) -> bool {
        match graph.states[usize::from(state)].motion {
            Motion::Clip { clip, looping: false, .. } => {
                graph.clip(clips, clip).is_some_and(|clip| now - started >= clip_ticks(clip))
            }
            Motion::Touchdown(shots) | Motion::Takeoff(shots) => {
                let mut duration = 0.0;
                let mut sum = 0.0;
                let elapsed = now - started;
                if catch && let Some(catch) = shots.accelerating {
                    let forward = input.speed * self.math.cos(input.direction);
                    return self.acceleration(shots) == 1.0
                        && forward >= catch.touchdown[1]
                        && elapsed >= graph_clip_ticks(graph, clips, shots.clips[3]) + OneShot::CONTACT_TICK;
                }
                for (clip, weight, sample_time) in self.shots(shots, graph, clips, elapsed) {
                    if let Some(clip) = clip {
                        duration += f64::from(weight) * (clip_ticks(clip) + (elapsed - sample_time));
                        sum += f64::from(weight);
                    }
                }
                sum > 0.0 && elapsed >= duration / sum
            }
            _ => false,
        }
    }

    /// The layers' pose at `moment`, into `scratch.out`: the binding's layer ops, bottom first. Returns
    /// whether a clip it wanted wasn't there. Reads nothing but its arguments and writes nothing but the
    /// scratch, so a transition can ask for the same layers at other times. Allocates nothing.
    fn write_target(
        &self,
        graph: &GraphBinding,
        clips: &(impl ClipSource + ?Sized),
        pose: &CharacterPose,
        moment: Moment,
        footwork: Option<GroundFootwork>,
        scratch: Scratch<'_>,
    ) -> bool {
        let Scratch { sampled, delta, registers, out, references } = scratch;
        let rest = pose.rest();
        let mut missing = false;
        out.landing_shift = Vec3::ZERO;
        out.weights.copy_from_slice(pose.rest_weights());
        let entry = self.combat.map(|playing| playing.shown(graph));
        for op in &graph.ops[graph.first_shown(entry)..] {
            match *op {
                LayerOp::Base => {
                    missing |= self.write_locomotion(graph, clips, pose, moment, sampled, out);
                    ground_footwork::write_body(
                        graph, clips, pose, footwork, moment, self.math, sampled, out,
                    );
                    self.write_landing_shift(
                        graph,
                        clips,
                        pose,
                        moment,
                        entry.is_none(),
                        sampled,
                        delta,
                        out,
                    );
                }
                LayerOp::Machine(layer) => {
                    let active = self.layer_states[usize::from(layer.slot)];
                    let mut weights = [0.0; MAX_BLEND_SAMPLES];
                    self.blend_weights(graph, active.state, &mut weights);
                    let [own, reference] = &mut *registers;
                    missing |= self.write_state(
                        graph,
                        clips,
                        pose,
                        (active.state, active.started, &weights),
                        moment,
                        sampled,
                        own,
                    );
                    let mask = layer.mask.map(|mask| &graph.masks[usize::from(mask)]);
                    if layer.additive {
                        // Each clip less its own first tick, blended as the pose is.
                        let at_start = Moment { reference: true, ..moment };
                        let state = (active.state, active.started, &weights);
                        self.write_state(graph, clips, pose, state, at_start, sampled, reference);
                        make_delta_with_math(&own.joints, &reference.joints, delta, self.math);
                        add_with_math(&mut out.joints, delta, layer.weight, mask, self.math);
                    } else {
                        blend_with_math(&mut out.joints, &own.joints, layer.weight, mask, self.math);
                    }
                }
                LayerOp::Combat => {
                    let Some(entry) = entry else { continue };
                    match graph.clip(clips, entry.clip) {
                        Some(clip) => {
                            let position = clip_position(clip, moment.combat) as f32;
                            match entry.mask {
                                None => sample::sample(clip, position, rest, &mut out.joints),
                                Some(mask) => {
                                    sample::sample(clip, position, rest, sampled);
                                    blend_with_math(
                                        &mut out.joints,
                                        sampled,
                                        1.0,
                                        Some(&graph.masks[usize::from(mask)]),
                                        self.math,
                                    );
                                }
                            }
                            overlay_weights(clip, position, &mut out.weights);
                        }
                        None => {
                            missing = true;
                            if entry.mask.is_none() {
                                out.joints.copy_from_slice(rest);
                            }
                        }
                    }
                }
                LayerOp::Additive(slot) => {
                    if self.defeated {
                        continue;
                    }
                    let layer = &graph.additive[usize::from(slot)];
                    match graph.clip(clips, layer.clip) {
                        Some(clip) => {
                            let position = looped_position(clip, moment.ticks);
                            add_layer(
                                graph,
                                clip,
                                position,
                                layer,
                                references,
                                usize::from(slot),
                                layer.weight,
                                rest,
                                sampled,
                                delta,
                                &mut out.joints,
                                self.math,
                            );
                        }
                        None => missing = true,
                    }
                }
                LayerOp::Reactions => {
                    let Some(playing) = self.reaction else { continue };
                    let layer = &graph.reactions[usize::from(playing.entry)];
                    match graph.clip(clips, layer.clip) {
                        Some(clip) => {
                            let elapsed = moment.ticks - playing.started;
                            let weight = reaction_weight(layer, clip, elapsed);
                            let position = clip_position(clip, elapsed) as f32;
                            add_layer(
                                graph,
                                clip,
                                position,
                                layer,
                                references,
                                MAX_ADDITIVE_LAYERS,
                                weight,
                                rest,
                                sampled,
                                delta,
                                &mut out.joints,
                                self.math,
                            );
                        }
                        None => missing = true,
                    }
                }
            }
        }
        missing
    }

    /// A landing's catch held in its first support's frame: how far the changing weights would move the
    /// supporting foot, which the stage takes off the root.
    #[allow(clippy::too_many_arguments, reason = "the buffers of one step of one frame")]
    fn write_landing_shift(
        &self,
        graph: &GraphBinding,
        clips: &(impl ClipSource + ?Sized),
        pose: &CharacterPose,
        moment: Moment,
        no_move: bool,
        sampled: &mut [Transform],
        delta: &mut [Transform],
        out: &mut Frame,
    ) {
        let rest = pose.rest();
        if let Motion::Touchdown(shots) = graph.states[usize::from(self.state)].motion
            && no_move
            && let Some(joint) = self.landing.and_then(|landing| landing.support)
        {
            let elapsed = moment.ticks - self.started;
            let current = self.shot_weights(shots, graph, clips, elapsed);
            // Keep the accelerating sample on its own support trajectory in both poses.
            let contact = self.landing_weights(shots, graph, clips, elapsed, OneShot::CONTACT_TICK);
            if current != contact
                && let Some(current_root) = shot_root(shots, current, graph, clips, elapsed, self.math)
                && let Some(contact_root) = shot_root(shots, contact, graph, clips, elapsed, self.math)
            {
                // Both poses advance on the same authored clock. Rebase the adapting pose in
                // the original support frame so changing weights alone cannot move the catch.
                let mut sum = 0.0;
                for (index, (id, weight)) in
                    shots.clips.into_iter().zip(contact).enumerate().filter(|&(_, (_, w))| w > 0.0)
                {
                    let Some(clip) = graph.clip(clips, id) else { continue };
                    let position = clip_position(clip, OneShot::time(index, elapsed)) as f32;
                    if sum == 0.0 {
                        sample::sample(clip, position, rest, delta);
                    } else {
                        sample::sample(clip, position, rest, sampled);
                        blend_with_math(delta, sampled, weight / (sum + weight), None, self.math);
                    }
                    sum += weight;
                }
                let reference =
                    self.math.transform_point(&contact_root, model_point(self.math, pose, delta, joint));
                let changing = self
                    .math
                    .transform_point(&current_root, model_point(self.math, pose, &out.joints, joint));
                out.landing_shift = (reference - changing).with_y(0.0);
            }
        }
    }

    /// The first layer's state's pose at `moment`, into `out`.
    fn write_locomotion(
        &self,
        graph: &GraphBinding,
        clips: &(impl ClipSource + ?Sized),
        pose: &CharacterPose,
        moment: Moment,
        sampled: &mut [Transform],
        out: &mut Frame,
    ) -> bool {
        self.write_state(graph, clips, pose, (self.state, self.started, &self.blend), moment, sampled, out)
    }

    /// Each clip a leaf state plays, with its weight, where it was at `then` and is at `now`, and
    /// whether it loops: what the graph's events watch. `layer` is the layer's weight and mask.
    ///
    /// A blend's clips, and a landing's shots, each send their own events at their weights, but their feet step from
    /// one clip (M6 A6's reviews): the heaviest whose clip has a foot's marker, at the share of the state the clips
    /// with markers hold together, so a blend of gaits each under an event's `min_weight` still steps, a creep that
    /// shows the idle doesn't, and two clips never both send one plant. Where the heaviest is synced (or a
    /// landing's), a marker is placed where the stepping clips put it together: how far ahead of each clip its
    /// marker of the kind lies, in cycles (a landing's in clip lengths), weighed by the clips' weights, a synced
    /// sample's nearest and a landing's shot's by order, the n-th plant of the foot (her shots don't plant alike). It
    /// fires on the frame that place goes from ahead (or level) to behind, judged against where last frame's weights
    /// and clock put it. So it fires exactly once each time the clock passes the place: when the heaviest changes
    /// mid-cycle between gaits whose markers sit at different phases, and when the weights move the place forward or
    /// back, as long as the clock gains on it. A landing's foot that its shots start planted on reads a `Down` at
    /// tick 0, its touchdown. **The limits** are [`GraphPlayer::events`]': a place the weights swing back past the
    /// clock, faster than the clock moves, is passed again; a loop's place isn't passed by a frame from half its
    /// cycle to a whole one, so such a hitch drops that plant (a landing's place doesn't wrap, and any frame passes
    /// it); only the base layer's exit is judged, so a machine layer's state left on a frame, or the base's left as a
    /// replaced graph comes in, judges nothing past its last frame; a state's first frame places its markers at its
    /// start by this frame's weights; and an unsynced heaviest sample keeps its clip's own window. A landing that
    /// gains speed from a slow departure can hand over to a gait whose phase has a foot still to land that the
    /// landing already landed, which then sounds again: her catch from 0.6 m/s to 5.0 sends her right on its fourth
    /// tick and again 14 ticks on, as the hand-over's phase match (no receiving foot, held to v1's by A5b's and A5c's
    /// pins) starts the gait with it in swing. A landing into a stop, the stick let go at the touchdown, plays a
    /// different pose at each rate: the hand-over's `smoothed_speed >= 1.0` is read at the first drawn tick at or
    /// after `ready`, so at one tick a frame she hands over at tick 3 to the idle, which has no foot track, before
    /// `land_move`'s right comes down, and her stops from 3 and 5 m/s sound their touchdown alone; at two the speed
    /// is under 1.0 by then, the landing plays out, and they sound L0 R6 L14 and L0 R8 L14. The footsteps follow each
    /// pose; the event rule is the same at both rates, and the stop is left as a limit, the landing's hand-over's. A
    /// plant still ahead in the state left is carried only if that state would pass it within the frame, so a frame
    /// of 10 ticks or more across a landing's hand-over carries a plant that many ticks off (round 5's double at 4.4
    /// m/s, the left still planted), and one under a frame off but over a tick is carried at two ticks a frame and
    /// not at one; and the frame's end is read in whichever shot is heaviest then, so a heaviest shot changing within
    /// the hand-over's frame reads another shot's plant. A turn's hand-off re-phases a blend within its own state,
    /// and the place's jump reads as a crossing, so a plant can sound at the jump, or again when the phase steps back
    /// past one just sent. A rebound's state starts two ticks before its frame, so it gets no start placement and its
    /// first frame fires only a carry.
    #[allow(
        clippy::too_many_arguments,
        reason = "a state, its clock, its layer, the frame's span and the visitor"
    )]
    fn passes(
        &self,
        graph: &GraphBinding,
        clips: &(impl ClipSource + ?Sized),
        (state, started, blend): (u16, f64, &[f32; MAX_BLEND_SAMPLES]),
        (layer, mask): (f32, Option<&JointMask>),
        then: Moment,
        now: Moment,
        visit: &mut impl FnMut(
            &ArchivedClip,
            (Option<f32>, Option<f32>),
            Option<&JointMask>,
            f32,
            f32,
            Reads,
            FeetAt<'_>,
        ),
    ) {
        match &graph.states[usize::from(state)].motion {
            Motion::Clip { clip, looping, sync } => {
                let Some(clip) = graph.clip(clips, *clip) else { return };
                let at = |moment: Moment| {
                    if sync.is_some() {
                        graph.synced_position(clip, *sync, moment.phase.rem_euclid(1.0))
                    } else if *looping {
                        looped_position(clip, moment.ticks - started)
                    } else {
                        clip_position(clip, moment.ticks - started) as f32
                    }
                };
                let weight = Some(layer);
                let reads = if *looping || sync.is_some() {
                    Reads::cycle(clip, sync.is_some(), then, now)
                } else {
                    Reads::Once
                };
                visit(clip, (weight, weight), mask, at(then), at(now), reads, None);
            }
            Motion::Takeoff(shots) | Motion::Touchdown(shots) => {
                // A landing's foot that starts planted lands on its first tick.
                let landing = matches!(graph.states[usize::from(state)].motion, Motion::Touchdown(_));
                let reads = if landing { Reads::Landing } else { Reads::Once };
                let step = now.ticks - then.ticks;
                let elapsed = now.ticks - started;
                let shots = || self.shots(*shots, graph, clips, elapsed);
                let (stepping, share) =
                    heaviest_stepping(shots().map(|(clip, weight, _)| (clip, weight)), reads);
                // How far ahead of a shot at `time` its marker at `tick` lies, in its lengths.
                let ahead_in = |clip: &ArchivedClip, time: f64| {
                    let (length, position) =
                        (clip_ticks(clip).max(1.0) as f32, clip_position(clip, time) as f32);
                    move |tick: f32| (tick - position) / length
                };
                // Where the stepping shots put the foot's `nth` marker, the heaviest's `base` ahead: paired by
                // order, not nearness (M6 A6's fourth review), since her shots needn't plant alike. A shot's
                // touchdown already behind would pull a later plant of the heaviest back to it, and a shot with
                // fewer plants leaves that one's place to the rest.
                let ahead =
                    |foot: HumanBone, marker: sapphire_pose_formats::clip::Marker, nth: usize, base: f32| {
                        let shots = shots().filter_map(|(clip, weight, time)| {
                            let clip = clip.filter(|_| weight > 0.0)?;
                            Some((weight, ahead_in(clip, time)(nth_marker(clip, foot, marker, reads, nth)?)))
                        });
                        blended(shots, base, false)
                    };
                for (index, (clip, weight, time)) in shots().enumerate() {
                    let Some(clip) = clip else { continue };
                    let from = clip_position(clip, time - step) as f32;
                    let feet = (stepping == Some(index)).then_some(layer * share);
                    let own = ahead_in(clip, time);
                    let feet_at =
                        |foot: HumanBone, marker: sapphire_pose_formats::clip::Marker, tick: f32| {
                            let nth =
                                marker_ticks(clip, foot, marker, reads).filter(|&other| other < tick).count();
                            ahead(foot, marker, nth, own(tick))
                        };
                    let placed = feet.is_some().then_some(&feet_at as &dyn Fn(_, _, _) -> _);
                    let to = clip_position(clip, time) as f32;
                    visit(clip, (Some(layer * weight), feet), mask, from, to, reads, placed);
                }
            }
            Motion::Blend(space) => {
                let samples = || {
                    space
                        .samples
                        .iter()
                        .zip(blend)
                        .map(|(sample, &weight)| (sample, weight, graph.clip(clips, sample.clip)))
                };
                let (stepping, share) =
                    heaviest_stepping(samples().map(|(_, weight, clip)| (clip, weight)), Reads::Loop);
                let phase = now.phase.rem_euclid(1.0);
                // How far ahead of the blend's phase a synced sample's marker at `tick` lies, in cycles.
                let ahead_in = |clip: &ArchivedClip, offset: f32, tick: f32| {
                    wrap_half(graph.synced_phase(clip, space.group, tick) - offset - phase)
                };
                // Where the synced samples that step put the foot's marker the heaviest has `base` ahead.
                let ahead = |foot: HumanBone, marker: sapphire_pose_formats::clip::Marker, base: f32| {
                    let synced = samples().filter_map(|(sample, weight, clip)| {
                        let clip = clip.filter(|_| weight > 0.0 && sample.sync)?;
                        let ahead = |tick| ahead_in(clip, sample.phase, tick);
                        Some((weight, nearest_marker(clip, foot, marker, Reads::Loop, ahead, base)?))
                    });
                    blended(synced, base, true)
                };
                for (index, (sample, weight, clip)) in samples().enumerate() {
                    if weight <= 0.0 {
                        continue;
                    }
                    let Some(clip) = clip else { continue };
                    let at = |moment: Moment| {
                        if sample.sync {
                            graph.synced_position(
                                clip,
                                space.group,
                                (moment.phase.rem_euclid(1.0) + sample.phase).rem_euclid(1.0),
                            )
                        } else {
                            looped_position(clip, moment.ticks)
                        }
                    };
                    let feet = (stepping == Some(index)).then_some(layer * share);
                    let own = |tick| ahead_in(clip, sample.phase, tick);
                    let feet_at =
                        |foot: HumanBone, marker: sapphire_pose_formats::clip::Marker, tick: f32| {
                            ahead(foot, marker, own(tick))
                        };
                    let synced = (feet.is_some() && sample.sync).then_some(&feet_at as &dyn Fn(_, _, _) -> _);
                    let reads = Reads::cycle(clip, sample.sync, then, now);
                    visit(clip, (Some(layer * weight), feet), mask, at(then), at(now), reads, synced);
                }
            }
            Motion::Machine(_) => {}
        }
    }

    /// A leaf state's pose at `moment`, into `out`: the state, when it started and its blend's weights.
    /// At a reference moment each clip plays its first tick.
    #[allow(clippy::too_many_arguments, reason = "a state, its clock, its weights and the frame's buffers")]
    fn write_state(
        &self,
        graph: &GraphBinding,
        clips: &(impl ClipSource + ?Sized),
        pose: &CharacterPose,
        (state, started, blend): (u16, f64, &[f32; MAX_BLEND_SAMPLES]),
        moment: Moment,
        sampled: &mut [Transform],
        out: &mut Frame,
    ) -> bool {
        let rest = pose.rest();
        let at = |position: f32| if moment.reference { 0.0 } else { position };
        match &graph.states[usize::from(state)].motion {
            Motion::Clip { clip, looping, sync } => {
                let Some(clip) = graph.clip(clips, *clip) else {
                    out.joints.copy_from_slice(rest);
                    return true;
                };
                let elapsed = moment.ticks - started;
                let position = if sync.is_some() {
                    graph.synced_position(clip, *sync, moment.phase.rem_euclid(1.0))
                } else if *looping {
                    looped_position(clip, elapsed)
                } else {
                    clip_position(clip, elapsed) as f32
                };
                let position = at(position);
                sample::sample(clip, position, rest, &mut out.joints);
                overlay_weights(clip, position, &mut out.weights);
                false
            }
            Motion::Takeoff(shots) | Motion::Touchdown(shots) => {
                let mut missing = false;
                let mut sum = 0.0;
                let elapsed = moment.ticks - started;
                let rest_weights = pose.rest_weights();
                out.weights.copy_from_slice(rest_weights);
                for (clip, weight, sample_time) in self.shots(*shots, graph, clips, elapsed) {
                    let Some(clip) = clip else {
                        missing = true;
                        continue;
                    };
                    let position = at(clip_position(clip, sample_time) as f32);
                    if sum == 0.0 {
                        sample::sample(clip, position, rest, &mut out.joints);
                    } else {
                        sample::sample(clip, position, rest, sampled);
                        blend_with_math(&mut out.joints, sampled, weight / (sum + weight), None, self.math);
                    }
                    for track in clip.weights.iter() {
                        let target = usize::from(track.target.to_native());
                        if let Some(out) = out.weights.get_mut(target) {
                            *out += weight * (clip.weight(track, position) - rest_weights[target]);
                        }
                    }
                    sum += weight;
                }
                if sum == 0.0 {
                    out.joints.copy_from_slice(rest);
                } else if missing {
                    for (out, &rest) in out.weights.iter_mut().zip(rest_weights) {
                        *out = rest + (*out - rest) / sum;
                    }
                }
                missing
            }
            Motion::Blend(space) => {
                let mut missing = false;
                let mut sum = 0.0;
                let mut heaviest = (0.0, None);
                for (sample, &weight) in space.samples.iter().zip(blend) {
                    if weight <= 0.0 {
                        continue;
                    }
                    let Some(clip) = graph.clip(clips, sample.clip) else {
                        missing = true;
                        continue;
                    };
                    let position = if sample.sync {
                        graph.synced_position(
                            clip,
                            space.group,
                            (moment.phase + sample.phase).rem_euclid(1.0),
                        )
                    } else {
                        looped_position(clip, moment.ticks)
                    };
                    let position = at(position);
                    if sum == 0.0 {
                        sample::sample(clip, position, rest, &mut out.joints);
                    } else {
                        sample::sample(clip, position, rest, sampled);
                        blend_with_math(&mut out.joints, sampled, weight / (sum + weight), None, self.math);
                    }
                    sum += weight;
                    if weight > heaviest.0 {
                        heaviest = (weight, Some((clip, position)));
                    }
                }
                if sum == 0.0 {
                    out.joints.copy_from_slice(rest);
                }
                if let (_, Some((clip, position))) = heaviest {
                    overlay_weights(clip, position, &mut out.weights);
                }
                missing
            }
            // Entering a machine enters its start, so no leaf plays one.
            Motion::Machine(_) => {
                out.joints.copy_from_slice(rest);
                false
            }
        }
    }
}

/// A 1D blend's weights at `value`: its two neighbours, linear between them, or the end sample past
/// either end. `samples` go by increasing place.
fn line_weights(samples: &[Sample], value: f32, weights: &mut [f32; MAX_BLEND_SAMPLES]) {
    weights.fill(0.0);
    let Some(last) = samples.len().checked_sub(1) else { return };
    let above = samples.partition_point(|sample| sample.at.x() <= value);
    match above {
        0 => weights[0] = 1.0,
        above if above > last => weights[last] = 1.0,
        above => {
            let (low, high) = (samples[above - 1].at.x(), samples[above].at.x());
            let t = ((value - low) / (high - low)).clamp(0.0, 1.0);
            weights[above - 1] = 1.0 - t;
            weights[above] = t;
        }
    }
}

/// Whether a cooked marker is `wanted`.
fn is_marker(
    marker: &sapphire_pose_formats::clip::ArchivedMarker,
    wanted: sapphire_pose_formats::clip::Marker,
) -> bool {
    use sapphire_pose_formats::clip::{ArchivedMarker, Marker};
    matches!((marker, wanted), (ArchivedMarker::Down, Marker::Down) | (ArchivedMarker::Up, Marker::Up))
}

/// In place of a clip's window, how far ahead a foot's marker at a tick of the clip lies, placed by the clips
/// stepping together: a synced blend's in cycles, a landing's in clip lengths.
type FeetAt<'a> = Option<&'a dyn Fn(HumanBone, sapphire_pose_formats::clip::Marker, f32) -> f32>;

/// A foot track's markers as footsteps read them (M6 A6), at their ticks: its own, and for a looping clip whose
/// foot starts planted and whose last marker is `Up`, a `Down` at tick 0. That foot lands at the loop's seam,
/// which the cook leaves unmarked (its markers start at tick 1), as her gaits' left heels do. Read here, so no
/// cook or fingerprint moves.
pub fn foot_markers(
    track: &sapphire_pose_formats::clip::ArchivedContactTrack,
    looping: bool,
) -> impl Iterator<Item = (f32, sapphire_pose_formats::clip::Marker)> + '_ {
    read_markers(track, Reads::of(looping))
}

/// How a clip's foot markers read (M6 A6): a looping clip's with the `Down` at its seam, a landing's with the
/// touchdown of a foot that starts planted, which the cook leaves unmarked (M6 A6's third review).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Reads {
    Loop,
    FullLoop,
    Once,
    Landing,
}

impl Reads {
    fn of(looping: bool) -> Self {
        if looping { Self::Loop } else { Self::Once }
    }

    fn cycle(clip: &ArchivedClip, synced: bool, then: Moment, now: Moment) -> Self {
        let length = clip_ticks(clip);
        let complete = if synced { now.phase - then.phase >= 1.0 } else { now.ticks - then.ticks >= length };
        if length > 0.0 && complete { Self::FullLoop } else { Self::Loop }
    }

    fn loops(self) -> bool {
        matches!(self, Self::Loop | Self::FullLoop)
    }
}

/// Which layer op, state and start a place was judged in; [`NOWHERE`] before any.
type PlacedIn = (usize, u16, u64);
const NOWHERE: PlacedIn = (usize::MAX, u16::MAX, 0);

/// A foot track's markers as `reads` reads them: its own, a looping one's `Down` at its seam ([`foot_markers`]),
/// and a landing's `Down` at tick 0 for a foot that starts planted, its touchdown.
fn read_markers(
    track: &sapphire_pose_formats::clip::ArchivedContactTrack,
    reads: Reads,
) -> impl Iterator<Item = (f32, sapphire_pose_formats::clip::Marker)> + '_ {
    use sapphire_pose_formats::clip::Marker;
    let kind = |marker: &sapphire_pose_formats::clip::ArchivedMarker| {
        if is_marker(marker, Marker::Down) { Marker::Down } else { Marker::Up }
    };
    let start = match reads {
        Reads::Loop | Reads::FullLoop => {
            track.planted && track.markers.last().is_some_and(|last| kind(&last.marker) == Marker::Up)
        }
        Reads::Landing => track.planted,
        Reads::Once => false,
    };
    start.then_some((0.0, Marker::Down)).into_iter().chain(
        track.markers.iter().map(move |found| (f32::from(found.tick.to_native()), kind(&found.marker))),
    )
}

/// Whether a placed marker that lay `before` ahead and lies `now` ahead was passed: ahead or level, then behind,
/// and in a loop by less than half a cycle (not the far side of the loop coming round). A landing's place doesn't
/// wrap, so any frame that crosses it passes it. `NaN` before, none.
fn passed_place(before: f32, now: f32, looping: bool) -> bool {
    before >= 0.0 && now < 0.0 && (!looping || before - now < 0.5)
}

/// Where a place lay last frame, as `here` judges it: `before` if it was judged `here` too; level, so a place
/// already behind fires, if it was judged in the state the base just left (`handed`), still ahead there at its
/// exit and behind there by the frame's end (`beyond`, M6 A6's fifth review), as the plant then happens at the
/// hand-over; none (`NaN`) otherwise, a place judged elsewhere, or one the state left wouldn't have reached this
/// frame, saying nothing.
fn place_before(
    before: f32,
    was: PlacedIn,
    here: PlacedIn,
    (handed, beyond): (Option<PlacedIn>, f32),
) -> f32 {
    if was == here {
        before
    } else if handed == Some(was) && before >= 0.0 && beyond < 0.0 {
        0.0
    } else {
        f32::NAN
    }
}

/// `value` into [-0.5, 0.5) cycles.
fn wrap_half(value: f32) -> f32 {
    (value + 0.5).rem_euclid(1.0) - 0.5
}

/// Of `clips` with their weights, the heaviest that has any foot's marker (the first of equals), and the share
/// those with markers hold together.
fn heaviest_stepping<'a>(
    clips: impl Iterator<Item = (Option<&'a ArchivedClip>, f32)>,
    reads: Reads,
) -> (Option<usize>, f32) {
    let steps =
        |clip: &ArchivedClip| clip.contacts.iter().any(|track| read_markers(track, reads).next().is_some());
    let (mut heaviest, mut share) = (None::<(usize, f32)>, 0.0);
    for (index, (clip, weight)) in clips.enumerate() {
        if weight <= 0.0 || !clip.is_some_and(steps) {
            continue;
        }
        share += weight;
        if heaviest.is_none_or(|(_, most)| weight > most) {
            heaviest = Some((index, weight));
        }
    }
    (heaviest.map(|(index, _)| index), share)
}

/// The ticks of `clip`'s markers of `marker` on `foot`, as `reads` reads them.
fn marker_ticks(
    clip: &ArchivedClip,
    foot: HumanBone,
    marker: sapphire_pose_formats::clip::Marker,
    reads: Reads,
) -> impl Iterator<Item = f32> + '_ {
    clip.contacts
        .iter()
        .filter(move |track| track.foot == foot)
        .flat_map(move |track| read_markers(track, reads))
        .filter(move |&(_, kind)| kind == marker)
        .map(|(tick, _)| tick)
}

/// The tick of `clip`'s `nth` marker of `marker` on `foot` in tick order, as `reads` reads them: a landing's
/// shots pair their plants of a foot by order.
fn nth_marker(
    clip: &ArchivedClip,
    foot: HumanBone,
    marker: sapphire_pose_formats::clip::Marker,
    reads: Reads,
    nth: usize,
) -> Option<f32> {
    marker_ticks(clip, foot, marker, reads)
        .find(|&tick| marker_ticks(clip, foot, marker, reads).filter(|&other| other < tick).count() == nth)
}

/// Of `clip`'s markers of `marker` on `foot`, as far ahead as `ahead` puts each, the one nearest `base`.
fn nearest_marker(
    clip: &ArchivedClip,
    foot: HumanBone,
    marker: sapphire_pose_formats::clip::Marker,
    reads: Reads,
    ahead: impl Fn(f32) -> f32,
    base: f32,
) -> Option<f32> {
    let off = |value: f32| if reads.loops() { wrap_half(value - base) } else { value - base };
    clip.contacts
        .iter()
        .filter(|track| track.foot == foot)
        .flat_map(|track| read_markers(track, reads))
        .filter(|&(_, kind)| kind == marker)
        .map(|(tick, _)| ahead(tick))
        .min_by(|a, b| off(*a).abs().total_cmp(&off(*b).abs()))
}

/// `base`, moved toward each of `placed` (a weight and how far ahead it puts the marker) by its share of their
/// weight: where they put the marker together.
fn blended(placed: impl Iterator<Item = (f32, f32)>, base: f32, looping: bool) -> f32 {
    let (mut moved, mut total) = (0.0_f32, 0.0_f32);
    for (weight, ahead) in placed {
        moved += weight * if looping { wrap_half(ahead - base) } else { ahead - base };
        total += weight;
    }
    let place = if total > 0.0 { base + moved / total } else { base };
    if looping { wrap_half(place) } else { place }
}

/// Whether a tick lies in `[from, to)` of a clip's ticks, wrapping past `end` for a looping one.
fn crossed(tick: f32, from: f32, to: f32, looping: bool) -> bool {
    if to >= from { tick >= from && tick < to } else { looping && (tick >= from || tick < to) }
}

/// A reaction's weight `elapsed` ticks in: its own, faded out smoothly over its last `fade_out` ticks.
fn reaction_weight(layer: &Added, clip: &ArchivedClip, elapsed: f64) -> f32 {
    let left = clip_ticks(clip) - elapsed;
    let fade = if layer.fade_out > 0.0 { (left as f32 / layer.fade_out).clamp(0.0, 1.0) } else { 1.0 };
    layer.weight * fade * fade * (3.0 - 2.0 * fade)
}

/// `clip` at `position`, less its first tick, over `pose`.
#[allow(clippy::too_many_arguments, reason = "the buffers of one step of one frame")]
fn add_layer(
    graph: &GraphBinding,
    clip: &ArchivedClip,
    position: f32,
    layer: &Added,
    references: &mut LayerReferences,
    slot: usize,
    weight: f32,
    rest: &[Transform],
    sampled: &mut [Transform],
    delta: &mut [Transform],
    pose: &mut [Transform],
    math: PoseMath,
) {
    if weight <= 0.0 {
        return;
    }
    sample::sample(clip, position, rest, sampled);
    let reference = references.get(slot, graph.clips[usize::from(layer.clip)], clip, rest);
    make_delta_with_math(sampled, reference, delta, math);
    let mask = layer.mask.map(|mask| &graph.masks[usize::from(mask)]);
    add_with_math(pose, delta, weight, mask, math);
}

#[cfg(test)]
#[allow(clippy::disallowed_methods, reason = "a test measures the eyes' turn with std's trigonometry")]
mod eyes_tests;
#[cfg(test)]
mod fit_tests;
#[cfg(test)]
mod hits_tests;
#[cfg(test)]
#[allow(clippy::disallowed_methods, reason = "reference fixtures also exercise the legacy math policy")]
mod tests;
#[cfg(test)]
mod v2_tests;

#[cfg(test)]
mod placed_tests {
    use super::{NOWHERE, crossed, passed_place, place_before, wrap_half};

    /// A landing's place doesn't wrap (M6 A6's third review): a long frame that crosses it passes it, though a
    /// loop's would be the far side coming round.
    #[test]
    fn a_landings_place_is_passed_by_any_frame_that_crosses_it() {
        assert!(passed_place(0.6, -0.1, false), "a landing's, crossed in one long frame");
        assert!(!passed_place(0.6, -0.1, true), "a loop's: the far side");
        assert!(passed_place(0.1, -0.05, true) && passed_place(0.0, -0.05, false));
        assert!(!passed_place(f32::NAN, -0.05, false) && !passed_place(-0.1, -0.2, false));
    }

    /// A place is judged against the last only where both were judged (M6 A6's fourth and fifth reviews): in the
    /// same layer op, state and start it is the last; in the state the base just left, still ahead at its exit and
    /// passed there by the frame's end, it is level, so the new state's place already behind fires once at the
    /// hand-over; anywhere else, behind, or not reached within the frame, it is none.
    #[test]
    fn a_place_judged_elsewhere_says_nothing() {
        let (here, left, other) = ((0, 3, 7), (0, 2, 5), (1, 3, 7));
        let handed = (Some(left), -0.05);
        assert_eq!(place_before(0.2, here, here, (None, f32::NAN)), 0.2, "the same op, state and start");
        assert_eq!(place_before(0.02, left, here, handed), 0.0, "ahead in the state left, passed by now");
        assert!(place_before(0.5, left, here, (Some(left), 0.4)).is_nan(), "not reached in the state left");
        assert!(place_before(0.5, left, here, (Some(left), f32::NAN)).is_nan(), "not followed to the end");
        assert!(place_before(-0.1, left, here, handed).is_nan(), "already behind in the state left");
        assert!(place_before(0.2, other, here, handed).is_nan(), "another layer op's");
        assert!(
            place_before(0.2, left, here, (None, -0.05)).is_nan(),
            "no state handed over: a replaced graph's"
        );
        assert!(place_before(0.2, NOWHERE, here, (None, f32::NAN)).is_nan(), "none judged yet");
    }

    /// A placed foot's marker fires once each time the clock passes it (M6 A6's second review), however the
    /// weights move the place: drifting ±0.002 a frame, or ±0.01, against the phase's 0.02, over 5,000 frames.
    /// Round 1's rule, now's place against the window the clock moved over, counts wrong wherever it moves.
    #[test]
    fn a_moving_place_fires_once_each_time_the_clock_passes_it() {
        let (rate, frames) = (0.02_f64, 5000);
        for drift in [0.0_f64, 0.002, -0.002, 0.01, -0.01] {
            let (mut phase, mut place, mut before) = (0.0_f32, 0.37_f32, f32::NAN);
            let (mut fired, mut windowed) = (0, 0);
            for _ in 0..frames {
                let then = phase;
                phase = (phase + rate as f32).rem_euclid(1.0);
                place = (place + drift as f32).rem_euclid(1.0);
                let ahead = wrap_half(place - phase);
                fired += usize::from(passed_place(before, ahead, true));
                before = ahead;
                windowed += usize::from(crossed(place, then, phase, true));
            }
            // The clock gains on the place by `rate - drift` a frame, from 0.37 behind it.
            let gained = -0.37 + f64::from(frames) * (rate - drift);
            let passes = (gained.floor() - (-0.37_f64).floor()) as usize;
            assert_eq!(fired, passes, "drifting {drift} a frame");
            if drift != 0.0 {
                assert_ne!(windowed, passes, "round 1's rule, drifting {drift} a frame");
            }
        }
    }
}
