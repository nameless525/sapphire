//! Rigid bodies: crates and barrels that fall, stack, are pushed and come to rest, solved by Jolt.
//!
//! A world has none until [`PhysicsWorld::with_rigid_bodies`] makes room for them, and until then has no solver.
//! [`PhysicsWorld::step`] moves them all by one step. Between steps, and for every query and move, each is a body of the
//! world like a character or a hurtbox: [`RigidId::body`] is its [`BodyId`]. The solver's statics are the world's own.
//!
//! # Groups
//!
//! A rigid body is in [`Group::Prop`], and not in [`Group::World`], so that only a query or a character that takes props
//! meets it. Its filter says what may stop on it:
//!
//! - **A heavy one**'s takes [`Group::Character`]: a character stands on it and is stopped by it.
//! - **A light one**'s doesn't: a character walks through it, as far as its own move goes, and kicks it aside.
//!
//! In the solver a character that is in [`Group::Character`] meets both, if its own filter takes [`Group::Prop`], and
//! nothing pushes a character: it's where [`PhysicsWorld::move_and_collide`] left it. What it does to a heavy one it walks
//! into is the caller's, as a [`PhysicsWorld::push_rigid`].
//!
//! A light one meets the upright cylinder around a character's capsule, which pushes it level, all along its side, so that
//! it slides. One that the character comes down on goes aside, and so does one with a wall, a heavy body or another
//! character behind it, since neither side would give way. It takes the nearer side that has room, so it leaves a corner. One
//! that's shut in on every side is walked through, and ends up behind the character. A step leaves what a character touches no
//! faster than it was itself, or than the fastest of what touched it.
//!
//! The last of the marks a game may tell bodies apart by ([`GroupMask::mark`]) means nothing in the solver, which has it for
//! itself.
//!
//! # Parts
//!
//! A body is one convex shape, or up to [`MAX_RIGID_PARTS`] of them that hold together and never meet each other
//! ([`RigidParts`]): a table's top and its legs.
//!
//! - **To the solver it's one body,** with the mass and the turning of all its parts. What slides over parts that lie flush
//!   slides as over one. See the limits below.
//! - **To a query and a move each part is a body of the world,** numbered over the rigid body's own ID
//!   ([`RigidId::part`]), so a hit says which. The first has the ID that a body of one part has. A query that leaves out
//!   [`RigidId::body`] leaves out every part.
//! - **Where a body is** is where its own space begins, the space its parts are placed in, wherever in it its mass lies.
//!   Only the solver goes by the middle of its mass. [`RigidBody::middle`] is where that is, and [`RigidState::velocity`]
//!   is how fast that moves, so how fast any other point does is asked of [`RigidBody::velocity_at`].
//! - **A light one has one part.** What a character does to it, at walls and in rows, goes by a single shape.
//!
//! # What a step depends on
//!
//! The world's contents, the numbers of its rigid bodies and of its statics, since the solver goes in an order of their
//! numbers, and the steps these bodies have been through together: a stack stands on what held it in the step before. What
//! was in the world before them changes nothing, nor does the order they or the characters came in, nor the room the world
//! was made with. The exception is a step that had too little of it, and says so: which contacts it drops does depend on
//! that.
//!
//! A body added, removed or pushed changes only what it touches or lies near. A character that comes or goes may also wake
//! what's near those of a higher [`BodyId`], and restarts the contacts of awake bodies that touch them.
//!
//! [`PhysicsWorld::write_canonical`] has each body as it stands, and not those contacts, how long a body has been still,
//! or the velocity a character was given for the next step. So two worlds with equal bytes can still part later.
//!
//! # Limits of the solver
//!
//! - A body's middle never passes a static collider it meets, at any speed, but for one it starts in. An end of it may,
//!   where a fast one lands on the other, and is pushed out again in the steps after.
//! - A mesh and a height field hold a body on the front of their triangles alone: up, for ground. Queries meet both sides.
//!   A body whose middle is put in under the ground falls.
//! - A body slides over a mesh, a height field and from one field to the next as over one surface. Over boxes and meshes
//!   that lie flush it does so on a level floor and a gentle ramp. Of 60 kicked down a ramp of flush boxes at 5 m/s, a
//!   crate of 0.5 m hopped over 2 cm in none at 10 degrees, 3 at 20 and 10 at 30, and a ball of 0.6 m in 8, 15 and none.
//! - It still catches on a wall of flush boxes. It can catch where a height field meets a box or a mesh, and on a mesh so
//!   fine that over 40 of its squares lie under the body side by side.
//! - A light box kicked at up to 8 m/s rises no more than 5 cm off level ground, against a wall too, and a barrel, which
//!   tumbles, 15 cm.
//! - It trips over a kerb. Of 1,000 of a shape kicked over one of 10 cm at 6 m/s, 95 in 100 rose less than 20 cm if they were
//!   boxes and 54 if they were barrels, and the worst 31 and 87. At 8 m/s the worst rose 69 cm and 1.5 m.
//! - A light box kicked against a wall at 8 m/s may rest up to 4 cm in the character's side. The solver leaves 2 cm of any
//!   touch. The rest isn't accounted for.
//! - A light one can stay in the character:
//!   - One that's shut in on every side is walked through. One wider than the character ends up behind it, and a smaller one
//!     can stay in it for as long as the character stands at the wall.
//!   - In a corner sharper than a right angle. At 8 m/s 208 of 400 did at 60° and 263 at 45°, by up to 11 and 35 cm, and
//!     at 2 m/s 5 and 20, by 6 cm at most.
//!   - A tile lying at a wall whose foot is level with the floor. At 8 m/s, of 1,000 of 4, 6 and 10 cm thick, 21, 11 and
//!     none did, up to 31 cm deep, and hardly any where the wall goes 10 cm into the ground.
//!   - Between boxes laid flush, at 8 m/s. In a corner of them up to 2 of 400 balls did. In a corridor of them that
//!     leaves a crate a centimetre or less, up to 2 of 200 were walked through, and it's up to 15 cm in while it's shoved.
//!   - Of several loose crates in a corner some are still in it when it stops, the more the faster it came. They leave it
//!     within 2 s, but for 2 of 400 by 14 cm.
//! - Of light ones in a row or a heap at a wall one is squeezed up. Of 5,040 piles of 2 to 20 at each speed, one rose over
//!   50 cm in 1 at 2 m/s, 7 at 4 and 56 at 8, and the worst 55 cm, 68 cm and 1 m. Of as many that a character jumped into
//!   at 8 m/s, 5 sent one over a metre up, and the worst 1.3 m. What throws one still moves it for a step, by up to 15 cm.
//! - One that outweighs the next 32 before it together is pushed as if it could go. At a wall it's driven some metres up.
//! - One that's pushed at others as heavy as it is goes aside, in the open too, or stays where it is while the character
//!   walks through. Its middle is in the character for a moment then, for 4 steps at most at 2 m/s, and 9 at 8.
//! - A blow that reaches a light one through another at rest gives it less while a character touches it: 1.6 m/s in place of
//!   2.5, where all three were light.
//! - While a character touches one of a pile, what comes from further off than the next prop throws none of it up faster than
//!   1 m/s. A crate on one end of a light plank goes 44 cm up and not 2.3 m when 100 kg falls 1 m onto the other. A blow of
//!   6 m/s under a stack takes it 30 cm up in place of 1.5 to 2 m.
//! - A light one at a wall that's clipped by more than about 2 cm is carried along the wall at the walker's pace. One that
//!   goes aside begins with a jump, of 8 cm as a rule and up to 18 at 8 m/s. A barrel that leans in a corner may sink
//!   slowly, to be put back 10 cm at once.
//! - A body a few centimetres thick, or one that lands on its very edge, can sink into a crack of under 2 mm between two
//!   boxes.
//! - Of bodies of several parts:
//!   - A crack of 1 mm or more between two parts trips what slides over it, as one between two static boxes does: a crate at
//!     4 m/s hops 19 cm. Half a millimetre doesn't.
//!   - On a slope of 25 degrees or more a crate may hop 8 cm at a joint, as over static boxes that lie flush.
//!   - Two in a heap can come to rest in each other. Of 240 heaps of 12 tables, benches, chairs and crates, 34 did by over
//!     3 cm, and the worst by 8.
//!   - One cube of 147 thrown down at 25 m/s went through a joint, and none at 15.
//!   - One made of flush parts that itself slides over gaps between static boxes goes less far than one board.

