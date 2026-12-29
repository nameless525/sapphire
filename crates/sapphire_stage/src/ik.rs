//! IK in the sandbox (`--ik on`, M2 N4): the seam between `sapphire_anim`'s solvers, which take the
//! ground as plain data, and whoever knows the ground, here `sapphire_physics`.
//!
//! - **[`IkDriver`]** is what a [`ClipPlayer`](crate::bodies::ClipPlayer) or a
//!   [`GraphDriver`](crate::bodies::GraphDriver) keeps beside its pose: a character's
//!   [`CharacterIk`], the world it casts for ground in, and its [`IkControls`], the plain inputs a graph
//!   or a game drives: how grounded the feet are, what to look at and how hard, what the hands hold.
//! - **Casts run in the character's job,** after sampling, which is the only place a foot's place is
//!   known. `PhysicsWorld` is `Sync` and its queries take `&self`, so jobs can share one; a test below
//!   holds that.
//! - **Its own key.** A position that repeats skips a pose's evaluation, at no cost. IK adds what else
//!   can move a pose ([`IkDriver::wants_evaluation`]). Under a clock that ran, that's a control or the
//!   character's place changing, or a solve still settling, so a target moving under a held position
//!   is followed. Under a frozen clock it's only what takes effect with no time passing, a grip: a
//!   look's rate limit and the feet's easing run on the owner's clock, so they can't move, and however
//!   a target moves a frozen character costs nothing and holds its bytes (`IkInput::frozen_key`).
//!   A graph has its own key, which covers all of that but a grip, since nothing's solved until it
//!   hands over a new pose: a grip moved under a frozen graph waits for the thaw
//!   ([`GraphDriver::pose_joints`](crate::bodies::GraphDriver::pose_joints)).
//! - **[`IkGround`]** is the test bed, `--ik-ground flat|step|slope`: colliders and stone blocks that
//!   match, in the look-dev square, with the character standing where the controller's capsule would
//!   ([`IkGround::stand`]), so a slope's round-foot gap is there to close.

use std::sync::Arc;

use sapphire_anim::{
    BodyTuning, CharacterIk, CharacterMotion, CharacterPose, FeetInput, FootContact, FootProbe, GroundHit,
    HeldFace, HeldWeapon, IkInput, IkRig, LookInput, SpringFloor,
};
use sapphire_math::{Affine3A, Mat4, Quat, Vec3};
use sapphire_physics::{
    Group, PhysicsWorld, Pose, QueryFilter, RayTally, Shape, StaticCollider, StaticShape,
};
use sapphire_time::TICK_HZ;

/// The controller's capsule (`sapphire_gameplay`'s `ControllerProfile`), which a character stands on.
const CAPSULE_RADIUS: f32 = 0.3;
const CAPSULE_HEIGHT: f32 = 1.6;

/// The slope's angle, across the character's stance, and how far up it the character stands: far
/// enough that its lower foot is still on it and not on the paving.
const SLOPE_DEGREES: f32 = 30.0;
const SLOPE_RISE: f32 = 0.6;
/// The step's height, and how far left of the character's middle its edge is.
const STEP_HEIGHT: f32 = 0.18;
const STEP_EDGE: f32 = 0.05;
/// How far the blocks run, which is out of the close shots' frames.
const BLOCK_REACH: f32 = 6.0;

/// What the character stands on (`--ik-ground`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum IkGround {
    /// The square's paving, as it is.
    #[default]
    Flat,
    /// A step under its left foot, with its right on the paving.
    Step,
    /// A slope rising to its left.
    Slope,
}

impl IkGround {
    pub const ALL: [Self; 3] = [Self::Flat, Self::Step, Self::Slope];

    pub fn name(self) -> &'static str {
        match self {
            Self::Flat => "flat",
            Self::Step => "step",
            Self::Slope => "slope",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|ground| ground.name() == name)
    }

    /// The boxes it adds to the paving, each by its half extents and its middle's place and turn.
    fn boxes(self) -> Vec<(Vec3, Vec3, Quat)> {
        match self {
            Self::Flat => Vec::new(),
            Self::Step => {
                let half = Vec3::new(BLOCK_REACH * 0.5, STEP_HEIGHT * 0.5, BLOCK_REACH * 0.5);
                vec![(half, Vec3::new(STEP_EDGE + half.x, half.y, 0.0), Quat::IDENTITY)]
            }
            Self::Slope => {
                // A slab with its top through where the character stands.
                let half = Vec3::new(BLOCK_REACH * 0.5, 0.5, BLOCK_REACH * 0.5);
                let turn = Quat::from_rotation_z(SLOPE_DEGREES.to_radians());
                vec![(half, Vec3::Y * SLOPE_RISE + turn * Vec3::new(0.0, -half.y, 0.0), turn)]
            }
        }
    }

    /// Where the slope's top is over (`x`, `z`), and its normal: what `--vfx decal-slope` lays its decals on
    /// (M5 L7), on the bed `--ik-ground slope` builds.
    pub(crate) fn slope_surface(x: f32, z: f32) -> (Vec3, Vec3) {
        let (sin, cos) = SLOPE_DEGREES.to_radians().sin_cos();
        (Vec3::new(x, SLOPE_RISE + x * sin / cos, z), Vec3::new(-sin, cos, 0.0))
    }

    /// Where the stage's stone box goes, for each block: the box stands on its base's middle, a unit
    /// each way before these scales.
    pub(crate) fn blocks(self) -> Vec<Mat4> {
        self.boxes()
            .into_iter()
            .map(|(half, middle, turn)| {
                let base = middle + turn * Vec3::new(0.0, -half.y, 0.0);
                Mat4::from_scale_rotation_translation(half * 2.0, turn, base)
            })
            .collect()
    }

    /// Its colliders.
    pub(crate) fn world(self) -> PhysicsWorld {
        let collider = |id: u32, half: Vec3, pose: Pose| StaticCollider {
            id: sapphire_physics::ColliderId(id),
            shape: StaticShape::Convex(Shape::Box { half_extents: half }),
            pose,
            memberships: Group::World.mask(),
        };
        let mut colliders =
            vec![collider(0, Vec3::new(60.0, 0.5, 60.0), Pose::at(Vec3::new(0.0, -0.5, 0.0)))];
        for (place, (half, middle, turn)) in self.boxes().into_iter().enumerate() {
            colliders.push(collider(place as u32 + 1, half, Pose::new(middle, turn)));
        }
        PhysicsWorld::new(colliders, 0).expect("the test bed's colliders are valid")
    }

    /// How high over its surface the root of a character whose capsule stands at this place on the
    /// ground rests, in `world`: the controller's round foot, as `sapphire_gameplay` leaves it.
    pub(crate) fn stand(world: &PhysicsWorld, x: f32, z: f32) -> f32 {
        let half_height = CAPSULE_HEIGHT * 0.5 - CAPSULE_RADIUS;
        let shape = Shape::Capsule { half_height, radius: CAPSULE_RADIUS };
        let from = Vec3::new(x, 8.0, z);
        let filter = QueryFilter::new(Group::World.mask());
        let hit = world
            .cast_shape(&shape, Pose::at(from), Vec3::NEG_Y, 16.0, &filter)
            .expect("the test bed's ground is everywhere");
        from.y - hit.distance - CAPSULE_HEIGHT * 0.5
    }
}

