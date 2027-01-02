//! Props (M7 D3b): crates and barrels that fall, stack, are pushed by characters and knocked by hits, as rigid bodies of
//! the world the characters move in ([`sapphire_physics::rigid`]).
//!
//! A zone's document says where its own stand ([`sapphire_zone::props`]), and they go in as the zone is given: all of
//! them, or the zone is refused. Others are added and removed between steps, like actors:
//! [`Simulation::add_prop`](crate::Simulation::add_prop). They all go with the zone they're in, as its statics do. A
//! world has room for [`MAX_PROPS`], which it's given with its first. Until then it has
//! no solver, and goes on as if there were no such thing as a prop.
//!
//! A [`PropId`] says which prop, for as long as it's part of its zone, and never another. Where each was after the last
//! two steps is in [`Simulation::props`](crate::Simulation::props), for drawing. The `props::table` module keeps both.
//!
//! # Several parts
//!
//! A heavy one is one shape or several that hold together, a table's top and its legs ([`RigidParts`]), and a world has room
//! for [`MAX_PROP_PARTS`] of them all. It's one prop to everyone: a character stands on its seat, walks under its top and is
//! stopped by its leg, and what they push or hit is the whole of it, at the part they met. Where it is, is where its own
//! space begins, and it turns about the middle of its mass, which may be anywhere.
//!
//! # In a step
//!
//! All in [`CombatSet::Movement`](crate::CombatSet::Movement), but for the hits:
//!
//! 1. Drives say what each move wants of its character.
//! 2. The solver moves the props by what the world's clock did this tick: slow motion slows them, and a hitstop, which
//!    stops actors' clocks alone, doesn't. Then those that have fallen [`LOST_UNDER`] metres under the lowest of the
//!    scenery are out of the world.
//! 3. Each character moves against the props where they now are, and pushes the heavy ones it runs into. The solver is
//!    told where it is and what's left of its velocity, for the next tick: never how far it went, which would kick what
//!    it ran into through a wall.
//! 4. Hits are found where the props are, and knock them for the next tick (`CombatSet::Hits` and `CombatSet::Resolve`).
//!
//! # Light and heavy
//!
//! A character walks through a light one and kicks it aside, all in the solver, at its own speed and at most a sprint's:
//! a dash goes several times as fast and would send it across the map. One against a wall goes along it, and one in a
//! corner stays and is walked through. How far they still hop is among the limits of [`sapphire_physics::rigid`]. A
//! heavy one is ground and a wall: it's stood on, stepped onto and stopped by. What a character does to one it runs
//! into is a push of its own, since the solver never sees it get there:
//!
//! - **How hard.** What brings the prop to the speed the character wants to go at, and at most
//!   [`ControllerProfile::push_force`](crate::ControllerProfile::push_force). That fades as the prop nears that speed, as a
//!   person's push does, so a crate too heavy to run with settles at a pace of its own. The character walks behind it at
//!   that pace.
//! - **Which way.** The way the character wants to go, level, by as much of it as goes into the prop. Standing on one
//!   pushes nothing.
//! - **Where.** At the height where the push and the ground's drag, which is all on the prop's underside, don't turn it
//!   over between them. A push at the hip would tip a tall crate over its far edge, and here it slides.
//!
//! # Hits
//!
//! A hit volume that does something finds props as it finds hurtboxes, each once per group and volley of a swing
//! ([`crate::HitQuery`]). It knocks the prop where it met it, away from the attacker, with the momentum its knockback
//! gives a person of [`PERSON`] kilograms: their speed is the knockback's distance over its time. A heavy crate gets less
//! speed than that, and a light one no more, though the momentum would give 3 kg twenty times as much. Several blows on one
//! in a tick add up, where a person takes the strongest. A prop takes no damage, stops no clock and is nobody's target.
//!
//! # What presentation hears of
//!
//! A blow, a kick or a shove that sends a prop off and a prop's landing are cues of that prop's
//! ([`CueFrom::Prop`](crate::CueFrom::Prop)), the strongest eight of each a step. How fast one slides or rolls over what it
//! lies on is with where it is ([`Prop::slides`], [`Prop::rolls`]). The `props::impacts` module works them out.
//!
//! # What isn't kept
//!
//! [`Simulation::checksum`](crate::Simulation::checksum) has every prop's place, speed and whether it's awake, in every zone
//! on the shelf too. The solver knows more, which the checksum doesn't say and nothing can read out yet: the forces its
//! contacts held last, how long each prop has been still, and the velocity each character was given for the next step. A
//! simulation put back from a save in the middle of a run would need those as well to go on to the bit, and no simulation
//! does that today: a save holds a place to start from.

