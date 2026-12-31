//! An optional simulation-owned body writer. It publishes a pre-hit pair for presentation and for
//! the separate, explicitly bound overhead contact route.

mod package;

pub use package::{
    BodyAssets, BodyBindError, BodyGraphAssets, BodyProfile, BodyProfileOptions, HeadAuthority,
};
pub use sapphire_body_pose::{BodySample, BodyTuning, MotionHistory, MotionObservation};

use bevy_ecs::system::SystemState;
use sapphire_body_pose::{
    AuthoredFootMotion, BodyRoot, BodyStep, CombatInput, FootContact, FootSettings, GraphInput,
    GraphStepStamp, GroundHit, HeldFace, LookInput,
};
use sapphire_core::Name;
use sapphire_ecs::prelude::*;
use sapphire_math::{Affine3A, Vec3, det};
use sapphire_physics::{PhysicsWorld, QueryFilter, UNDERFOOT};
use sapphire_time::SUBTICKS_PER_TICK;

use crate::actors::ActorTable;
use crate::simulation::view;
use crate::traversal::TraversalKind;
use crate::{ActorId, ActorView, CharacterWorld, GroundMode, MoveLibrary, StateHasher, Stick, TraversalMode};

/// Converts controller state once into the common pose observation.
#[must_use]
pub fn observe_motion(view: &ActorView) -> MotionObservation {
    let state = &view.controller.state;
    MotionObservation {
        velocity: state.velocity,
        yaw: view.yaw,
        grounded: state.mode != GroundMode::Airborne,
        preparing_jump: state.preparing_jump(),
        moving_jump_preparation: state.moving_jump_preparation(),
        jumped: state.events.jumped,
        left_ground: state.events.left_ground,
        landed: state.events.landed,
        traversal: state.traversal,
        face: state.climb.filter(|_| state.traversal == TraversalMode::Climbing).map(|hold| hold.normal),
    }
}

/// The face an actor climbs, as its hands and feet hold it (M6 A16b): the hold's normal, and while a corner's turn
/// carries it, the two faces it turns between (M6 A18), so a limb on either is held. `None` off a face.
#[must_use]
pub fn held_face(view: &ActorView) -> Option<HeldFace> {
    let state = &view.controller.state;
    let hold = state.climb.filter(|_| state.traversal == TraversalMode::Climbing)?;
    Some(HeldFace { normal: hold.normal, turn: hold.turn.map(|turn| [turn.from, turn.onto]) })
}

/// Where a wrist is keyed across from a mantle's middle, and how far onto its top and over it, in metres: the
/// heroine's mantles' planted hands (`tools/motion/traversal.py`).
pub const MANTLE_WRISTS: (f32, f32, f32) = (0.22, 0.04, 0.03);
/// The tick of each mantle's clip whose key last plants her hands on the ledge, by the move's name: the reach holds
/// them from the move's first tick until it, and lets them go as it comes (`tools/motion/traversal.py`: the low
/// mantle's at 14 of 24, the high one's at 22 of 34). By that key the body has risen past an arm's reach of the
/// edge (`move_hands.rs` measures the arms 2.5 to 8 cm short there, and on no earlier tick), so the clip's own lift
/// takes over from it. Presentation data, so no replay moves with it.
pub const MANTLE_HOLDS: [(Name, u32); 2] = [(Name::new("mantle_low"), 14), (Name::new("mantle_high"), 22)];
/// The share of a mantle's ticks the reach holds its hands for when [`MANTLE_HOLDS`] doesn't name it, from its
/// first: the heroine's clips plant them by a sixth of the way in and lift them from about three fifths.
pub const MANTLE_HOLD_SHARE: f32 = 0.58;
/// Where a wrist is keyed across from a grapple's line, and how far down it from the anchor, in metres: the
/// heroine's grapple's grip (`tools/motion/traversal.py`'s `on_the_line`, swung with the body).
pub const GRAPPLE_WRISTS: (f32, f32) = (0.05, 0.1);
/// How far behind a mantle's edge its face's ray starts, in metres, past the root's goal's distance from it: in
/// front of the face for any approach the probe takes (within 45 degrees of square).
const FACE_RAY_BACK: f32 = 0.6;
/// How far under a mantle's top its face's ray runs, in metres: on the face, under the edge's rounding.
const FACE_RAY_UNDER: f32 = 0.05;
/// How far a face the ray meets may lie from the one the probe met, in metres, along its normal: the probe's goal is
/// `past` beyond the edge it met, so a face nearer or further (a block's side met past its corner, a post in front)
/// isn't the ledge's.
const FACE_PLANE_SLACK: f32 = 0.03;

