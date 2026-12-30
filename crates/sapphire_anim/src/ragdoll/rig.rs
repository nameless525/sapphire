//! What a ragdoll needs besides a solver, so that each solver has only solving to do: [`RagdollRig`] reads a
//! character's pose into bodies that move as it moved, and writes bodies back into a pose; [`RagdollRest`] says when
//! they have come to rest.

use sapphire_body_pose::{CharacterPose, Transform};
use sapphire_math::det::{max, min, quat_conjugate, quat_from_mat3, quat_mul, quat_normalize, quat_rotate};
use sapphire_math::{Mat3, Mat4, Quat, Vec3};

use super::maths::{Frame, held, spin};
use super::{
    AIRBORNE_RESET, BodyGroup, BodyShape, GRAVITY, LEAST_INERTIA, MAX_FRAME_SECONDS, MAX_RAGDOLL_BODIES,
    MAX_SPEED, MAX_SPIN, MIN_FRAME_SECONDS, REACH, RagdollBody, RagdollError, RagdollJoint, RagdollProfile,
    SETTLE_AFTER, SETTLE_DAMPING, SETTLE_LIMIT, SETTLE_RAMP, SETTLED_SPEED, SETTLED_SPIN, SLEEP_DRIFT,
    SLEEP_SECONDS, SLEEP_TURN,
};

/// No body index: a joint no body drives.
const NONE: u16 = u16::MAX;

/// A body as a start finds it, in metres about [`RagdollRig::origin`] and along the world's axes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RagdollStart {
    pub position: Vec3,
    pub rotation: Quat,
    pub velocity: Vec3,
    pub spin: Vec3,
    /// Its shape in metres.
    pub shape: BodyShape,
    pub inverse_mass: f32,
    /// About the body's own axes.
    pub inverse_inertia: Vec3,
}

/// A profile on one character's skeleton. Its bodies' places are the solver's, which hands them over where they're
/// asked for: metres about [`Self::origin`], along the world's axes. Only [`Self::new`] allocates.
#[derive(Clone, Debug, PartialEq)]
pub struct RagdollRig {
    /// The profile's bodies, for their joints and offsets, their shapes in their joints' frames at rest, and
    /// its joints, with their anchors in the bodies' own.
    bodies: Vec<RagdollBody>,
    joints: Vec<RagdollJoint>,
    /// Each body's frame's scale since the last start: the world's metres to the model's units.
    scales: Vec<f32>,
    /// Each skeleton joint's parent, or [`NONE`], and the body that drives it, or [`NONE`].
    parents: Vec<u16>,
    driven: Vec<u16>,
    /// The pose it started from, which the joints no body drives keep.
    locals: Vec<Transform>,
    /// Scratch: each joint's frame in the model's space, as a pose is read or written.
    model: Vec<Frame>,
    before: Vec<Frame>,
    /// Fixed for a fall.
    origin: Vec3,
    /// The model's frame relative to `origin`.
    place: Frame,
    /// Each body's drive group (M6 A12), read from the rest pose at [`Self::new`].
    groups: Vec<BodyGroup>,
}

impl RagdollRig {
    /// `profile` on characters posed as `pose` is.
    pub fn new(profile: &RagdollProfile, pose: &CharacterPose) -> Result<Self, RagdollError> {
        let joints = pose.joint_count();
        profile.check(joints)?;
        let mut driven = vec![NONE; joints];
        for (index, body) in profile.bodies.iter().enumerate() {
            driven[usize::from(body.joint)] = index as u16;
        }
        // Each body's group, from where it lies at rest against the root.
        let mut model = vec![Frame::IDENTITY; joints];
        let parents: Vec<u16> =
            (0..joints).map(|joint| pose.parent(joint).map_or(NONE, |parent| parent as u16)).collect();
        walk(&parents, pose.rest(), &mut model);
        let middle = |body: &RagdollBody| {
            model[usize::from(body.joint)].compose(&Frame::rigid(body.offset, body.turn)).position
        };
        // A profile's shapes are in the model's units and a body's scale is its joint's, which a skeleton
        // authored in centimetres scales: each shape goes into its joint's frame, where the scale undoes it.
        // One within rounding of 1, as an exporter leaves, stays as it is, and so does the fall to the bit.
        let in_joint = |body: &RagdollBody| {
            let scale = model[usize::from(body.joint)].scale;
            let undo = if scale.is_normal() && (scale - 1.0).abs() > 1e-5 { 1.0 / scale } else { 1.0 };
            RagdollBody { shape: body.shape.scaled(undo), ..*body }
        };
        let root = &profile.bodies[0];
        let (root_middle, half_width) = (
            middle(root),
            match root.shape {
                BodyShape::Box { half_extents } => half_extents.x,
                BodyShape::Capsule { radius, .. } => radius,
            },
        );
        let groups = profile
            .bodies
            .iter()
            .enumerate()
            .map(|(index, body)| {
                let at = middle(body) - root_middle;
                if index == 0 {
                    BodyGroup::Torso
                } else if at.x.abs() > half_width {
                    BodyGroup::Arms
                } else if at.y < 0.0 {
                    BodyGroup::Legs
                } else {
                    BodyGroup::Torso
                }
            })
            .collect();
        Ok(Self {
            bodies: profile.bodies.iter().map(in_joint).collect(),
            joints: profile.joints.clone(),
            scales: vec![1.0; profile.bodies.len()],
            parents,
            driven,
            locals: pose.rest().to_vec(),
            model: vec![Frame::IDENTITY; joints],
            before: vec![Frame::IDENTITY; joints],
            origin: Vec3::ZERO,
            place: Frame::IDENTITY,
            groups,
        })
    }