/// `--ik on` and what goes with it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct IkOptions {
    /// What the character stands on (`--ik-ground`).
    pub ground: IkGround,
    /// What it looks at (`--ik-look`).
    pub look: Option<IkLook>,
}

/// What a character looks at (`--ik-look`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum IkLook {
    /// A place in the world (`x,y,z`), relative to where the character's feet would be on flat ground.
    Point(Vec3),
    /// Something circling it at head height, a turn every [`ORBIT_TICKS`], so it keeps crossing
    /// behind (`orbit`): what a bench needs of a target, and a way to watch one.
    Orbit,
}

/// How long [`IkLook::Orbit`] takes to go round, in ticks of the character's clock.
const ORBIT_TICKS: f64 = 480.0;
const ORBIT_RADIUS: f32 = 3.0;

impl IkLook {
    /// `--ik-look`'s value.
    pub fn parse(raw: &str) -> Result<Self, String> {
        if raw == "orbit" {
            return Ok(Self::Orbit);
        }
        let invalid = || format!("--ik-look expects x,y,z or orbit, got {raw:?}");
        let numbers =
            raw.split(',').map(str::parse::<f32>).collect::<Result<Vec<_>, _>>().map_err(|_| invalid())?;
        match numbers[..] {
            [x, y, z] if numbers.iter().all(|number| number.is_finite()) => {
                Ok(Self::Point(Vec3::new(x, y, z)))
            }
            _ => Err(format!("--ik-look expects x,y,z or orbit, got {raw:?}")),
        }
    }

    /// Where it is at `ticks` on the character's clock, with the character standing at `height`.
    pub(crate) fn at(self, ticks: f64, height: f32) -> Vec3 {
        match self {
            Self::Point(place) => place + Vec3::Y * height,
            Self::Orbit => {
                let angle = (ticks / ORBIT_TICKS).fract() as f32 * std::f32::consts::TAU;
                let (sine, cosine) = angle.sin_cos();
                Vec3::new(ORBIT_RADIUS * sine, height + 1.5, ORBIT_RADIUS * cosine)
            }
        }
    }
}

/// The plain inputs a character's IK runs on, which a graph or a game will drive.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct IkControls {
    /// 0 lets the feet go as animated, 1 grounds them: in the air, or a move that wants its feet, 0.
    pub(crate) feet: f32,
    /// What to look at, in the world.
    pub(crate) look_target: Option<Vec3>,
    /// How much of the look to show.
    pub(crate) look: f32,
    /// What the hands hold.
    pub(crate) weapon: Option<HeldWeapon>,
}

impl IkControls {
    /// What a character starts on under `motion`.
    pub fn of(motion: &CharacterMotion) -> Self {
        Self { feet: motion.feet_weight, look_target: None, look: motion.look_weight, weapon: None }
    }
}

impl Default for IkControls {
    /// What a character starts on under the shipped document.
    fn default() -> Self {
        Self::of(CharacterMotion::shipped())
    }
}

/// One character's IK. See the [module docs](self).
#[derive(Clone)]
pub struct IkDriver {
    ik: CharacterIk,
    ground: Arc<PhysicsWorld>,
    controls: IkControls,
    foot_contact: FootContact,
    /// How much of the feet shows on the ground, which a graph takes back in the air.
    feet_weight: f32,
    /// Presented ticks on the character's clock when last asked.
    presented: Option<f64>,
    /// Seconds of its clock since then, which the next solve takes.
    dt: f32,
    /// What the last solve ran on: `None` before the first.
    solved: Option<(IkControls, Mat4)>,
    /// Whether its body's numbers were edited since the last solve.
    edited: bool,
    /// Whether its feet and look let go, for a character too far for them to show (M5 C1).
    resting: bool,
    /// The face it climbs, which its hands and feet hold (M6 A16b; round a corner, M6 A18): `None` off a face.
    face: Option<HeldFace>,
    /// The rays its last solve cast for its hands and feet on a face and a mantle's ledge, through the tallied path.
    limb_rays: u32,
    /// What a running traversal move holds, for its wrists (M6 A18): `None` otherwise.
    hands_on: Option<HandsAim>,
}

impl std::fmt::Debug for IkDriver {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IkDriver").field("controls", &self.controls).finish_non_exhaustive()
    }
}

impl IkDriver {
    /// Chooses how the feet follow the ground for the motion being sampled.
    pub fn set_foot_contact(&mut self, contact: FootContact) {
        self.foot_contact = contact;
    }

