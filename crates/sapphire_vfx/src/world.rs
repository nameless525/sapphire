//! [`VfxWorld`]: the effects playing, each on its owner's clock, and the frame they resolve to.

pub(crate) mod strip;

use std::f32::consts::TAU;

use glam::{Quat, Vec2, Vec3};
use sapphire_look::vfx::stateless::particles_hash;
use sapphire_look::{
    StatelessEmitter, StatelessInstance, VfxBend, VfxBound, VfxFrame, VfxMesh, VfxMeshParticle,
    VfxPointLight, VfxRibbonPoint, VfxSheet, VfxSprite, VfxSpriteBend, VfxStatelessEmitter, VfxStats,
    drawing_time,
};
use sapphire_serialize::AssetId;

use crate::budget::{VfxBudget, VfxLevel};
use crate::decal::DecalLayerDesc;
use crate::document::{
    Effect, EffectId, EffectLibrary, EmitterDesc, Facing, Light, MAX_EMITTERS, MAX_TRAIL_SAMPLES, MeshAlign,
    Render, Source, Spawn, TrailDesc,
};
use crate::events::{
    EventTrigger, Fires, Links, ParticleEvent, Pending, Queue, child_key, event_base, event_stream,
    most_alive, root_key,
};
use crate::forces::{Force, Here, Meeting, Resolved, noise_offset};
use crate::mesh::{Bend, Distortion, MAX_BEND, MeshLayerDesc};
use crate::rng::{Rng, mix};
use crate::trail::{Segment, TrailSample};
use crate::wind::WindSample;

/// What sets the marks' random streams apart from every other effect's, from the same seed.
const MARK_SEED: u64 = 0x6D61_726B_7321;

/// What sets keyed effects' random streams ([`VfxWorld::spawn_keyed`], M6 S1e) apart from the spawned and the marks'.
const KEYED_SEED: u64 = 0x6B65_7965_6421;

/// The farthest an effect moves in one step and still fires a rate a meter along the way, in metres (M6 N2):
/// 180 m/s at 60 steps a second, past any dash or launch. A longer move is a jump, a teleport, a respawn or a
/// hop between zones, and it lays no line of particles across the gap.
const MAX_STEP_MOVE: f32 = 3.0;

/// The age in seconds past which an effect's is summed in 64 bits. In 32 a sixtieth of a second rounds the more the
/// longer it plays: a sixteenth too little after nine hours, and to nothing after six days. Below it a step loses at
/// most a part in 500, and an effect's look stays to the bit what a sum in 32 bits gives.
const LONG_AGE: f32 = 1024.0;

/// An emitter that isn't stateless, in [`VfxWorld`]'s map of each effect's emitters into its stateless table.
const NOT_STATELESS: u32 = u32::MAX;

/// The most owners [`VfxWorld::set_party`] keeps whole: a party of four, past any the reference games field.
pub const MAX_PARTY: usize = 4;

/// Every how many of its emitter's slots a thinned effect's stateless instances draw (M6 N10).
const THINNED_STRIDE: u32 = 2;

/// What sets a mesh particle's own stream apart from its key's events' (M6 N7), and its turn's numbers from both.
const MESH_STREAM: u64 = 0x6D65_7368_6573;
const MESH_TURN: u64 = 0x7475_6D62_6C65;

/// How fast a bending particle's shimmer rises through its quad, in repeats of the noise a second of its life (M6
/// N13): a heat haze's slow climb.
const SHIMMER_RISE: f32 = 0.6;

/// Whose clock an effect runs on: a plain key, an actor's stable ID in a game. Gameplay never reads
/// back through it (R3: effects read cues, never affect them).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct OwnerId(pub u64);

impl OwnerId {
    /// The world's own effects, which keep running through any character's hitstop.
    pub const WORLD: Self = Self(0);
}

/// This step's time per owner, in seconds of each owner's clock, as the caller read them (rule R2,
/// spec §4.5): 0 for an owner in hitstop, scaled for one in slow motion.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct OwnerSteps<'a> {
    /// The step of every owner not listed in [`Self::owners`], [`OwnerId::WORLD`] among them.
    pub world: f32,
    pub owners: &'a [(OwnerId, f32)],
}

impl OwnerSteps<'_> {
    /// `owner`'s step: never negative, 0 where it isn't finite.
    fn of(&self, owner: OwnerId) -> f32 {
        let step = self.owners.iter().find(|(id, _)| *id == owner).map_or(self.world, |(_, step)| *step);
        if step.is_finite() { step.max(0.0) } else { 0.0 }
    }
}

/// Where an effect plays, in the world: its emitters' sources and directions are relative to it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    pub position: Vec3,
    /// Relative to the world. At spawn or update, a non-unit turn is normalized, a zero or invalid one ignored.
    pub rotation: Quat,
    /// The point its beams reach for (M6 N6, [`BeamEnd::Target`](crate::BeamEnd::Target)), in the world, if its owner
    /// gives one: a cue's dispatcher gives the blow's other end. An effect with none draws no such beam.
    pub target: Option<Vec3>,
}

impl Placement {
    fn normalized(mut self) -> Self {
        let turn = self.rotation;
        if !turn.is_normalized() {
            let scale = turn.to_array().into_iter().map(f32::abs).fold(0.0, f32::max);
            self.rotation = if turn.is_finite() && scale > 0.0 {
                sapphire_math::det::quat_normalize(Quat::from_array(
                    turn.to_array().map(|value| value / scale),
                ))
            } else {
                Quat::IDENTITY
            };
        }
        self
    }

    pub fn at(position: Vec3) -> Self {
        Self { position, rotation: Quat::IDENTITY, target: None }
    }

    /// At `position`, turned by `rotation`, with no target.
    pub fn turned(position: Vec3, rotation: Quat) -> Self {
        Self { position, rotation, target: None }
    }

    /// It, its beams reaching for `target` (M6 N6).
    #[must_use]
    pub fn with_target(self, target: Vec3) -> Self {
        Self { target: Some(target), ..self }
    }
}

impl Default for Placement {
    fn default() -> Self {
        Self::at(Vec3::ZERO)
    }
}

/// An effect playing. Handles to an effect that ended do nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct EffectHandle {
    slot: u16,
    generation: u32,
}

#[derive(Clone, Copy, Debug, Default)]
struct EmitterState {
    /// A burst has fired.
    fired: bool,
    /// Its live particles: a bending emitter with none left and none to fire releases its places while another
    /// emitter keeps playing.
    live: u32,
    /// Fractions of a particle a rate, or a rate a meter, has owed since its last one.
    owed: f32,
    /// Seconds to go before it starts, or before a repeat's next burst.
    delay_left: f32,
    /// A finite rate's seconds from activation, negative while waiting.
    elapsed: f64,
    /// The bursts a repeat has fired.
    bursts: u32,
    /// Where its noise starts in the noise's lattice (M6 N2), from a stream of its own.
    noise_offset: Vec3,
    /// The particles it has fired on its own: each one's key (M6 N3), counted, not drawn.
    born: u32,
    /// Parity of all requests, including drops, independent of random keys.
    odd: bool,
}

/// An effect's place in the world.
#[derive(Clone, Debug)]
struct Slot {
    live: bool,
    generation: u32,
    /// Its generation when its world last [started over](VfxWorld::start_over), else 0 (M6 N12): a stateless
    /// instance's seed counts the generations since, so a world started over seeds as a fresh one does.
    begun: u32,
    effect: u16,
    owner: OwnerId,
    placement: Placement,
    rng: Rng,
    /// Where its events' streams start (M6 N3): forked off `rng` as it spawned, never advanced.
    events: Rng,
    /// Seconds on the owner's clock since it spawned.
    age: f32,
    /// `age` as it's summed past [`LONG_AGE`].
    long_age: f64,
    /// This step's time on the owner's clock, which a frame reads back along ([`VfxWorld::write_frame`]).
    step: f32,
    /// No more emission or samples; it ends when what it holds has.
    stopped: bool,
    /// Its age when it was stopped, which a stateless emitter's last particle is counted from (M6 N9).
    stopped_at: f32,
    /// Live particles it spawned.
    particles: u32,
    /// Particles born to it so far, of every emitter, sub-emitters' too (M6 N6): each one's serial, which a ribbon
    /// joins its particles in the order of.
    births: u32,
    emitters: [EmitterState; MAX_EMITTERS],
    /// Its place in the trails, if its effect has one and there was room.
    trail: Option<u16>,
    /// Seconds on the owner's clock from its start to its actor's next strike, where its cue knew one
    /// ([`VfxWorld::set_strike`]): what a telegraph's decal lives until.
    strike: Option<f32>,
    /// The height of its owner's ground, which its particles' [`Ground`](crate::Ground) lies at: where it was
    /// placed, until [`VfxWorld::set_ground`] says.
    ground: f32,
    /// Where it emitted from on the last step that emitted, which a rate a meter measures from.
    emitted_from: Vec3,
    /// Whether this step is a noise's (one of every two, under `noise_on_alternate_steps`), and the time the
    /// steps it skipped owe it.
    noise_turn: bool,
    noise_owed: f32,
    /// Its bound's place among the last frame's [`VfxFrame::effects`] (M6 E1), which what it draws is owned by.
    drawn: u16,
    /// How much of its particles play by its distance from the eye (M6 N10): what its emitters fire and its
    /// particles draw from the next step and frame.
    level: VfxLevel,
    /// How many of its mesh particles the frame being written draws (M6 N7): counted, then all of them if it's
    /// admitted, or none.
    mesh_room: u32,
    /// Whether its mesh particles draw (M6 N7), decided once, at its first frame written while it isn't stopped.
    mesh_admission: MeshAdmission,
    /// What its particles would have drawn in the frame being written, had its level let them: a stopped effect's
    /// bound, which its distance is still measured by.
    unseen: VfxBound,
    /// Its last bound with anything in it, as corners about its placement: what its distance is measured from, so
    /// one that draws nothing for a while (a stopped one between particles) is measured where it last reached.
    reach: [Vec3; 2],
    /// Whether the cap on particles' bends holds its places (M6 N13, [`VfxWorld::admit_bends`]): its bending
    /// particles all draw while it does, and none while it doesn't.
    bends_admitted: bool,
    /// Its emitters whose lights the last frame kept (M6 N13), a bit each: they rank [`KEPT_LIGHT_MARGIN`] higher,
    /// so two near-tied lights at the cap don't swap with each small move of the eye.
    lights_kept: u8,
    /// The wind its particles' `Wind` forces carry them by in place of the world's, where its owner said
    /// ([`VfxWorld::set_air`], M6 G5): a falling leaf's, the air where it was loosed, in place of the world's one
    /// sample at the eye ([`VfxWorld::set_wind`]).
    air: Option<WindSample>,
    /// What its coloured layers are multiplied by ([`VfxWorld::set_tint`], M6 G5, N15): white unless said.
    tint: Vec3,
    /// Which of its emitters fire, a bit each by its place ([`VfxWorld::set_firing`], M6 N16): all unless said.
    firing: u8,
    /// What its stateless emitters seed from in place of its slot and generation ([`VfxWorld::set_key`], M6 N16).
    key: Option<u32>,
    /// Endless stateless emitters count from the world clock, including their stop (see
    /// [`VfxWorld::set_world_aged`]). Finite emitters still use the local clock.
    world_aged: bool,
    history_ended: bool,
    world_stop: f64,
    /// Its stateless emitters draw every second slot however near it is ([`VfxWorld::set_thinned`], M6 N16).
    thinned: bool,
    /// It plays thinned past its tier's stop line, never stopped ([`VfxWorld::keep_in_sight`], M6 H8b).
    in_sight: bool,
}

impl Slot {
    /// Delay is local even when a placement draws its endless particles on the world clock.
    fn never_draws(&self, emitter: &StatelessEmitter) -> bool {
        (self.stopped && self.stopped_at <= emitter.delay()) || (self.history_ended && emitter.is_endless())
    }

    /// Read both times on the same clock and wrap them together before testing the last live particle.
    fn stateless_age(&self, emitter: &StatelessEmitter, clock: f64, back: f32) -> (f32, Option<f32>) {
        if self.world_aged && emitter.is_endless() {
            emitter.wrapped_age(clock - f64::from(back), self.stopped.then_some(self.world_stop))
        } else {
            emitter
                .wrapped_age(f64::from(self.age - back), self.stopped.then_some(f64::from(self.stopped_at)))
        }
    }

    fn retire(&mut self, index: u16, rings: &mut [TrailRing], free_slots: &mut Vec<u16>, effects: &mut u32) {
        if let Some(trail) = self.trail {
            rings[usize::from(trail)].live = false;
        }
        self.live = false;
        self.generation = self.generation.wrapping_add(1);
        free_slots.push(index);
        *effects -= 1;
    }

    fn new() -> Self {
        Self {
            live: false,
            generation: 0,
            begun: 0,
            effect: 0,
            owner: OwnerId::WORLD,
            placement: Placement::default(),
            rng: Rng::new(0, 0),
            events: Rng::new(0, 0),
            age: 0.0,
            long_age: 0.0,
            step: 0.0,
            stopped: false,
            stopped_at: 0.0,
            particles: 0,
            births: 0,
            emitters: [EmitterState::default(); MAX_EMITTERS],
            trail: None,
            strike: None,
            ground: 0.0,
            emitted_from: Vec3::ZERO,
            noise_turn: false,
            noise_owed: 0.0,
            drawn: 0,
            air: None,
            tint: Vec3::ONE,
            firing: u8::MAX,
            key: None,
            world_aged: false,
            history_ended: false,
            world_stop: 0.0,
            thinned: false,
            in_sight: false,
            level: VfxLevel::Whole,
            mesh_room: 0,
            mesh_admission: MeshAdmission::Waiting,
            unseen: VfxBound::EMPTY,
            reach: [Vec3::ZERO; 2],
            bends_admitted: false,
            lights_kept: 0,
        }
    }
}

/// Whether an effect's mesh particles draw (M6 N7, [`VfxBudget::max_mesh_particles`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MeshAdmission {
    /// Not yet drawn: started since the last frame, or stopped (M6 N10) since it started.
    Waiting,
    /// All of them, for its life, holding the most its mesh emitters keep alive of the cap.
    Admitted(u32),
    /// None, for its life: the cap had no room for its most at its first frame.
    Refused,
}

/// A trail's samples: a ring in the world's pool, [`MAX_TRAIL_SAMPLES`] long per trail, of which
/// its document uses `capacity`.
#[derive(Clone, Copy, Debug, Default)]
struct TrailRing {
    live: bool,
    /// The oldest sample's place in the ring.
    oldest: u16,
    len: u16,
    capacity: u16,
    /// The part admitted this frame, before blades are written in slot order.
    draw: Option<BladeSpan>,
}

#[derive(Clone, Copy, Debug)]
struct BladeSpan {
    reached: usize,
    head: Option<f32>,
    lost: usize,
}

/// A particle, in the world from birth: its effect moves on without it.
#[derive(Clone, Copy, Debug)]
struct Particle {
    position: Vec3,
    velocity: Vec3,
    age: f32,
    lifetime: f32,
    /// Its effect's age when it was born (M6 N5): what a stepped emitter's drawings are counted from, so each holds
    /// the same age to the bit across the frames it's shown.
    born: f32,
    rotation: f32,
    spin: f32,
    size: f32,
    /// Cached from its emitter: the update reads these for every particle.
    gravity: f32,
    drag: f32,
    slot: u16,
    emitter: u8,
    /// Whether its emitter has forces or a ground (M6 N2), which a step has resolved for it.
    forced: bool,
    /// Whether it has met its ground yet, which a collision event fires on the first time (M6 N3).
    landed: bool,
    /// What its emitter's events fire on (M6 N3), and its key: what its events' streams are drawn from, made
    /// from its emitter's place and count or its parent's, so it's the same whichever order a step meets it in.
    fires: Fires,
    key: u64,
    /// Its place among its effect's births (M6 N6, `Slot::births`): what a ribbon joins its particles in the order of,
    /// whatever order a step meets them in.
    serial: u32,
}

