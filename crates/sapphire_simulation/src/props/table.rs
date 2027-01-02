//! Whose each of a world's props is: the IDs a simulation gives them, the names a zone's document does, and where each
//! was after the last two steps, for whoever draws them.
//!
//! A world has one table, [`Props`], beside it, and the two go everywhere together: onto the shelf with their zone and
//! back. A prop's place in its table, its slot, is its number in the solver ([`RigidId`]), which nothing outside this
//! crate sees. [`PropMaker`] fills them all, so an ID is made in one place.

use sapphire_core::Name;
use sapphire_ecs::prelude::*;
use sapphire_math::{Vec3, det};
use sapphire_physics::{PhysicsWorld, Pose, RigidBody, RigidDesc, RigidId, RigidLimits, Shape, WorldError};
use sapphire_zone::props::{MAX_PROP_PARTS, MAX_PROPS};

use super::{PropDesc, is_heavy};
use crate::controller::CharacterWorld;
use crate::zone::ZoneId;

/// A prop of a simulation, which made it as the prop went in. It finds that prop, in the zone the prop is in, for as long
/// as the prop is part of that zone: through a restart, and while the zone waits on the shelf. No other prop of that
/// simulation ever has it. Another [`Simulation`](crate::Simulation) counts from 0 again, so its IDs say nothing here.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PropId {
    zone: Option<ZoneId>,
    slot: u32,
    /// See [`Self::serial`]. A count for each slot would start over with a zone put on a removed one's row, whose IDs would
    /// then find the new zone's props.
    serial: u32,
}

impl PropId {
    /// The zone on the shelf that it's in, or `None` in what the simulation started on, a zone it was started in too
    /// ([`Simulation::set_zone`](crate::Simulation::set_zone)).
    #[must_use]
    pub const fn zone(self) -> Option<ZoneId> {
        self.zone
    }

    /// A number that no other prop of this simulation ever has, in any zone, for who needs a plain key for one: how many
    /// had been made before it. One that's removed, or whose zone is, takes its number with it. A prop keeps its own over
    /// a trip and through a restart, which moves it back to where it was added, and those added after a restart go on
    /// from the last. Another [`Simulation`](crate::Simulation) counts from 0 again.
    #[must_use]
    pub const fn serial(self) -> u32 {
        self.serial
    }

    /// Its number in its world.
    pub(crate) const fn slot(self) -> RigidId {
        RigidId(self.slot)
    }

    #[cfg(test)]
    pub(crate) const fn for_tests(slot: u32, serial: u32) -> Self {
        Self { zone: None, slot, serial }
    }

    #[cfg(test)]
    pub(crate) const fn in_zone(self, zone: ZoneId) -> Self {
        Self { zone: Some(zone), ..self }
    }
}

/// A prop as the latest step left it, and as the one before did.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Prop {
    pub id: PropId,
    /// What its zone's document calls it, which is how presentation finds its mesh. None for one a caller added.
    pub name: Option<Name>,
    /// [`PropDesc::light`]: characters walk through it.
    pub light: bool,
    /// Its own, which sits at [`Self::now`]. Of several parts it's the first one's, **and that part sits somewhere else**:
    /// in the prop's own space, where its [`RigidPart::pose`](sapphire_physics::RigidPart::pose) says, which isn't told here.
    pub shape: Shape,
    /// kg.
    pub mass: f32,
    /// Where it was a step before [`Self::now`], to draw it on the way from there. None for one that has only just come to
    /// be where it is, which is drawn there: one added, put back by a restart, or whose zone was entered, until its next
    /// step.
    pub before: Option<Pose>,
    pub now: Pose,
    /// m/s, of the middle of its mass.
    pub velocity: Vec3,
    /// rad/s, about each axis of the world.
    pub spin: Vec3,
    /// m/s, how fast its underside slips over what it lies on: a crate that's shoved along. 0 in the air and at rest.
    pub slides: f32,
    /// m/s, how fast it rolls over what it lies on: a barrel on its side. A box tumbles, and rolls never.
    pub rolls: f32,
    /// It lay at rest after both steps, so it's where it was, and nothing that follows from that needs working out again.
    pub slept: bool,
    /// It lies at rest now.
    asleep: bool,
}

impl Prop {
    /// Where to draw it `alpha` of the way from [`Self::before`] to [`Self::now`]: the one way anyone does.
    #[must_use]
    pub fn drawn(&self, alpha: f32) -> Pose {
        match self.before {
            Some(before) if !self.slept => Pose::new(
                before.position.lerp(self.now.position, alpha),
                det::quat_slerp(before.rotation, self.now.rotation, alpha),
            ),
            _ => self.now,
        }
    }

    fn new(id: PropId, name: Option<Name>, body: &RigidBody) -> Self {
        Self {
            id,
            name,
            light: !is_heavy(body.desc.groups),
            shape: body.desc.parts[0].shape,
            mass: body.desc.mass,
            before: None,
            now: place(body),
            velocity: body.state.velocity,
            spin: body.state.spin,
            slides: 0.0,
            rolls: 0.0,
            slept: false,
            asleep: !body.state.awake,
        }
    }
}