    /// Reads a pose, `now`, placed in the world by `world_from_model`, into bodies that move as they moved from
    /// `before`, placed by `before_world_from_model`, over the `seconds` between them (0 for ones that start still).
    /// Hands `body` each in the profile's order.
    pub fn start(
        &mut self,
        (now, before, seconds): (&[Transform], &[Transform], f32),
        world_from_model: &Mat4,
        before_world_from_model: &Mat4,
        mut body: impl FnMut(usize, RagdollStart),
    ) {
        // A gravity step can be only a few micrometres. Compose both poses near zero
        // before differencing them, keeping near-origin placements in their original frame.
        // Eight-metre cells leave at most four metres on each axis at the start.
        self.origin = (world_from_model.w_axis.truncate() / 8.0).round() * 8.0;
        self.place_at(world_from_model);
        let mut placed_before = frame_of(before_world_from_model);
        placed_before.position -= self.origin;
        self.locals.copy_from_slice(now);
        walk(&self.parents, now, &mut self.model);
        walk(&self.parents, before, &mut self.before);
        for (index, profile) in self.bodies.iter().enumerate() {
            let offset = Frame::rigid(profile.offset, profile.turn);
            let joint = usize::from(profile.joint);
            let frame = self.place.compose(&self.model[joint]).compose(&offset);
            let was = placed_before.compose(&self.before[joint]).compose(&offset);
            self.scales[index] = frame.scale;
            let shape = profile.shape.scaled(frame.scale);
            let moving = seconds >= MIN_FRAME_SECONDS && seconds.is_finite();
            let (velocity, spin) = if moving {
                (
                    held((frame.position - was.position) / seconds, MAX_SPEED),
                    held(spin(was.rotation, frame.rotation, seconds), MAX_SPIN),
                )
            } else {
                (Vec3::ZERO, Vec3::ZERO)
            };
            body(
                index,
                RagdollStart {
                    position: frame.position,
                    rotation: frame.rotation,
                    velocity,
                    spin,
                    shape,
                    inverse_mass: 1.0 / profile.mass,
                    inverse_inertia: shape.inverse_inertia(profile.mass),
                },
            );
        }
    }

    /// Takes `target`, the locals of a pose placed at `world_from_model`, for the joints no body drives, and hands
    /// `body` each body's place in it.
    pub fn aim(
        &mut self,
        target: &[Transform],
        world_from_model: &Mat4,
        mut body: impl FnMut(usize, (Vec3, Quat)),
    ) {
        self.place_at(world_from_model);
        self.locals.copy_from_slice(target);
        walk(&self.parents, target, &mut self.before);
        for (index, profile) in self.bodies.iter().enumerate() {
            let frame = self
                .place
                .compose(&self.before[usize::from(profile.joint)])
                .compose(&Frame::rigid(profile.offset, profile.turn));
            body(index, (frame.position, frame.rotation));
        }
    }