/// The simulation (spec §5.16): effects spawned on owners, stepped by owners' clocks, resolved into
/// a [`VfxFrame`] for the renderer. See the crate docs.
///
/// Everything is sized from the [`VfxBudget`] when it's made: past a cap it counts what it dropped
/// and keeps drawing, and nothing allocates per frame once a frame's vectors have grown.
#[derive(Clone, Debug)]
pub struct VfxWorld {
    library: EffectLibrary,
    budget: VfxBudget,
    seed: u64,
    /// Effects spawned so far, but marks: each one's random stream.
    spawned: u64,
    /// Marks spawned so far (M4 A5, [`Effect::mark`]): their streams, apart from the others'.
    marks: u64,
    slots: Vec<Slot>,
    /// The generation its slots started at: 0, or past every one a handle was given before the last
    /// [`Self::set_budget`], so none of those names an effect started since (M6 N9). A slot a budget's change kept
    /// goes on from its own, the last its place was given.
    first_generation: u32,
    /// Slots not in use, the next last. With those in use, as many as the budget's effects, which `slots` may be
    /// longer than where a smaller budget kept an effect past its end.
    free_slots: Vec<u16>,
    /// Slots in use, in the order their effects started: what a cap keeps of equal priority, whichever slot an
    /// effect took ([`write_capped`]).
    by_age: Vec<u16>,
    particles: Vec<Particle>,
    /// Each playing emitter's forces as this step applies them (M6 N2), [`MAX_EMITTERS`] a slot: written for
    /// the emitters that have them, read by their particles.
    resolved: Vec<Resolved>,
    /// The wind this step's `Wind` forces carry particles by.
    wind: WindSample,
    /// Each effect's events resolved (M6 N3), by its place in the library.
    links: Vec<Links>,
    /// This step's events, at most the budget's, and the counts of those fired and dropped.
    queue: Queue,
    /// The painted sheets its library's atlas holds (M6 N4b, [`Self::set_sheets`]), and each emitter's, by the
    /// effect's place and the emitter's.
    sheets: Vec<(AssetId, VfxSheet)>,
    emitter_sheets: Vec<[Option<VfxSheet>; MAX_EMITTERS]>,
    /// Its library's stateless emitters resolved (M6 N8b), once a library, and each effect's emitters' places
    /// among them, by the effect's place and the emitter's.
    stateless: Vec<StatelessEmitter>,
    stateless_of: Vec<[u32; MAX_EMITTERS]>,
    /// Where each of [`Self::stateless`] went in the frame being written, valid where its mark is the write's: so
    /// a frame holds each emitter once, with nothing to clear between frames.
    stateless_written: Vec<(u32, u32)>,
    stateless_mark: u32,
    /// The centre wrapping stateless emitters' boxes follow (M6 N8b, [`Self::set_wrap_center`]).
    wrap_center: Vec3,
    /// Seconds of [`OwnerId::WORLD`]'s clock this world has stepped, as `f64` so it never runs out of precision: what
    /// a [world-aged](Self::set_world_aged) effect's endless stateless emitters age by (M6 N16). A budget's change
    /// keeps it, so what re-lays then draws as it did; [`Self::start_over`] sets it back to 0.
    world_clock: f64,
    rings: Vec<TrailRing>,
    samples: Vec<TrailSample>,
    effects: u32,
    dropped_particles: u64,
    dropped_ribbon_points: u64,
    dropped_effects: u64,
    dropped_trails: u64,
    dropped_meshes: u64,
    dropped_decals: u64,
    dropped_distortions: u64,
    dropped_stateless: u64,
    dropped_mesh_particles: u64,
    /// The frame being written's mesh particles (M6 N7), each with its effect's place and its own in the pool, put in
    /// the order their effects started before the frame takes them. Its capacity is the budget's cap's.
    mesh_writes: Vec<(u16, u32, VfxMeshParticle)>,
    dropped_sprite_bends: u64,
    /// The stateless instances the last frame written held (M6 N10), which [`Self::stats`] reports.
    last_stateless: u32,
    /// The mesh particles and ribbon points (trails' and strips') the last frame written drew (M6 N11), which
    /// [`Self::stats`] reports, so a load laid each step can hold to a line under their caps.
    last_mesh_particles: u32,
    last_ribbon_points: u32,
    /// Where the eye is, which its levels by distance measure from (M6 N10, [`Self::set_eye`]): none plays every
    /// effect whole.
    eye: Option<Vec3>,
    /// The owners whose effects always play whole (M6 N10, [`Self::set_party`]), the first `party_len`.
    party: [OwnerId; MAX_PARTY],
    party_len: usize,
    /// The events fired before the last frame written: what a frame's events are counted from.
    events_written: u64,
    /// Each effect's emitters that draw as strips (M6 N6), a bit an emitter by its place, by the effect's place; and
    /// whether any does, so a library without them passes over none of it.
    strips: Vec<u8>,
    has_strips: bool,
    /// Each effect's emitters that draw as meshes (M6 N7), as [`Self::strips`]; and whether any does.
    meshes: Vec<u8>,
    /// The most each effect's mesh emitters keep alive at once (M6 N7, `events::most_alive`): what admitting it
    /// holds of the cap.
    mesh_bounds: Vec<[u32; MAX_EMITTERS]>,
    has_meshes: bool,
    /// The strips' particles in the frame being written, sorted into their strips (M6 N6): as many as the particles'
    /// pool holds, so a frame allocates nothing.
    strip_order: Vec<StripEntry>,
    /// Each effect's emitters that cast a light (M6 N13), a bit an emitter by its place, by the effect's place; and
    /// whether any does, so a library without them passes over none of its particles for them.
    lit: Vec<u8>,
    has_lights: bool,
    /// Each effect's places under the cap on particles' bends (M6 N13): its bending emitters' most particles alive at
    /// once, summed, which it holds whole while it plays ([`Self::admit_bends`]); and whether any effect has one.
    bend_places: Vec<u64>,
    has_bends: bool,
    /// The frame being written's lights (M6 N13): each slot's emitters' particles summed, [`MAX_EMITTERS`] a slot,
    /// and the lights they cast before the cap, at most one an emitter a slot. Sized with the slots, so a frame
    /// allocates nothing.
    light_sums: Vec<LightSum>,
    light_candidates: Vec<LightCandidate>,
    /// The last frame written's lights and those its cap refused (M6 N13), which [`Self::stats`] reports.
    last_lights: u32,
    last_refused_lights: u32,
}

/// An emitter's live particles summed as a frame sees them (M6 N13): where its light stands and how far through
/// their lives they are.
#[derive(Clone, Copy, Debug, Default)]
struct LightSum {
    position: Vec3,
    life: f32,
    count: u32,
}

/// A light an emitter would cast this frame (M6 N13), before the cap: how much it would show at the eye, and its
/// place among the frame's candidates, which ties keep.
#[derive(Clone, Copy, Debug)]
struct LightCandidate {
    light: VfxPointLight,
    weight: f32,
    order: u32,
    /// Its slot and emitter's place, whose bit in [`Slot::lights_kept`] it sets if kept.
    slot: u16,
    place: u8,
}

/// How much higher a light the last frame kept ranks against the others for the cap's places (M6 N13): a newcomer
/// takes its place only by being this much brighter at the eye, so near-ties hold still.
const KEPT_LIGHT_MARGIN: f32 = 1.25;

/// A particle of a strip (M6 N6), by what sorts it into its strip and its place there: its effect's bound's place in
/// the frame (so the strips go in the order their effects started), its emitter's place and how many of its effect's
/// births came after it, most first (counted from its serial by wrapping, so the order holds past 2^32 births while
/// fewer are alive), then its place among the particles.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct StripEntry {
    /// Its effect's squared distance from where the frame is seen from, as ordered bits: the nearest first.
    near: u32,
    drawn: u16,
    emitter: u8,
    /// `u32::MAX` less the births since its own: the oldest first.
    younger: u32,
    index: u32,
}

impl VfxWorld {
    /// A world playing `library`'s effects within `budget`, its random numbers from `seed`: two
    /// worlds given the same seed and the same calls resolve the same frames.
    pub fn new(library: EffectLibrary, budget: VfxBudget, seed: u64) -> Self {
        let budget = budget.for_world();
        let effects = budget.max_effects.min(u32::from(u16::MAX)) as u16;
        let trails = budget.max_trails.min(u32::from(u16::MAX)) as usize;
        let (stateless, stateless_of) = stateless_of(&library);
        let strips = strips_of(&library);
        let meshes = meshes_of(&library);
        let lit = lit_of(&library);
        let bend_places = bend_places_of(&library);
        let emitters = usize::from(effects) * MAX_EMITTERS;
        Self {
            has_strips: strips.iter().any(|&bits| bits != 0),
            has_lights: lit.iter().any(|&bits| bits != 0),
            lit,
            has_bends: bend_places.iter().any(|&places| places != 0),
            bend_places,
            light_sums: vec![LightSum::default(); emitters],
            light_candidates: Vec::with_capacity(emitters),
            last_lights: 0,
            last_refused_lights: 0,
            strips,
            has_meshes: meshes.iter().any(|&bits| bits != 0),
            meshes,
            mesh_bounds: mesh_bounds_of(&library),
            strip_order: Vec::with_capacity(budget.max_particles as usize),
            links: links_of(&library),
            stateless_written: vec![(0, 0); stateless.len()],
            stateless,
            stateless_of,
            stateless_mark: 0,
            wrap_center: Vec3::ZERO,
            world_clock: 0.0,
            queue: Queue::new(budget.max_events),
            sheets: Vec::new(),
            emitter_sheets: Vec::new(),
            library,
            budget,
            seed,
            spawned: 0,
            marks: 0,
            slots: vec![Slot::new(); usize::from(effects)],
            first_generation: 0,
            free_slots: (0..effects).rev().collect(),
            by_age: Vec::with_capacity(usize::from(effects)),
            particles: Vec::with_capacity(budget.max_particles as usize),
            resolved: vec![Resolved::NONE; usize::from(effects) * MAX_EMITTERS],
            wind: WindSample::CALM,
            rings: vec![TrailRing::default(); trails],
            samples: vec![TrailSample::default(); trails * MAX_TRAIL_SAMPLES],
            effects: 0,
            dropped_particles: 0,
            dropped_ribbon_points: 0,
            dropped_effects: 0,
            dropped_trails: 0,
            dropped_meshes: 0,
            dropped_decals: 0,
            dropped_distortions: 0,
            dropped_stateless: 0,
            dropped_mesh_particles: 0,
            mesh_writes: Vec::with_capacity(budget.max_mesh_particles as usize),
            dropped_sprite_bends: 0,
            last_stateless: 0,
            last_mesh_particles: 0,
            last_ribbon_points: 0,
            eye: None,
            party: [OwnerId::WORLD; MAX_PARTY],
            party_len: 0,
            events_written: 0,
        }
    }

    pub fn library(&self) -> &EffectLibrary {
        &self.library
    }

    pub fn budget(&self) -> VfxBudget {
        self.budget
    }

    /// Plays within `budget` from now on (a quality tier's change, M4 T3), resizing what it's sized by: the
    /// effects playing end, as with [`Self::clear`], but those of ground decals alone, and the seeded sequence and
    /// the world's clock go on. An effect of ground decals alone, a telegraph's, holds nothing the budget sizes and
    /// draws no random number, so it plays on under its own handle, the oldest first where the new budget has room
    /// for fewer: a foe's warning outlives a tier's change in mid-attack. The handles of those that ended stay
    /// invalid, as after [`Self::clear`]: the resized slots start past every generation a handle was given, whatever
    /// slots there were (M6 N9, where a placed effect's stale handle named another's effect). Allocates, so a game
    /// calls it at a pause or a wipe, never in a step. Nothing changes for the budget it has.
    pub fn set_budget(&mut self, budget: VfxBudget) {
        let budget = budget.for_world();
        if budget == self.budget {
            return;
        }
        let given = self.slots.iter().map(|slot| slot.generation).fold(self.first_generation, u32::max);
        let mut fresh = Self::new(self.library.clone(), budget, self.seed);
        fresh.first_generation = given.wrapping_add(1);
        for slot in &mut fresh.slots {
            slot.generation = fresh.first_generation;
        }
        fresh.keep_ground_decals(self);
        let (spawned, marks, wind, wrap_center) = (self.spawned, self.marks, self.wind, self.wrap_center);
        let world_clock = self.world_clock;
        let (eye, party, party_len) = (self.eye, self.party, self.party_len);
        let (sheets, emitter_sheets) =
            (std::mem::take(&mut self.sheets), std::mem::take(&mut self.emitter_sheets));
        *self = Self {
            spawned,
            marks,
            wind,
            wrap_center,
            world_clock,
            eye,
            party,
            party_len,
            sheets,
            emitter_sheets,
            ..fresh
        };
    }

    /// Takes over what `old`, a world of its library, plays of ground decals alone, for [`Self::set_budget`] on a
    /// world that plays nothing yet. Each keeps its slot's place and generation, so its handle: past the budget's
    /// slots there are more, and as many fewer to take, so no more play than its effects.
    fn keep_ground_decals(&mut self, old: &Self) {
        let cap = self.free_slots.len();
        for &index in &old.by_age {
            let slot = &old.slots[usize::from(index)];
            let alone =
                self.library.effect(EffectId(slot.effect)).is_some_and(Effect::is_ground_decals_alone);
            if alone && self.by_age.len() < cap {
                self.by_age.push(index);
            }
        }
        let places = self.by_age.iter().map(|&index| usize::from(index) + 1).fold(cap, usize::max);
        let unused = Slot { generation: self.first_generation, ..Slot::new() };
        self.slots.resize(places, unused);
        self.resolved.resize(places * MAX_EMITTERS, Resolved::NONE);
        self.light_sums.resize(places * MAX_EMITTERS, LightSum::default());
        for &index in &self.by_age {
            self.slots[usize::from(index)] = old.slots[usize::from(index)].clone();
        }
        let Self { slots, free_slots, by_age, .. } = self;
        free_slots.retain(|&index| !slots[usize::from(index)].live);
        // Those next to be taken are last.
        free_slots.drain(..free_slots.len() + by_age.len() - cap);
        self.effects = self.by_age.len() as u32;
    }

    /// Shows `sheets`, each a painted sheet's ID and where its library's effects atlas holds it (M6 N4b, what the
    /// renderer's `load_effect_atlas` gives), on the emitters that name them: their quads show the frame of the
    /// sheet each particle's age reaches ([`VfxSheet::frame`]) in place of their shapes. An emitter naming a sheet
    /// not listed shows its shape; none shows every shape, as when the atlas is let go. Allocates; nothing else
    /// moves, since a sheet changes what a quad shows and draws no random number.
    pub fn set_sheets(&mut self, sheets: &[(AssetId, VfxSheet)]) {
        self.sheets = sheets.to_vec();
        self.resolve_sheets();
    }

    /// Each emitter's sheet, from [`Self::sheets`].
    fn resolve_sheets(&mut self) {
        let sheets = &self.sheets;
        let of = |id: Option<AssetId>| {
            id.and_then(|id| sheets.iter().find(|(named, _)| *named == id).map(|&(_, sheet)| sheet))
        };
        self.emitter_sheets = if sheets.is_empty() {
            Vec::new()
        } else {
            self.library
                .effects()
                .iter()
                .map(|effect| {
                    std::array::from_fn(|place| of(effect.emitters.get(place).and_then(|e| e.sheet)))
                })
                .collect()
        };
    }

    /// Replaces the effects (a reload), ending every effect playing: their places in the library
    /// may have moved.
    pub fn set_library(&mut self, library: EffectLibrary) {
        self.clear();
        self.links = links_of(&library);
        self.strips = strips_of(&library);
        self.has_strips = self.strips.iter().any(|&bits| bits != 0);
        self.meshes = meshes_of(&library);
        self.has_meshes = self.meshes.iter().any(|&bits| bits != 0);
        self.mesh_bounds = mesh_bounds_of(&library);
        self.lit = lit_of(&library);
        self.has_lights = self.lit.iter().any(|&bits| bits != 0);
        self.bend_places = bend_places_of(&library);
        self.has_bends = self.bend_places.iter().any(|&places| places != 0);
        (self.stateless, self.stateless_of) = stateless_of(&library);
        self.stateless_written = vec![(0, 0); self.stateless.len()];
        self.library = library;
        self.resolve_sheets();
    }

    /// Ends every effect playing at once.
    pub fn clear(&mut self) {
        self.particles.clear();
        self.queue.clear();
        for ring in &mut self.rings {
            ring.live = false;
        }
        for (index, slot) in self.slots.iter_mut().enumerate() {
            if slot.live {
                slot.live = false;
                slot.generation = slot.generation.wrapping_add(1);
                self.free_slots.push(index as u16);
            }
        }
        self.by_age.clear();
        self.effects = 0;
        self.last_stateless = 0;
        self.last_lights = 0;
        self.last_refused_lights = 0;
        self.last_mesh_particles = 0;
        self.last_ribbon_points = 0;
    }