use glam::{DVec3, Quat, Vec3};
use sapphire_colliders::{CollisionGroups, Group, GroupMask};
use sapphire_jolt_sys::Status;
use sapphire_math::det;
use sapphire_math::float_state::DefaultFloats;

use crate::native::rigid::{NativeSolids, middle_of, takes_character};
use crate::shape::{Pose, Shape};
use crate::stats::{Counters, SolverCounts};
use crate::world::{BodyEntry, BodyId, PhysicsWorld, WorldError, write_f64s, write_floats, write_shape};

mod parts;

pub use parts::{MAX_RIGID_PARTS, RigidPart, RigidParts};

/// m/s², down.
pub const GRAVITY: f32 = 9.81;

/// Every static collider's friction. Of two that touch it's the geometric mean.
pub const STATIC_FRICTION: f32 = 0.5;

/// m: the most for a radius or a half extent of a rigid body, or of a character among them. No part of several reaches
/// further than this from the body's place, along any axis of its space.
pub const MAX_RIGID_SIZE: f32 = 100.0;

/// The most rigid bodies a world has room for. Its statics' numbers in the solver begin here, so a step doesn't depend on
/// [`RigidLimits::bodies`], and another value here changes what every world of rigid bodies does.
pub const MAX_RIGID_BODIES: u32 = 256;