fn place(body: &RigidBody) -> Pose {
    Pose::new(body.state.position.as_vec3(), body.state.rotation)
}

/// Why a prop, or a zone's, can't go in. Nothing has changed.
#[derive(Debug, thiserror::Error)]
pub enum PropError {
    #[error("a world has room for {room} props, and this one has {held}, so {adding} more don't fit")]
    NoRoom { adding: usize, held: usize, room: usize },
    #[error(
        "a world's props have up to {room} parts together, and this one's have {held}, so {adding} more don't fit"
    )]
    NoRoomForParts { adding: usize, held: usize, room: usize },
    /// Out of [`PropDesc`]'s ranges, or in a world the solver can't have.
    #[error(transparent)]
    Refused(#[from] WorldError),
}

/// Who has a slot.
#[derive(Clone, Copy, Debug)]
struct Holder {
    id: PropId,
    name: Option<Name>,
    parts: usize,
}

/// A world's props: see the [module docs](self).
#[derive(Debug, Default)]
pub(crate) struct Props {
    /// By slot. One that fell out of the world keeps its own, since a restart puts it back.
    holders: Vec<Option<Holder>>,
    /// Those in the world, by slot. No checksum has them, since they follow from the bodies. But what a step tells of its
    /// props is worked out from where they were and how fast ([`impacts::feel`](super::impacts::feel)), and that's in the
    /// checksum, so they're noted by the simulation's own numbers and not to suit a frame.
    there: Vec<Prop>,
}

impl Props {
    /// Those in the world, by slot.
    pub(crate) fn there(&self) -> &[Prop] {
        &self.there
    }

    /// One that's in the world.
    pub(crate) fn get(&self, id: PropId) -> Option<&Prop> {
        let at = self.there.binary_search_by_key(&id.slot, |prop| prop.id.slot).ok()?;
        Some(&self.there[at]).filter(|prop| prop.id == id)
    }

    /// Who has a slot, in the world or fallen out of it.
    pub(crate) fn holder(&self, slot: RigidId) -> Option<PropId> {
        self.holders.get(slot.0 as usize)?.map(|holder| holder.id)
    }

    /// What its zone's document calls one, in the world or fallen out of it.
    pub(crate) fn name(&self, id: PropId) -> Option<Name> {
        self.holders.get(id.slot as usize)?.as_ref().filter(|holder| holder.id == id)?.name
    }

    /// The prop its zone's document calls this.
    pub(crate) fn named(&self, name: Name) -> Option<PropId> {
        let mut holders = self.holders.iter().flatten();
        holders.find(|holder| holder.name == Some(name)).map(|holder| holder.id)
    }

    /// The slots nobody has, the lowest first.
    fn free(&self) -> impl Iterator<Item = RigidId> + '_ {
        (0..MAX_PROPS as u32).map(RigidId).filter(|&slot| self.holder(slot).is_none())
    }

    /// How many slots are taken.
    pub(crate) fn held(&self) -> usize {
        self.holders.iter().flatten().count()
    }

    /// How many parts those have.
    fn parts(&self) -> usize {
        self.holders.iter().flatten().map(|holder| holder.parts).sum()
    }

    /// None slides or rolls, in a step that moved none.
    pub(super) fn hold_still(&mut self) {
        for prop in &mut self.there {
            (prop.slides, prop.rolls) = (0.0, 0.0);
        }
    }

    /// Each as it was noted last, with its body as it now is.
    pub(super) fn with_bodies<'a>(
        &'a mut self,
        physics: &'a PhysicsWorld,
    ) -> impl Iterator<Item = (&'a mut Prop, &'a RigidBody)> {
        // Both are by slot, and those that are there are the bodies.
        self.there.iter_mut().zip(physics.rigid_bodies()).inspect(|(prop, body)| {
            debug_assert_eq!(prop.id.slot(), body.id);
        })
    }

    /// Notes where each now is, a step after the last time, and lets go of those that fell out of the world.
    pub(super) fn step(&mut self, physics: &PhysicsWorld) {
        let bodies = physics.rigid_bodies();
        let mut at = 0;
        // Both are by slot, and a step adds none.
        self.there.retain_mut(|prop| {
            while bodies.get(at).is_some_and(|body| body.id < prop.id.slot()) {
                at += 1;
            }
            let Some(body) = bodies.get(at).filter(|body| body.id == prop.id.slot()) else { return false };
            let asleep = !body.state.awake;
            *prop = Prop {
                before: Some(prop.now),
                slept: prop.asleep && asleep,
                slides: prop.slides,
                rolls: prop.rolls,
                ..Prop::new(prop.id, prop.name, body)
            };
            true
        });
    }

    /// Notes where each now is, as if it had always been there: a restart put it back, or its zone was entered. Takes
    /// nothing from the heap.
    pub(crate) fn arrive(&mut self, physics: &PhysicsWorld) {
        self.there.clear();
        self.there.extend(physics.rigid_bodies().iter().filter_map(|body| {
            let holder = self.holders.get(body.id.0 as usize)?.as_ref()?;
            Some(Prop::new(holder.id, holder.name, body))
        }));
    }

    /// Puts each back where it was added, those that fell out too, for a fight that starts over.
    pub(crate) fn restart(&mut self, physics: &mut PhysicsWorld) {
        physics.restart_rigid_bodies();
        self.arrive(physics);
    }

    /// Takes one out of the world for good, and says whether it was a prop of it.
    pub(crate) fn remove(&mut self, physics: &mut PhysicsWorld, id: PropId) -> bool {
        if self.holder(id.slot()) != Some(id) {
            return false;
        }
        physics.remove_rigid(id.slot());
        self.holders[id.slot as usize] = None;
        self.there.retain(|prop| prop.id != id);
        true
    }
}