    /// What it looks at, in the world, of what the rest of its controls say.
    pub fn set_look_target(&mut self, look_target: Option<Vec3>) {
        self.set_controls(IkControls { look_target, ..self.controls() });
    }

    /// IK for a character with `rig`'s bones, on `ground`, solving by `body`'s numbers, the table a
    /// simulation's bodies run on, and showing as much of it as `motion` says.
    pub fn new(
        rig: IkRig,
        ground: Arc<PhysicsWorld>,
        controls: IkControls,
        motion: &CharacterMotion,
        body: &BodyTuning,
    ) -> Self {
        let mut ik = CharacterIk::new(rig, body.feet, body.look);
        // What only the screen's pose takes (M6 A7b): a start's stepping shoe clears the floor first.
        ik.set_launch_lifts_first(true);
        Self {
            ik,
            ground,
            controls,
            foot_contact: FootContact::default(),
            feet_weight: motion.feet_weight,
            presented: None,
            dt: 0.0,
            solved: None,
            edited: false,
            resting: false,
            face: None,
            limb_rays: 0,
            hands_on: None,
        }
    }

    /// Lets the feet and the look go, or takes them up again (M5 C1): a character past its tier's band
    /// for IK. They go and come back as a jump's do, over the feet's and the look's own fades on the
    /// character's clock, from wherever they've got to, so neither pops; once the feet have faded they
    /// cast for no ground. What the hands hold is kept: a grip is where a blade's drawn.
    pub fn set_resting(&mut self, resting: bool) {
        self.resting = resting;
    }

    /// Whether the feet and look have been let go ([`Self::set_resting`]).
    pub fn is_resting(&self) -> bool {
        self.resting
    }

    /// Holds its hands and feet on the face it climbs, `face` (either of a corner's two faces while one carries it,
    /// M6 A18), or lets them go with `None` (M6 A16b): one ray a limb a solve, cast through [`PhysicsWorld::cast_ray_tallied`], so the
    /// simulation's per-step tally never sees them. They come and go over their own fade, on its clock.
    pub fn set_climb_face(&mut self, face: Option<HeldFace>) {
        self.face = face;
    }

    /// Puts its wrists on what a traversal move holds (M6 A18): a mantle's ledge's edge or a grapple's anchor,
    /// wherever the move's warp took it, at [`HandsAim::points`]. `None` lets them go. They come and go over their
    /// own eases, on its clock; a mantle's casts one ray a solve for its face, through
    /// [`PhysicsWorld::cast_ray_tallied`], so the simulation's per-step tally never sees it.
    pub fn set_hands_on(&mut self, aim: Option<HandsAim>) {
        self.hands_on = aim;
    }

    /// The rays its last solve cast for its hands and feet: 4 while climbing, 1 while a mantle holds its ledge (its
    /// face's ray, M6 A18), 0 otherwise.
    pub fn limb_rays(&self) -> u32 {
        self.limb_rays
    }

    /// Shows as much as `motion` says from now on: an edit of its document, on a character already standing.
    pub(crate) fn set_motion(&mut self, motion: &CharacterMotion) {
        self.feet_weight = motion.feet_weight;
        self.controls.feet = motion.feet_weight;
        self.controls.look = motion.look_weight;
    }

    /// Solves by `body`'s numbers from now on, wherever the feet and the gaze have got to: an edit of its
    /// document, on a character already standing.
    pub(crate) fn set_body(&mut self, body: &BodyTuning) {
        self.ik.set_settings(body.feet, body.look);
        self.edited = true;
    }

    /// How much of the feet shows on the ground.
    pub(crate) fn feet_weight(&self) -> f32 {
        self.feet_weight
    }

    /// Casts in `ground` from now on: a character gone to another zone.
    pub fn set_ground(&mut self, ground: Arc<PhysicsWorld>) {
        if !Arc::ptr_eq(&self.ground, &ground) {
            self.ground = ground;
            self.reset();
        }
    }

    /// The world it casts in.
    pub fn ground(&self) -> &Arc<PhysicsWorld> {
        &self.ground
    }

    /// The inputs it runs on.
    pub(crate) fn controls(&self) -> IkControls {
        self.controls
    }

    pub(crate) fn set_controls(&mut self, controls: IkControls) {
        self.controls = controls;
    }

    /// Starts over, for a character that jumped rather than moved: the next solve comes up from the
    /// pose, as secondary motion does.
    pub(crate) fn reset(&mut self) {
        self.ik.reset();
        self.solved = None;
    }

    /// Whether anything it answers for wants the pose evaluated again, its clock now at `ticks` and the
    /// character at `transform`. See the [module docs](self). Only a clip asks, whose IK is told of its controls
    /// and its body's numbers; a face, a hold and a rest are told to a graph's, which has its own key.
    pub(crate) fn wants_evaluation(&mut self, ticks: f64, transform: Mat4) -> bool {
        self.take_time(ticks);
        let Some((controls, place)) = self.solved else { return true };
        if self.dt == 0.0 {
            return controls.weapon != self.controls.weapon;
        }
        controls != self.controls || place != transform || self.edited || !self.ik.is_settled()
    }

    /// Its clock is now at `ticks`: the next solve takes the time since it was last told.
    pub(crate) fn take_time(&mut self, ticks: f64) {
        let last = self.presented.replace(ticks);
        self.dt = last.map_or(0.0, |last| ((ticks - last).max(0.0) / f64::from(TICK_HZ)) as f32);
    }

    /// Solves `pose`, just sampled, for a character at `transform`. [`CharacterPose::finish`] comes
    /// after. Allocates nothing.
    pub(crate) fn solve(&mut self, pose: &mut CharacterPose, transform: Mat4) {
        self.solve_with_contact(pose, transform, None, 1.0);
    }

    pub(crate) fn set_launch_speed_before(&mut self, speed: f32) {
        self.ik.set_launch_speed_before(speed);
    }

    pub(crate) fn set_release(&mut self, airborne: bool, prepared: bool) {
        self.ik.set_airborne(airborne);
        self.ik.set_prepared_release(airborne && prepared);
    }