    /// What each joint's child carries about its anchor, kilogram square metres: every body below it, by its mass and
    /// where `body` says it is. A drive as stiff as this times its angular frequency squared answers at that frequency.
    pub fn carried(&self, body: impl Fn(usize) -> (Vec3, Quat), carried: &mut [f32]) {
        // Summed from the leaves up (joints come parent before child). Positions are taken from the
        // root body's, so a fight a kilometre from the zone's origin sums the same metres as one beside it
        // (in the world's, the parallel-axis terms cancel in `f32`).
        let origin = body(0).0;
        let mut mass = [0.0_f32; MAX_RAGDOLL_BODIES];
        let mut moment = [Vec3::ZERO; MAX_RAGDOLL_BODIES];
        let mut square = [0.0_f32; MAX_RAGDOLL_BODIES];
        for (index, profile) in self.bodies.iter().enumerate() {
            let position = body(index).0 - origin;
            mass[index] = profile.mass;
            moment[index] = position * profile.mass;
            // A scalar drive represents all axes. Add the mean principal moment
            // to the point-mass term so a body centred on its anchor still turns.
            let moments = profile.shape.scaled(self.scales[index]).principal_moments(profile.mass);
            let centered = (moments.x + moments.y + moments.z) / 3.0;
            square[index] = position.length_squared() * profile.mass + centered;
        }
        for joint in self.joints.iter().rev() {
            let (parent, child) = (usize::from(joint.parent), usize::from(joint.child));
            mass[parent] += mass[child];
            moment[parent] += moment[child];
            square[parent] += square[child];
        }
        for (index, (inertia, joint)) in carried.iter_mut().zip(&self.joints).enumerate() {
            let (position, rotation) = body(usize::from(joint.parent));
            let anchor = position + quat_rotate(rotation, self.anchors(index)[0]) - origin;
            let child = usize::from(joint.child);
            *inertia = max(
                square[child] - 2.0 * anchor.dot(moment[child]) + mass[child] * anchor.length_squared(),
                1e-4,
            );
        }
    }

    /// Turns `locals`, a pose of the character it was made for, as `body` says its bodies lie: each bone a body
    /// drives turns as the body does, the root's moves with it too, and every other joint keeps the pose it
    /// started from or was last aimed at. With no bodies it writes that pose.
    pub fn write_pose(&mut self, body: Option<impl Fn(usize) -> (Vec3, Quat)>, locals: &mut [Transform]) {
        let undo = self.place.inverse();
        for joint in 0..self.locals.len() {
            let parent = match self.parents[joint] {
                NONE => Frame::IDENTITY,
                parent => self.model[usize::from(parent)],
            };
            let mut local = self.locals[joint];
            let driver = self.driven[joint];
            if let (true, Some(body)) = (driver != NONE, &body) {
                let index = usize::from(driver);
                let ((position, rotation), profile) = (body(index), &self.bodies[index]);
                let offset = Frame::rigid(profile.offset, profile.turn).inverse();
                let world = Frame { position, rotation, scale: self.scales[index] };
                let model = undo.compose(&world).compose(&offset);
                let undo_parent = quat_conjugate(parent.rotation);
                local.rotation = quat_normalize(quat_mul(undo_parent, model.rotation));
                if index == 0 {
                    local.translation =
                        quat_rotate(undo_parent, model.position - parent.position) / parent.scale;
                }
            }
            self.model[joint] = parent.then(&local);
            locals[joint] = local;
        }
    }

    /// Places the character at `world_from_model` from now on, as it is drawn: [`Self::write_pose`] writes the bones
    /// against it.
    pub fn place_at(&mut self, world_from_model: &Mat4) {
        self.place = frame_of(world_from_model);
        self.place.position -= self.origin;
    }

    /// The corner of the world the bodies' places are read from since the last start: near it, so that a fall far
    /// from the world's origin plays as it does beside it.
    #[must_use]
    pub fn origin(&self) -> Vec3 {
        self.origin
    }

    /// The profile's bodies, their shapes in their joints' frames.
    #[must_use]
    pub fn bodies(&self) -> &[RagdollBody] {
        &self.bodies
    }

    /// The profile's joints, their anchors in the model's units: [`Self::anchors`] has them in metres.
    #[must_use]
    pub fn joints(&self) -> &[RagdollJoint] {
        &self.joints
    }

    /// Joint `index`'s anchors in its parent and in its child, in metres since the last start.
    #[must_use]
    pub fn anchors(&self, index: usize) -> [Vec3; 2] {
        let joint = &self.joints[index];
        [
            joint.anchor_in_parent * self.scales[usize::from(joint.parent)],
            joint.anchor_in_child * self.scales[usize::from(joint.child)],
        ]
    }

    /// The pose it started from or was last aimed at, and the rest pose before either.
    #[must_use]
    pub fn pose(&self) -> &[Transform] {
        &self.locals
    }