/// Makes every prop of a simulation, in whichever world: the room a world gets for them with its first, and their IDs.
#[derive(Resource, Debug)]
pub(crate) struct PropMaker {
    pub(super) room: RigidLimits,
    /// Never goes back, not in a restart either: see [`PropId::serial`].
    made: u32,
}

impl PropMaker {
    /// For a simulation of up to `actors`.
    pub(crate) fn new(actors: u32) -> Self {
        Self { room: super::room(actors), made: 0 }
    }

    /// Puts a prop in `physics` and its table `props`, the world of `zone`, in the lowest slot that's free. A world's
    /// first makes the room for all it'll ever have.
    pub(crate) fn add(
        &mut self,
        zone: Option<ZoneId>,
        world: (&mut PhysicsWorld, &mut Props),
        name: Option<Name>,
        desc: &PropDesc,
    ) -> Result<PropId, PropError> {
        Self::check_room(world.1, 1)?;
        Self::check_parts(world.1, desc.parts.len())?;
        let slot = world.1.free().next().expect("there's room");
        self.put(zone, world, name, slot, &check(slot, desc)?)
    }

    /// [`Self::add`], for all of a zone's: every one, or none if there's one that can't go in.
    pub(crate) fn add_all(
        &mut self,
        zone: Option<ZoneId>,
        (physics, props): (&mut PhysicsWorld, &mut Props),
        adding: impl ExactSizeIterator<Item = (Name, PropDesc)>,
    ) -> Result<(), PropError> {
        Self::check_room(props, adding.len())?;
        let checked =
            adding.zip(props.free()).map(|((name, desc), slot)| Ok((name, slot, check(slot, &desc)?)));
        let checked = checked.collect::<Result<Vec<_>, WorldError>>()?;
        Self::check_parts(props, checked.iter().map(|(.., desc)| desc.parts.len()).sum())?;
        for (name, slot, desc) in checked {
            self.put(zone, (&mut *physics, &mut *props), Some(name), slot, &desc)?;
        }
        Ok(())
    }

    /// Puts one that's been checked in a free slot. Only a world's first can fail, with no room for another solver.
    fn put(
        &mut self,
        zone: Option<ZoneId>,
        (physics, props): (&mut PhysicsWorld, &mut Props),
        name: Option<Name>,
        slot: RigidId,
        desc: &RigidDesc,
    ) -> Result<PropId, PropError> {
        if physics.rigid_limits().is_none() {
            physics.make_rigid_room(&self.room)?;
        }
        props.holders.resize(MAX_PROPS, None);
        props.there.reserve_exact(MAX_PROPS - props.there.len());
        physics.add_rigid(slot, desc).expect("it was checked, and the slot is free");
        let id = PropId { zone, slot: slot.0, serial: self.made };
        self.made = self.made.checked_add(1).expect("fewer than 2³² props");
        props.holders[slot.0 as usize] = Some(Holder { id, name, parts: desc.parts.len() });
        let body = physics.rigid_body(slot).expect("it has just gone in");
        let at = props.there.partition_point(|prop| prop.id.slot < slot.0);
        props.there.insert(at, Prop::new(id, name, body));
        Ok(id)
    }

    fn check_room(props: &Props, adding: usize) -> Result<(), PropError> {
        let held = props.held();
        if held + adding > MAX_PROPS {
            return Err(PropError::NoRoom { adding, held, room: MAX_PROPS });
        }
        Ok(())
    }

    fn check_parts(props: &Props, adding: usize) -> Result<(), PropError> {
        let held = props.parts();
        if held + adding > MAX_PROP_PARTS {
            return Err(PropError::NoRoomForParts { adding, held, room: MAX_PROP_PARTS });
        }
        Ok(())
    }
}

/// What the solver is given of a prop, or why it won't take it, before anything is made for it.
fn check(slot: RigidId, desc: &PropDesc) -> Result<RigidDesc, WorldError> {
    let rigid = desc.rigid();
    rigid.check(slot)?;
    Ok(rigid)
}

/// [`FixedPost`], once nothing more moves or knocks a prop: keeps where each is, for drawing.
pub(crate) fn note_props(mut characters: ResMut<'_, CharacterWorld>) {
    if characters.props().there.is_empty() {
        return;
    }
    let (physics, props) = characters.physics_and_props();
    props.step(physics);
}