    /// Starts the seeded sequence over, as a fresh world with this library and budget would.
    /// Ends every effect and clears drop counters, preserving all pool capacities. Old handles
    /// stay invalid, including when their slots are reused. Allocates nothing.
    pub fn start_over(&mut self) {
        self.clear();
        // As many as the budget's effects, all free now.
        let effects = self.free_slots.len() as u16;
        self.free_slots.clear();
        self.free_slots.extend((0..effects).rev());
        for slot in &mut self.slots {
            slot.begun = slot.generation;
        }
        self.spawned = 0;
        self.marks = 0;
        self.world_clock = 0.0;
        self.dropped_particles = 0;
        self.dropped_ribbon_points = 0;
        self.dropped_effects = 0;
        self.dropped_trails = 0;
        self.dropped_meshes = 0;
        self.dropped_decals = 0;
        self.dropped_distortions = 0;
        self.dropped_stateless = 0;
        self.dropped_mesh_particles = 0;
        self.dropped_sprite_bends = 0;
        self.last_stateless = 0;
        self.last_mesh_particles = 0;
        self.last_ribbon_points = 0;
        self.queue.fired = 0;
        self.queue.dropped = 0;
        self.events_written = 0;
    }

    /// Starts `effect` at `placement` on `owner`'s clock. `None` if the library has no such effect
    /// or the budget's cap on effects is full, which is counted. An effect whose trail didn't fit
    /// spawns without it, also counted. A [mark](Effect::mark) takes its numbers from the marks'
    /// stream, so it moves no other effect's. An effect of ground decals alone (M5 L7), or of them and mesh layers
    /// that only bend the picture (M5 L6), or of stateless emitters (M6 N8a), takes no stream at all, as it uses no
    /// random numbers here: playing one moves no spark of any effect spawned after it. Its particles' events (M6 N3)
    /// draw from streams forked off its own, which it doesn't advance, one an event and a particle, so an event
    /// moves none of its other particles either.
    ///
    /// Allocates nothing.
    pub fn spawn(&mut self, effect: EffectId, owner: OwnerId, placement: Placement) -> Option<EffectHandle> {
        self.spawn_from(effect, owner, placement, None)
    }

    /// As [`Self::spawn`], its random numbers drawn from `key` and `play` alone (M6 S1e): its CPU emitters' from a
    /// stream of their own, and its stateless emitters seeded from `key` as [`Self::set_key`] seeds them. So it draws
    /// the same particles whatever the world spawned before it, and spawning it moves no other effect's stream: what
    /// a zone's placement needs, since the order and the step its cell streams in at follow the machine's reads.
    /// `play` tells a key's plays apart, a looped placement's loops say: its CPU emitters draw other particles each
    /// play, where its stateless ones, seeded from `key` alone, draw the same (M6 N16's world-aged loops).
    ///
    /// Allocates nothing.
    pub fn spawn_keyed(
        &mut self,
        effect: EffectId,
        owner: OwnerId,
        placement: Placement,
        key: u32,
        play: u32,
    ) -> Option<EffectHandle> {
        let stream = u64::from(play) << 32 | u64::from(key);
        let handle = self.spawn_from(effect, owner, placement, Some(stream))?;
        self.set_key(handle, key);
        Some(handle)
    }

    fn spawn_from(
        &mut self,
        effect: EffectId,
        owner: OwnerId,
        placement: Placement,
        key: Option<u64>,
    ) -> Option<EffectHandle> {
        let desc = self.library.effect(effect)?;
        let mark = desc.mark;
        if desc.emitters.iter().all(EmitterDesc::is_stateless)
            && desc.trail.is_none()
            // Older standalone color layers count as a spawn in the recorded random sequence.
            && (!desc.emitters.is_empty() || desc.meshes.iter().all(MeshLayerDesc::bends_only))
        {
            return self.start(effect, owner, placement);
        }
        let handle = self.start(effect, owner, placement)?;
        let stream = match key {
            Some(key) => Rng::new(self.seed ^ KEYED_SEED, key),
            None if mark => {
                self.marks += 1;
                Rng::new(self.seed ^ MARK_SEED, self.marks)
            }
            None => {
                self.spawned += 1;
                Rng::new(self.seed, self.spawned)
            }
        };
        // A noise's offset comes from its emitter's own stream, forked off this one, which it doesn't advance.
        let mut offsets = [Vec3::ZERO; MAX_EMITTERS];
        let emitters = self.library.effect(effect).map_or(&[][..], |desc| &desc.emitters[..]);
        for (place, emitter) in emitters.iter().enumerate().take(MAX_EMITTERS) {
            if !emitter.is_stateless() && emitter.forces.iter().any(Force::is_noise) {
                offsets[place] = noise_offset(&stream, place);
            }
        }
        if let Some(slot) = self.slot_mut(handle) {
            slot.rng = stream;
            slot.events = event_base(&stream);
            for (state, offset) in slot.emitters.iter_mut().zip(offsets) {
                state.noise_offset = offset;
            }
        }
        Some(handle)
    }

    /// As [`Self::spawn`], for an effect that's a trail and nothing else, which takes no random numbers: so
    /// it leaves those of the effects spawned after it as they'd be without it. One with emitters needs
    /// numbers of its own, and is spawned as ever.
    pub fn spawn_trail(
        &mut self,
        effect: EffectId,
        owner: OwnerId,
        placement: Placement,
    ) -> Option<EffectHandle> {
        if self.library.effect(effect)?.emitters.is_empty() {
            self.start(effect, owner, placement)
        } else {
            self.spawn(effect, owner, placement)
        }
    }

    /// Takes a slot, and a ring for a trail, for `effect`.
    fn start(&mut self, effect: EffectId, owner: OwnerId, placement: Placement) -> Option<EffectHandle> {
        // Its level from its first step (M6 N10): by where it's placed, until a frame has measured its bound.
        let first_level = self
            .leveled_eye(owner)
            .map_or(VfxLevel::Whole, |eye| self.budget.levels.first(eye.distance(placement.position)));
        let desc = self.library.effect(effect)?;
        let Some(index) = self.free_slots.pop() else {
            self.dropped_effects += 1;
            return None;
        };
        let trail = desc.trail.as_ref().and_then(|desc| {
            let ring = self.rings.iter().position(|ring| !ring.live);
            if ring.is_none() {
                self.dropped_trails += 1;
            }
            ring.map(|ring| {
                let capacity = desc.max_samples.min(MAX_TRAIL_SAMPLES as u32) as u16;
                self.rings[ring] = TrailRing { live: true, capacity, ..TrailRing::default() };
                ring as u16
            })
        });
        let slot = &mut self.slots[usize::from(index)];
        *slot = Slot {
            live: true,
            generation: slot.generation,
            begun: slot.begun,
            effect: effect.0,
            owner,
            placement: placement.normalized(),
            trail,
            ground: placement.position.y,
            emitted_from: placement.position,
            level: first_level,
            ..Slot::new()
        };
        for (state, emitter) in slot.emitters.iter_mut().zip(&desc.emitters) {
            state.delay_left = emitter.delay;
            state.elapsed = -f64::from(emitter.delay);
        }
        self.by_age.push(index);
        self.effects += 1;
        Some(EffectHandle { slot: index, generation: slot.generation })
    }

    /// Moves where `handle`'s effect emits from now on. Particles already born stay where they are. It replaces the
    /// placement whole, its beams' target too (M6 N6, [`Placement::target`]): a mover of an effect whose beams reach a
    /// target gives it again, or they draw none.
    pub fn set_placement(&mut self, handle: EffectHandle, placement: Placement) {
        if let Some(slot) = self.slot_mut(handle) {
            slot.placement = placement.normalized();
        }
    }

    /// Says when `handle`'s actor's next strike lands: `seconds` on its owner's clock from the effect's start,
    /// which a decal that lives `until_strike` lives until (M5 L7). A cue's dispatcher sets it as it plays a
    /// telegraph; nothing else reads it. Ignored unless it's finite and above 0.
    pub fn set_strike(&mut self, handle: EffectHandle, seconds: f32) {
        if let Some(slot) = self.slot_mut(handle) {
            slot.strike = (seconds.is_finite() && seconds > 0.0).then_some(seconds);
        }
    }

    /// Says where `handle`'s owner stands: the height of the level ground its particles' [`Ground`](crate::Ground)
    /// lies at (M6 N2), from the next step on. Until it's said, the ground is where the effect was placed, which
    /// suits dust at the feet and not sparks at a chest. Ignored unless it's finite.
    pub fn set_ground(&mut self, handle: EffectHandle, height: f32) {
        if let Some(slot) = self.slot_mut(handle)
            && height.is_finite()
        {
            slot.ground = height;
        }
    }

    /// The wind for the steps from now on, until it's set again: what particles with a `Wind` force are carried
    /// by (M6 N2). The caller fills it before each step, from the wind field once there's one (M6 Y1); calm until
    /// then. A sample that isn't finite is calm.
    pub fn set_wind(&mut self, wind: WindSample) {
        self.wind = wind.finite();
    }

    /// The wind `handle`'s particles with a `Wind` force are carried by from the next step, in place of the world's
    /// ([`Self::set_wind`]), until it's said again (M6 G5): what a play that asks for the air where it is sets each
    /// step, where every other takes the world's one sample (the stage's, at the eye). A sample that isn't finite is
    /// calm.
    pub fn set_air(&mut self, handle: EffectHandle, wind: WindSample) {
        if let Some(slot) = self.slot_mut(handle) {
            slot.air = Some(wind.finite());
        }
    }

    /// Multiplies the colours `handle`'s effect draws in by `tint` from the next frame: a falling leaf takes its tree's
    /// leaf colour so (M6 G5), and a blow its striker's element (M6 N15). It reaches every emitter's sprites, mesh
    /// particles and strips and every mesh layer, but one whose document says `tinted: false`, and a trail's glow.
    /// What it never reaches is a core, which stays as it's written: a strip's or a trail's bright line, an erosion's
    /// burning edge. Nor does it reach what isn't the effect's own light: its decals, the lights it casts, and
    /// stateless emitters, whose instances carry no colour. White, as until it's set, changes no bit. Ignored unless
    /// it's finite and none of it is below 0.
    pub fn set_tint(&mut self, handle: EffectHandle, tint: Vec3) {
        if let Some(slot) = self.slot_mut(handle)
            && tint.is_finite()
            && tint.cmpge(Vec3::ZERO).all()
        {
            slot.tint = tint;
        }
    }

    /// Has only those of `handle`'s CPU emitters fire from the next step that `emitters` has a bit for, by their place
    /// in its document (M6 N16): how a play is fewer particles on a small tier, as a falling leaf's play of three is
    /// one of them on Mobile-Low. The rest fire nothing, are done when they would be, and hold none of the cap on mesh
    /// particles ([`VfxBudget::max_mesh_particles`]) if they're told before the play's first frame; an emitter an event
    /// fires still does. All of them, as until it's set, changes no bit.
    pub fn set_firing(&mut self, handle: EffectHandle, emitters: u8) {
        if let Some(slot) = self.slot_mut(handle) {
            slot.firing = emitters;
        }
    }

    /// Seeds `handle`'s stateless emitters from `key` from the next frame, in place of the slot it took and the
    /// slot's generation (M6 N16): two plays of one key, the same age, draw the same particles in the same places,
    /// whatever else the world was playing when each began. Set it as the effect begins, since a new seed is new
    /// particles. Unset, as until then, changes no bit.
    pub fn set_key(&mut self, handle: EffectHandle, key: u32) {
        if let Some(slot) = self.slot_mut(handle) {
            slot.key = Some(key);
        }
    }

    /// Ages `handle`'s endless stateless emitters from the world's clock, the seconds [`OwnerId::WORLD`] has stepped
    /// since this world was made or [started over](Self::start_over), in place of the seconds since it began (M6 N16):
    /// a looped stateless effect begun a step later, or after another took a slot first, then draws as one begun
    /// earlier would at the same step, as a placement whose cell streams in a frame later does. Such an emitter is
    /// withheld until the effect's own age passes its delay, and its particles are born by the world's clock. A
    /// finite emitter counts its delay, births and end from the effect's start, as without it, so a looped
    /// placement's draws every loop from that loop's start (after M6 Z3's review). Set it with [`Self::set_key`], as
    /// the effect begins; unset, as until then, changes no bit.
    pub fn set_world_aged(&mut self, handle: EffectHandle) {
        if let Some(slot) = self.slot_mut(handle) {
            slot.world_aged = true;
        }
    }

    /// Has `handle`'s stateless emitters draw every second slot from the next frame, as a thinned effect's do, however
    /// near the eye it is (M6 N16): a ground mist's fewer sheets on the smallest tier, whose thin line alone leaves a
    /// near bank whole. Its level by distance still stops it.
    pub fn set_thinned(&mut self, handle: EffectHandle) {
        if let Some(slot) = self.slot_mut(handle) {
            slot.thinned = true;
        }
    }

    /// Keeps `handle`'s effect in sight however far the eye goes (M6 H8b): past its tier's stop line (N10's levels) it
    /// plays thinned, never stopped. For the few effects that mark a place from across a zone, a fall's mist, which
    /// the world's own effects keep so. Until its effect ends; a new one starts without it.
    pub fn keep_in_sight(&mut self, handle: EffectHandle) {
        if let Some(slot) = self.slot_mut(handle) {
            slot.in_sight = true;
            slot.level = slot.level.min(VfxLevel::Thinned);
        }
    }

    /// Where the frames from now on are seen from, until it's set again: the centre stateless emitters that wrap
    /// keep their particles about (M6 N8b), so ambient motes fill the box round the camera wherever it goes. The
    /// caller sets it before writing each frame; the origin until then. A centre that isn't finite is ignored.
    pub fn set_wrap_center(&mut self, center: Vec3) {
        if center.is_finite() {
            self.wrap_center = center;
        }
    }

    /// Where the eye is from now on, until it's set again: what each effect's level by distance is measured from
    /// (M6 N10, [`VfxBudget::levels`]), at each frame written from the nearest point of its bound, and as it starts
    /// from where it's placed. The caller sets it before writing each frame, the camera's eye; `None`, as until it's
    /// set, plays every effect whole, and an eye that isn't finite is `None`. Presentation only: a level changes
    /// what an effect's emitters fire and its particles draw, and no simulation reads either.
    pub fn set_eye(&mut self, eye: Option<Vec3>) {
        self.eye = eye.filter(|eye| eye.is_finite());
        if self.eye.is_none() {
            for slot in &mut self.slots {
                slot.level = VfxLevel::Whole;
            }
        }
    }

    /// The owners whose effects play whole however far they are from the eye (M6 N10): a fight's party, so the
    /// effects on its members' own clocks never thin. An effect on another's clock levels by its distance, a party
    /// member's hit on a far enemy's (`EffectOwner::Subject`) and the world's own among them. The first
    /// [`MAX_PARTY`] are kept; an empty list keeps none.
    pub fn set_party(&mut self, party: &[OwnerId]) {
        let kept = party.len().min(MAX_PARTY);
        if self.party[..self.party_len] == party[..kept] {
            return;
        }
        // An override may arrive between spawn and the first step, before the next distance pass.
        for &index in &self.by_age {
            let slot = &mut self.slots[usize::from(index)];
            if party[..kept].contains(&slot.owner) {
                slot.level = VfxLevel::Whole;
            }
        }
        self.party[..kept].copy_from_slice(&party[..kept]);
        self.party_len = kept;
    }

    /// The eye `owner`'s effects are leveled from: none where no eye is set or the owner is the party's.
    fn leveled_eye(&self, owner: OwnerId) -> Option<Vec3> {
        self.eye.filter(|_| !self.party[..self.party_len].contains(&owner))
    }

    /// Stops `handle`'s effect: no more emission or samples, and it ends when its particles and its
    /// trail have.
    pub fn stop(&mut self, handle: EffectHandle) {
        let clock = self.world_clock;
        if let Some(slot) = self.slot_mut(handle)
            && !slot.stopped
        {
            slot.stopped = true;
            slot.stopped_at = slot.age;
            slot.world_stop = clock;
        }
    }

    /// Starts `handle`'s effect emitting again after a [`Self::stop`], while what it put out still plays (after M6 Z3's
    /// review): it goes on as if never stopped, so a world-aged stateless one draws the motes one never stopped would,
    /// where a new play of its key would draw each of its live motes twice. Whether it did: not for an effect that has
    /// ended. Allocates nothing.
    pub fn resume(&mut self, handle: EffectHandle) -> bool {
        let Some(slot) = self.slot_mut(handle) else { return false };
        slot.stopped = false;
        slot.history_ended = false;
        true
    }

    /// A new play has taken over a stopped placement's endless stateless particles. Leave its finite
    /// layers to finish, dropping only the shared history.
    pub fn end_world_history(&mut self, handle: EffectHandle) {
        if let Some(slot) = self.slot_mut(handle)
            && slot.stopped
            && slot.world_aged
        {
            slot.history_ended = true;
        }
    }

    /// Ends `handle`'s effect now (M6 G5): it's stopped, its particles are gone from the next frame, and its slot is
    /// free at once, whatever its level, where [`Self::stop`] lets what it put out play out, and an
    /// effect too far to step never would. What lets go of a play it has no more use for, as a falling leaf left far
    /// behind. Allocates nothing.
    pub fn end(&mut self, handle: EffectHandle) {
        let Some(slot) = self.slot(handle) else { return };
        if slot.particles > 0 {
            self.particles.retain(|particle| particle.slot != handle.slot);
        }
        self.slots[usize::from(handle.slot)].retire(
            handle.slot,
            &mut self.rings,
            &mut self.free_slots,
            &mut self.effects,
        );
        self.by_age.retain(|&index| index != handle.slot);
    }