use sapphire_core::Name;
use sapphire_ecs::prelude::*;
use sapphire_math::{Quat, Vec3, det};
use sapphire_moves::Knockback;
use sapphire_physics::rigid::{GRAVITY, MAX_RIGID_BODIES, STATIC_FRICTION};
use sapphire_physics::{
    BEARS, BodyId, CollisionGroups, Group, GroupMask, HitTarget, Pose, RigidBody, RigidDesc, RigidId,
    RigidLimits, RigidParts, Shape,
};
use sapphire_time::SimDuration;
use sapphire_zone::props::{FRICTION, MAX_PROP_PARTS, MAX_PROPS};
use sapphire_zone::{ArchivedZone, PropShape};

use crate::controller::CharacterWorld;

mod impacts;
mod table;

pub(crate) use impacts::{Impacts, publish_prop_cues};
pub use table::{Prop, PropError, PropId};
pub(crate) use table::{PropMaker, Props, note_props};

/// How far under the lowest static collider a prop's middle is when it's out of the world, in metres.
pub const LOST_UNDER: f32 = 50.0;

/// Who a knockback is written for, in kilograms: a hit gives a prop the momentum it would give them.
pub const PERSON: f32 = 63.2;

const _: () = assert!(MAX_PROPS <= MAX_RIGID_BODIES as usize);

/// The fastest a character kicks a light prop, in m/s: a sprint. Moves go up to five times as fast.
const KICK: f32 = 8.0;

/// The solver's steps, in seconds.
const LEAST_STEP: f32 = 1.0e-4;
const LONGEST_STEP: f32 = 0.1;

// A faction's mark on a hurtbox would hold a foot up, and a heavy prop would be an ally.
const _: () = assert!(BEARS.bits() == GroupMask::mark(crate::Faction::COUNT as u32).bits());

/// A defeated character's capsule among props: in no group a character meets, and yet a heavy prop holds it up.
pub(crate) const FALLEN: GroupMask = GroupMask::mark(crate::Faction::COUNT as u32 + 1);

/// A prop to add.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PropDesc {
    /// One alone sits at [`Self::pose`], and a light prop has no more.
    pub parts: RigidParts,
    /// Where it goes in, at rest and awake.
    pub pose: Pose,
    /// A character walks through it and kicks it aside, where a heavy one stops them.
    pub light: bool,
    /// kg, 0.1 to 1,000,000.
    pub mass: f32,
    /// 0 to 100. The scenery's is 0.5, and of two that touch it's the geometric mean.
    pub friction: f32,
    /// How much of its speed a bounce gives back, 0 to 1.
    pub restitution: f32,
    /// The share of its velocity it loses in a second, 0 to 100.
    pub damping: f32,
    /// The same of its spin.
    pub spin_damping: f32,
}

impl PropDesc {
    /// A heavy one, upright, whose middle is at `position`, with the surface of rough wood.
    #[must_use]
    pub const fn new(shape: Shape, position: Vec3, mass: f32) -> Self {
        Self::of(RigidParts::one(shape), position, mass)
    }

    /// The same of several parts, whose own space begins at `position`.
    #[must_use]
    pub const fn of(parts: RigidParts, position: Vec3, mass: f32) -> Self {
        Self {
            parts,
            pose: Pose::at(position),
            light: false,
            mass,
            friction: FRICTION,
            restitution: 0.0,
            damping: 0.05,
            spin_damping: 0.05,
        }
    }

    pub(crate) fn rigid(&self) -> RigidDesc {
        let Self { parts, pose, light, mass, friction, restitution, damping, spin_damping } = *self;
        let among = Group::World | Group::Prop;
        let groups = if light {
            CollisionGroups::new(Group::Prop.mask(), among)
        } else {
            CollisionGroups::new(BEARS | Group::Prop, among | Group::Character | FALLEN)
        };
        RigidDesc { parts, pose, groups, mass, friction, restitution, damping, spin_damping }
    }
}