/// The first of the rigid bodies' [`BodyId`]s, which go up to twice this: over any actor's, and under the hurtboxes'.
const FIRST_BODY: u32 = 1 << 30;

/// A part's place among its body's is in the bits from here up to that one.
const PART_BITS: u32 = 27;

const _: () = assert!(MAX_RIGID_PARTS << PART_BITS == FIRST_BODY as usize);

/// A rigid body's number, chosen by whoever adds it, from 0 to [`RigidLimits::bodies`] less one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RigidId(pub u32);

impl RigidId {
    /// What a query that hits it says it hit, or that hits its first part.
    #[must_use]
    pub const fn body(self) -> BodyId {
        self.part(0)
    }

    /// What a query that hits this part of it says it hit, by its place among [`RigidDesc::parts`]. So among equal hits
    /// the earlier parts come first, those of other rigid bodies too, and then the lower number.
    #[must_use]
    pub const fn part(self, part: usize) -> BodyId {
        BodyId(FIRST_BODY | (part as u32) << PART_BITS | self.0)
    }

    /// The rigid body a hit is on, if it's one.
    #[must_use]
    pub const fn from_body(body: BodyId) -> Option<Self> {
        match Self::part_of(body) {
            Some((id, _)) => Some(id),
            None => None,
        }
    }

    /// The rigid body a hit is on, if it's one, and the part's place among [`RigidDesc::parts`].
    #[must_use]
    pub const fn part_of(body: BodyId) -> Option<(Self, usize)> {
        if body.0 >> 30 != 1 {
            return None;
        }
        let part = (body.0 - FIRST_BODY) >> PART_BITS;
        Some((Self(body.0 & ((1 << PART_BITS) - 1)), part as usize))
    }
}

/// The room a world has for rigid bodies. It's all taken when the world is made, so a step takes none.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RigidLimits {
    /// 1 to [`MAX_RIGID_BODIES`].
    pub bodies: u32,
    /// For bodies of several parts, all of their parts together, up to [`MAX_RIGID_PARTS`] for each of
    /// [`MAX_RIGID_BODIES`]. A body of one part takes none of it, and one that [`PhysicsWorld::remove_rigid_under`] took
    /// out keeps what it took.
    pub parts: u32,
    /// Room for this many pairs of bodies near enough to touch in one step, 4 to 262,144. It's no limit by itself:
    /// pairs share their room with contacts, so a step has more of them wherever contacts are fewer than
    /// [`Self::contacts`] or have under four points each, and leaves pairs out only once all of it is taken.
    pub pairs: u32,
    /// Pairs of surfaces that touch, 4 to 131,072. A step takes no more.
    pub contacts: u32,
    /// Characters that push them. Twice as many, the static colliders and [`MAX_RIGID_BODIES`] together, at most 65,536.
    pub characters: u32,
}