    /// Each body's drive group.
    #[must_use]
    pub fn groups(&self) -> &[BodyGroup] {
        &self.groups
    }

    /// How many joints the skeleton has: the pose it reads and writes.
    #[must_use]
    pub fn joint_count(&self) -> usize {
        self.parents.len()
    }
}

/// When a ragdoll that lies on the ground settles, and when it sleeps: the rules in the module docs of
/// [`ragdoll`](super), whoever solves it.
#[derive(Clone, Debug, PartialEq)]
pub struct RagdollRest {
    /// Where every body lay as the ragdoll last began to keep still.
    still: Vec<(Vec3, Quat)>,
    asleep: bool,
    /// How long every body has kept within sleep's reach of where it lay, in the owner clock's seconds.
    calm: f32,
    /// How long it has lain on the ground since it started, was thrown or last left it, in the owner
    /// clock's seconds: frames on which a contact pushed.
    grounded: f32,
    /// How long since a contact last pushed, in the owner clock's seconds.
    aloft: f32,
    /// Whether a contact pushed in its last frame: only then does it settle.
    pub(super) touching: bool,
}

/// How a body lies and moves at a frame's end, for [`RagdollRest::frame`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RagdollMotion {
    pub position: Vec3,
    pub rotation: Quat,
    pub velocity: Vec3,
    pub spin: Vec3,
}

impl RagdollRest {
    /// For `bodies` bodies. Allocates; nothing after it does.
    #[must_use]
    pub fn new(bodies: usize) -> Self {
        Self {
            still: vec![(Vec3::ZERO, Quat::IDENTITY); bodies],
            asleep: false,
            calm: 0.0,
            grounded: 0.0,
            aloft: 0.0,
            touching: false,
        }
    }

    /// Awake, and on the ground for no time yet: what a start and a throw leave it. `bodies` are where they are.
    pub fn wake(&mut self, bodies: impl Iterator<Item = (Vec3, Quat)>) {
        self.asleep = false;
        self.calm = 0.0;
        self.grounded = 0.0;
        self.aloft = 0.0;
        self.touching = false;
        self.still.iter_mut().zip(bodies).for_each(|(still, body)| *still = body);
    }

    /// How hard it settles over the next frame, a second: nothing until it has lain on the ground a while, nor off it.
    #[must_use]
    pub fn settling(&self) -> f32 {
        let ramp = min(max((self.grounded - SETTLE_AFTER) / SETTLE_RAMP, 0.0), 1.0);
        if self.touching { SETTLE_DAMPING * ramp } else { 0.0 }
    }

    /// Takes a frame of `seconds` in which a contact pushed or didn't, and that left its bodies as `bodies`. Returns
    /// whether it fell asleep.
    pub fn frame(
        &mut self,
        seconds: f32,
        pushing: bool,
        bodies: impl Iterator<Item = RagdollMotion> + Clone,
    ) -> bool {
        self.touching = pushing;
        if pushing {
            self.grounded += seconds;
            self.aloft = 0.0;
        } else {
            self.aloft += seconds;
            if self.aloft >= AIRBORNE_RESET {
                self.grounded = 0.0;
            }
        }
        // Still: every body within reach of where it lay as the stillness began, or it begins again here.
        let near = cos_half(SLEEP_TURN);
        let still = bodies.clone().zip(&self.still).all(|(body, still)| {
            let [a, b] = [body.rotation, still.1];
            let alike = a.x * b.x + a.y * b.y + a.z * b.z + a.w * b.w;
            (body.position - still.0).length_squared() < SLEEP_DRIFT * SLEEP_DRIFT
                && (alike >= near || -alike >= near)
        });
        if still && pushing {
            self.calm += seconds;
        } else {
            self.calm = 0.0;
            for (still, body) in self.still.iter_mut().zip(bodies.clone()) {
                *still = (body.position, body.rotation);
            }
        }
        let settled = pushing
            && (self.grounded >= SETTLE_LIMIT
                || self.grounded >= SETTLE_AFTER + SETTLE_RAMP
                    && bodies.clone().all(|body| {
                        body.velocity.length_squared() < SETTLED_SPEED * SETTLED_SPEED
                            && body.spin.length_squared() < SETTLED_SPIN * SETTLED_SPIN
                    }));
        if self.calm >= SLEEP_SECONDS || settled {
            self.asleep = true;
        }
        self.asleep
    }