/// What a cooked zone says of its props, in its own order, which is by ID.
pub(crate) fn of_zone(zone: &ArchivedZone) -> impl ExactSizeIterator<Item = (Name, PropDesc)> + '_ {
    zone.simulation.props.iter().map(|prop| {
        let shape = match prop.shape() {
            PropShape::Box { half_extents } => Shape::Box { half_extents: Vec3::from(half_extents) },
            PropShape::Sphere { radius } => Shape::Sphere { radius },
            PropShape::Capsule { half_height, radius } => Shape::Capsule { half_height, radius },
        };
        let position = Vec3::from(prop.position());
        let desc = PropDesc {
            pose: Pose::new(position, Quat::from_array(prop.rotation())),
            light: prop.light,
            friction: prop.friction.to_native(),
            restitution: prop.restitution.to_native(),
            ..PropDesc::new(shape, position, prop.mass.to_native())
        };
        (Name::from_u64(prop.id.to_native()), desc)
    })
}

/// The room a world has for its props, among `actors` characters. A crate in a pile touches some ten others, and each
/// character may stand among a few. However many parts two props meet with, they're one pair.
fn room(actors: u32) -> RigidLimits {
    let bodies = MAX_PROPS as u32;
    let of = |each: u32, character: u32, most: u32| {
        actors.saturating_mul(character).saturating_add(bodies * each).min(most)
    };
    RigidLimits {
        bodies,
        parts: MAX_PROP_PARTS as u32,
        pairs: of(32, 16, 262_144),
        contacts: of(16, 8, 131_072),
        characters: actors,
    }
}

/// Whether these are the groups of a character's capsule, and not of a defeated one's.
pub(crate) fn is_standing(groups: CollisionGroups) -> bool {
    groups.memberships.intersects(Group::Character.mask())
}

/// Whether these are the groups of a heavy prop, and not of a light one.
pub(crate) fn is_heavy(groups: CollisionGroups) -> bool {
    groups.memberships.intersects(BEARS)
}

/// The prop a hit is on, if it's one.
pub(crate) fn prop_of(target: HitTarget) -> Option<RigidId> {
    match target {
        HitTarget::Body(body) => RigidId::from_body(body),
        HitTarget::Static(_) => None,
    }
}

/// A heavy prop a character ran into.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Met {
    pub(crate) prop: RigidId,
    pub(crate) point: Vec3,
    /// Level, out of the prop.
    pub(crate) normal: Vec3,
}

/// What a character pushes with.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Push {
    /// The velocity it wants, level, in m/s of the world's time.
    pub(crate) wanted: Vec3,
    /// In newtons.
    pub(crate) force: f32,
    /// How long the world's clock went on for, in seconds.
    pub(crate) time: f32,
}

impl Push {
    /// The impulse it gives `body`, and where. See the [module docs](self#light-and-heavy).
    fn on(&self, body: &RigidBody, met: &Met) -> Option<(Vec3, Vec3)> {
        let speed = self.wanted.length();
        let way = self.wanted.try_normalize()?;
        let into = -met.normal.dot(way);
        let gap = speed - gives(body, met.point).dot(way);
        if into <= 0.0 || gap <= 0.0 || self.time <= 0.0 {
            return None;
        }
        let RigidDesc { mass, friction, .. } = body.desc;
        let force = (self.force * (gap / speed).min(1.0)).min(mass * gap / self.time) * into;
        let drag = (friction * STATIC_FRICTION).sqrt() * mass * GRAVITY;
        let middle = body.middle().as_vec3();
        // The push at `up` and the drag at 0 turn it about its middle by `force * (up - low) + drag * low`, `low` being
        // how far its underside is under that.
        let low = reach_down(body);
        let up = low * (1.0 - drag / force).max(0.0);
        let point = Vec3::new(met.point.x, middle.y - low + up, met.point.z);
        Some((way * (force * self.time), point))
    }
}

/// How fast a prop goes where a character met it. One of a single shape is taken to go as its middle does, and one of several
/// swings round when it's pushed at a leg.
pub(crate) fn gives(body: &RigidBody, point: Vec3) -> Vec3 {
    if body.desc.parts.len() == 1 { body.state.velocity } else { body.velocity_at(point) }
}