/// A rigid body to add.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RigidDesc {
    /// One alone sits at the body's own place. None of its sizes is over [`MAX_RIGID_SIZE`].
    pub parts: RigidParts,
    /// Where it goes in, at rest and awake.
    pub pose: Pose,
    /// See the [module docs](self#groups).
    pub groups: CollisionGroups,
    /// kg, 0.1 to 1,000,000, spread evenly through the shape, or through several by [`RigidPart::share`].
    pub mass: f32,
    /// 0 to 100. Of two that touch it's the geometric mean.
    pub friction: f32,
    /// How much of its speed a bounce gives back, 0 to 1. Of two that touch it's the larger, and a static's is 0.
    pub restitution: f32,
    /// The share of its velocity it loses in a second, 0 to 100.
    pub damping: f32,
    /// The same of its spin.
    pub spin_damping: f32,
}

impl RigidDesc {
    /// Whether a world with room for it takes a body like this as `id`, or what [`PhysicsWorld::add_rigid`] would say.
    /// Needs no world, so nothing has to be made for one that it won't take.
    pub fn check(&self, id: RigidId) -> Result<(), WorldError> {
        let _floats = DefaultFloats::hold();
        self.middle(id).map(drop)
    }

    /// The middle of its mass in its own space, if it's one that a world takes.
    fn middle(&self, id: RigidId) -> Result<Vec3, WorldError> {
        let problem = |problem| Err(WorldError::InvalidRigidParts { id, problem });
        if let [only] = &self.parts[..] {
            if only.pose != Pose::IDENTITY {
                return problem("one part alone sits at the body's own place");
            }
            // It has all of the mass, whatever this says, but what's wrong for one of several is wrong for it.
            if !(0.0..=1.0e6).contains(&only.share) {
                return problem("a part's share of the mass is 0 to 1,000,000");
            }
        }
        if self.parts.len() > 1 && !self.groups.filter.intersects(Group::Character.mask()) {
            return problem("a light body has one part, since characters push it by a single shape");
        }
        let Pose { position, rotation } = self.pose;
        let sound = self.pose.is_valid()
            && self.parts.iter().all(|part| {
                let valid = part.shape.is_valid() && part.pose.is_valid();
                valid && part.shape.bounds(&part.place(position.into(), rotation)).is_some()
            });
        sound.then(|| middle_of(self)).flatten().ok_or(WorldError::InvalidRigidBody(id))
    }
}

/// Where a rigid body is and how it moves.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RigidState {
    /// Where its own space begins: see the [module docs](self#parts).
    pub position: DVec3,
    pub rotation: Quat,
    /// m/s, of the middle of its mass.
    pub velocity: Vec3,
    /// rad/s, about each axis of the world.
    pub spin: Vec3,
    /// Not yet come to rest. One that has doesn't move until something wakes it.
    pub awake: bool,
}

/// A rigid body in a world.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RigidBody {
    pub id: RigidId,
    /// As it was added.
    pub desc: RigidDesc,
    pub state: RigidState,
    /// The middle of its mass in its own space. 0 for one of a single part.
    middle: Vec3,
}

impl RigidBody {
    /// Where the middle of its mass is.
    #[must_use]
    pub fn middle(&self) -> DVec3 {
        if self.middle == Vec3::ZERO {
            return self.state.position;
        }
        self.state.position + DVec3::from(det::quat_rotate(self.state.rotation, self.middle))
    }

    /// m/s, how fast what's at this place of the world moves with it.
    #[must_use]
    pub fn velocity_at(&self, point: Vec3) -> Vec3 {
        self.state.velocity + self.state.spin.cross(point - self.middle().as_vec3())
    }
}

struct Character {
    id: BodyId,
    /// For the next step.
    velocity: Vec3,
}

/// A world's rigid bodies and their solver.
pub(crate) struct Rigid {
    solver: NativeSolids,
    limits: RigidLimits,
    /// Sorted by ID, within their reserved space.
    bodies: Vec<RigidBody>,
    /// The parts of them all as queries see them, sorted by ID. So the first part of each comes first, in the order of
    /// [`Self::bodies`].
    entries: Vec<BodyEntry>,
    /// Every group one of them is in, and some that one was.
    groups: GroupMask,
    /// Each as it was added, but for those [`PhysicsWorld::remove_rigid`] took out: what
    /// [`PhysicsWorld::restart_rigid_bodies`] puts back. Sorted by ID, within their reserved space.
    given: Vec<(RigidId, RigidDesc)>,
    /// Sorted by ID, within their reserved space.
    characters: Vec<Character>,
    /// What each character is in the solver, by its place there: the one of that place among [`Self::characters`], as of
    /// the last step. So the solver's numbers don't tell who came first.
    placed: Vec<Option<(BodyId, Shape, CollisionGroups)>>,
}

