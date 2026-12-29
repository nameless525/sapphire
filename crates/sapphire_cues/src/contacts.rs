//! Clip events where they happen (M6 A6): what a character's graph sent this frame, at the foot that sent it, with
//! the ground under it.
//!
//! A graph's events come from the pose presentation shows on the character's own clock
//! ([`GraphPlayer::events`], which says why each marker fires once at any speed and through a hitstop's hold). For
//! each, [`contacts_of`] finds where it happened: a foot's contact at the foot's joint as the pose has it after
//! [`GraphPlayer::finish`] (and IK, which plants it), a clip's own event at the character's feet. One ray down from
//! there meets the ground: its point, its normal, and the collider it hit, which the zone's
//! [`SurfaceMap`] names the kind of. The foot's yaw is the way its joint turned from rest, carried round the
//! character's own facing, so a toe-out step prints toed out. The [`Contact`] that makes is plain data of a fixed
//! size; [`CueDispatcher::fire_contact`](crate::CueDispatcher::fire_contact) fires its event's row and keeps it for
//! the frame ([`CueDispatcher::contacts`](crate::CueDispatcher::contacts)), where V7's footprints read its place,
//! yaw, normal and the ground's print.
//!
//! **Presentation only.** Nothing here reaches the simulation's `CueQueue` or a checksum: the rays are cast with
//! [`PhysicsWorld::cast_ray_tallied`] into the caller's tally, on scenery alone, never into the step's counters.

use sapphire_anim::{FiredEvent, GraphPlayer};
use sapphire_assets::graph::v2::Foot;
use sapphire_core::Name;
use sapphire_gameplay::ActorId;
use sapphire_math::{Affine3A, Vec3};
use sapphire_physics::{Group, GroupMask, HitTarget, PhysicsWorld, QueryFilter, RayTally};
use sapphire_zone::{GroundKind, GroundLayers, SurfaceMap};

/// How far over a foot's joint its ray starts, in metres: past an ankle's height over its sole on a slope, so a foot
/// planted on a step's edge still finds the step.
pub const RAY_ABOVE: f32 = 0.5;
/// How far a ray looks, in metres: a metre under the joint, as far as a planted foot can be from its ground.
pub const RAY_REACH: f32 = 1.5;

/// What a footstep's ray may meet: scenery alone, every body left out.
const SCENERY: QueryFilter = QueryFilter::new(Group::World.mask()).excluding_groups(GroupMask::ALL);

/// A clip event where it happened, from [`contacts_of`]: plain data of a fixed size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Contact {
    /// The event's name, as the graph sent it.
    pub event: Name,
    /// Whose it was: its sounds follow the actor's emitter and its effects its clock. `None` for a character no
    /// simulation stands, whose sounds play where it happened and whose effects run on the world's clock.
    pub actor: Option<ActorId>,
    /// The foot whose contact marker sent it: `None` for a clip's own event.
    pub foot: Option<Foot>,
    /// Where it happened: on the ground under the foot (or the character's feet), or where the foot is if the ray
    /// met nothing.
    pub at: Vec3,
    /// The way the foot points across the ground, as an actor's yaw: radians, +Z at 0, turning toward +X.
    pub yaw: f32,
    /// The ground's normal at [`Self::at`], out of it: +Y where the ray met nothing.
    pub normal: Vec3,
    /// The kind of ground there, by the zone's surfaces: `None` for ground no row names, or none met, which plays
    /// the step cue's default.
    pub ground: Option<GroundKind>,
}

/// The world a footstep's ray is cast in and the kinds of its ground: a zone's collision as presentation holds it, and
/// its surfaces resolved against the same colliders, and the layers its terrain's tiles paint (M6 W13b), where the
/// surfaces name a layer's kind: a ray that meets the terrain takes the kind of the layer that weighs most where
/// it met it.
#[derive(Clone, Copy)]
pub struct Underfoot<'a> {
    pub world: &'a PhysicsWorld,
    pub surfaces: &'a SurfaceMap,
    /// `None` without terrain, or where its surfaces name no layer's kind: all of it is then the terrain's kind.
    pub layers: Option<&'a GroundLayers>,
}

/// The ground a ray down met: where, its normal out of it, and its kind (`None` for ground no row names).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Footing {
    pub at: Vec3,
    pub normal: Vec3,
    pub ground: Option<GroundKind>,
}

impl Underfoot<'_> {
    /// The ground under `from`: one ray down from [`RAY_ABOVE`] over it, [`RAY_REACH`] long, onto scenery alone,
    /// counted into `tally`. `None` where it meets nothing, or starts inside a collider (distance 0, which isn't
    /// ground, as IK's rays hold). Allocates nothing.
    pub fn footing(&self, from: Vec3, tally: &mut RayTally) -> Option<Footing> {
        let hit = self.world.cast_ray_tallied(
            from + Vec3::Y * RAY_ABOVE,
            Vec3::NEG_Y,
            RAY_REACH,
            &SCENERY,
            tally,
        )?;
        if hit.distance <= 0.0 {
            return None;
        }
        let ground = match hit.target {
            HitTarget::Static(id) => {
                let layer = || self.layers.and_then(|layers| layers.layer_at(hit.point.x, hit.point.z));
                self.surfaces.ground_on(id.0, layer)
            }
            HitTarget::Body(_) => None,
        };
        Some(Footing { at: hit.point, normal: hit.normal, ground })
    }
}

