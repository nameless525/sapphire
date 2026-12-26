//! What the character holds on its joints: a fight's weapon in its right hand (M2 O3), and the parts the look it
//! wears attaches (M6 W19b, a variant's `attached`). One path spawns both ([`spawn`]) and places both: each
//! frame, after whatever poses and places the character and before extraction, a held thing goes to its joint as
//! the character's pose has it, times its socket ([`place`]). It draws as a character with no body ([`Figure::of_item_at`]): lit by its
//! holder's head, fading with its holder, adding no capsule to its shadow and never coarsened.

use sapphire_ecs::prelude::*;
use sapphire_math::Mat4;
use sapphire_world::light_rig::{CharacterLightRig, LightRigId};

use super::{Figure, NearFade};
use crate::anim_graph::GraphDriver;
use crate::animate::ClipPlayer;
use crate::extract::{RenderMesh, RenderTransform};
use crate::playable::WornPart;

/// The joint a held thing sits on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Grip {
    /// The right hand, as whatever poses the character finds it: the joint its kind holds its weapon by.
    RightHand,
    /// A joint of its skeleton, by its index there.
    Joint(usize),
}

/// Something the character holds, which [`place`] puts on its joint each frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HeldItem {
    /// What draws it.
    pub entity: Entity,
    pub grip: Grip,
    /// Where the character's held pose has that joint, in its own space: where it sits while nothing poses
    /// the character.
    pub rest: Mat4,
    /// Its mesh in the joint's space.
    pub socket: Mat4,
}

/// Spawns `mesh` held by `holder` on `grip` at `socket`, lit by its holder's light rig, where the held pose has
/// it (`rest`) until the first [`place`]. `holder_figure` is as [`place`]'s.
pub(crate) fn spawn(
    world: &mut World,
    holder: Entity,
    holder_figure: Figure,
    mesh: sapphire_render::MeshHandle,
    grip: Grip,
    rest: Mat4,
    socket: Mat4,
) -> HeldItem {
    let at = rest * socket;
    let held = world.entity(holder);
    let place = held.get::<RenderTransform>().map_or(Mat4::IDENTITY, |transform| transform.0);
    let rig = held.get::<CharacterLightRig>().map_or(LightRigId::DEFAULT, |rig| rig.rig);
    let figure = held.get::<Figure>().copied().unwrap_or(holder_figure).of_item_at(at);
    let entity = world
        .spawn((
            RenderMesh(mesh),
            RenderTransform(place * at),
            CharacterLightRig { rig, head: figure.head },
            figure,
            NearFade::With(holder),
        ))
        .id();
    HeldItem { entity, grip, rest, socket }
}

/// Moves `item` to where `holder`'s pose has its joint this frame: by the clip or the graph that poses it, or
/// where its held pose has it when neither does (or a graph hasn't posed it yet). `holder_figure` is the
/// holder's own figure for a holder that has none on its entity. Allocates nothing.
pub(crate) fn place(world: &mut World, holder: Entity, holder_figure: Figure, item: &HeldItem) {
    let character = world.entity(holder);
    let place = character.get::<RenderTransform>().map_or(Mat4::IDENTITY, |transform| transform.0);
    let (clip, graph) = (character.get::<ClipPlayer>(), character.get::<GraphDriver>());
    let joint = match item.grip {
        Grip::RightHand => {
            clip.and_then(ClipPlayer::right_hand).or_else(|| graph.and_then(GraphDriver::right_hand))
        }
        Grip::Joint(joint) => {
            clip.and_then(|clip| clip.joint(joint)).or_else(|| graph.and_then(|graph| graph.joint(joint)))
        }
    }
    .unwrap_or(item.rest);
    let rig = character.get::<CharacterLightRig>().map_or(LightRigId::DEFAULT, |rig| rig.rig);
    let holder = character.get::<Figure>().copied().unwrap_or(holder_figure);
    let at = joint * item.socket;
    let figure = holder.of_item_at(at);
    let mut held = world.entity_mut(item.entity);
    if let Some(mut transform) = held.get_mut::<RenderTransform>() {
        transform.set_if_neq(RenderTransform(place * at));
    }
    if let Some(mut own) = held.get_mut::<Figure>() {
        own.set_if_neq(figure);
    }
    if let Some(mut light) = held.get_mut::<CharacterLightRig>() {
        light.set_if_neq(CharacterLightRig { rig, head: figure.head });
    }
}

/// The parts the character's worn look attaches, each held on its joint, as [`WornPart`]s they were spawned from.
#[derive(Debug, Default)]
pub(crate) struct WornParts(pub(crate) Vec<(WornPart, HeldItem)>);