impl Rigid {
    pub(crate) fn entries(&self) -> &[BodyEntry] {
        &self.entries
    }

    pub(crate) fn groups(&self) -> GroupMask {
        self.groups
    }

    fn slot(&self, id: RigidId) -> Result<usize, usize> {
        self.bodies.binary_search_by_key(&id, |body| body.id)
    }

    /// A body that's gone is no character. The solver lets go of it at the next step.
    pub(crate) fn forget_character(&mut self, id: BodyId) {
        self.characters.retain(|character| character.id != id);
    }

    /// Takes every character out of the solver.
    pub(crate) fn forget_characters(&mut self) {
        self.characters.clear();
        for (slot, placed) in self.placed.iter_mut().enumerate() {
            if placed.take().is_some() {
                self.solver.remove_character(slot);
            }
        }
    }

    pub(crate) fn set_static(&mut self, number: usize, with: &crate::world::StaticEntry) {
        self.solver
            .set_static(number, with.native(), &with.pose, with.memberships)
            .expect("the shape and place were checked as the entry was built");
        self.read_back();
    }

    /// Brings what has moved since the last time up to date.
    fn read_back(&mut self) {
        let Self { solver, bodies, entries, .. } = self;
        solver.read_moved(|number, state| {
            let slot = bodies.binary_search_by_key(&RigidId(number), |body| body.id).expect("a body put in");
            let body = &mut bodies[slot];
            body.state = state;
            for (at, part) in body.desc.parts.iter().enumerate() {
                let slot =
                    if at == 0 { slot } else { entry(entries, body.id.part(at)).expect("as it went in") };
                entries[slot]
                    .set_pose(part.place(state.position, state.rotation))
                    .expect("the solver keeps a body's place finite");
            }
        });
    }

    /// Puts the characters where their bodies are now, and says whether each was one the solver takes. If not, nothing
    /// has changed.
    fn place_characters(&mut self, world: &[BodyEntry]) -> Result<(), WorldError> {
        let find = |id: BodyId| {
            let slot =
                world.binary_search_by_key(&id, |body| body.id).expect("a character goes with its body");
            &world[slot]
        };
        for character in &self.characters {
            let body = find(character.id);
            if !takes_character(&body.shape, &body.pose(), character.velocity) {
                return Err(WorldError::InvalidBody(character.id));
            }
        }
        for (slot, placed) in self.placed.iter_mut().enumerate() {
            let next = self.characters.get(slot).map(|character| (find(character.id), character.velocity));
            let stays = |&(id, shape, _): &(BodyId, Shape, CollisionGroups)| {
                next.is_some_and(|(body, _)| id == body.id && shape == body.shape)
            };
            if placed.as_ref().is_some_and(|placed| !stays(placed)) {
                *placed = None;
                self.solver.remove_character(slot);
            }
            let Some((body, velocity)) = next else { continue };
            match placed {
                None => self.solver.add_character(slot, body).expect("checked above"),
                Some((_, _, groups)) if *groups != body.groups => {
                    self.solver.set_character_groups(slot, body.groups);
                }
                Some(_) => {}
            }
            *placed = Some((body.id, body.shape, body.groups));
            self.solver.drive_character(slot, body, velocity).expect("checked above");
        }
        Ok(())
    }