/// What an actor's hands hold while one of its traversal moves runs (M6 A18), from the last step: see
/// [`hands_aim`] and [`HandsAim::points`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum HandsAim {
    /// A mantle's ledge: its warp's goal, `past` beyond the edge along the face's normal and
    /// [`crate::traversal::CLEARANCE`] over the top, and the heading the move started along, roughly into the
    /// face.
    Mantle { toward: Vec3, past: f32, heading: Vec3 },
    /// A grapple's anchor, where the feet are now, and the fighter's left.
    Grapple { anchor: Vec3, feet: Vec3, left: Vec3 },
}

/// What an actor's hands hold while one of its traversal moves runs (M6 A18): a mantle's ledge for the ticks of the
/// move its clip plants them ([`MANTLE_HOLDS`]), and a grapple's anchor the whole move. `None` for any other move,
/// a vault (whose top its aim can't say) and no move. Presentation's reach eases the hands onto its
/// [`HandsAim::points`], after the clip has put them where its table was keyed for, so at any ledge's height or
/// any anchor's distance they meet what the move aimed at.
#[must_use]
pub fn hands_aim(view: &ActorView) -> Option<HandsAim> {
    let current = view.moves.current?;
    let aim = current.aim?;
    let hold = aim.hold?;
    match aim.kind {
        TraversalKind::Mantle => {
            let elapsed = current.elapsed.as_subticks();
            let holding = match MANTLE_HOLDS.iter().find(|(name, _)| *name == current.name) {
                Some(&(_, last)) => elapsed < u64::from(last) * u64::from(SUBTICKS_PER_TICK),
                None => {
                    (elapsed as f32)
                        < MANTLE_HOLD_SHARE * (u64::from(current.ticks) * u64::from(SUBTICKS_PER_TICK)) as f32
                }
            };
            let heading = det::direction_from_yaw(current.frame_yaw);
            holding.then_some(HandsAim::Mantle { toward: aim.toward, past: aim.past, heading })
        }
        TraversalKind::Grapple => Some(HandsAim::Grapple {
            anchor: hold,
            feet: view.position,
            left: det::rotate_y(Vec3::X, view.yaw),
        }),
        TraversalKind::Vault => None,
    }
}

impl HandsAim {
    /// Where the wrists go, the left's and the right's, in the world.
    ///
    /// - **A mantle's:** on the ledge's edge, either side of where the probe met the face, along the face and a
    ///   little onto the top. The face is found by one ray, `cast` (from, direction, reach, as
    ///   [`PhysicsWorld::cast_ray`] against scenery), along the move's heading from in front of it to just under
    ///   the top, and taken only if its plane lies `past` from the goal (within `FACE_PLANE_SLACK`), as the
    ///   probe's face does: the edge is then the goal projected onto that plane, along the face's own normal,
    ///   whatever the approach's angle or the warp's turn. With no face met, or another (a block's side met past
    ///   its corner, a post in front), square ahead of the heading, `past` back from the goal.
    /// - **A grapple's:** a hand's width either side of the line from the anchor to the feet, down it from the
    ///   anchor as the clip keys the grip ([`GRAPPLE_WRISTS`]), so the hands follow the line as it swings. Casts
    ///   nothing.
    #[must_use]
    pub fn points(&self, cast: impl FnOnce(Vec3, Vec3, f32) -> Option<GroundHit>) -> [Vec3; 2] {
        match *self {
            Self::Mantle { toward, past, heading } => {
                let top = toward.y - crate::traversal::CLEARANCE;
                let from =
                    Vec3::new(toward.x, top - FACE_RAY_UNDER, toward.z) - heading * (past + FACE_RAY_BACK);
                let goal = Vec3::new(toward.x, top, toward.z);
                let (outward, depth) = cast(from, heading, past + FACE_RAY_BACK + past)
                    .and_then(|hit| {
                        let outward = Vec3::new(hit.normal.x, 0.0, hit.normal.z).try_normalize()?;
                        // How far into the top the goal is from the plane the ray met.
                        let depth = (goal - hit.point).dot(-outward);
                        (outward.dot(heading) < 0.0 && (depth - past).abs() < FACE_PLANE_SLACK)
                            .then_some((outward, depth))
                    })
                    .unwrap_or((-heading, past));
                let edge = goal + outward * depth;
                let (across, onto, over) = MANTLE_WRISTS;
                // The face's own left, facing into it.
                let left = Vec3::new(-outward.z, 0.0, outward.x);
                let at = edge - outward * onto + Vec3::Y * over;
                [at + left * across, at - left * across]
            }
            Self::Grapple { anchor, feet, left } => {
                let (across, down) = GRAPPLE_WRISTS;
                let line = (feet - anchor).try_normalize().unwrap_or(Vec3::NEG_Y);
                let at = anchor + line * down;
                [at + left * across, at - left * across]
            }
        }
    }
}