/// Each event `player`'s last evaluation sent, as a [`Contact`], for a character drawn at `world_from_model` whose
/// actor is `actor`: one ray each down onto `underfoot`'s world, counted into `tally`. With no world, each stands
/// where its foot is, on no ground. Call it after the frame's pose is finished. Allocates nothing.
pub fn contacts_of(
    player: &GraphPlayer,
    world_from_model: Affine3A,
    actor: Option<ActorId>,
    underfoot: Option<Underfoot<'_>>,
    tally: &mut RayTally,
    mut each: impl FnMut(Contact),
) {
    let facing = sapphire_math::det::yaw_of_direction(world_from_model.transform_vector3(Vec3::Z));
    for event in player.events() {
        each(contact_of(player, event, world_from_model, facing, actor, underfoot, tally));
    }
}

fn contact_of(
    player: &GraphPlayer,
    event: &FiredEvent,
    world_from_model: Affine3A,
    facing: f32,
    actor: Option<ActorId>,
    underfoot: Option<Underfoot<'_>>,
    tally: &mut RayTally,
) -> Contact {
    let pose = player.pose();
    let joint =
        event.foot.and_then(|foot| foot.joint).map(usize::from).filter(|&joint| joint < pose.model().len());
    let (from, yaw) = match joint {
        Some(joint) => {
            let model = pose.model()[joint];
            // How the foot turned from rest, carried round the model's front: a rig's own foot axes don't count.
            // Nonuniform scale can shear the model matrix. Accumulate just the joint rotations,
            // matching the rest chain, and keep the scaled matrix for the contact position.
            let mut rotation = pose.locals()[joint].rotation;
            let mut parent = pose.parent(joint);
            while let Some(at) = parent {
                rotation = pose.locals()[at].rotation * rotation;
                parent = pose.parent(at);
            }
            let turned = rotation.normalize() * pose.rest_rotation(joint).inverse();
            let front = world_from_model.transform_vector3(turned * Vec3::Z);
            let yaw = if front.x.hypot(front.z) > 1e-4 {
                sapphire_math::det::yaw_of_direction(front)
            } else {
                facing
            };
            (world_from_model.transform_point3(Vec3::from(model.translation)), yaw)
        }
        None => (world_from_model.translation.into(), facing),
    };
    let mut contact = Contact {
        event: event.name,
        actor,
        foot: event.foot.map(|foot| foot.foot),
        at: from,
        yaw,
        normal: Vec3::Y,
        ground: None,
    };
    if let Some(footing) = underfoot.and_then(|underfoot| underfoot.footing(from, tally)) {
        contact.at = footing.at;
        contact.normal = footing.normal;
        contact.ground = footing.ground;
    }
    contact
}

#[cfg(test)]
mod tests {
    use sapphire_anim::{CharacterPose, FiredFoot, GraphBinding};
    use sapphire_assets::{
        AssetId,
        clip::{Clip, DEFAULT_RATE},
        graph::v2::{AnimGraph, Contact as Marker},
        skeleton::{Joint, JointTransform, Skeleton},
    };
    use sapphire_math::Quat;

    use super::*;

    #[test]
    fn a_scaled_root_moves_the_contact_without_changing_its_turn() {
        let id = AssetId::from_bytes([7; 16]);
        let joints = [
            Joint { name: "root".into(), parent: None, rest: JointTransform::IDENTITY },
            Joint {
                name: "foot".into(),
                parent: Some(0),
                rest: JointTransform { translation: [0., 0., 1.], ..JointTransform::IDENTITY },
            },
        ];
        let rig = Skeleton::new(&joints).to_cooked().unwrap();
        let skeleton = Skeleton::read(&rig).unwrap();
        let bytes = Clip {
            name: "rest".into(),
            skeleton: Some(AssetId::from_bytes([9; 16])),
            joint_count: 2,
            rate: DEFAULT_RATE,
            ticks: 30,
            ..Clip::default()
        }
        .to_cooked()
        .unwrap();
        let clips = [(id, Clip::read(&bytes).unwrap())];
        let mut graph = AnimGraph::from_document(
            r#"(type:"sapphire::assets::AnimGraph",version:1,data:(
            clips:[(name:"rest",source:"07070707-0707-0707-0707-070707070707")],
            locomotion:(start:"standing",states:[(name:"standing",plays:Clip(clip:"rest",looping:true))]),
        ))"#,
        )
        .unwrap();
        graph.resolve(|_| id);
        let binding =
            GraphBinding::from_program(&graph.compile().unwrap(), skeleton, None, 0, clips.as_slice())
                .unwrap();
        let mut player = GraphPlayer::new(binding.into(), CharacterPose::new(skeleton, &[], &[], vec![]), 5);
        let event = FiredEvent {
            name: Name::new("step"),
            foot: Some(FiredFoot { foot: Foot::Left, contact: Marker::Down, joint: Some(1) }),
        };
        for scale in [Vec3::ONE, Vec3::splat(0.5), Vec3::new(1., 2., 0.5)] {
            player.pose_mut().locals_mut()[0].scale = scale;
            player.pose_mut().locals_mut()[1].rotation = Quat::from_rotation_y(std::f32::consts::FRAC_PI_2);
            player.pose_mut().finish();
            let step =
                contact_of(&player, &event, Affine3A::IDENTITY, 0., None, None, &mut RayTally::default());
            assert!((step.yaw.to_degrees() - 90.).abs() < 0.01);
            assert_eq!(step.at.z, scale.z);
        }
    }
}