    /// Whether `handle`'s effect still plays.
    pub fn is_playing(&self, handle: EffectHandle) -> bool {
        self.slot(handle).is_some()
    }

    /// Whether another effect would find a place: one spawned with none is dropped, and counted
    /// (`VfxStats::dropped_effects`). What waits for room asks first, so it's counted once (M6 N9).
    #[must_use]
    pub fn has_room(&self) -> bool {
        !self.free_slots.is_empty()
    }

    /// Adds a sample of the two sockets to `handle`'s trail: `base` the blade's base, say, and `tip`
    /// its tip, `ago` seconds before now on the owner's clock. Call it at sub-tick rate, oldest
    /// first, for a smooth arc: after [`Self::advance`], with the sub-tick's sockets (from
    /// interpolated poses, once animation feeds them). Samples are smoothed by a centripetal
    /// Catmull-Rom spline through each socket's path (the `trail` module).
    ///
    /// Does nothing for an effect without a trail, a stopped one, sockets that aren't finite, a
    /// sample older than the newest it has, or sockets that haven't moved since it (a frozen owner
    /// repeating its pose): a trail that holds still adds no points.
    pub fn sample_trail(&mut self, handle: EffectHandle, base: Vec3, tip: Vec3, ago: f32) {
        /// Sockets closer than this to the last sample haven't moved: 1 mm squared.
        const MIN_MOVE: f32 = 1e-6;
        let Some(slot) = self.slot(handle) else { return };
        let Some(trail) = slot.trail.filter(|_| !slot.stopped) else { return };
        if !base.is_finite() || !tip.is_finite() || !ago.is_finite() {
            return;
        }
        let time = slot.age - ago.max(0.0);
        let index = usize::from(trail);
        let ring = self.rings[index];
        let start = index * MAX_TRAIL_SAMPLES;
        let at = |place: u16| start + usize::from((ring.oldest + place) % ring.capacity);
        if ring.len > 0 {
            let newest = self.samples[at(ring.len - 1)];
            let unmoved =
                newest.base.distance_squared(base) < MIN_MOVE && newest.tip.distance_squared(tip) < MIN_MOVE;
            if time < newest.time || unmoved {
                return;
            }
        }
        let sample = TrailSample { base, tip, time };
        let ring = &mut self.rings[index];
        if ring.len == ring.capacity {
            self.samples[start + usize::from(ring.oldest)] = sample;
            ring.oldest = (ring.oldest + 1) % ring.capacity;
        } else {
            let place = (ring.oldest + ring.len) % ring.capacity;
            self.samples[start + usize::from(place)] = sample;
            ring.len += 1;
        }
    }

    /// One step: `steps` says how far each owner's clock moved. Particles age and move, emitters
    /// fire and effects that have finished end, each by its owner's time alone, so an owner in
    /// hitstop holds its effects exactly where they are while others go on. The particles' events this step met
    /// (M6 N3) fire last, up to [`VfxBudget::max_events`], their sub-emitters' bursts born where they were.
    /// Allocates nothing.
    pub fn advance(&mut self, steps: &OwnerSteps<'_>) {
        profiling::scope!("VfxWorld::advance");
        self.world_clock += f64::from(steps.of(OwnerId::WORLD));
        for slot in self.slots.iter_mut().filter(|slot| slot.live) {
            slot.step = steps.of(slot.owner);
            if slot.age < LONG_AGE {
                slot.age = (slot.age + slot.step).min(f32::MAX);
                slot.long_age = f64::from(slot.age);
            } else {
                slot.long_age = (slot.long_age + f64::from(slot.step)).min(f64::from(f32::MAX));
                slot.age = slot.long_age as f32;
            }
        }
        self.resolve_forces();
        self.update_particles();
        self.retire_samples();
        self.emit();
        self.fire_events();
        self.retire_effects();
    }

    /// Each moving emitter's forces and ground, in the world, for this step (M6 N2): once an emitter, so a
    /// particle only runs through them. Only emitters with forces or a ground are written, and only their
    /// particles read them.
    fn resolve_forces(&mut self) {
        let Self { library, budget, slots, resolved, wind, .. } = self;
        for (index, slot) in slots.iter_mut().enumerate() {
            if !slot.live || slot.step <= 0.0 {
                continue;
            }
            let Some(effect) = library.effect(EffectId(slot.effect)) else { continue };
            if !effect.emitters.iter().any(EmitterDesc::is_moved) {
                continue;
            }
            let noise_step = if budget.noise_on_alternate_steps {
                slot.noise_turn = !slot.noise_turn;
                if slot.noise_turn {
                    slot.noise_owed += slot.step;
                    0.0
                } else {
                    std::mem::take(&mut slot.noise_owed) + slot.step
                }
            } else {
                slot.step
            };
            let here = Here {
                position: slot.placement.position,
                rotation: slot.placement.rotation,
                ground: slot.ground,
                age: slot.age,
                step: slot.step,
                noise_step,
                wind: slot.air.unwrap_or(*wind),
            };
            for (place, emitter) in effect.emitters.iter().enumerate().take(MAX_EMITTERS) {
                if emitter.is_moved() {
                    let offset = slot.emitters[place].noise_offset;
                    resolved[index * MAX_EMITTERS + place] =
                        Resolved::new(&emitter.forces, emitter.collide.as_ref(), offset, &here);
                }
            }
        }
    }

    /// Ages and moves every particle whose owner's clock moved, ending those whose life is over, which an
    /// attractor takes in or the ground ends, and queues the events their deaths and first landings fire. A stopped
    /// effect's particles meet none (M6 N10): they would start a burst that draws nothing, and take the step's
    /// room from an event that draws.
    fn update_particles(&mut self) {
        let Self { library, slots, particles, resolved, queue, .. } = self;
        let mut index = 0;
        while index < particles.len() {
            let particle = &mut particles[index];
            let slot = &mut slots[usize::from(particle.slot)];
            let step = slot.step;
            if step <= 0.0 {
                index += 1;
                continue;
            }
            particle.age += step;
            let mut alive = particle.age < particle.lifetime;
            if alive {
                particle.velocity.y -= particle.gravity * step;
                if particle.forced {
                    let resolved =
                        &resolved[usize::from(particle.slot) * MAX_EMITTERS + usize::from(particle.emitter)];
                    alive = resolved.pull(particle.position, &mut particle.velocity);
                    if alive {
                        particle.velocity *= (-particle.drag * step).exp();
                        particle.position += particle.velocity * step;
                        if let Some(ground) = resolved.ground {
                            let meeting = ground.meet(&mut particle.position, &mut particle.velocity);
                            if meeting != Meeting::Clear && !particle.landed {
                                particle.landed = true;
                                if ground.fade > 0.0 {
                                    particle.lifetime = particle.lifetime.min(particle.age + ground.fade);
                                }
                                if particle.fires.on(EventTrigger::Collide) && slot.level != VfxLevel::Stopped
                                {
                                    let events = events_of(library, slot.effect, particle.emitter);
                                    let mut on_ground = pending(particle);
                                    on_ground.position.y = ground.height;
                                    queue.meet(events, EventTrigger::Collide, on_ground);
                                }
                            }
                            alive = meeting != Meeting::Ended;
                        }
                    }
                } else {
                    particle.velocity *= (-particle.drag * step).exp();
                    particle.position += particle.velocity * step;
                }
            }
            if !alive {
                if particle.fires.on(EventTrigger::Death) && slot.level != VfxLevel::Stopped {
                    let events = events_of(library, slot.effect, particle.emitter);
                    queue.meet(events, EventTrigger::Death, pending(particle));
                }
                slot.particles -= 1;
                slot.emitters[usize::from(particle.emitter)].live -= 1;
                particles.swap_remove(index);
                continue;
            }
            particle.rotation += particle.spin * step;
            index += 1;
        }
    }

    /// Lets go of each trail's samples past their lifetime, but for the youngest of them, which the
    /// tail fades into: the strip's last stretch reaches an age of 1 rather than stopping short.
    fn retire_samples(&mut self) {
        for slot in self.slots.iter().filter(|slot| slot.live && slot.step > 0.0) {
            let Some(trail) = slot.trail else { continue };
            let Some(desc) = self.library.effect(EffectId(slot.effect)).and_then(|e| e.trail.as_ref()) else {
                continue;
            };
            let index = usize::from(trail);
            let start = index * MAX_TRAIL_SAMPLES;
            let ring = &mut self.rings[index];
            // A stepped strip keeps what its drawing shows until the next one, and a frame may still show the step
            // before, so it's that step's drawing it lets go by.
            let age = match desc.step {
                Some(_) => desc.shown_age(slot.age - slot.step),
                None => slot.age,
            };
            while ring.len > 1 {
                let next = (ring.oldest + 1) % ring.capacity;
                if age - self.samples[start + usize::from(next)].time < desc.lifetime {
                    break;
                }
                ring.oldest = next;
                ring.len -= 1;
            }
            if ring.len == 1 && age - self.samples[start + usize::from(ring.oldest)].time >= desc.lifetime {
                ring.len = 0;
            }
        }
    }

    fn emit(&mut self) {
        let Self { library, budget, slots, particles, dropped_particles, links, queue, .. } = self;
        for (index, slot) in slots.iter_mut().enumerate() {
            if !slot.live || slot.stopped || slot.step <= 0.0 {
                continue;
            }
            let Some(effect) = library.effect(EffectId(slot.effect)) else { continue };
            // The way it was moved since it last emitted, which a rate a meter spreads its births along. A
            // move too far for a step is a jump, a teleport or a respawn: it owes nothing across the gap.
            let (mut from, to) = (slot.emitted_from, slot.placement.position);
            let moved = from.distance(to);
            let moved = if moved.is_finite() && moved <= MAX_STEP_MOVE {
                moved
            } else {
                from = to;
                0.0
            };
            // A stateless emitter is the GPU's (M6 N8a): it takes no state, budget or random number here. A
            // sub-emitter (M6 N3) fires only at its events, from their streams.
            let links = links[usize::from(slot.effect)];
            for (place, emitter) in effect
                .emitters
                .iter()
                .enumerate()
                .filter(|&(place, emitter)| !emitter.is_stateless() && !links.is_sub(place))
            {
                let state = &mut slot.emitters[place];
                let along = matches!(emitter.spawn, Spawn::PerMeter { .. });
                // Only the active suffix contributes distance. The jump test above still sees the whole move.
                let active = if along && state.delay_left > 0.0 {
                    (slot.step - state.delay_left).max(0.0) / slot.step
                } else {
                    1.0
                };
                let count = owed_particles(emitter, state, slot.age, slot.step, moved * active);
                // A stopped effect's births are let go, never owed (M6 N10): it comes back firing what its rate owes
                // from then on, not a heap of what it missed. So are those of an emitter its play was told not
                // to fire (M6 N16).
                if slot.level == VfxLevel::Stopped || slot.firing & (1 << place) == 0 {
                    continue;
                }
                // Only what fits is walked, so a step costs the budget at most, however much a long
                // one's rate owes. A drop takes no random numbers, so what's kept doesn't move.
                let room = (budget.max_particles as usize).saturating_sub(particles.len());
                let thin = slot.level == VfxLevel::Thinned;
                let first = u32::from(thin && state.odd);
                let stride = 1 + u32::from(thin);
                let eligible = count.saturating_sub(first).div_ceil(stride);
                state.odd ^= count % 2 == 1;
                let born = room.min(eligible as usize);
                state.live += born as u32;
                let start = if active == 1.0 { from } else { to.lerp(from, active) };
                for birth_index in 0..born {
                    let origin = if along {
                        let index = first + birth_index as u32 * stride;
                        start.lerp(to, (index + 1) as f32 / count as f32)
                    } else {
                        to
                    };
                    let key = root_key(place, state.born);
                    state.born = state.born.wrapping_add(1);
                    let at = Born {
                        origin,
                        slot: index as u16,
                        emitter: place as u8,
                        key,
                        age: slot.age,
                        serial: slot.births,
                    };
                    slot.births = slot.births.wrapping_add(1);
                    // A mesh particle draws from a stream of its own (M6 N7), keyed by its key off its effect's
                    // events' base, so adding a mesh emitter moves none of its effect's other particles.
                    let mut own;
                    let rng = if emitter.render.is_mesh() {
                        own = slot.events.fork(mix(key ^ MESH_STREAM));
                        &mut own
                    } else {
                        &mut slot.rng
                    };
                    let particle = birth(emitter, rng, &slot.placement, at);
                    if particle.fires.on(EventTrigger::Birth) {
                        queue.meet(&emitter.events, EventTrigger::Birth, pending(&particle));
                    }
                    particles.push(particle);
                    slot.particles += 1;
                }
                *dropped_particles = dropped_particles.saturating_add(u64::from(eligible) - born as u64);
            }
            slot.emitted_from = to;
        }
    }

    /// Fires the step's events, oldest first (M6 N3): each starts its sub-emitter's burst where its particle was,
    /// drawn from its own stream, its particles carrying the event's share of that one's velocity. A burst's births
    /// queue the events they fire behind the rest, while the step has room for them; what doesn't fit was
    /// counted as it was met. A burst's particles past the budget's cap are dropped and counted, as any are.
    fn fire_events(&mut self) {
        let Self { library, budget, slots, particles, dropped_particles, links, queue, .. } = self;
        let mut index = 0;
        while let Some(event) = queue.get(index) {
            index += 1;
            let slot = &mut slots[usize::from(event.slot)];
            // A stopped effect's particles meet no events (`update_particles`, M6 N10), and a level changes only
            // between steps, where the queue is empty.
            debug_assert_ne!(slot.level, VfxLevel::Stopped, "a stopped effect's event");
            let Some(effect) = library.effect(EffectId(slot.effect)) else { continue };
            let (place, number) = (usize::from(event.emitter), usize::from(event.event));
            let Some(desc) = effect.emitters.get(place).and_then(|emitter| emitter.events.get(number)) else {
                continue;
            };
            let target = links[usize::from(slot.effect)].target(place, number);
            let Some(sub) = effect.emitters.get(target) else { continue };
            // A check holds that a sub-emitter's spawn is a burst.
            let Spawn::Burst { count } = sub.spawn else { continue };
            let mut rng = event_stream(&slot.events, event.key, number);
            let room = (budget.max_particles as usize).saturating_sub(particles.len());
            let born = room.min(count as usize);
            slot.emitters[target].live += born as u32;
            for child in 0..born {
                let key = child_key(event.key, number, child as u32);
                let at = Born {
                    origin: event.position,
                    slot: event.slot,
                    emitter: target as u8,
                    key,
                    age: slot.age,
                    serial: slot.births,
                };
                slot.births = slot.births.wrapping_add(1);
                let mut particle = birth(sub, &mut rng, &slot.placement, at);
                particle.velocity += event.velocity * desc.inherit;
                if particle.fires.on(EventTrigger::Birth) {
                    queue.meet(&sub.events, EventTrigger::Birth, pending(&particle));
                }
                particles.push(particle);
                slot.particles += 1;
            }
            *dropped_particles = dropped_particles.saturating_add(u64::from(count) - born as u64);
        }
        queue.finish();
    }

    fn retire_effects(&mut self) {
        let Self { library, budget, slots, free_slots, by_age, rings, effects, links, .. } = self;
        let mut retired = false;
        for (index, slot) in slots.iter_mut().enumerate() {
            if !slot.live || slot.particles > 0 {
                continue;
            }
            let Some(effect) = library.effect(EffectId(slot.effect)) else { continue };
            let done = match slot.trail {
                // A trail records until it's stopped, then until its samples have gone.
                Some(trail) => slot.stopped && rings[usize::from(trail)].len == 0,
                // Without one: an effect whose trail didn't fit plays out as if it had none.
                None => slot.stopped || emitters_done(effect, slot, &links[usize::from(slot.effect)]),
            } && meshes_done(effect, slot)
                && decals_done(effect, slot, budget)
                && stateless_done(effect, slot, self.world_clock);
            if !done {
                continue;
            }
            slot.retire(index as u16, rings, free_slots, effects);
            retired = true;
        }
        if retired {
            by_age.retain(|&index| slots[usize::from(index)].live);
        }
    }