    pub(crate) fn write_canonical(&self, sink: &mut impl FnMut(&[u8])) {
        /// Before a body's parts, where there are several. No body's number, which is what may come there otherwise.
        const SEVERAL: u32 = u32::from_le_bytes(*b"part");

        sink(&(self.bodies.len() as u32).to_le_bytes());
        // The middle of its mass follows from the rest.
        for RigidBody { id, desc, state, middle: _ } in &self.bodies {
            // `pose` is where it went in, which says nothing of it now.
            let RigidDesc { parts, pose: _, groups, mass, friction, restitution, damping, spin_damping } =
                desc;
            sink(&id.0.to_le_bytes());
            write_shape(&parts[0].shape, sink);
            sink(&groups.memberships.bits().to_le_bytes());
            sink(&groups.filter.bits().to_le_bytes());
            write_floats(&[*mass, *friction, *restitution, *damping, *spin_damping], sink);
            write_f64s(&state.position.to_array(), sink);
            write_floats(&state.rotation.to_array(), sink);
            write_floats(&state.velocity.to_array(), sink);
            write_floats(&state.spin.to_array(), sink);
            sink(&u32::from(state.awake).to_le_bytes());
            if parts.len() > 1 {
                sink(&SEVERAL.to_le_bytes());
                sink(&(parts.len() as u32).to_le_bytes());
                for RigidPart { shape, pose, share } in parts.iter() {
                    write_shape(shape, sink);
                    write_floats(&pose.position.to_array(), sink);
                    write_floats(&pose.rotation.to_array(), sink);
                    write_floats(&[*share], sink);
                }
            }
        }
    }

    /// How many parts the bodies of several have together, all but this one: those that a restart would bring back too.
    fn parts_but(&self, id: RigidId) -> usize {
        let others = self.given.iter().filter(|&&(given, _)| given != id);
        others.map(|(_, desc)| desc.parts.len()).filter(|&parts| parts > 1).sum()
    }

    fn take_out(&mut self, slot: usize) {
        let body = self.bodies.remove(slot);
        self.solver.remove(body.id.0);
        for part in 0..body.desc.parts.len() {
            self.entries.remove(entry(&self.entries, body.id.part(part)).expect("it went in with its body"));
        }
        if self.bodies.is_empty() {
            self.groups = GroupMask::NONE;
            // What each was told is of a world that's gone, and whoever moves them may say nothing while there's no body.
            self.forget_characters();
        }
        self.read_back();
    }

    pub(crate) fn has_bodies(&self) -> bool {
        !self.bodies.is_empty()
    }

    /// How many bodies there are, and how many are awake.
    pub(crate) fn count(&self) -> (u32, u32) {
        let awake = self.bodies.iter().filter(|body| body.state.awake).count();
        (self.bodies.len() as u32, awake as u32)
    }
}

/// Where a part is among the bodies that queries see, or where it goes.
fn entry(entries: &[BodyEntry], id: BodyId) -> Result<usize, usize> {
    entries.binary_search_by_key(&id, |entry| entry.id)
}

impl PhysicsWorld {
    /// Makes room for rigid bodies in a world that has no such room yet, on the static colliders it has now. Allocates
    /// all they'll ever take.
    pub fn with_rigid_bodies(mut self, limits: &RigidLimits) -> Result<Self, WorldError> {
        self.make_rigid_room(limits)?;
        Ok(self)
    }

    /// The same as [`Self::with_rigid_bodies`], in place.
    pub fn make_rigid_room(&mut self, limits: &RigidLimits) -> Result<(), WorldError> {
        let _floats = DefaultFloats::hold();
        if self.rigid.is_some() {
            return Err(WorldError::HasRigidBodies);
        }
        if !(1..=MAX_RIGID_BODIES).contains(&limits.bodies)
            || limits.parts > MAX_RIGID_BODIES * MAX_RIGID_PARTS as u32
        {
            return Err(WorldError::InvalidRigidLimits(*limits));
        }
        let statics = self.statics.entries.iter();
        let statics = statics.map(|entry| (entry.native(), &entry.pose, entry.memberships));
        let solver = NativeSolids::new(limits, statics).map_err(|status| match status {
            Status::TOO_MANY_WORLDS => {
                WorldError::Unsupported("the physics library has no room for another solver")
            }
            _ => WorldError::InvalidRigidLimits(*limits),
        })?;
        let mut placed = Vec::new();
        placed.resize_with(limits.characters as usize, || None);
        self.rigid = Some(Box::new(Rigid {
            solver,
            limits: *limits,
            bodies: Vec::with_capacity(limits.bodies as usize),
            entries: Vec::with_capacity((limits.bodies + limits.parts) as usize),
            groups: GroupMask::NONE,
            given: Vec::with_capacity(limits.bodies as usize),
            characters: Vec::with_capacity(limits.characters as usize),
            placed,
        }));
        Ok(())
    }

    /// The room it has for rigid bodies, if any was made.
    pub fn rigid_limits(&self) -> Option<RigidLimits> {
        self.rigid.as_deref().map(|rigid| rigid.limits)
    }