    pub(crate) fn set_moving_takeoff(&mut self, phase: Option<f32>) {
        self.ik.set_moving_takeoff(phase);
    }

    pub(crate) fn turn_support(&self) -> Option<usize> {
        self.ik.feet()?.turn_support()
    }

    pub(crate) fn ground_support(&self) -> Option<usize> {
        self.ik.feet()?.ground_support()
    }

    /// Applies the graph's contact and head-look policies while retaining the caller's controls.
    pub(crate) fn solve_with_contact(
        &mut self,
        pose: &mut CharacterPose,
        transform: Mat4,
        contact: Option<FootContact>,
        head_look_weight: f32,
    ) {
        let world_from_model = Affine3A::from_mat4(transform);
        let ground = &self.ground;
        let shown = if self.resting { 0.0 } else { 1.0 };
        let dt = self.dt;
        self.ik.solve_on_ground(
            pose,
            IkInput {
                dt,
                world_from_model,
                feet: FeetInput { weight: self.controls.feet * shown, ..FeetInput::default() },
                look: LookInput { target: self.controls.look_target, weight: self.controls.look * shown },
                weapon: self.controls.weapon,
            },
            contact.unwrap_or(self.foot_contact),
            head_look_weight,
            |at, settings| ground_under(ground, at, settings),
        );
        // Hands and feet on a face it climbs (M6 A16b), after the feet, which a climb has let go.
        let mut tally = RayTally::default();
        let face = self.face.filter(|_| !self.resting);
        self.ik.solve_on_face(pose, &world_from_model, face, dt, |probe| {
            let hit =
                ground.cast_ray_tallied(probe.from, probe.direction, probe.reach, &SCENERY, &mut tally)?;
            (hit.distance > 0.0).then_some(GroundHit { point: hit.point, normal: hit.normal })
        });
        // Hands on what a traversal move holds (M6 A18), after the face, which no such move climbs.
        let hands_on = self.hands_on.filter(|_| !self.resting).map(|aim| {
            aim.points(|from, direction, reach| {
                let hit = ground.cast_ray_tallied(from, direction, reach, &SCENERY, &mut tally)?;
                (hit.distance > 0.0).then_some(GroundHit { point: hit.point, normal: hit.normal })
            })
        });
        self.limb_rays = tally.rays;
        self.ik.solve_hands_on(pose, &world_from_model, hands_on, dt);
        self.solved = Some((self.controls, transform));
        self.edited = false;
        // A later solve in the same presented time, for a grip, must not take this time again.
        self.dt = 0.0;
    }

    /// The floor a character standing at `transform` lays its hair and cloth on (M5 C2), in its model's
    /// space: the ground the feet's own probes find, by their reach and their limit on steepness, under
    /// whichever foot stands lower, so at a stair's edge it's the step below and nothing hangs in the air
    /// over it. A foot's plane is its ankle's, or its ball's where the ankle finds none. `None` where
    /// neither foot finds ground, as the feet then let go of it: no floor, and the springs run as before.
    /// Allocates nothing.
    pub(crate) fn spring_floor(&self, pose: &mut CharacterPose, transform: Mat4) -> Option<SpringFloor> {
        let world_from_model = Affine3A::from_mat4(transform);
        let probes = self.ik.foot_probes(pose, &world_from_model)?;
        let settings = self.ik.feet()?.settings();
        let ground = |at: Vec3| {
            ground_under(&self.ground, at, settings).filter(|hit| hit.normal.y >= settings.min_normal_y)
        };
        let under = |probe: FootProbe| ground(probe.ankle).or_else(|| probe.ball.and_then(ground));
        let [left, right] = probes;
        let middle = (left.ankle + right.ankle) * 0.5;
        // How high a plane stands under the feet's middle.
        let height = |hit: &GroundHit| {
            hit.point.y
                - (hit.normal.x * (middle.x - hit.point.x) + hit.normal.z * (middle.z - hit.point.z))
                    / hit.normal.y
        };
        let hit = match (under(left), under(right)) {
            (Some(left), Some(right)) => {
                if height(&left) <= height(&right) {
                    left
                } else {
                    right
                }
            }
            (left, right) => left.or(right)?,
        };
        let model_from_world = world_from_model.inverse();
        let normal = model_from_world.transform_vector3(hit.normal).try_normalize()?;
        Some(SpringFloor { point: model_from_world.transform_point3(hit.point), normal })
    }
}

/// What a limb's ray on a face can meet: the world's scenery, never a character.
const SCENERY: QueryFilter = QueryFilter::new(Group::World.mask());

/// What a foot's probe finds: the world's scenery, from a little above it to a little below. Something
/// the probe starts inside isn't ground under a foot, so a foot in a wall lets go of the ground.
use sapphire_gameplay::body::{HandsAim, ground_under};

#[cfg(test)]
mod tests {
    use sapphire_anim::{
        AnimGraph, Clip, GraphBinding, GraphInput, GraphPlayer, Joint, JointTransform, Skeleton, Target,
    };
    use sapphire_assets::AssetId;
    use sapphire_assets::clip::DEFAULT_RATE;
    use sapphire_assets::rig::HumanBone;

    use super::*;
    use crate::anim_graph::ClipTable;
    use crate::bodies::GraphDriver;
    use crate::lookdev::FigureJoints;

    /// A humanoid facing +Z with its hips 0.9 m up and its ankles 0.1 m up, on a floor at 0.
    fn character_skeleton() -> Skeleton {
        const ANKLE: f32 = 0.1;
        let joint = |parent: Option<u16>, translation: [f32; 3]| Joint {
            name: String::new(),
            parent,
            rest: JointTransform { translation, ..JointTransform::IDENTITY },
        };
        let shin = (0.9 - ANKLE) * 0.5;
        let joints = [
            joint(None, [0.0, 0.9, 0.0]),
            joint(Some(0), [0.0, 0.8, 0.0]),
            joint(Some(0), [0.1, 0.0, 0.0]),
            joint(Some(2), [0.0, -shin, 0.03]),
            joint(Some(3), [0.0, -shin, -0.03]),
            joint(Some(4), [0.0, -ANKLE * 0.6, 0.13]),
            joint(Some(0), [-0.1, 0.0, 0.0]),
            joint(Some(6), [0.0, -shin, 0.03]),
            joint(Some(7), [0.0, -shin, -0.03]),
            joint(Some(8), [0.0, -ANKLE * 0.6, 0.13]),
        ];
        Skeleton::new(&joints)
    }