    /// Writes the frame `alpha` of the way from the step before the latest to the latest into `frame`,
    /// replacing what it held, keeping its vectors' capacity: where transforms and poses draw (spec
    /// §4.5, review WA-3), each effect by its own owner's last step, so a frozen owner's hold exactly and
    /// nothing leads the pose it accents. A particle born on the latest step, or a trail that only just
    /// began, reads from where it begins, whatever the `alpha`. Each live effect gets a bound round everything it
    /// draws in this frame, and each thing written names its effect's (M6 E1: [`VfxFrame::effects`] and
    /// [`VfxFrame::owners`]), which the renderer culls by and levels by distance measure from. Allocates nothing
    /// once `frame` has held as much.
    pub fn write_frame(&mut self, frame: &mut VfxFrame, alpha: f32) {
        profiling::scope!("VfxWorld::write_frame");
        frame.clear();
        frame.stats = self.write_after(frame, alpha);
    }

    /// As [`Self::write_frame`], after what another world has written to `frame` this frame, which it keeps (M6 N9: the
    /// world's own effects after combat's): its bounds go after the frame's [`VfxFrame::effects`] and its things after
    /// the frame's, each owned by its own bound's place, so the renderer culls both worlds' effects as it would each
    /// alone (M6 E1). A list the first writer left without owners stays without them, drawn whole, as it was. Its caps
    /// are its own budget's, whatever the frame held, but for those both worlds share (M6 N13: lights and bends), where
    /// it takes what the first writer left of its own budget's. Leaves [`VfxFrame::stats`] the first writer's, and
    /// returns its own: what it holds, and what it appended this frame. Allocates nothing once `frame` has held as
    /// much. When the combined bounds would overflow the 16-bit owner indices, appends nothing.
    pub fn append_frame(&mut self, frame: &mut VfxFrame, alpha: f32) -> VfxStats {
        profiling::scope!("VfxWorld::append_frame");
        // Nothing playing leaves the frame as it was, without passing over the first writer's bounds again.
        if self.by_age.is_empty() && self.particles.is_empty()
            || frame.effects.len().saturating_add(self.by_age.len()) > usize::from(u16::MAX) + 1
        {
            self.last_stateless = 0;
            (self.last_lights, self.last_refused_lights) = (0, 0);
            self.last_mesh_particles = 0;
            self.last_ribbon_points = 0;
            let frame_events = self.frame_events();
            return VfxStats { frame_events, ..self.stats() };
        }
        frame.appended_from = Some(frame.effects.len() as u16);
        self.write_after(frame, alpha)
    }

    /// Which live effects' bending particles draw this frame (M6 N13), under [`VfxBudget::max_sprite_bends`] on both
    /// worlds together. Each effect holds its places whole, its bending emitters' most particles alive at once
    /// ([`Effect::most_bending`]), not its live count, so an older effect's particles growing never push a younger
    /// one out. An emitter with nothing left to fire and no particle alive gives its own up. First the effects
    /// admitted last frame keep their places, in the order they started; then those waiting take what's left, in the
    /// same order, each that fits whole. So an admitted effect stays admitted until it ends, and a refused one bends
    /// nothing until there's room for it whole, then joins. A stopped effect (M6 N10) draws nothing and gives its
    /// places up, asking again when it comes back. Combat writes first, and the world takes what combat's places
    /// leave (`frame.stats`, [`VfxStats::reserved_sprite_bends`]): so only an effect combat starts can push one of
    /// the world's out, whole, until there's room again. Returns the places held. No allocation.
    fn admit_bends(&mut self, frame: &VfxFrame) -> u32 {
        let max_bends = self.budget.max_sprite_bends;
        if !self.has_bends || max_bends == 0 {
            return 0;
        }
        let before = frame.stats.reserved_sprite_bends.max(frame.sprite_bends.len() as u32);
        let room = max_bends.saturating_sub(before);
        let mut left = room;
        let Self { slots, bend_places, by_age, library, .. } = self;
        let places_of = |slot: &Slot| {
            let mut places = bend_places[usize::from(slot.effect)];
            if places != 0 {
                let emitters = &library.effects()[usize::from(slot.effect)].emitters;
                for (emitter, state) in emitters.iter().zip(&slot.emitters) {
                    if state.live == 0 && emitter.render.is_bend() && spent(emitter, state) {
                        places = places.saturating_sub(emitter.most_alive().unwrap_or(0));
                    }
                }
            }
            places.min(u64::from(u32::MAX)) as u32
        };
        for &index in by_age.iter() {
            let slot = &mut slots[usize::from(index)];
            if slot.bends_admitted {
                let places = places_of(slot);
                slot.bends_admitted = slot.level != VfxLevel::Stopped && places <= left;
                if slot.bends_admitted {
                    left -= places;
                }
            }
        }
        for &index in by_age.iter() {
            let slot = &mut slots[usize::from(index)];
            let places = places_of(slot);
            if !slot.bends_admitted && places != 0 && slot.level != VfxLevel::Stopped && places <= left {
                slot.bends_admitted = true;
                left -= places;
            }
        }
        room - left
    }

    /// The events fired since the last frame written, which it then counts from.
    fn frame_events(&mut self) -> u32 {
        let fired = self.queue.fired.saturating_sub(self.events_written);
        self.events_written = self.queue.fired;
        fired.min(u64::from(u32::MAX)) as u32
    }

    /// Each live effect's level for this frame and the steps after it (M6 N10), by the nearest point of where it last
    /// reached to the eye, and none of what it hasn't drawn yet.
    fn level_effects(&mut self) {
        let levels = self.budget.levels;
        for place in 0..self.by_age.len() {
            let index = usize::from(self.by_age[place]);
            let eye = self.leveled_eye(self.slots[index].owner);
            let slot = &mut self.slots[index];
            slot.unseen = VfxBound::EMPTY;
            slot.level = eye.map_or(VfxLevel::Whole, |eye| {
                let at = slot.placement.position;
                let nearest = eye.max(at + slot.reach[0]).min(at + slot.reach[1]);
                let level = levels.next(slot.level, nearest.distance(eye));
                if slot.in_sight { level.min(VfxLevel::Thinned) } else { level }
            });
        }
    }

    /// Takes where each live effect reached in this frame (M6 N10): its bound, and what its level didn't draw.
    fn measure_reach(&mut self, frame: &VfxFrame) {
        for &index in &self.by_age {
            let slot = &mut self.slots[usize::from(index)];
            let Some(&drawn) = frame.effects.get(usize::from(slot.drawn)) else { continue };
            let (min, max) = (drawn.min.min(slot.unseen.min), drawn.max.max(slot.unseen.max));
            let bound = VfxBound { min, max };
            if !bound.is_empty() && bound.is_finite() {
                let at = slot.placement.position;
                slot.reach = [min - at, max - at];
            }
        }
    }

    /// Writes this world's things after what `frame` holds, its bounds after the frame's, and returns its stats.
    fn write_after(&mut self, frame: &mut VfxFrame, alpha: f32) -> VfxStats {
        // Written so that NaN draws the previous state, as `presented_ticks` does.
        let unplayed = 1.0 - if alpha >= 0.0 { alpha.min(1.0) } else { 0.0 };
        let first = Written::of(frame);
        self.level_effects();
        // One bound a live effect, in the order they started (M6 E1), after any the frame holds: what each draws
        // below is owned by its place. The world's cap and the append check keep every place representable.
        let base = frame.effects.len();
        let mut room = self.budget.max_ribbon_points as usize;
        let subdivisions = self.budget.trail_subdivisions.max(1) as usize;
        for (place, &index) in self.by_age.iter().enumerate() {
            let slot = &mut self.slots[usize::from(index)];
            slot.drawn = (base + place) as u16;
            // Earlier blades get first claim on complete stretches, even after a lower slot is reused.
            if let Some(trail) = slot.trail {
                let index = usize::from(trail);
                let start = index * MAX_TRAIL_SAMPLES;
                let ring = &mut self.rings[index];
                ring.draw = admit_blade(
                    *ring,
                    &self.samples[start..start + MAX_TRAIL_SAMPLES],
                    slot.age - unplayed * slot.step,
                    subdivisions,
                    &mut room,
                    &mut self.dropped_ribbon_points,
                );
            }
        }
        frame.effects.resize(base + self.by_age.len(), VfxBound::EMPTY);
        frame.sprites.reserve(self.particles.len());
        let mut stepped = 0;
        frame.owners.sprites.reserve(self.particles.len());
        let reserved_bends = self.admit_bends(frame);
        let max_bends = self.budget.max_sprite_bends as usize;
        let (mut bends, mut dropped_bends) = (0_u32, 0_u64);
        self.make_mesh_room();
        let Self { particles, slots, library, emitter_sheets, strips, mesh_writes, .. } = self;
        for (index, particle) in particles.iter().enumerate() {
            let slot = &mut slots[usize::from(particle.slot)];
            // A strip's particles draw as its points (M6 N6, `write_strips`).
            if marked(strips, slot.effect, particle.emitter) {
                continue;
            }
            let Some(effect) = library.effect(EffectId(slot.effect)) else { continue };
            let Some(emitter) = effect.emitters.get(usize::from(particle.emitter)) else { continue };
            let floor = emitter.collide.map(|_| slot.ground);
            // A mesh emitter's particles draw as meshes (M6 N7), as many as the cap left their effect room for.
            if let Render::Mesh { shape, align, .. } = emitter.render {
                let mesh =
                    mesh_particle(particle, emitter, (shape, align), (slot.age, unplayed * slot.step), floor);
                let mesh = VfxMeshParticle { color: tinted(mesh.color, emitter.tinted, slot.tint), ..mesh };
                if slot.level == VfxLevel::Stopped {
                    slot.unseen.hold_mesh_particle(&mesh);
                } else if slot.mesh_room > 0 {
                    slot.mesh_room -= 1;
                    mesh_writes.push((slot.drawn, index as u32, mesh));
                }
                continue;
            }
            // A bending particle draws into the bends' pass (M6 N13), under its own cap: none on a tier without.
            if let Render::Bend(distortion) = &emitter.render {
                if max_bends == 0 {
                    continue;
                }
                let bend =
                    sprite_bend(particle, emitter, distortion, (slot.age, unplayed * slot.step), floor);
                if slot.level == VfxLevel::Stopped {
                    slot.unseen.hold(bend.position, bend.half_width * std::f32::consts::SQRT_2);
                // Its places bound what it keeps alive, so the cap's own check never cuts an admitted effect.
                } else if slot.bends_admitted && frame.sprite_bends.len() < max_bends {
                    frame.sprite_bends.push(bend);
                    frame.owners.sprite_bends.push(slot.drawn);
                    bends += 1;
                } else {
                    dropped_bends += 1;
                }
                continue;
            }
            let sheet = emitter_sheets
                .get(usize::from(slot.effect))
                .and_then(|sheets| sheets.get(usize::from(particle.emitter)).copied().flatten());
            let mut sprite = sprite(particle, emitter, (slot.age, unplayed * slot.step), floor, sheet);
            sprite.color = tinted(sprite.color, emitter.tinted, slot.tint);
            // A stopped effect's particles draw nothing (M6 N10): its distance is measured by where they'd be.
            if slot.level == VfxLevel::Stopped {
                slot.unseen.hold_sprite(&sprite);
                continue;
            }
            frame.sprites.push(sprite);
            frame.owners.sprites.push(slot.drawn);
            stepped += u32::from(emitter.step.is_some());
        }
        // In the order their effects started, each effect's in its pool's: unstable, so it never allocates, and each
        // key is its own, so it's deterministic.
        mesh_writes.sort_unstable_by_key(|&(drawn, index, _)| (drawn, index));
        let mesh_particles = mesh_writes.len() as u32;
        frame.mesh_particles.extend(mesh_writes.iter().map(|&(_, _, mesh)| mesh));
        frame.owners.mesh_particles.extend(mesh_writes.drain(..).map(|(drawn, _, _)| drawn));
        let mut ribbons = 0;
        // Versions 1 to 4 wrote overlapping blades in slot order. Keep that order after admission.
        for slot in self.slots.iter().filter(|slot| slot.live) {
            let Some(trail) = slot.trail else { continue };
            let Some(desc) = self.library.effect(EffectId(slot.effect)).and_then(|e| e.trail.as_ref()) else {
                continue;
            };
            let index = usize::from(trail);
            let start = index * MAX_TRAIL_SAMPLES;
            let before = frame.ribbon_points.len();
            let ring = self.rings[index];
            let Some(span) = ring.draw else { continue };
            write_ribbon(
                desc,
                ring,
                &self.samples[start..start + MAX_TRAIL_SAMPLES],
                (slot.age - unplayed * slot.step, slot.tint),
                subdivisions,
                span,
                &mut frame.ribbon_points,
            );
            // One owner a point it wrote, so a list another writer left without owners stays short of them.
            let wrote = frame.ribbon_points.len() - before;
            frame.owners.ribbon_points.extend(std::iter::repeat_n(slot.drawn, wrote));
            ribbons += 1;
        }
        self.dropped_sprite_bends = self.dropped_sprite_bends.saturating_add(dropped_bends);
        let (strips, strip_points) = self.write_strips(frame, unplayed, first.ribbon_points);
        self.write_meshes(frame, unplayed);
        self.write_decals(frame, unplayed);
        self.write_distortions(frame, unplayed);
        let stateless = self.write_stateless(frame, unplayed);
        self.last_stateless = stateless;
        (self.last_lights, self.last_refused_lights) = self.write_lights(frame, unplayed);
        frame.bound_effects();
        self.measure_reach(frame);
        let wrote = Written::of(frame).since(first);
        (self.last_mesh_particles, self.last_ribbon_points) = (mesh_particles, wrote.ribbon_points as u32);
        VfxStats {
            ribbons: ribbons + strips,
            ribbon_points: wrote.ribbon_points as u32,
            strips,
            strip_points,
            meshes: wrote.meshes as u32,
            mesh_particles,
            decals: wrote.decals as u32,
            distortions: wrote.distortions as u32,
            stepped_sprites: stepped,
            stateless,
            sprite_bends: bends,
            reserved_sprite_bends: reserved_bends,
            frame_events: self.frame_events(),
            ..self.stats()
        }
    }

    /// How many of each live effect's mesh particles the frame being written draws (M6 N7, `Slot::mesh_room`): all of
    /// an admitted effect's, or none, for its life, so none draws a part, and an admitted one draws whole every frame
    /// while each effect's owner steps at the fixed tick its bound assumes and its values are within what the bounds'
    /// margin was searched over (past that, a longer step, other values, a sub-emitter's chain, or a clock slowed over
    /// most of a long life, whose shorter steps round more, can keep a burst more for a step, and the guard drops that
    /// effect whole for the frame). An effect is admitted at its first frame written while it isn't stopped, in the
    /// order the effects started, whichever slot each took, if the most its mesh emitters keep alive (`mesh_bounds`:
    /// bounds on such steps, which the document's checks keep within Mobile-Low's cap) fits in what the cap leaves
    /// after those admitted before it; a later one that fits is admitted after one refused. A refused effect's are
    /// counted in `dropped_mesh_particles`, once a frame each. A stopped effect's (M6 N10) draw none, uncounted; one
    /// admitted keeps its room. No live effect with a mesh emitter, no particle walked. Allocates nothing.
    fn make_mesh_room(&mut self) {
        let has = |index: &u16| {
            self.meshes
                .get(usize::from(self.slots[usize::from(*index)].effect))
                .is_some_and(|&bits| bits != 0)
        };
        if !self.has_meshes || !self.by_age.iter().any(has) {
            return;
        }
        let Self {
            particles, slots, by_age, meshes, mesh_bounds, links, budget, dropped_mesh_particles, ..
        } = self;
        for &index in by_age.iter() {
            slots[usize::from(index)].mesh_room = 0;
        }
        for particle in particles.iter() {
            let slot = &mut slots[usize::from(particle.slot)];
            if slot.level != VfxLevel::Stopped && marked(meshes, slot.effect, particle.emitter) {
                slot.mesh_room += 1;
            }
        }
        let cap = budget.max_mesh_particles;
        let held = |slot: &Slot| match slot.mesh_admission {
            MeshAdmission::Admitted(most) => most,
            MeshAdmission::Waiting | MeshAdmission::Refused => 0,
        };
        let mut admitted =
            by_age.iter().map(|&index| held(&slots[usize::from(index)])).fold(0, u32::saturating_add);
        // The bounds keep what admitted effects draw within the cap; the room is spent as well, so a bound passed (a
        // step longer than the tick, or f32's drift past what `BOUND_MARGIN` was searched to, as a clock slowed over a
        // long life can make) drops a whole effect that frame, never more than the frame holds.
        let mut room = cap;
        for &index in by_age.iter() {
            let slot = &mut slots[usize::from(index)];
            let has = meshes.get(usize::from(slot.effect)).is_some_and(|&bits| bits != 0);
            if has && slot.mesh_admission == MeshAdmission::Waiting && slot.level != VfxLevel::Stopped {
                // An emitter its play was told not to fire holds nothing (M6 N16), unless an event fires it.
                let most = mesh_bounds.get(usize::from(slot.effect)).map_or(u32::MAX, |bounds| {
                    let links = &links[usize::from(slot.effect)];
                    (bounds.iter().enumerate())
                        .filter(|&(place, _)| slot.firing & (1 << place) != 0 || links.is_sub(place))
                        .fold(0, |most, (_, &bound)| most.saturating_add(bound))
                });
                slot.mesh_admission = if admitted.saturating_add(most) <= cap {
                    admitted += most;
                    MeshAdmission::Admitted(most)
                } else {
                    MeshAdmission::Refused
                };
            }
            if matches!(slot.mesh_admission, MeshAdmission::Admitted(_)) && slot.mesh_room <= room {
                room -= slot.mesh_room;
            } else {
                *dropped_mesh_particles = dropped_mesh_particles.saturating_add(u64::from(slot.mesh_room));
                slot.mesh_room = 0;
            }
        }
    }