    fn rigid(&mut self) -> Result<&mut Rigid, WorldError> {
        self.rigid.as_deref_mut().ok_or(WorldError::NoRigidBodies)
    }

    /// Adds a rigid body, at rest. What sleeps near it wakes.
    pub fn add_rigid(&mut self, id: RigidId, desc: &RigidDesc) -> Result<(), WorldError> {
        let _floats = DefaultFloats::hold();
        let rigid = self.rigid()?;
        if id.0 >= rigid.limits.bodies {
            return Err(WorldError::TooManyRigidBodies { capacity: rigid.limits.bodies });
        }
        let Err(slot) = rigid.slot(id) else { return Err(WorldError::DuplicateBody(id.body())) };
        let middle = desc.middle(id)?;
        if desc.parts.len() > 1 && rigid.parts_but(id) + desc.parts.len() > rigid.limits.parts as usize {
            return Err(WorldError::TooManyRigidParts { capacity: rigid.limits.parts });
        }
        rigid.solver.add(id.0, desc).expect("it has just been checked, and there's room for it");
        let Pose { position, rotation } = desc.pose;
        let state = RigidState {
            position: position.into(),
            rotation,
            velocity: Vec3::ZERO,
            spin: Vec3::ZERO,
            awake: true,
        };
        rigid.bodies.insert(slot, RigidBody { id, desc: *desc, state, middle });
        for (at, part) in desc.parts.iter().enumerate() {
            let (id, pose) = (id.part(at), part.place(state.position, state.rotation));
            let aabb = part.shape.bounds(&pose).expect("it has just been checked");
            let Pose { position, rotation } = pose;
            let part = BodyEntry { id, shape: part.shape, position, rotation, groups: desc.groups, aabb };
            let slot = entry(&rigid.entries, id).expect_err("no other body has its number");
            rigid.entries.insert(slot, part);
        }
        rigid.groups |= desc.groups.memberships;
        match rigid.given.binary_search_by_key(&id, |&(given, _)| given) {
            Ok(slot) => rigid.given[slot].1 = *desc,
            Err(slot) => rigid.given.insert(slot, (id, *desc)),
        }
        rigid.read_back();
        Ok(())
    }

    /// Removes a rigid body, returning whether it was there. What slept on it wakes. One that [`Self::remove_rigid_under`]
    /// took out before stays out of a restart from here on.
    pub fn remove_rigid(&mut self, id: RigidId) -> bool {
        let _floats = DefaultFloats::hold();
        let Some(rigid) = self.rigid.as_deref_mut() else { return false };
        rigid.given.retain(|&(given, _)| given != id);
        let Ok(slot) = rigid.slot(id) else { return false };
        rigid.take_out(slot);
        true
    }

    /// Removes every rigid body whose mass has its middle lower than `height`, in ID order, and says how many: what has
    /// fallen out of the world. Allocates nothing.
    pub fn remove_rigid_under(&mut self, height: f32) -> u32 {
        let _floats = DefaultFloats::hold();
        let Some(rigid) = self.rigid.as_deref_mut() else { return 0 };
        let mut removed = 0;
        while let Some(slot) = rigid.bodies.iter().position(|body| body.middle().y < f64::from(height)) {
            rigid.take_out(slot);
            removed += 1;
        }
        removed
    }

    /// Puts every rigid body back as it was added, at rest and awake, those [`Self::remove_rigid_under`] removed too, and
    /// leaves no trace of the steps since: a fight that starts over. One that [`Self::remove_rigid`] took out stays out.
    /// No body is a character until [`Self::set_character`] says so again.
    pub fn restart_rigid_bodies(&mut self) {
        let _floats = DefaultFloats::hold();
        let Some(rigid) = self.rigid.as_deref_mut() else { return };
        rigid.forget_characters();
        while let Some(last) = rigid.bodies.len().checked_sub(1) {
            rigid.take_out(last);
        }
        for at in 0..rigid.given.len() {
            let (id, desc) = self.rigid.as_deref().expect("it has room for them").given[at];
            self.add_rigid(id, &desc).expect("it went in before");
        }
    }

