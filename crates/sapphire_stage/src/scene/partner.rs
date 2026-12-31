//! Whom the look-dev character shakes hands with (`--look-dev <shot> --graph handshake`, M7 I5): the smallest scene
//! that has two characters joined together. With `handshake-struck` the character is hit meanwhile (M7 D5).
//!
//! The partner is of the character's own kind and plays the same graph from the same script, further on in its idle,
//! so the two sway apart and the hands have something to hold against. It has a mesh, a face and hair, and no IK: its
//! soles stand by its clip. It's here for as long as the version of the character it was made with.

use std::sync::Arc;

use sapphire_anim::GraphInput;
use sapphire_assets::AssetId;
use sapphire_body::{AnchorId, Body};
use sapphire_contact::{
    Contact, ContactEnd, ContactFlags, ContactId, ContactKind, ContactLoad, ContactSpec, Endpoint, GroupKey,
    MemberKey, Motion, Request, Source, SupportMode,
};
use sapphire_ecs::prelude::*;
use sapphire_math::{Mat4, Vec3};

use super::Scene;
use crate::Content;
use crate::bodies::{GraphDriver, JoinError};
use crate::extract::{RenderMesh, RenderTransform};

/// How far in front of the character the partner stands, in metres, where two people shake hands.
const APART: f32 = 0.75;
/// How far on in the graph the partner is, in ticks: most of a breath.
const AHEAD: f64 = 70.0;
/// Over how many ticks the hands take each other. Letting go takes as long.
const TAKES: u16 = 18;

/// The look-dev character's partner.
#[derive(Debug)]
pub(super) struct Partner {
    pub(super) entity: Entity,
    group: GroupKey,
    shake: Request,
    /// Whether the two were told to shake hands.
    is_told: bool,
}

/// Right palm to right palm.
pub(crate) fn handshake(members: [MemberKey; 2]) -> Request {
    let palm = AnchorId::named("palm_r").expect("a standard anchor");
    let [a, b] = members.map(|member| ContactEnd::Anchor { member, anchor: palm });
    let spec = ContactSpec {
        id: ContactId::new(1).expect("not 0"),
        generation: 0,
        a,
        b,
        kind: ContactKind::Grip,
        effector_end: Some(Endpoint::A),
        support_modes: [SupportMode::Free; 2],
        gap: 0.0,
        tolerance: 0.0,
        slide: 0.0,
        weight: ContactLoad::FULL,
        priority: 0,
        flags: ContactFlags::ALIGN_NORMAL,
        breaks: None,
    };
    let contact = Contact::new(spec).expect("two hands of two people");
    Request { contact, motion: Motion::Ramp { ticks: TAKES }, let_go_ticks: TAKES, make_way_ticks: 0 }
}

impl Partner {
    /// Where the partner stands, and what it plays, beside a character at `root` that plays `input`.
    pub(super) fn frame(root: Mat4, input: GraphInput) -> (Mat4, GraphInput) {
        let there = Mat4::from_translation(Vec3::Z * APART) * Mat4::from_rotation_y(std::f32::consts::PI);
        (root * there, GraphInput { ticks: input.ticks + AHEAD, ..input })
    }
}

impl Scene {
    /// Stands somebody of the playable `kind`, which `content` holds, in front of the character of that kind that
    /// [`Self::play_graph`] gave a graph. They shake hands while the script says so
    /// ([`GraphScript::has_partner`](crate::anim_graph::GraphScript::has_partner)). `springs_on` is for the partner's.
    pub fn stand_partner(
        &mut self,
        content: &Content,
        kind: AssetId,
        springs_on: bool,
    ) -> Result<(), String> {
        let body = content
            .body_of(kind)?
            .ok_or("two can only be joined by a cooked body, and this kind has none")?;
        let driver = crate::lookdev::graph_driver(content, kind)?.with_springs_on(springs_on);
        self.add_partner(driver, &body).map_err(|error| error.to_string())
    }

    pub(crate) fn add_partner(&mut self, driver: GraphDriver, body: &Arc<Body>) -> Result<(), JoinError> {
        self.leave_partner();
        let world = self.ecs.world_mut();
        let character = world.entity(self.character);
        let (Some(&mesh), Some(&rig)) = (character.get::<RenderMesh>(), character.get()) else {
            return Err(JoinError::NoGraph);
        };
        let rig: sapphire_world::light_rig::CharacterLightRig = rig;
        let place = character.get::<RenderTransform>().map_or(Mat4::IDENTITY, |transform| transform.0);
        let (pose, figure) = (driver.render_pose(), driver.render_figure());
        let entity = world.spawn((mesh, RenderTransform(place), driver, pose, figure, rig)).id();
        let joined = self.join_partner(entity, body);
        if joined.is_err() {
            self.ecs.world_mut().despawn(entity);
        }
        self.own.partner = Some(joined?);
        self.extract_poses();
        Ok(())
    }

    fn join_partner(&mut self, entity: Entity, body: &Arc<Body>) -> Result<Partner, JoinError> {
        let group = self.groups_mut().ok_or(JoinError::Midway)?.create_group()?;
        let members = [self.join(group, self.character, body)?, self.join(group, entity, body)?];
        Ok(Partner { entity, group, shake: handshake(members), is_told: false })
    }

    /// Sends the partner away: the character plays something else, or is another.
    pub(super) fn leave_partner(&mut self) {
        if let Some(partner) = self.own.partner.take() {
            self.ecs.world_mut().despawn(partner.entity);
        }
    }

    /// Has the two shake hands from now on, or let go.
    pub(super) fn tell_partner(&mut self, shakes: bool) {
        let Some(partner) = &mut self.own.partner else { return };
        if std::mem::replace(&mut partner.is_told, shakes) == shakes {
            return;
        }
        let (group, shake) = (partner.group, partner.shake);
        let asked = if shakes { std::slice::from_ref(&shake) } else { &[] };
        // Refused if either has left, as whoever falls has. Then there's nobody to shake hands with.
        if let Some(Err(error)) = self.groups_mut().map(|groups| groups.want(group, Source::Authored, asked))
        {
            tracing::info!(target: super::LOG_TARGET, %error, "nobody shakes hands");
        }
    }
}