    fn character() -> (CharacterPose, IkRig) {
        let bytes = character_skeleton().to_cooked().expect("cooked");
        let skeleton = Skeleton::read(&bytes).expect("a valid skeleton");
        let pose = CharacterPose::new(skeleton, &[], &[], Vec::new());
        let rig = rig_of(&pose);
        (pose, rig)
    }

    fn rig_of(pose: &CharacterPose) -> IkRig {
        let bones = [
            (HumanBone::Hips, 0),
            (HumanBone::Head, 1),
            (HumanBone::LeftUpperLeg, 2),
            (HumanBone::LeftLowerLeg, 3),
            (HumanBone::LeftFoot, 4),
            (HumanBone::LeftToes, 5),
            (HumanBone::RightUpperLeg, 6),
            (HumanBone::RightLowerLeg, 7),
            (HumanBone::RightFoot, 8),
            (HumanBone::RightToes, 9),
        ];
        IkRig::new(pose, &bones, Vec3::ZERO, None, 0.0)
    }

    fn world_from(colliders: Vec<StaticCollider>) -> Arc<PhysicsWorld> {
        Arc::new(PhysicsWorld::new(colliders, 0).expect("valid colliders"))
    }

    fn block(id: u32, half: Vec3, middle: Vec3, turn: Quat) -> StaticCollider {
        StaticCollider {
            id: sapphire_physics::ColliderId(id),
            shape: StaticShape::Convex(Shape::Box { half_extents: half }),
            pose: Pose::new(middle, turn),
            memberships: Group::World.mask(),
        }
    }

    fn floor() -> StaticCollider {
        block(0, Vec3::new(30.0, 0.5, 30.0), Vec3::new(0.0, -0.5, 0.0), Quat::IDENTITY)
    }

    /// Solves `pose` on `world` for a character at `transform`, long enough for everything to settle.
    fn stand(world: &Arc<PhysicsWorld>, transform: Mat4) -> (CharacterPose, IkDriver) {
        let (mut pose, rig) = character();
        let mut driver = IkDriver::new(
            rig,
            world.clone(),
            IkControls::default(),
            CharacterMotion::shipped(),
            BodyTuning::shipped(),
        );
        for tick in 0..120 {
            pose.reset();
            assert!(driver.wants_evaluation(f64::from(tick), transform) || driver.ik.is_settled());
            driver.solve(&mut pose, transform);
            pose.finish();
        }
        (pose, driver)
    }

    /// The ground straight below `at` in `world`, however far.
    fn below(world: &PhysicsWorld, at: Vec3) -> (f32, Vec3) {
        let filter = QueryFilter::new(Group::World.mask());
        let hit =
            world.cast_ray(Vec3::new(at.x, 20.0, at.z), Vec3::NEG_Y, 40.0, &filter).expect("there's ground");
        (hit.point.y, hit.normal)
    }

    const FEET: [usize; 2] = [4, 8];

    /// How far `pose`'s feet stand from what's under them, along the ground's normal, less the ankle's
    /// height.
    fn sole_gaps(pose: &CharacterPose, world: &PhysicsWorld, transform: Mat4) -> [f32; 2] {
        FEET.map(|foot| {
            let at = transform.transform_point3(Vec3::from(pose.model()[foot].translation));
            let (height, normal) = below(world, at);
            (at.y - height) * normal.y - 0.1
        })
    }

    /// A character stands on a slope as the controller leaves it, its capsule's round foot hovering;
    /// both soles land on the slope. M2 G1's gap, with the real capsule and casts.
    #[test]
    fn a_capsule_on_a_slope_and_feet_on_the_slope() {
        let ground = IkGround::Slope;
        let world = Arc::new(ground.world());
        let root = IkGround::stand(&world, 0.0, 0.0);
        let hover = CAPSULE_RADIUS * (1.0 / SLOPE_DEGREES.to_radians().cos() - 1.0);
        let over = root - SLOPE_RISE;
        assert!((over - hover).abs() < 2e-3, "the capsule hovers {over} m, as G1 worked out: {hover}");
        let transform = Mat4::from_translation(Vec3::new(0.0, root, 0.0));
        let (pose, driver) = stand(&world, transform);
        for gap in sole_gaps(&pose, &world, transform) {
            assert!(gap.abs() < 3e-3, "{gap} m off the slope");
        }
        assert!(driver.ik.is_settled());
        // And without IK they aren't.
        let (mut plain, _) = character();
        plain.reset();
        plain.finish();
        assert!(sole_gaps(&plain, &world, transform).iter().any(|gap| gap.abs() > 0.03));
    }