    /// Changes a rigid body's velocity and spin at once, as a blow of `impulse` N s at `point` does, and wakes it.
    pub fn push_rigid(&mut self, id: RigidId, impulse: Vec3, point: Vec3) -> Result<(), WorldError> {
        let _floats = DefaultFloats::hold();
        let rigid = self.rigid()?;
        rigid.slot(id).map_err(|_| WorldError::UnknownBody(id.body()))?;
        rigid.solver.push(id.0, impulse, point.into()).map_err(|_| WorldError::InvalidPush(id))?;
        rigid.read_back();
        Ok(())
    }

    /// Says that a body of the world is a character, or anything else that pushes rigid bodies, and how fast it's moving,
    /// in m/s and at most 500. At the next step it's where the body is by then, and pushes the light ones it meets at
    /// that velocity. At every step after that it stands still, wherever its body is, unless it's said again. It's a
    /// character until its body is removed, the last rigid body goes, the statics are swapped or
    /// [`Self::unset_character`].
    ///
    /// To a heavy one it always stands still. Its own move will stop at it, and the step, which doesn't know that, would
    /// run it into a crate it had only come near.
    ///
    /// Give it what's left of its velocity once it has moved, without what stopped it, and not how far it went in the
    /// step.
    pub fn set_character(&mut self, id: BodyId, velocity: Vec3) -> Result<(), WorldError> {
        let slot = self.body_slot(id).map_err(|_| WorldError::UnknownBody(id))?;
        let body = self.bodies[slot];
        let rigid = self.rigid()?;
        if !takes_character(&body.shape, &body.pose(), velocity) {
            return Err(WorldError::InvalidBody(id));
        }
        match rigid.characters.binary_search_by_key(&id, |character| character.id) {
            Ok(slot) => rigid.characters[slot].velocity = velocity,
            Err(_) if rigid.characters.len() >= rigid.limits.characters as usize => {
                return Err(WorldError::TooManyCharacters { capacity: rigid.limits.characters });
            }
            Err(slot) => rigid.characters.insert(slot, Character { id, velocity }),
        }
        Ok(())
    }

    /// Says that a body is no character any more, though it's still in the world: rigid bodies pass through it from the
    /// next step on. Nothing changes for one that isn't.
    pub fn unset_character(&mut self, id: BodyId) {
        if let Some(rigid) = &mut self.rigid {
            rigid.forget_character(id);
        }
    }

    /// Moves the rigid bodies on by `seconds`, 0.0001 to 0.1. 0 does nothing. Allocates nothing. One that falls
    /// past the ground falls until it's removed.
    ///
    /// Contacts that [`RigidLimits`] has no room for are dropped for the step, so bodies may sink into each other,
    /// and [`PhysicsStats::rigid_steps_overflowed`](crate::PhysicsStats::rigid_steps_overflowed) counts it.
    pub fn step(&mut self, seconds: f32) -> Result<(), WorldError> {
        let _floats = DefaultFloats::hold();
        profiling::scope!("PhysicsWorld::step");
        if seconds == 0.0 {
            return Ok(());
        }
        if !(1.0e-4..=0.1).contains(&seconds) {
            return Err(WorldError::InvalidStep(seconds));
        }
        let Some(rigid) = self.rigid.as_deref_mut() else { return Ok(()) };
        if rigid.has_bodies() {
            rigid.place_characters(&self.bodies)?;
            let fitted =
                rigid.solver.step(seconds).expect("the time was checked, and nothing else uses the solver");
            Counters::add(&self.counters.rigid_steps_overflowed, u32::from(!fitted));
            rigid.read_back();
        }
        for character in &mut rigid.characters {
            character.velocity = Vec3::ZERO;
        }
        Ok(())
    }

    pub fn rigid_body(&self, id: RigidId) -> Option<&RigidBody> {
        let rigid = self.rigid.as_deref()?;
        Some(&rigid.bodies[rigid.slot(id).ok()?])
    }

    /// What the last step of its rigid bodies worked on, all 0 without room for any. For a test or a bench: it goes
    /// over every pair. Once the last body is removed there's nothing to step, so the counts stay as they were.
    pub fn solver_counts(&self) -> SolverCounts {
        self.rigid.as_deref().map_or_else(SolverCounts::default, |rigid| rigid.solver.counts())
    }

    /// Every rigid body, in ID order.
    pub fn rigid_bodies(&self) -> &[RigidBody] {
        self.rigid.as_deref().map_or(&[], |rigid| &rigid.bodies)
    }
}