    /// Whether it has stopped: it steps nothing until it wakes.
    #[must_use]
    pub fn is_asleep(&self) -> bool {
        self.asleep
    }

    /// How long it has gone without a contact pushing, in seconds of the owner's clock.
    #[must_use]
    pub fn seconds_aloft(&self) -> f32 {
        self.aloft
    }
}

impl BodyShape {
    /// The furthest any point of it lies from its middle.
    #[must_use]
    pub fn reach(&self) -> f32 {
        match *self {
            Self::Capsule { half_height, radius } => half_height + radius,
            Self::Box { half_extents } => half_extents.length(),
        }
    }

    /// The box round everything a body of this shape may meet over a frame of `seconds` (at most
    /// [`MAX_FRAME_SECONDS`]): from where it is to where its speed and gravity would carry it, widened by its own size
    /// and the contacts' reach.
    #[must_use]
    pub fn swept_box(&self, position: Vec3, velocity: Vec3, seconds: f32) -> (Vec3, Vec3) {
        let seconds = min(seconds, MAX_FRAME_SECONDS);
        let travel = velocity * seconds + Vec3::new(0.0, -0.5 * GRAVITY * seconds * seconds, 0.0);
        let reach = Vec3::splat(self.reach() + REACH);
        let carried = position + travel;
        (position.min(carried) - reach, position.max(carried) + reach)
    }

    /// The points a body of this shape is told from the ground by, in its own frame, each with the radius round it: a
    /// capsule's ends, a box's corners.
    pub fn probes(self) -> impl Iterator<Item = (Vec3, f32)> {
        let (count, half, radius) = match self {
            Self::Capsule { half_height, radius } => (2, Vec3::Y * half_height, radius),
            Self::Box { half_extents } => (8, half_extents, 0.0),
        };
        (0..count).map(move |corner| {
            if count == 2 {
                return (if corner == 0 { half } else { -half }, radius);
            }
            let sign = |bit: u32| if corner & bit == 0 { -1.0 } else { 1.0 };
            (Vec3::new(half.x * sign(1), half.y * sign(2), half.z * sign(4)), radius)
        })
    }

    /// Principal moments about the centre of mass, in body space.
    fn principal_moments(self, mass: f32) -> Vec3 {
        match self {
            Self::Capsule { half_height, radius } => {
                // A cylinder as long as the capsule's segment and one radius more.
                let length = 2.0 * half_height + radius;
                let across = mass * (3.0 * radius * radius + length * length) / 12.0;
                Vec3::new(across, 0.5 * mass * radius * radius, across)
            }
            Self::Box { half_extents: h } => {
                let square = h * h;
                Vec3::new(square.y + square.z, square.x + square.z, square.x + square.y) * (mass / 3.0)
            }
        }
    }

    /// The inverse of a body's inertia about its axes, its least moment held to [`LEAST_INERTIA`] of its
    /// greatest.
    pub(super) fn inverse_inertia(self, mass: f32) -> Vec3 {
        let moments = self.principal_moments(mass);
        let least = moments.max_element() * LEAST_INERTIA;
        Vec3::new(1.0 / max(moments.x, least), 1.0 / max(moments.y, least), 1.0 / max(moments.z, least))
    }
}

/// Each joint's frame in the model's space for `locals`, in scalars.
fn walk(parents: &[u16], locals: &[Transform], model: &mut [Frame]) {
    for joint in 0..parents.len() {
        let parent = match parents[joint] {
            NONE => Frame::IDENTITY,
            parent => model[usize::from(parent)],
        };
        model[joint] = parent.then(&locals[joint]);
    }
}

/// A world-from-model matrix as a frame: its place, its turn and its scale (read from its first column,
/// as uniform).
pub(super) fn frame_of(matrix: &Mat4) -> Frame {
    let (x, y, z) = (matrix.x_axis.truncate(), matrix.y_axis.truncate(), matrix.z_axis.truncate());
    let scale = x.length();
    let rotation = if scale > 1e-9 {
        quat_from_mat3(&Mat3::from_cols(x / scale, y / y.length(), z / z.length()))
    } else {
        Quat::IDENTITY
    };
    Frame { position: matrix.w_axis.truncate(), rotation, scale: if scale > 1e-9 { scale } else { 1.0 } }
}

/// The cosine of half of `angle`, for comparing a turn's quaternion against it: `det`'s, so the same
/// everywhere.
fn cos_half(angle: f32) -> f32 {
    sapphire_math::det::sin_cos(0.5 * angle).1
}