    /// The live effects' strips (M6 N6), after their trails, their effects nearest the eye first
    /// ([`Self::set_eye`], falling back to [`Self::set_wrap_center`] with levels off), then in the order they
    /// started: each ribbon emitter's particles joined in the order they were born, and each of a beam emitter's
    /// particles a beam, as [`crate::Render`] says, under the budget's cap on ribbon points past `first`, where this
    /// world's begin, which the trails share. A ribbon and a beam each draw whole or not at all, so a far one never
    /// takes a near one's room and none is cut short. Combat's world writes first and the world's after, each under its
    /// own cap, so the world's never take combat's. What doesn't fit is counted in `dropped_ribbon_points`. A stopped
    /// effect's strips draw nothing, as its quads don't (M6 N10), only growing what it reaches; a thinned one's join
    /// the particles it fired. Returns the strips drawn and their points; allocates nothing once the frame has held as
    /// many.
    fn write_strips(&mut self, frame: &mut VfxFrame, unplayed: f32, first: usize) -> (u32, u32) {
        // No live effect with a strip emitter, no particle to walk: the shipped library holds strips, but most frames
        // play none.
        let has = |index: &u16| {
            self.strips
                .get(usize::from(self.slots[usize::from(*index)].effect))
                .is_some_and(|&bits| bits != 0)
        };
        if !self.has_strips || !self.by_age.iter().any(has) {
            return (0, 0);
        }
        let Self {
            particles,
            slots,
            library,
            strips,
            strip_order,
            budget,
            dropped_ribbon_points,
            wrap_center,
            eye,
            ..
        } = self;
        let camera = eye.unwrap_or(*wrap_center);
        strip_order.clear();
        for (index, particle) in particles.iter().enumerate() {
            let slot = &slots[usize::from(particle.slot)];
            if marked(strips, slot.effect, particle.emitter) {
                let younger = u32::MAX - slot.births.wrapping_sub(particle.serial);
                let (drawn, emitter) = (slot.drawn, particle.emitter);
                // A squared distance is never negative, so its bits order as it does; one not finite goes last.
                let distance = slot.placement.position.distance_squared(camera);
                let near = if distance.is_finite() { distance.to_bits() } else { u32::MAX };
                strip_order.push(StripEntry { near, drawn, emitter, younger, index: index as u32 });
            }
        }
        strip_order.sort_unstable();
        let before = frame.ribbon_points.len();
        let (mut drawn, mut dropped) = (0_u32, 0_u64);
        let mut rest = &strip_order[..];
        while let Some(head) = rest.first().copied() {
            let len =
                rest.iter().position(|entry| (entry.drawn, entry.emitter) != (head.drawn, head.emitter));
            let (group, after) = rest.split_at(len.unwrap_or(rest.len()));
            rest = after;
            let slot = &mut slots[usize::from(particles[group[0].index as usize].slot)];
            let Some(emitter) = library
                .effect(EffectId(slot.effect))
                .and_then(|effect| effect.emitters.get(usize::from(head.emitter)))
            else {
                continue;
            };
            let room = (budget.max_ribbon_points as usize).saturating_sub(frame.ribbon_points.len() - first);
            let at = frame.ribbon_points.len();
            let mut strip = strip::Strip { emitter, slot, unplayed, room, dropped: &mut dropped };
            drawn += strip
                .write(group.iter().map(|entry| &particles[entry.index as usize]), &mut frame.ribbon_points);
            let wrote = frame.ribbon_points.len() - at;
            frame.owners.ribbon_points.extend(std::iter::repeat_n(slot.drawn, wrote));
        }
        *dropped_ribbon_points = dropped_ribbon_points.saturating_add(dropped);
        (drawn, (frame.ribbon_points.len() - before) as u32)
    }

    /// The live effects' stateless instances (M6 N8b), one an emitter that can show anything at the frame's age:
    /// from its delay until its last particle has lived out ([`StatelessEmitter::last_age`]). Each emitter goes into
    /// the frame's table once, after what it holds, and its instances name it there. Past
    /// [`VfxBudget::max_stateless`] the effects that started last write none, counted in `dropped_stateless`, so an
    /// instance already drawing is never evicted by a newer one. An endless one's age is wrapped
    /// ([`StatelessEmitter::wrapped_age`]). A thinned effect's instances draw every second slot, and a stopped one's
    /// write none and take no room under the cap, only growing what it reaches (M6 N10). Returns how many it wrote;
    /// allocates nothing once the frame has held as many.
    fn write_stateless(&mut self, frame: &mut VfxFrame, unplayed: f32) -> u32 {
        if self.stateless.is_empty() {
            return 0;
        }
        self.stateless_mark = self.stateless_mark.wrapping_add(1);
        if self.stateless_mark == 0 {
            // Dormant emitters can still have a mark from the previous cycle.
            self.stateless_written.fill((0, 0));
            self.stateless_mark = 1;
        }
        let mark = self.stateless_mark;
        let (cap, seed, wind, center, clock) =
            (self.budget.max_stateless, self.seed, self.wind.velocity, self.wrap_center, self.world_clock);
        let Self { slots, by_age, stateless, stateless_of, stateless_written, emitter_sheets, .. } = self;
        let (mut written, mut dropped) = (0_u32, 0_u64);
        for &index in by_age.iter() {
            let slot = &mut slots[usize::from(index)];
            let Some(places) = stateless_of.get(usize::from(slot.effect)) else { continue };
            let back = unplayed * slot.step;
            for (place, &entry) in places.iter().enumerate().filter(|&(_, &entry)| entry != NOT_STATELESS) {
                let emitter = &stateless[entry as usize];
                // Delay is local even for a late placement drawing the world's history.
                if slot.age - back < emitter.delay() || slot.never_draws(emitter) {
                    continue;
                }
                let (age, stop) = slot.stateless_age(emitter, clock, back);
                if emitter.last_age(stop).is_some_and(|last| age >= last) {
                    continue;
                }
                if slot.level == VfxLevel::Stopped {
                    let placement = &slot.placement;
                    let mut unseen =
                        StatelessInstance::new(placement.position, placement.rotation, age, 0, 0)
                            .with_wrap_center(center)
                            .with_wind(slot.air.map_or(wind, |air| air.velocity));
                    if let Some(stop) = stop {
                        unseen = unseen.stopped_at(stop);
                    }
                    slot.unseen.hold_stateless(emitter, &unseen);
                    continue;
                }
                if written >= cap {
                    dropped += 1;
                    continue;
                }
                let at = match stateless_written[entry as usize] {
                    (written_mark, at) if written_mark == mark => at,
                    _ => {
                        let at = frame.stateless_emitters.len() as u32;
                        let sheet =
                            emitter_sheets.get(usize::from(slot.effect)).and_then(|sheets| sheets[place]);
                        frame.stateless_emitters.push(VfxStatelessEmitter { emitter: *emitter, sheet });
                        stateless_written[entry as usize] = (mark, at);
                        at
                    }
                };
                let placement = &slot.placement;
                let (from, generation) =
                    slot.key.map_or((index, slot.generation.wrapping_sub(slot.begun)), |key| (KEYED, key));
                let key = stateless_seed(seed, from, generation, place);
                let mut instance =
                    StatelessInstance::new(placement.position, placement.rotation, age, key, at)
                        .with_wind(slot.air.map_or(wind, |air| air.velocity))
                        .with_wrap_center(center);
                if let Some(stop) = stop {
                    instance = instance.stopped_at(stop);
                }
                if slot.level == VfxLevel::Thinned || slot.thinned {
                    instance = instance.with_stride(THINNED_STRIDE);
                }
                frame.stateless.push(instance);
                frame.owners.stateless.push(slot.drawn);
                written += 1;
            }
        }
        self.dropped_stateless = self.dropped_stateless.saturating_add(dropped);
        written
    }

    /// The lights the live effects' emitters cast (M6 N13, [`EffectLight`](crate::EffectLight)): each lit emitter
    /// with a live particle casts one at its particles' centre as this frame sees them, `intensity` times its curve
    /// at their mean share of life lived. The frame's lights take at most [`VfxBudget::max_lights`] together, so a
    /// second world's take what the first's left (combat's, written first); past it the ones showing least at the
    /// eye (intensity over the square of their distance, at least a meter; by intensity alone with no eye) are
    /// refused, of equal weight those of the effects that started last. One of none, or a stopped effect's (M6 N10),
    /// is no candidate. Returns the lights written and refused; allocates nothing.
    fn write_lights(&mut self, frame: &mut VfxFrame, unplayed: f32) -> (u32, u32) {
        let has = |index: &u16| {
            self.lit.get(usize::from(self.slots[usize::from(*index)].effect)).is_some_and(|&bits| bits != 0)
        };
        if !self.has_lights || !self.by_age.iter().any(has) {
            return (0, 0);
        }
        let Self {
            particles, slots, library, lit, light_sums, light_candidates, by_age, budget, eye, ..
        } = self;
        light_sums.fill(LightSum::default());
        for particle in particles.iter() {
            let slot = &slots[usize::from(particle.slot)];
            if !marked(lit, slot.effect, particle.emitter) || slot.level == VfxLevel::Stopped {
                continue;
            }
            let Some(emitter) = library
                .effect(EffectId(slot.effect))
                .and_then(|effect| effect.emitters.get(usize::from(particle.emitter)))
            else {
                continue;
            };
            let floor = emitter.collide.map(|_| slot.ground);
            let seen = seen(particle, emitter, (slot.age, unplayed * slot.step), floor);
            let sum =
                &mut light_sums[usize::from(particle.slot) * MAX_EMITTERS + usize::from(particle.emitter)];
            sum.position += seen.position;
            sum.life += seen.age / particle.lifetime;
            sum.count += 1;
        }
        light_candidates.clear();
        for &index in by_age.iter() {
            let slot = &slots[usize::from(index)];
            let Some(effect) = library.effect(EffectId(slot.effect)) else { continue };
            for (place, emitter) in effect.emitters.iter().enumerate() {
                let Some(light) = &emitter.point_light else { continue };
                let sum = light_sums[usize::from(index) * MAX_EMITTERS + place];
                if sum.count == 0 {
                    continue;
                }
                let count = sum.count as f32;
                let intensity = light.intensity * light.over_life.sample((sum.life / count).clamp(0.0, 1.0));
                let position = sum.position / count;
                let color = Vec3::from(light.color);
                if !(intensity > 0.0 && position.is_finite() && (color * intensity).is_finite()) {
                    continue;
                }
                let weight = eye.map_or(intensity, |eye| intensity / position.distance_squared(eye).max(1.0));
                let kept = slot.lights_kept >> place & 1 == 1;
                let weight = if kept { weight * KEPT_LIGHT_MARGIN } else { weight };
                let light = VfxPointLight { position, color, intensity, range: light.radius };
                let order = light_candidates.len() as u32;
                let (slot, place) = (index, place as u8);
                light_candidates.push(LightCandidate { light, weight, order, slot, place });
            }
        }
        light_candidates.sort_unstable_by(|a, b| b.weight.total_cmp(&a.weight).then(a.order.cmp(&b.order)));
        let room = (budget.max_lights as usize).saturating_sub(frame.lights.len());
        let kept = light_candidates.len().min(room);
        for &index in by_age.iter() {
            slots[usize::from(index)].lights_kept = 0;
        }
        for candidate in &light_candidates[..kept] {
            frame.lights.push(candidate.light);
            slots[usize::from(candidate.slot)].lights_kept |= 1 << candidate.place;
        }
        (kept as u32, (light_candidates.len() - kept) as u32)
    }

    /// The live effects' mesh layers, by the budget: past [`VfxBudget::max_meshes`] the highest priority
    /// draw, and of equal priority those of the effects that started first, so what's kept doesn't flicker; the
    /// rest are counted in `dropped_meshes`, once a frame each. Two passes, no allocation.
    fn write_meshes(&mut self, frame: &mut VfxFrame, unplayed: f32) {
        let Self { library, slots, by_age, budget, dropped_meshes, .. } = self;
        let (library, slots): (&EffectLibrary, &[Slot]) = (library, slots);
        let dropped = write_capped(
            ByAge { slots, order: by_age },
            unplayed,
            budget.max_meshes,
            move |slot| library.effect(EffectId(slot.effect)).map_or(&[][..], |effect| &effect.meshes[..]),
            |layer: &MeshLayerDesc, _, age| (layer.has_color() && layer.shows(age)).then_some(layer.priority),
            |layer, slot, age| {
                let mesh = layer.resolve(&slot.placement, age)?;
                Some(VfxMesh { color: tinted(mesh.color, layer.tinted, slot.tint), ..mesh })
            },
            (&mut frame.meshes, &mut frame.owners.meshes),
        );
        *dropped_meshes = dropped_meshes.saturating_add(dropped);
    }

    /// The live effects' ground decals, by the budget, as [`Self::write_meshes`] does meshes:
    /// past [`VfxBudget::max_decals`], counted in `dropped_decals`.
    fn write_decals(&mut self, frame: &mut VfxFrame, unplayed: f32) {
        let Self { library, slots, by_age, budget, dropped_decals, .. } = self;
        let (library, slots, budget): (&EffectLibrary, &[Slot], VfxBudget) = (library, slots, *budget);
        let dropped = write_capped(
            ByAge { slots, order: by_age },
            unplayed,
            budget.max_decals,
            move |slot| library.effect(EffectId(slot.effect)).map_or(&[][..], |effect| &effect.decals[..]),
            |layer: &DecalLayerDesc, slot, age| {
                layer.shows(age, slot.strike, &budget).then_some(layer.priority)
            },
            |layer, slot, age| layer.resolve(&slot.placement, age, slot.strike, &budget),
            (&mut frame.decals, &mut frame.owners.decals),
        );
        *dropped_decals = dropped_decals.saturating_add(dropped);
    }

    /// The live effects' mesh layers that bend the picture (M5 L6), by the budget, as [`Self::write_meshes`]
    /// does the meshes that draw light, and apart from them: past [`VfxBudget::max_distortions`], counted in
    /// `dropped_distortions`. A cap of 0 writes none.
    fn write_distortions(&mut self, frame: &mut VfxFrame, unplayed: f32) {
        // A tier without them (Mobile-Low) has nothing past a cap to count.
        if self.budget.max_distortions == 0 {
            return;
        }
        let Self { library, slots, by_age, budget, dropped_distortions, .. } = self;
        let (library, slots): (&EffectLibrary, &[Slot]) = (library, slots);
        let dropped = write_capped(
            ByAge { slots, order: by_age },
            unplayed,
            budget.max_distortions,
            move |slot| library.effect(EffectId(slot.effect)).map_or(&[][..], |effect| &effect.meshes[..]),
            |layer: &MeshLayerDesc, _, age| {
                (layer.distortion.is_some() && layer.shows(age)).then_some(layer.priority)
            },
            |layer, slot, age| layer.resolve_distortion(&slot.placement, age),
            (&mut frame.distortions, &mut frame.owners.distortions),
        );
        *dropped_distortions = dropped_distortions.saturating_add(dropped);
    }

    /// What it holds and what it has dropped. Its stateless instances, mesh particles and ribbon points are the last
    /// frame written's (the ribbons and strips themselves and the rest of a frame's are in [`VfxFrame::stats`]).
    pub fn stats(&self) -> VfxStats {
        VfxStats {
            effects: self.effects,
            particles: self.particles.len() as u32,
            dropped_particles: self.dropped_particles,
            dropped_ribbon_points: self.dropped_ribbon_points,
            dropped_effects: self.dropped_effects,
            dropped_trails: self.dropped_trails,
            dropped_meshes: self.dropped_meshes,
            dropped_decals: self.dropped_decals,
            dropped_distortions: self.dropped_distortions,
            events: self.queue.fired,
            dropped_events: self.queue.dropped,
            dropped_stateless: self.dropped_stateless,
            dropped_mesh_particles: self.dropped_mesh_particles,
            stateless: self.last_stateless,
            mesh_particles: self.last_mesh_particles,
            ribbon_points: self.last_ribbon_points,
            thinned_effects: self.with_level(VfxLevel::Thinned),
            stopped_effects: self.with_level(VfxLevel::Stopped),
            lights: self.last_lights,
            refused_lights: self.last_refused_lights,
            dropped_sprite_bends: self.dropped_sprite_bends,
            ..VfxStats::default()
        }
    }