/// The ground under a foot at `at`, as presentation's own probe finds it for those it poses: [`UNDERFOOT`] is what both
/// meet.
#[must_use]
pub fn ground_under(world: &PhysicsWorld, at: Vec3, settings: &FootSettings) -> Option<GroundHit> {
    let filter = QueryFilter::new(UNDERFOOT);
    let from = at + Vec3::Y * settings.reach_up;
    let hit = world.cast_ray(from, Vec3::NEG_Y, settings.reach_up + settings.reach_down, &filter)?;
    (hit.distance > 0.0).then_some(GroundHit { point: hit.point, normal: hit.normal })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum BodyAttachError {
    #[error("bind an authoritative body only at tick zero")]
    Started,
    #[error("this actor already has an authoritative body")]
    Bound,
    #[error("the body actor or its look target is not live")]
    Actor,
    #[error("the body was bound on other feet and look numbers than the simulation's table")]
    Tuning,
    #[error("the simulation's table changes only before its first step and its first body")]
    TableInUse,
}

/// The table a simulation's bodies solve their feet and look by, [`BodyTuning::shipped`] until told
/// otherwise. Every simulation holds one, and its `tables_hash` takes it, bodies or none, as it takes
/// targeting's weights: whatever a game's document says reaches every replay's hash the same way.
#[derive(Resource, Clone, Copy, Debug, PartialEq)]
pub(crate) struct BodyTable(pub(crate) BodyTuning);

#[derive(Resource, Default)]
pub(crate) struct BodyAuthority {
    owners: Vec<BodyOwner>,
}

/// A replacement position has no swept interval from the previous endpoint.
pub(crate) fn cut(world: &mut World, actor: ActorId) {
    if let Some(mut body) = world.get_resource_mut::<BodyAuthority>() {
        body.cut(actor);
        crate::hits::overhead::clear_result(world, Some(actor));
    }
}

impl BodyAuthority {
    pub(crate) fn insert(&mut self, actor: ActorId, target: Option<ActorId>, profile: BodyProfile) {
        let index = self.index(actor).expect_err("an actor can only bind once");
        self.owners.insert(index, BodyOwner::new(actor, target, profile));
    }

    fn index(&self, actor: ActorId) -> Result<usize, usize> {
        self.owners.binary_search_by_key(&actor, |owner| owner.actor)
    }

    pub(crate) fn contains(&self, actor: ActorId) -> bool {
        self.index(actor).is_ok()
    }

    pub(crate) fn restart(&mut self) {
        for owner in &mut self.owners {
            owner.restart();
        }
    }

    /// As if `actor` had just left the ground, which its body remembers while it's in the air: for a test of
    /// [`Self::restart`].
    #[cfg(test)]
    pub(crate) fn leave_the_ground(&mut self, actor: &ActorView) {
        let index = self.index(actor.id).unwrap();
        let sample = MotionObservation { grounded: false, left_ground: true, ..observe_motion(actor) };
        self.owners[index].cursor.observe(sample);
    }

    pub(crate) fn cut(&mut self, actor: ActorId) {
        if let Ok(index) = self.index(actor) {
            self.owners[index].cut();
        }
    }

    pub(crate) fn sample_buffer(&self, actor: ActorId) -> Option<BodySample> {
        Some(self.owners[self.index(actor).ok()?].profile.owner.sample_buffer())
    }

    pub(crate) fn read(&self, actor: ActorId, fraction: f32, sample: &mut BodySample) -> bool {
        self.index(actor).is_ok_and(|index| self.owners[index].read(fraction, sample))
    }

    pub(crate) fn motion_bound(
        &self,
        actor: ActorId,
        joint: usize,
        radius: f32,
    ) -> Result<sapphire_body_pose::BodyMotionBound, sapphire_body_pose::BodyMotionError> {
        let index = self.index(actor).map_err(|_| sapphire_body_pose::BodyMotionError::Unavailable)?;
        let owner = &self.owners[index];
        if !owner.readable {
            return Err(sapphire_body_pose::BodyMotionError::Unavailable);
        }
        owner.profile.owner.motion_bound(joint, radius)
    }

    pub(crate) fn graph_snapshot(&self, actor: ActorId, out: &mut sapphire_body_pose::GraphSnapshot) -> bool {
        let Ok(index) = self.index(actor) else { return false };
        let owner = &self.owners[index];
        owner.readable && owner.profile.owner.graph_snapshot(out)
    }

    pub(crate) fn stamp(&self, actor: ActorId) -> Option<GraphStepStamp> {
        let owner = &self.owners[self.index(actor).ok()?];
        if !owner.readable {
            return None;
        }
        owner.profile.owner.endpoint().map(|(stamp, _)| stamp)
    }

    pub(crate) fn receipt(&self, actor: ActorId) -> Option<(GraphStepStamp, FootContact, u64)> {
        self.owners[self.index(actor).ok()?].receipt()
    }

    pub(crate) fn write_identity(&self, hash: &mut StateHasher) {
        if self.owners.len() > 1 {
            hash.bytes(b"sapphire.pre-resolve-bodies.v1");
            hash.u32(self.owners.len() as u32);
        }
        for owner in &self.owners {
            owner.write_identity(hash);
        }
    }

    pub(crate) fn write_state(&self, hash: &mut StateHasher) {
        if self.owners.len() > 1 {
            hash.bytes(b"sapphire.pre-resolve-bodies.v1");
            hash.u32(self.owners.len() as u32);
        }
        for owner in &self.owners {
            owner.write_state(hash);
        }
    }
}

struct BodyOwner {
    actor: ActorId,
    target: Option<ActorId>,
    profile: BodyProfile,
    cursor: MotionHistory,
    generation: u32,
    pending_cut: bool,
    readable: bool,
}

impl BodyOwner {
    fn new(actor: ActorId, target: Option<ActorId>, profile: BodyProfile) -> Self {
        Self {
            actor,
            target,
            profile,
            cursor: MotionHistory::fixed(),
            generation: 0,
            pending_cut: true,
            readable: false,
        }
    }

    pub(crate) fn restart(&mut self) {
        let Self {
            // Whose body it is.
            actor: _,
            target: _,
            // The body itself. The pose in it isn't read until a step has made another.
            profile: _,
            cursor,
            generation,
            pending_cut,
            readable,
        } = self;
        *generation = 0;
        cursor.clear();
        *pending_cut = true;
        *readable = false;
    }

    fn cut(&mut self) {
        if !self.pending_cut {
            self.generation = self.generation.wrapping_add(1);
            self.cursor.clear();
            self.pending_cut = true;
            self.readable = false;
        }
    }

    fn read(&self, fraction: f32, sample: &mut BodySample) -> bool {
        self.readable && self.profile.owner.read(fraction, sample)
    }

    fn receipt(&self) -> Option<(GraphStepStamp, FootContact, u64)> {
        if !self.readable {
            return None;
        }
        let (stamp, contact) = self.profile.owner.endpoint()?;
        let mut hash = StateHasher::new();
        self.write_state(&mut hash);
        Some((stamp, contact, hash.finish()))
    }

    pub(crate) fn write_identity(&self, hash: &mut StateHasher) {
        hash.bytes(b"sapphire.pre-resolve-body.v1");
        hash.u64(self.profile.fingerprint());
        hash.u32(self.actor.raw());
        hash.u32(self.target.map_or(0, ActorId::raw));
    }

    pub(crate) fn write_state(&self, hash: &mut StateHasher) {
        self.write_identity(hash);
        hash.u32(self.generation);
        hash.u8(u8::from(self.pending_cut));
        hash.u8(u8::from(self.readable));
        self.cursor.write_canonical(&mut |bytes| hash.bytes(bytes));
        if self.readable {
            self.profile.owner.write_canonical(&mut |bytes| hash.bytes(bytes));
        }
    }

    fn observe(&self, world: &World) -> Option<(ActorView, Option<Vec3>)> {
        let table = world.resource::<ActorTable>();
        let actor = view(world, self.actor, table.entity(self.actor)?);
        if actor.off_field {
            return None;
        }
        let look_target = self
            .target
            .and_then(|id| table.entity(id).map(|entity| view(world, id, entity)))
            .filter(|target| !target.off_field && !target.fighter.is_defeated())
            .map(|target| target.position + Vec3::Y * self.profile.look_height);
        Some((actor, look_target))
    }

    fn advance(
        &mut self,
        step: u64,
        observation: Option<(ActorView, Option<Vec3>)>,
        moves: &MoveLibrary,
        ground: &PhysicsWorld,
    ) {
        let Some((actor, look_target)) = observation else {
            self.cut();
            return;
        };
        let sample = observe_motion(&actor);
        self.cursor.observe(sample);
        let locomotion = self.cursor.input(sample);
        let combat = actor.moves.current.map(|current| CombatInput {
            name: current.name,
            serial: current.serial,
            position: current.elapsed.as_subticks() as f64 / f64::from(SUBTICKS_PER_TICK),
        });
        let defeated = actor.fighter.is_defeated();
        let fallback_contact = if !locomotion.grounded || defeated {
            FootContact::Sole
        } else if combat.is_none() {
            FootContact::RollingStance
        } else {
            authored_foot_motion(&actor, moves, self.profile.scale)
                .map_or(FootContact::Sole, FootContact::Authored)
        };
        let step = BodyStep {
            stamp: GraphStepStamp { step, owner_now: actor.clock_now, generation: self.generation },
            graph: GraphInput { locomotion, combat, defeated, ..GraphInput::default() },
            root: BodyRoot { translation: actor.position, yaw: actor.yaw, scale: self.profile.scale },
            movement_released: self.profile.grounded_gather && actor.controls.current.stick == Stick::CENTER,
            fallback_contact,
            look: LookInput { target: look_target, weight: self.profile.look_weight },
            weapon: None,
        };
        let probe = |at, settings: &FootSettings| ground_under(ground, at, settings);
        let result = if self.pending_cut {
            self.profile.owner.advance_after_cut(step, probe)
        } else {
            self.profile.owner.advance(step, probe)
        };
        if result.is_ok() {
            self.readable = true;
            self.pending_cut = false;
        } else {
            // Withhold the sample. A later valid actor state starts a fresh pair.
            self.cut();
            self.cursor.clear();
        }
    }
}

fn authored_foot_motion(actor: &ActorView, moves: &MoveLibrary, scale: f32) -> Option<AuthoredFootMotion> {
    let current = actor.moves.current?;
    let motion = moves.get(current.at)?;
    if !motion.warps.iter().any(|warp| warp.max_distance > 0.0) {
        return None;
    }
    let root = motion.tables.root_at(current.elapsed);
    Some(AuthoredFootMotion {
        serial: current.serial,
        source_from_model: Affine3A::from_scale_rotation_translation(
            Vec3::splat(scale),
            det::quat_from_rotation_y(root.yaw),
            root.offset(),
        ),
    })
}

pub(crate) type AdvanceParams<'w, 's> = ParamSet<
    'w,
    's,
    (
        &'static World,
        (ResMut<'static, BodyAuthority>, Res<'static, MoveLibrary>, Res<'static, CharacterWorld>),
    ),
>;

/// Runs after controller movement and before the hit sweep. The resource is absent in legacy fights.
pub(crate) fn advance(world: &mut World, cache: &mut SystemState<AdvanceParams<'_, '_>>) {
    if !world.contains_resource::<BodyAuthority>() {
        return;
    }
    // Keep this system exclusive, but borrow resources instead of temporarily removing them.
    let mut inputs = cache.get_mut(world).expect("the body writer is installed with its resources");
    let (step, count) = {
        let world = inputs.p0();
        (world.resource::<WorldClock>().0.ticks(), world.resource::<BodyAuthority>().owners.len())
    };
    for index in 0..count {
        let observation = {
            let world = inputs.p0();
            world.resource::<BodyAuthority>().owners[index].observe(world)
        };
        let (mut authority, moves, characters) = inputs.p1();
        authority.owners[index].advance(step, observation, &moves, characters.physics());
    }
}

#[cfg(test)]
pub(crate) mod tests;