/// How far a prop goes under the middle of its mass.
fn reach_down(body: &RigidBody) -> f32 {
    let middle = body.middle().as_vec3();
    let under = body.desc.parts.iter().map(|part| {
        let at = part.place(body.state.position, body.state.rotation);
        let up = det::quat_rotate(det::quat_conjugate(at.rotation), Vec3::Y);
        let low = match part.shape {
            Shape::Sphere { radius } => radius,
            Shape::Capsule { half_height, radius } => half_height * up.y.abs() + radius,
            Shape::Box { half_extents } => half_extents.dot(up.abs()),
        };
        low + (middle.y - at.position.y)
    });
    under.fold(f32::NEG_INFINITY, f32::max)
}

/// The momentum a knockback gives a prop of `mass`, `direction` being which way.
pub(crate) fn knock(knockback: Knockback, direction: Vec3, mass: f32) -> Vec3 {
    if knockback.ticks == 0 {
        return Vec3::ZERO;
    }
    let time = SimDuration::from_ticks(u64::from(knockback.ticks)).as_secs_f32();
    direction * (knockback.distance / time * mass.min(PERSON))
}

impl CharacterWorld {
    /// Whether there's a prop in the world, which is when characters meet them.
    pub(crate) fn has_props(&self) -> bool {
        !self.physics().rigid_bodies().is_empty()
    }

    /// Moves the props on by what the world's clock did, and takes out those that fell out of the world. A world slower
    /// than the solver's shortest step, 1/167 of its speed, holds them still.
    fn step_props(&mut self, delta: SimDuration) {
        let seconds = delta.as_secs_f32();
        if seconds >= LEAST_STEP {
            let steps = (seconds / LONGEST_STEP).ceil().max(1.0);
            for _ in 0..steps as u32 {
                let stepped = self.physics_mut().step(seconds / steps);
                debug_assert!(stepped.is_ok(), "{stepped:?}");
            }
            let (physics, props, impacts) = self.felt_props();
            impacts::feel(physics, props, impacts, steps as u32, seconds / steps);
        } else {
            self.physics_and_props().1.hold_still();
        }
        let floor = self.physics().lowest_static().unwrap_or(0.0) - LOST_UNDER;
        let lost = self.physics_mut().remove_rigid_under(floor);
        self.props_lost += u64::from(lost);
        if lost > 0 {
            self.meet_props();
        }
    }

    /// Tells the solver how fast a character goes on from where it now is, if there's a prop to meet. One that's defeated
    /// is no character ([`Self::fell`]).
    pub(crate) fn tell_props(&mut self, character: BodyId, velocity: Vec3) {
        if self.has_props() && self.physics().body_groups(character).is_some_and(is_standing) {
            let kick = velocity.clamp_length_max(KICK);
            let told = self.physics_mut().set_character(character, kick);
            debug_assert!(told.is_ok(), "{told:?}");
        }
    }

    /// Pushes each heavy prop a character ran into, unless it's defeated.
    pub(crate) fn push_props(&mut self, character: BodyId, met: &[Option<Met>], push: &Push) {
        if !self.physics().body_groups(character).is_some_and(is_standing) {
            return;
        }
        for met in met.iter().flatten() {
            let Some(body) = self.physics().rigid_body(met.prop) else { continue };
            if let Some((impulse, point)) = push.on(body, met) {
                let mass = body.desc.mass;
                let (_, props, impacts) = self.felt_props();
                if let Some(prop) = props.holder(met.prop) {
                    impacts.pushed(character, prop, met.point, impulse.length(), mass);
                }
                let pushed = self.physics_mut().push_rigid(met.prop, impulse, point);
                debug_assert!(pushed.is_ok(), "{pushed:?}");
            }
        }
    }
}

/// [`crate::CombatSet::Movement`], after the drives and before any character moves.
pub(crate) fn step_props(clock: Res<'_, WorldClock>, mut characters: ResMut<'_, CharacterWorld>) {
    if characters.has_props() {
        characters.step_props(clock.0.last_delta());
    }
}

#[cfg(test)]
mod tests;