    /// The live effects at `level` (M6 N10).
    fn with_level(&self, level: VfxLevel) -> u32 {
        self.by_age.iter().filter(|&&index| self.slots[usize::from(index)].level == level).count() as u32
    }

    /// `handle`'s effect's level by its distance from the eye (M6 N10, [`Self::set_eye`]), as of the last frame
    /// written or, before one, as it started; `None` for one that has ended.
    #[must_use]
    pub fn level(&self, handle: EffectHandle) -> Option<VfxLevel> {
        self.slot(handle).map(|slot| slot.level)
    }

    #[cfg(test)]
    pub(crate) fn wrap_stateless_mark(&mut self) {
        self.stateless_mark = u32::MAX;
    }

    /// Every live particle's whole state, as bits, beside its effect's slot, its emitter's place and its key: what
    /// a test compares to the bit, in an order that doesn't hang on the order a step met them in.
    #[cfg(test)]
    pub(crate) fn particle_states(&self) -> Vec<ParticleState> {
        let mut states: Vec<ParticleState> = self
            .particles
            .iter()
            .map(|particle| ParticleState {
                slot: particle.slot,
                emitter: particle.emitter,
                key: particle.key,
                position: particle.position,
                velocity: particle.velocity,
                bits: [
                    particle.position.x,
                    particle.position.y,
                    particle.position.z,
                    particle.velocity.x,
                    particle.velocity.y,
                    particle.velocity.z,
                    particle.age,
                    particle.lifetime,
                    particle.rotation,
                    particle.spin,
                    particle.size,
                ]
                .map(f32::to_bits),
                landed: particle.landed,
            })
            .collect();
        states.sort_by_key(|state| (state.slot, state.emitter, state.key));
        states
    }

    /// The keys of the live particles of the effect in `slot`, in the order a step meets them.
    #[cfg(test)]
    pub(crate) fn met_order(&self, slot: u16) -> Vec<u64> {
        self.particles.iter().filter(|particle| particle.slot == slot).map(|particle| particle.key).collect()
    }

    fn slot(&self, handle: EffectHandle) -> Option<&Slot> {
        self.slots
            .get(usize::from(handle.slot))
            .filter(|slot| slot.live && slot.generation == handle.generation)
    }

    fn slot_mut(&mut self, handle: EffectHandle) -> Option<&mut Slot> {
        self.slots
            .get_mut(usize::from(handle.slot))
            .filter(|slot| slot.live && slot.generation == handle.generation)
    }
}

/// A particle's state as [`VfxWorld::particle_states`] gives it: every value it holds, as bits.
#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ParticleState {
    pub(crate) slot: u16,
    pub(crate) emitter: u8,
    pub(crate) key: u64,
    pub(crate) bits: [u32; 11],
    pub(crate) landed: bool,
    /// Its position and velocity, for a test to read: in `bits` too.
    pub(crate) position: Vec3,
    pub(crate) velocity: Vec3,
}

/// How many particles `emitter` owes in this step, its effect having been `moved` meters since it last emitted.
/// Rates use their own clock rather than subtracting large absolute ages; bursts retain their existing
/// absolute-clock admission boundary.
fn owed_particles(emitter: &EmitterDesc, state: &mut EmitterState, age: f32, step: f32, moved: f32) -> u32 {
    match emitter.spawn {
        Spawn::Burst { count } => {
            let since_start = age - emitter.delay;
            if since_start < 0.0 {
                return 0;
            }
            if state.fired {
                return 0;
            }
            state.fired = true;
            count
        }
        Spawn::Rate { per_second, duration } => {
            if duration > 0.0 {
                // Count through each endpoint, including births that did not fit. The last step always
                // reconciles against the authored duration regardless of how the caller divided it.
                // The whole duration's count is its product rounded as an `f32`, as the GPU's particles have it: a
                // duration of 0.7 is a hair under that, and would lose its last birth.
                let target = |time: f64| {
                    if time >= f64::from(duration) {
                        f64::from(per_second * duration).floor()
                    } else {
                        (time.max(0.0) * f64::from(per_second)).floor()
                    }
                };
                let previous = target(state.elapsed);
                state.elapsed = (state.elapsed + f64::from(step)).min(f64::from(duration));
                return (target(state.elapsed) - previous) as u32;
            }
            let active = (step - state.delay_left).max(0.0);
            state.delay_left = (state.delay_left - step).max(0.0);
            if state.delay_left > 0.0 {
                return 0;
            }
            let owed = state.owed + per_second * active;
            // Keep a finite fractional remainder even when the count saturates. Every finite
            // f32 rate/step product fits in f64; ordinary counts stay on the f32 path.
            if owed.is_finite() {
                let whole = owed.floor();
                state.owed = owed - whole;
                whole as u32
            } else {
                let owed = f64::from(state.owed) + f64::from(per_second) * f64::from(active);
                state.owed = (owed - owed.floor()) as f32;
                u32::MAX
            }
        }
        Spawn::Repeat { count, interval, times } => {
            if times > 0 && state.bursts >= times {
                return 0;
            }
            if state.delay_left > step {
                state.delay_left -= step;
                return 0;
            }
            // One burst is due as the wait runs out, and one more each interval of the step left after it.
            let rest = f64::from(step - state.delay_left);
            let due = 1.0 + (rest / f64::from(interval)).floor();
            let left = if times > 0 { f64::from(times - state.bursts) } else { f64::from(u32::MAX) };
            let bursts = due.min(left);
            state.delay_left =
                if due > left { interval } else { ((f64::from(interval) * bursts - rest) as f32).max(0.0) };
            let bursts = bursts as u32;
            state.bursts = state.bursts.saturating_add(bursts);
            count.saturating_mul(bursts)
        }
        Spawn::PerMeter { per_meter } => {
            state.delay_left = (state.delay_left - step).max(0.0);
            if state.delay_left > 0.0 {
                return 0;
            }
            let owed = state.owed + per_meter * moved;
            // As a rate's: a finite remainder, even when a leap owes more than a count holds.
            if owed.is_finite() && owed < u32::MAX as f32 {
                let whole = owed.floor();
                state.owed = owed - whole;
                whole as u32
            } else {
                state.owed = 0.0;
                u32::MAX
            }
        }
    }
}

/// How many of each thing a frame holds: what a world appends after another's is the difference (M6 N9).
#[derive(Clone, Copy)]
struct Written {
    ribbon_points: usize,
    meshes: usize,
    decals: usize,
    distortions: usize,
}

impl Written {
    fn of(frame: &VfxFrame) -> Self {
        Self {
            ribbon_points: frame.ribbon_points.len(),
            meshes: frame.meshes.len(),
            decals: frame.decals.len(),
            distortions: frame.distortions.len(),
        }
    }

    fn since(self, first: Self) -> Self {
        Self {
            ribbon_points: self.ribbon_points - first.ribbon_points,
            meshes: self.meshes - first.meshes,
            decals: self.decals - first.decals,
            distortions: self.distortions - first.distortions,
        }
    }
}

/// The live slots in the order their effects started, the oldest first: [`VfxWorld`]'s `by_age` over its slots.
#[derive(Clone, Copy)]
struct ByAge<'a> {
    slots: &'a [Slot],
    order: &'a [u16],
}

impl<'a> ByAge<'a> {
    fn iter(self) -> impl Iterator<Item = &'a Slot> {
        self.order.iter().map(move |&index| &self.slots[usize::from(index)])
    }
}

/// Appends the live slots' layers (`layers` of each) that show at the frame's age to `out`, by priority up to
/// `cap`: the highest priority first, and of equal priority those of the effects that started first, whichever
/// slot each took ([`ByAge`]), so what's kept doesn't flicker and an effect started in a slot an older one left
/// never evicts a layer already drawing. `shows` gives a layer's priority where it shows then, and `resolve`
/// what it draws; `out` is in the order the effects started, each beside its effect's bound's place in `owners`
/// (M6 E1). Returns how many didn't fit. Two passes over the live slots, no sort and no allocation once `out` has
/// held as much.
fn write_capped<'a, L: 'a, T>(
    live_slots: ByAge<'a>,
    unplayed: f32,
    cap: u32,
    layers: impl Fn(&Slot) -> &'a [L],
    shows: impl Fn(&L, &Slot, f32) -> Option<u8>,
    resolve: impl Fn(&L, &Slot, f32) -> Option<T>,
    (out, owners): (&mut Vec<T>, &mut Vec<u16>),
) -> u64 {
    let mut showing = [0_u32; 256];
    let mut total = 0_u32;
    let live = || {
        live_slots.iter().flat_map(|slot| {
            let age = slot.age - unplayed * slot.step;
            layers(slot).iter().map(move |layer| (layer, slot, age))
        })
    };
    for (layer, slot, age) in live() {
        if let Some(priority) = shows(layer, slot, age) {
            showing[usize::from(priority)] += 1;
            total += 1;
        }
    }
    if total == 0 {
        return 0;
    }
    // The lowest priority that draws, and how many of it fit.
    let (mut floor, mut room) = (0_usize, cap);
    let mut above = 0_u32;
    for priority in (0..256).rev() {
        if above + showing[priority] >= cap {
            floor = priority;
            room = cap - above;
            break;
        }
        above += showing[priority];
    }
    let before = out.len();
    out.reserve(total.min(cap) as usize);
    owners.reserve(total.min(cap) as usize);
    for (layer, slot, age) in live() {
        let Some(priority) = shows(layer, slot, age).map(usize::from) else { continue };
        if priority < floor || (priority == floor && room == 0) {
            continue;
        }
        if let Some(item) = resolve(layer, slot, age) {
            if priority == floor {
                room -= 1;
            }
            out.push(item);
            owners.push(slot.drawn);
        }
    }
    u64::from(total) - (out.len() - before) as u64
}

/// Whether every decal of `effect` has played out (M5 L7): as a mesh layer, a stop doesn't cut one short.
fn decals_done(effect: &Effect, slot: &Slot, budget: &VfxBudget) -> bool {
    effect.decals.iter().all(|layer| layer.done(slot.age, slot.strike, budget))
}

/// Whether every mesh layer of `effect` has played out: a stop doesn't cut one short, as it doesn't a
/// particle already born.
fn meshes_done(effect: &Effect, slot: &Slot) -> bool {
    effect.meshes.iter().all(|layer| layer.done(slot.age))
}

/// Whether every stateless emitter of `effect` (M6 N8a) can show nothing more: its effect keeps its place until its
/// delay, its births' end or its stop and its longest life have gone by (M6 N9), what the GPU draws it for. An
/// endless one plays until it's stopped. Allocates nothing.
fn stateless_done(effect: &Effect, slot: &Slot, clock: f64) -> bool {
    effect.emitters.iter().filter_map(EmitterDesc::stateless).all(|form| {
        if slot.never_draws(&form) {
            return true;
        }
        let (age, stop) = slot.stateless_age(&form, clock, 0.0);
        form.last_age(stop).is_some_and(|last| age >= last)
    })
}

/// Whether every CPU emitter of `effect` has nothing left to emit.
fn emitters_done(effect: &Effect, slot: &Slot, links: &Links) -> bool {
    effect.emitters.iter().zip(&slot.emitters).enumerate().all(|(place, (emitter, state))| {
        // A stateless one is the GPU's (M6 N8a): nothing here waits on it. A sub-emitter fires only at its events
        // (M6 N3), which particles still alive keep the effect for.
        emitter.is_stateless() || links.is_sub(place) || spent(emitter, state)
    })
}

/// Whether an emitter that fires on its own has fired all it ever will.
fn spent(emitter: &EmitterDesc, state: &EmitterState) -> bool {
    match emitter.spawn {
        Spawn::Burst { .. } => state.fired,
        Spawn::Rate { duration, .. } => duration > 0.0 && state.elapsed >= f64::from(duration),
        Spawn::Repeat { times, .. } => times > 0 && state.bursts >= times,
        Spawn::PerMeter { .. } => false,
    }
}

/// `library`'s stateless emitters resolved (M6 N8b), in order, and each effect's emitters' places among them.
fn stateless_of(library: &EffectLibrary) -> (Vec<StatelessEmitter>, Vec<[u32; MAX_EMITTERS]>) {
    let mut table = Vec::new();
    let places = library
        .effects()
        .iter()
        .map(|effect| {
            std::array::from_fn(|place| {
                let form = effect.emitters.get(place).and_then(EmitterDesc::stateless);
                form.map_or(NOT_STATELESS, |form| {
                    table.push(form);
                    (table.len() - 1) as u32
                })
            })
        })
        .collect();
    (table, places)
}

/// The slot a keyed effect's stateless emitters seed from ([`VfxWorld::set_key`]), past any a world has.
const KEYED: u16 = u16::MAX;

/// A stateless instance's seed (M6 N8b): its world's seed, its effect's slot and the slot's generation, which no
/// other effect has shared since the world began, and its emitter's place, hashed as the GPU hashes its particles'
/// numbers. It draws from no stream, so playing a stateless effect moves no spark of another's. The generation is
/// counted from the world's last start over (M6 N12), as a fresh world's is from 0, so the editor's effects pane,
/// which starts one world over at each scrub, seeds as a fresh capture's world does.
fn stateless_seed(seed: u64, slot: u16, generation: u32, place: usize) -> u32 {
    let world = particles_hash(seed as u32 ^ particles_hash((seed >> 32) as u32));
    particles_hash(
        world ^ particles_hash(u32::from(slot) | (place as u32) << 16) ^ particles_hash(generation),
    )
}

/// Each effect's emitters that draw as strips (M6 N6), a bit an emitter by its place, by the effect's place in
/// `library`.
fn strips_of(library: &EffectLibrary) -> Vec<u8> {
    let bits = |effect: &Effect| {
        effect
            .emitters
            .iter()
            .take(MAX_EMITTERS)
            .enumerate()
            .fold(0_u8, |bits, (place, emitter)| bits | u8::from(emitter.render.is_strip()) << place)
    };
    library.effects().iter().map(bits).collect()
}

/// Each effect's emitters that cast a light (M6 N13), a bit an emitter by its place, as [`strips_of`] maps its strips.
fn lit_of(library: &EffectLibrary) -> Vec<u8> {
    let bits = |effect: &Effect| {
        effect
            .emitters
            .iter()
            .take(MAX_EMITTERS)
            .enumerate()
            .fold(0_u8, |bits, (place, emitter)| bits | u8::from(emitter.point_light.is_some()) << place)
    };
    library.effects().iter().map(bits).collect()
}

/// Each effect's places under the cap on particles' bends (M6 N13, [`Effect::most_bending`]), by its place in
/// `library`: past `u32::MAX`, more than any cap holds.
fn bend_places_of(library: &EffectLibrary) -> Vec<u64> {
    library.effects().iter().map(Effect::most_bending).collect()
}

/// The most each mesh emitter of each of `library`'s effects keeps alive (M6 N7, `events::most_alive`), by its place,
/// 0 for an emitter of another kind, saturating: together, what admitting the effect holds of the cap. A document's
/// checks keep that within Mobile-Low's cap.
fn mesh_bounds_of(library: &EffectLibrary) -> Vec<[u32; MAX_EMITTERS]> {
    let most = |effect: &Effect| {
        std::array::from_fn(|place| {
            let mesh = effect.emitters.get(place).is_some_and(|emitter| emitter.render.is_mesh());
            let alive = if mesh { most_alive(effect, place).unwrap_or(u64::MAX) } else { 0 };
            u32::try_from(alive).unwrap_or(u32::MAX)
        })
    };
    library.effects().iter().map(most).collect()
}

/// Each effect's emitters that draw as meshes (M6 N7), as [`strips_of`] gives strips'.
fn meshes_of(library: &EffectLibrary) -> Vec<u8> {
    let bits = |effect: &Effect| {
        effect
            .emitters
            .iter()
            .take(MAX_EMITTERS)
            .enumerate()
            .fold(0_u8, |bits, (place, emitter)| bits | u8::from(emitter.render.is_mesh()) << place)
    };
    library.effects().iter().map(bits).collect()
}

/// Whether the emitter at `emitter` of the effect at `effect` is marked in `table`: [`strips_of`]'s,
/// [`meshes_of`]'s or [`lit_of`]'s.
fn marked(table: &[u8], effect: u16, emitter: u8) -> bool {
    table.get(usize::from(effect)).is_some_and(|bits| bits >> emitter & 1 == 1)
}

/// Each effect's events resolved, by its place in `library` (M6 N3).
fn links_of(library: &EffectLibrary) -> Vec<Links> {
    library.effects().iter().map(Links::of).collect()
}