    /// A character playing a graph, on `world`, in the rest pose of a clip with nothing in it.
    fn on_a_graph(
        world: &Arc<PhysicsWorld>,
        skeleton: &sapphire_anim::ArchivedSkeleton,
        table: &ClipTable<'_>,
        id: AssetId,
    ) -> GraphDriver {
        let mut graph = AnimGraph::from_document(
            r#"(type: "sapphire::assets::AnimGraph", version: 1, data: (
                clips: [(name: "idle", source: "15af86bb-67b3-4208-bc54-1618aabf450b")],
                locomotion: (start: "ground", states: [
                    (name: "ground", plays: Clip(clip: "idle", looping: true)),
                ]),
            ))"#,
        )
        .expect("a good document");
        graph.resolve(|_| id);
        let program = graph.compile_for(Target::COOKED).expect("it compiles");
        let binding = GraphBinding::from_program(&program, skeleton, None, 0, table).expect("it binds");
        let pose = CharacterPose::new(skeleton, &[], &[], Vec::new());
        let rig = rig_of(&pose);
        let joints = FigureJoints::of_joints(&pose, 1, 0.0, FEET);
        let player = GraphPlayer::new(Arc::new(binding), pose, 1);
        GraphDriver::new(player, joints).with_ik(IkDriver::new(
            rig,
            world.clone(),
            IkControls::default(),
            CharacterMotion::shipped(),
            BodyTuning::shipped(),
        ))
    }

    /// `--graph` with `--ik on`: the graph's pose takes a solve each frame it moves, over what the graph
    /// made and not over the last solve, and a frozen graph holds every bit, however its target and grip
    /// move: a grip waits for the thaw.
    #[test]
    fn a_graph_takes_ik_over_its_pose_and_a_frozen_one_holds_it() {
        let curb = block(1, Vec3::new(1.0, 0.06, 2.0), Vec3::new(1.03, 0.06, 0.0), Quat::IDENTITY);
        let world = world_from(vec![floor(), curb]);
        let skeleton_bytes = character_skeleton().to_cooked().expect("cooked");
        let skeleton = Skeleton::read(&skeleton_bytes).expect("a valid skeleton");
        let clip = Clip {
            name: "idle".to_owned(),
            skeleton: Some(AssetId::from_bytes([9; 16])),
            joint_count: 10,
            rate: DEFAULT_RATE,
            ticks: 60,
            ..Clip::default()
        };
        let clip_bytes = clip.to_cooked().expect("cooked");
        let id = AssetId::from_bytes([8; 16]);
        let table =
            ClipTable::new(0, [(id, Some(Clip::read(&clip_bytes).expect("a valid clip")))].into_iter());
        let mut driver = on_a_graph(&world, skeleton, &table, id);
        let place = Mat4::IDENTITY;
        let frame = |ticks: f64| GraphInput { ticks, ..GraphInput::default() };

        for tick in 0..120 {
            assert!(driver.pose_frame(&frame(f64::from(tick)), &table, place));
        }
        let gaps = sole_gaps(driver.played().pose(), &world, place);
        assert!(gaps.iter().all(|gap| gap.abs() < 3e-3), "on the curb and the floor: {gaps:?}");
        // A second run's solve on the same clip lands where the first did: nothing compounds.
        let settled = driver.played().pose().locals().to_vec();
        assert!(driver.pose_frame(&frame(120.0), &table, place));
        assert_eq!(driver.played().pose().locals(), settled);

        // Frozen, with everything that could tempt it moved.
        let ik = driver.ik_mut().expect("it has IK");
        ik.set_controls(IkControls {
            look_target: Some(Vec3::new(5.0, 1.5, 0.0)),
            weapon: Some(HeldWeapon {
                place: sapphire_anim::WeaponPlace::Model(Affine3A::IDENTITY),
                main: sapphire_anim::Hand::Right,
                main_grip: None,
                off_grip: None,
            }),
            ..ik.controls()
        });
        assert!(!driver.pose_frame(&frame(120.0), &table, place));
        assert_eq!(driver.played().pose().locals(), settled);

        // With the thaw, the look takes it up.
        assert!(driver.pose_frame(&frame(150.0), &table, place));
        assert_ne!(driver.played().pose().locals(), settled);
    }

    /// In the air the feet go as animated, and a cut starts the ground over as it does the springs.
    #[test]
    fn a_graphs_jump_lets_the_feet_go_and_a_cut_starts_the_ground_over() {
        let world =
            world_from(vec![block(0, Vec3::new(30.0, 0.5, 30.0), Vec3::new(0.0, -0.3, 0.0), Quat::IDENTITY)]);
        let skeleton_bytes = character_skeleton().to_cooked().expect("cooked");
        let skeleton = Skeleton::read(&skeleton_bytes).expect("a valid skeleton");
        let clip = Clip {
            name: "idle".to_owned(),
            skeleton: Some(AssetId::from_bytes([9; 16])),
            joint_count: 10,
            rate: DEFAULT_RATE,
            ticks: 60,
            ..Clip::default()
        };
        let clip_bytes = clip.to_cooked().expect("cooked");
        let id = AssetId::from_bytes([8; 16]);
        let table =
            ClipTable::new(0, [(id, Some(Clip::read(&clip_bytes).expect("a valid clip")))].into_iter());
        let mut driver = on_a_graph(&world, skeleton, &table, id);
        let place = Mat4::IDENTITY;
        let foot = |driver: &GraphDriver| driver.played().pose().model()[FEET[0]].translation.y;
        for tick in 0..120 {
            driver.pose_frame(&GraphInput { ticks: f64::from(tick), ..GraphInput::default() }, &table, place);
        }
        let standing = foot(&driver);
        assert!(
            (standing - 0.3).abs() < 3e-3,
            "the floor's raised 0.2 m under an ankle 0.1 m up: {standing}"
        );

        let airborne = |ticks: f64| GraphInput {
            ticks,
            locomotion: sapphire_anim::LocomotionInput { grounded: false, ..Default::default() },
            ..GraphInput::default()
        };
        for tick in 120..240 {
            driver.pose_frame(&airborne(f64::from(tick)), &table, place);
        }
        assert!((foot(&driver) - 0.1).abs() < 1e-3, "as animated: {}", foot(&driver));

        for tick in 240..360 {
            driver.pose_frame(&GraphInput { ticks: f64::from(tick), ..GraphInput::default() }, &table, place);
        }
        assert!((foot(&driver) - 0.3).abs() < 3e-3);
        let teleports = driver.played().teleports();
        let cut = GraphInput { ticks: 360.0, cut: true, ..GraphInput::default() };
        assert!(driver.pose_frame(&cut, &table, place));
        assert_eq!(driver.played().teleports(), teleports + 1);
        assert_eq!(driver.springs_saw(), teleports + 1);
    }

    /// The most a foot moves in one tick when IK comes back to a character that rested (M5 C1): in
    /// meters, against the 0.12 m curb it climbs back onto, which a snap would cover in one tick.
    const RETURN_STEP: f32 = 0.02;

    /// A character too far for its feet lets them go, onto its clip, and casts for nothing once they
    /// have; coming back near, they ease back onto the curb over the feet's fade, never more than
    /// [`RETURN_STEP`] a tick, and stand where they stood before.
    #[test]
    fn resting_feet_let_go_and_come_back_without_a_pop() {
        let curb = block(1, Vec3::new(1.0, 0.06, 2.0), Vec3::new(1.03, 0.06, 0.0), Quat::IDENTITY);
        let world = world_from(vec![floor(), curb]);
        let skeleton_bytes = character_skeleton().to_cooked().expect("cooked");
        let skeleton = Skeleton::read(&skeleton_bytes).expect("a valid skeleton");
        let clip = Clip {
            name: "idle".to_owned(),
            skeleton: Some(AssetId::from_bytes([9; 16])),
            joint_count: 10,
            rate: DEFAULT_RATE,
            ticks: 60,
            ..Clip::default()
        };
        let clip_bytes = clip.to_cooked().expect("cooked");
        let id = AssetId::from_bytes([8; 16]);
        let table =
            ClipTable::new(0, [(id, Some(Clip::read(&clip_bytes).expect("a valid clip")))].into_iter());
        let mut driver = on_a_graph(&world, skeleton, &table, id);
        let place = Mat4::IDENTITY;
        let frame = |ticks: u32| GraphInput { ticks: f64::from(ticks), ..GraphInput::default() };
        let foot = |driver: &GraphDriver| driver.played().pose().model()[FEET[0]].translation.y;
        for tick in 0..120 {
            driver.pose_frame(&frame(tick), &table, place);
        }
        let on_the_curb = foot(&driver);
        assert!(on_the_curb > 0.2, "up the curb: {on_the_curb}");

        driver.ik_mut().expect("it has IK").set_resting(true);
        let mut last = on_the_curb;
        let mut largest = 0.0_f32;
        for tick in 120..240 {
            driver.pose_frame(&frame(tick), &table, place);
            largest = largest.max((foot(&driver) - last).abs());
            last = foot(&driver);
        }
        assert!((last - 0.1).abs() < 1e-3, "as animated once it's let go: {last}");
        assert!(largest <= RETURN_STEP, "letting go moved a foot {largest} m in a tick");

        driver.ik_mut().expect("it has IK").set_resting(false);
        largest = 0.0;
        for tick in 240..360 {
            driver.pose_frame(&frame(tick), &table, place);
            largest = largest.max((foot(&driver) - last).abs());
            last = foot(&driver);
        }
        assert!(largest <= RETURN_STEP, "coming back moved a foot {largest} m in a tick");
        assert!((last - on_the_curb).abs() < 3e-3, "back on the curb: {last} against {on_the_curb}");
    }

    /// One foot up a curb.
    #[test]
    fn a_curb_under_one_foot() {
        let curb = block(1, Vec3::new(1.0, 0.06, 2.0), Vec3::new(1.03, 0.06, 0.0), Quat::IDENTITY);
        let world = world_from(vec![floor(), curb]);
        let transform = Mat4::IDENTITY;
        let (pose, _) = stand(&world, transform);
        assert_eq!(sole_gaps(&pose, &world, transform).map(|gap| gap.abs() < 3e-3), [true, true]);
        assert!(pose.model()[4].translation.y > pose.model()[8].translation.y + 0.1);
    }

    /// Facing up a flight of stairs with one foot on each of two treads, and walking onto them: every
    /// foot stands on the tread it's over, wherever the character stands on the flight.
    #[test]
    fn a_flight_of_stairs() {
        // Rises of 0.15 and treads of 0.3 m, going up toward +Z from z 0.
        let mut colliders = vec![floor()];
        for tread in 0..8 {
            let top = 0.15 * (tread + 1) as f32;
            let half = Vec3::new(2.0, top * 0.5, 0.15);
            let middle = Vec3::new(0.0, top * 0.5, 0.15 + 0.3 * tread as f32);
            colliders.push(block(tread + 1, half, middle, Quat::IDENTITY));
        }
        let world = world_from(colliders);
        let filter = QueryFilter::new(Group::World.mask());
        let shape = Shape::Capsule { half_height: 0.5, radius: CAPSULE_RADIUS };
        for step in 0..24 {
            // Where the capsule rests, as it climbs.
            let z = -0.2 + step as f32 * 0.1;
            let hit = world
                .cast_shape(&shape, Pose::at(Vec3::new(0.0, 8.0, z)), Vec3::NEG_Y, 16.0, &filter)
                .expect("ground");
            let root = 8.0 - hit.distance - CAPSULE_HEIGHT * 0.5;
            let transform = Mat4::from_translation(Vec3::new(0.0, root, z));
            let (pose, _) = stand(&world, transform);
            for foot in FEET {
                let at = transform.transform_point3(Vec3::from(pose.model()[foot].translation));
                let ball = transform.transform_point3(Vec3::from(pose.model()[foot + 1].translation));
                let under = below(&world, at).0.max(below(&world, ball).0);
                assert!((at.y - 0.1 - under).abs() < 3e-3, "at {z}: {foot} at {at}, the tread at {under}");
            }
        }
    }

    /// A character walking through a run of ground doesn't jump, on screen.
    #[test]
    fn feet_stay_smooth_walking_onto_a_step() {
        let curb = block(1, Vec3::new(2.0, 0.08, 2.0), Vec3::new(0.0, 0.08, 2.5), Quat::IDENTITY);
        let world = world_from(vec![floor(), curb]);
        let (mut pose, rig) = character();
        let mut driver = IkDriver::new(
            rig,
            world.clone(),
            IkControls::default(),
            CharacterMotion::shipped(),
            BodyTuning::shipped(),
        );
        let mut last = None;
        for tick in 0..240 {
            let z = tick as f32 * (2.0 / 60.0);
            let transform = Mat4::from_translation(Vec3::new(0.0, 0.0, z));
            pose.reset();
            driver.wants_evaluation(f64::from(tick), transform);
            driver.solve(&mut pose, transform);
            pose.finish();
            let at = transform.transform_point3(Vec3::from(pose.model()[4].translation)).y;
            if let Some(last) = last {
                let moved: f32 = at - last;
                // A 16 cm rise eases in over about 8 ticks, its first a quarter of the way.
                assert!(moved.abs() < 0.05, "tick {tick}: the ankle jumped {moved} m");
            }
            last = Some(at);
        }
    }

    /// Nothing a target does moves a frozen character, so nothing is asked for; a grip is.
    #[test]
    fn its_own_key_under_a_clock_that_stands_and_one_that_runs() {
        let world = Arc::new(IkGround::Flat.world());
        let (mut pose, rig) = character();
        let target = Vec3::new(1.0, 1.5, 2.0);
        let controls = IkControls { look_target: Some(target), ..IkControls::default() };
        let mut driver =
            IkDriver::new(rig, world, controls, CharacterMotion::shipped(), BodyTuning::shipped());
        let place = Mat4::IDENTITY;
        assert!(driver.wants_evaluation(0.0, place), "its first");
        for tick in 1..240 {
            driver.wants_evaluation(f64::from(tick), place);
            pose.reset();
            driver.solve(&mut pose, place);
            pose.finish();
        }
        // Running, settled, with nothing new: no need.
        assert!(driver.ik.is_settled());
        assert!(!driver.wants_evaluation(240.0, place));
        // Frozen: the target moves, and nothing wants to run, however far.
        for step in 0..4 {
            let moved = target + Vec3::X * (step + 1) as f32;
            driver.set_controls(IkControls { look_target: Some(moved), ..controls });
            assert!(!driver.wants_evaluation(240.0, place), "frozen, step {step}");
        }
        // The clock moving on with a target moved under a held position: it follows.
        assert!(driver.wants_evaluation(241.0, place));
        pose.reset();
        driver.solve(&mut pose, place);
        // The character carried somewhere else, likewise.
        driver.set_controls(controls);
        for tick in 242..500 {
            driver.wants_evaluation(f64::from(tick), place);
            pose.reset();
            driver.solve(&mut pose, place);
        }
        assert!(!driver.wants_evaluation(500.0, place));
        assert!(driver.wants_evaluation(501.0, Mat4::from_translation(Vec3::X)));
    }

    /// An edit of the body's document shows on a character whose clip holds one position, once its clock runs:
    /// it settles where one built on the edited document stands.
    #[test]
    fn an_edited_body_solves_again_under_a_held_position() {
        let world = Arc::new(IkGround::Step.world());
        let place = Mat4::from_translation(Vec3::Y * IkGround::stand(&world, 0.0, 0.0));
        let mut edited = *BodyTuning::shipped();
        edited.feet.max_drop = 0.02;
        let settle = |pose: &mut CharacterPose, driver: &mut IkDriver, from: u32| {
            for tick in from..from + 240 {
                if driver.wants_evaluation(f64::from(tick), place) {
                    pose.reset();
                    driver.solve(pose, place);
                    pose.finish();
                }
            }
            assert!(driver.ik.is_settled());
        };
        let built = |body: &BodyTuning| {
            let (pose, rig) = character();
            let controls = IkControls::default();
            (pose, IkDriver::new(rig, world.clone(), controls, CharacterMotion::shipped(), body))
        };
        let (mut pose, mut driver) = built(BodyTuning::shipped());
        settle(&mut pose, &mut driver, 0);
        let before = pose.model()[0].translation.y;
        driver.set_body(&edited);
        assert!(!driver.wants_evaluation(239.0, place), "a frozen character holds its bytes");
        settle(&mut pose, &mut driver, 240);
        let (mut fresh, mut reference) = built(&edited);
        settle(&mut fresh, &mut reference, 0);
        let (hips, wanted) = (pose.model()[0].translation.y, fresh.model()[0].translation.y);
        assert!((before - wanted).abs() > 0.01, "the edit shows: {before} against {wanted}");
        assert!((hips - wanted).abs() < 1e-3, "the hips stand at {hips}, not {wanted}");
        assert!(!driver.wants_evaluation(480.0, place), "and it solves no more");
    }

    /// Casting from `evaluate_all`'s jobs needs this; a test rather than a comment, since a `Cell` in a
    /// world would lose it silently everywhere but here.
    #[test]
    fn jobs_can_share_a_physics_world() {
        fn sync_and_send<T: Sync + Send>() {}
        sync_and_send::<PhysicsWorld>();
        sync_and_send::<IkDriver>();
    }

    #[test]
    fn look_rejects_every_invalid_token() {
        for raw in ["1,bad,2,3", "1,,2,3", "1,2,3,", "NaN,2,3", "1,2"] {
            assert!(IkLook::parse(raw).is_err(), "{raw}");
        }
        assert!(matches!(IkLook::parse("1,2,3"), Ok(IkLook::Point(v)) if v == Vec3::new(1.0, 2.0, 3.0)));
    }

    #[test]
    fn grounds_parse_by_name_and_their_blocks_match_their_colliders() {
        for ground in IkGround::ALL {
            assert_eq!(IkGround::from_name(ground.name()), Some(ground));
            let world = ground.world();
            for block in ground.blocks() {
                // The top middle of each block's unit box is on what its colliders say is ground.
                let top = block.transform_point3(Vec3::Y);
                let (height, _) = below(&world, top);
                assert!((height - top.y).abs() < 1e-3, "{ground:?}: {top} against {height}");
            }
        }
        assert_eq!(IkGround::from_name("hill"), None);
    }
}