/// The events of the emitter at `emitter` in the effect at `effect`.
fn events_of(library: &EffectLibrary, effect: u16, emitter: u8) -> &[ParticleEvent] {
    library
        .effect(EffectId(effect))
        .and_then(|effect| effect.emitters.get(usize::from(emitter)))
        .map_or(&[][..], |emitter| &emitter.events[..])
}

/// An event of `particle`'s, where it is now: which of its emitter's events the queue says.
fn pending(particle: &Particle) -> Pending {
    Pending {
        slot: particle.slot,
        emitter: particle.emitter,
        event: 0,
        position: particle.position,
        velocity: particle.velocity,
        key: particle.key,
    }
}

/// Where a particle is born and whose it is: its effect's slot, its emitter's place and its key (M6 N3).
#[derive(Clone, Copy)]
struct Born {
    /// Where the effect is, for a rate a meter somewhere along the way it moved, or for a sub-emitter where its
    /// event fired.
    origin: Vec3,
    slot: u16,
    emitter: u8,
    key: u64,
    /// Its effect's age (M6 N5).
    age: f32,
    /// Its place among its effect's births (M6 N6).
    serial: u32,
}

/// A new particle of `emitter`, from `rng` (its effect's stream, or an event's), in its effect's `placement`.
fn birth(emitter: &EmitterDesc, rng: &mut Rng, placement: &Placement, born: Born) -> Particle {
    let Born { origin, slot: slot_index, emitter: place, key, age: born, serial } = born;
    let source = match emitter.source {
        Source::Point => Vec3::ZERO,
        Source::Sphere(radius) => radius * rng.unit().cbrt() * unit_vector(rng),
        Source::Disc(radius) => {
            let (angle, reach) = (TAU * rng.unit(), radius * rng.unit().sqrt());
            Vec3::new(angle.cos() * reach, 0.0, angle.sin() * reach)
        }
        // M6 N8a's shapes, as the stateless form's (`sapphire_look::vfx::stateless`) are.
        Source::Ring { radius, width } => {
            let (angle, reach) = (TAU * rng.unit(), radius + width * (rng.unit() - 0.5));
            Vec3::new(angle.cos() * reach, 0.0, angle.sin() * reach)
        }
        Source::Cone { angle, length } => {
            let height = length * rng.unit().cbrt();
            let reach = height * angle.to_radians().tan() * rng.unit().sqrt();
            let turn = TAU * rng.unit();
            Vec3::new(turn.cos() * reach, height, turn.sin() * reach)
        }
        Source::Box(half) => {
            Vec3::from(half)
                * Vec3::new(2.0 * rng.unit() - 1.0, 2.0 * rng.unit() - 1.0, 2.0 * rng.unit() - 1.0)
        }
        Source::Line(length) => Vec3::new((rng.unit() - 0.5) * length, 0.0, 0.0),
    };
    let motion = &emitter.motion;
    let direction = cone(Vec3::from(motion.direction).normalize_or(Vec3::Y), motion.spread, rng);
    let velocity = placement.rotation * direction * rng.between(motion.speed);
    let (rotation, spin) = match (&emitter.render, emitter.facing) {
        // A mesh turns by its own (M6 N7): its quad's facing is unread.
        (Render::Mesh { spin, .. }, _) => (TAU * rng.unit(), rng.between(*spin)),
        (_, Facing::Camera { spin }) => (TAU * rng.unit(), rng.between(spin)),
        (_, Facing::Velocity { .. } | Facing::Upright) => (0.0, 0.0),
    };
    Particle {
        position: origin + placement.rotation * source,
        velocity,
        age: 0.0,
        lifetime: rng.between(emitter.lifetime),
        born,
        rotation,
        spin,
        size: rng.between(emitter.size_scale),
        gravity: motion.gravity,
        drag: motion.drag,
        slot: slot_index,
        emitter: place,
        forced: emitter.is_moved(),
        landed: false,
        fires: Fires::of(&emitter.events),
        key,
        serial,
    }
}

/// A random unit vector.
fn unit_vector(rng: &mut Rng) -> Vec3 {
    let z = 2.0 * rng.unit() - 1.0;
    let angle = TAU * rng.unit();
    let across = (1.0 - z * z).max(0.0).sqrt();
    Vec3::new(across * angle.cos(), across * angle.sin(), z)
}

/// A random unit vector within `spread` degrees of the unit vector `axis`, uniform over that cap.
fn cone(axis: Vec3, spread: f32, rng: &mut Rng) -> Vec3 {
    let cos_spread = spread.to_radians().cos();
    let z = 1.0 - rng.unit() * (1.0 - cos_spread);
    let angle = TAU * rng.unit();
    let across = (1.0 - z * z).max(0.0).sqrt();
    let (x_axis, y_axis) = axis.any_orthonormal_pair();
    axis * z + (x_axis * angle.cos() + y_axis * angle.sin()) * across
}

/// Where a frame sees a particle, and the age its look is read at (M6 N5): see [`sprite`].
#[derive(Clone, Copy, Debug)]
struct Seen {
    position: Vec3,
    age: f32,
    /// How far before its latest step `age` is: the frame's own where its look isn't stepped.
    turned_behind: f32,
}

/// Where `particle` is `behind` seconds of its owner's clock before its latest step, of its effect `effect_age`
/// seconds old at that step, and the age its look is read at then: what [`sprite`] draws it by, and a strip's point
/// (M6 N6).
fn seen(
    particle: &Particle,
    emitter: &EmitterDesc,
    (effect_age, behind): (f32, f32),
    floor: Option<f32>,
) -> Seen {
    let now = effect_age - behind;
    let behind = behind.min(particle.age);
    // The age its look is read at, and how far before its latest step that is: the frame's own, unstepped.
    let (age, turned_behind) = match emitter.step {
        Some(step) => {
            let age = (drawing_time(now, step.frames()) - particle.born).max(0.0);
            (age, particle.age - age)
        }
        None => (particle.age - behind, behind),
    };
    let mut position = particle.position - particle.velocity * behind;
    if let Some(floor) = floor {
        position.y = position.y.max(floor);
    }
    Seen { position, age, turned_behind }
}

/// `particle` as its emitter's curves show it at its age, `behind` seconds of its owner's clock before
/// its latest step, of its effect `effect_age` seconds old at that step. It moved in a straight line over that step,
/// so this is where it was, and no further back than its birth; and never under the `floor` it bounced on, if it
/// collides (M6 N2).
///
/// A stepped emitter's look (M6 N5, [`EmitterDesc::step`]) is read at the age its particle had when its effect's
/// drawing clock last turned ([`drawing_time`]), never before its birth: its sheet's frame, size, color, opacity and
/// turn hold for the drawing, while it goes on moving. Every particle of an effect turns on the same boundary, and
/// the age is counted from its birth on that clock, so it's the same to the bit on every frame of a drawing.
fn sprite(
    particle: &Particle,
    emitter: &EmitterDesc,
    at: (f32, f32),
    floor: Option<f32>,
    sheet: Option<VfxSheet>,
) -> VfxSprite {
    let Seen { position, age, turned_behind } = seen(particle, emitter, at, floor);
    let t = age / particle.lifetime;
    let half_width = emitter.size.sample(t) * particle.size;
    let (axis, half_length) = match emitter.facing {
        Facing::Camera { .. } | Facing::Upright => (Vec3::ZERO, half_width),
        Facing::Velocity { stretch } => {
            (particle.velocity, half_width + particle.velocity.length() * stretch)
        }
    };
    VfxSprite {
        position,
        axis,
        rotation: particle.rotation - particle.spin * turned_behind,
        half_width,
        half_length,
        color: emitter.color.sample_vec3(t),
        alpha: emitter.alpha.sample(t),
        additive: emitter.additive,
        soft: emitter.soft,
        shape: emitter.shape.into(),
        light: emitter.light.into(),
        sheet: sheet.map(|sheet| sheet.at(age, particle.lifetime)),
    }
}

/// `particle` drawn as a `shape` (M6 N7, [`Render::Mesh`]), as [`sprite`] draws a quad: where it is and the age its
/// look is read at by [`seen`], its shape's metre at twice its size, so it's as wide as its quad would be, turned as
/// `align` says by its own angle, held for a drawing under `step` as a quad's turn is.
fn mesh_particle(
    particle: &Particle,
    emitter: &EmitterDesc,
    (shape, align): (crate::MeshShape, MeshAlign),
    at: (f32, f32),
    floor: Option<f32>,
) -> VfxMeshParticle {
    let Seen { position, age, turned_behind } = seen(particle, emitter, at, floor);
    let t = age / particle.lifetime;
    let angle = particle.rotation - particle.spin * turned_behind;
    VfxMeshParticle {
        shape: shape.into(),
        position,
        rotation: mesh_turn(particle, align, angle),
        scale: 2.0 * emitter.size.sample(t) * particle.size,
        color: emitter.color.sample_vec3(t),
        alpha: emitter.alpha.sample(t),
        additive: emitter.additive,
        soft: emitter.soft,
        banded: emitter.light == Light::Banded,
    }
}

/// How a mesh particle is turned `angle` radians along its spin (M6 N7): tumbling, from a turn of its own about an
/// axis of its own, both from its key, so they take no random number; or along its velocity, its +Y the way it
/// moves (up while it stands still), rolled about that.
fn mesh_turn(particle: &Particle, align: MeshAlign, angle: f32) -> Quat {
    let turn = match align {
        MeshAlign::Tumble => {
            // Five shares of 0 to 1, 24 bits each, two a word.
            let first = mix(particle.key ^ MESH_TURN);
            let (second, third) = (mix(first), mix(mix(first)));
            let unit = |word: u64| (word & 0xFF_FFFF) as f32 / (1 << 24) as f32;
            let (u, v, w) = (unit(first), unit(first >> 24), unit(second));
            // An axis even over the sphere, and a start even over every turn (Shoemake's).
            let z = 2.0 * unit(second >> 24) - 1.0;
            let (sin, cos) = (TAU * unit(third)).sin_cos();
            let axis = Vec3::new((1.0 - z * z).max(0.0).sqrt() * cos, (1.0 - z * z).max(0.0).sqrt() * sin, z);
            let (a, b) = ((1.0 - u).sqrt(), u.sqrt());
            let (s1, c1) = (TAU * v).sin_cos();
            let (s2, c2) = (TAU * w).sin_cos();
            let start = Quat::from_xyzw(a * s1, a * c1, b * s2, b * c2);
            Quat::from_axis_angle(axis, angle) * start
        }
        MeshAlign::Velocity => {
            let way = particle.velocity.try_normalize().unwrap_or(Vec3::Y);
            Quat::from_rotation_arc(Vec3::Y, way) * Quat::from_rotation_y(angle)
        }
    };
    let turn = turn.normalize();
    if turn.is_finite() { turn } else { Quat::IDENTITY }
}

/// `particle` as a bend (M6 N13, [`Render::Bend`]), where and as big as [`sprite`] would draw it: its alpha its
/// emitter's, its strength `distortion`'s over its life, and its shimmer's noise rising through it as it ages, from
/// a place its own turn sets, so two side by side don't shimmer alike.
fn sprite_bend(
    particle: &Particle,
    emitter: &EmitterDesc,
    distortion: &Distortion,
    at: (f32, f32),
    floor: Option<f32>,
) -> VfxSpriteBend {
    let Seen { position, age, turned_behind } = seen(particle, emitter, at, floor);
    let t = age / particle.lifetime;
    let rotation = particle.rotation - particle.spin * turned_behind;
    VfxSpriteBend {
        position,
        half_width: emitter.size.sample(t) * particle.size,
        rotation,
        scroll: Vec2::new(particle.rotation / TAU, -age * SHIMMER_RISE),
        alpha: emitter.alpha.sample(t),
        soft: emitter.soft,
        bend: match distortion.bend {
            Bend::Outward => VfxBend::Outward,
            Bend::Shimmer => VfxBend::Shimmer,
        },
        strength: distortion.strength.sample(t).clamp(0.0, MAX_BEND),
    }
}

/// `color` as its effect's `tint` leaves it, where its layer takes one (M6 N15, [`VfxWorld::set_tint`]). A white tint
/// gives the same bits back.
fn tinted(color: Vec3, takes: bool, tint: Vec3) -> Vec3 {
    if takes { color * tint } else { color }
}

/// Reserve this blade's complete stretches up to the interpolated head, dropping the oldest first.
fn admit_blade(
    ring: TrailRing,
    samples: &[TrailSample],
    age: f32,
    subdivisions: usize,
    room: &mut usize,
    dropped: &mut u64,
) -> Option<BladeSpan> {
    let len = usize::from(ring.len);
    if len < 2 {
        return None;
    }
    let sample = |place: usize| samples[(usize::from(ring.oldest) + place) % usize::from(ring.capacity)];
    // The samples this frame has reached, and how far into the stretch after them it has got.
    let reached = (0..len).rev().find(|&place| sample(place).time <= age).map_or(0, |place| place + 1);
    if reached == 0 {
        return None;
    }
    let head = (reached < len).then(|| {
        let (from, to) = (sample(reached - 1), sample(reached));
        ((age - from.time) / (to.time - from.time).max(f32::MIN_POSITIVE)).clamp(0.0, 1.0)
    });
    let head = head.filter(|&share| share > 0.0);
    let stretches = reached - 1 + usize::from(head.is_some());
    if stretches == 0 {
        return None;
    }
    let wanted = stretches * subdivisions + 1;
    if *room <= subdivisions {
        *dropped += wanted as u64;
        return None;
    }
    let lost = wanted.saturating_sub(*room).div_ceil(subdivisions);
    *room -= wanted - lost * subdivisions;
    *dropped += (lost * subdivisions) as u64;
    Some(BladeSpan { reached, head, lost })
}

/// Smooth the admitted stretches, ending on the spline between samples so the head stays with the blade.
fn write_ribbon(
    desc: &TrailDesc,
    ring: TrailRing,
    samples: &[TrailSample],
    (age, tint): (f32, Vec3),
    subdivisions: usize,
    BladeSpan { reached, head, lost }: BladeSpan,
    points: &mut Vec<VfxRibbonPoint>,
) {
    let len = usize::from(ring.len);
    let sample = |place: usize| samples[(usize::from(ring.oldest) + place) % usize::from(ring.capacity)];
    let stretches = reached - 1 + usize::from(head.is_some());
    points.reserve((stretches - lost) * subdivisions + 1);
    let core_half_width = desc.core.half_width;
    let aged = desc.shown_age(age);
    let point = |base: Vec3, tip: Vec3, time: f32, ends: bool| {
        let t = ((aged - time) / desc.lifetime).clamp(0.0, 1.0);
        let start = if desc.start_fade > 0.0 {
            let share = (time / desc.start_fade).clamp(0.0, 1.0);
            share * share * (3.0 - 2.0 * share)
        } else {
            1.0
        };
        let width = desc.width.sample(t) * start;
        let anchor = base.lerp(tip, desc.anchor);
        VfxRibbonPoint {
            base: anchor + (base - anchor) * width,
            tip: anchor + (tip - anchor) * width,
            color: desc.color.sample_vec3(t) * tint,
            alpha: desc.alpha.sample(t) * start,
            core: desc.core.color.sample_vec3(t),
            core_position: desc.core.position,
            core_half_width,
            glow_reach: desc.glow_reach,
            additive: desc.additive,
            soft: desc.soft,
            half_width: 0.0,
            ends,
            banded: false,
        }
    };
    // Where the strip ends: the last sample it reached, or partway along the stretch after it.
    let mut end = sample(reached - 1);
    for place in lost..stretches {
        let (a, b) = (sample(place), sample(place + 1));
        // Beyond either end the path goes on as it was going: the sample before its first reflected.
        let before = if place > 0 {
            sample(place - 1)
        } else {
            TrailSample { base: a.base * 2.0 - b.base, tip: a.tip * 2.0 - b.tip, time: a.time }
        };
        let after = if place + 2 < len {
            sample(place + 2)
        } else {
            TrailSample { base: b.base * 2.0 - a.base, tip: b.tip * 2.0 - a.tip, time: b.time }
        };
        let bases = Segment::new(before.base, a.base, b.base, after.base);
        let tips = Segment::new(before.tip, a.tip, b.tip, after.tip);
        let reach = if place + 1 == reached { head.unwrap_or(1.0) } else { 1.0 };
        for step in 0..subdivisions {
            let u = step as f32 / subdivisions as f32 * reach;
            let time = a.time + (b.time - a.time) * u;
            points.push(point(bases.at(u), tips.at(u), time, false));
        }
        if place + 1 == reached {
            end = TrailSample { base: bases.at(reach), tip: tips.at(reach), time: age };
        }
    }
    points.push(point(end.base, end.tip, end.time, true));
}
