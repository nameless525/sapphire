//! Whom the look-dev character shakes hands with (`--look-dev <shot> --graph handshake`, M7 I5): the smallest scene
//! that has two characters joined together. With `handshake-struck` the character is hit meanwhile (M7 D5).
//!
//! The partner is of the character's own kind and plays the same graph from the same script, further on in its idle,
//! so the two sway apart and the hands have something to hold against. It has a mesh, a face and hair, and no IK: its
//! soles stand by its clip. It's here for as long as the version of the character it was made with.

use sapphire_anim::GraphInput;
use sapphire_assets::AssetId;
use sapphire_ecs::prelude::*;
use sapphire_math::{Mat4, Vec3};

use super::Scene;
use super::joined::{HANDSHAKE, HoldError, HoldKey, Source};
use crate::Content;
use crate::bodies::GraphDriver;
use crate::extract::{RenderMesh, RenderTransform};

/// How far in front of the character the partner stands, in metres, where two people shake hands.
const APART: f32 = 0.75;
/// How far on in the graph the partner is, in ticks: most of a breath.
const AHEAD: f64 = 70.0;

/// The look-dev character's partner.
#[derive(Debug)]
pub(super) struct Partner {
    pub(super) entity: Entity,
    /// Whether the two were told to shake hands, and the hold if they have one.
    is_told: bool,
    hold: Option<HoldKey>,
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
        let driver = crate::lookdev::graph_driver(content, kind)?.with_springs_on(springs_on);
        if !driver.has_mesh_body() {
            return Err("two can only be joined by a cooked body, and this kind has none".to_owned());
        }
        self.add_partner(driver)
    }

    pub(crate) fn add_partner(&mut self, driver: GraphDriver) -> Result<(), String> {
        self.leave_partner();
        let world = self.ecs.world_mut();
        let character = world.entity(self.character);
        let (Some(&mesh), Some(&rig)) = (character.get::<RenderMesh>(), character.get()) else {
            return Err("there's no character to stand in front of".to_owned());
        };
        let rig: sapphire_world::light_rig::CharacterLightRig = rig;
        let place = character.get::<RenderTransform>().map_or(Mat4::IDENTITY, |transform| transform.0);
        let (pose, figure) = (driver.render_pose(), driver.render_figure());
        let entity = world.spawn((mesh, RenderTransform(place), driver, pose, figure, rig)).id();
        self.own.partner = Some(Partner { entity, is_told: false, hold: None });
        self.extract_poses();
        Ok(())
    }

    /// Sends the partner away: the character plays something else, or is another.
    pub(super) fn leave_partner(&mut self) {
        if let Some(partner) = self.own.partner.take() {
            self.ecs.world_mut().despawn(partner.entity);
        }
    }

    /// Every hold is over, theirs as well: they take hands again if the script still says so.
    pub(super) fn forget_handshake(&mut self) {
        if let Some(partner) = &mut self.own.partner {
            (partner.is_told, partner.hold) = (false, None);
        }
    }

    /// Has the two shake hands while the script says so.
    pub(super) fn tell_partner(&mut self) {
        let shakes = self.graph_show.as_ref().is_some_and(|show| show.shakes_hands());
        let Some(&Partner { entity, is_told, hold }) = self.own.partner.as_ref() else { return };
        if is_told == shakes {
            return;
        }
        let held = if shakes {
            match self.hold(HANDSHAKE, &[self.character, entity], Source::Authored) {
                // It's asked for again with the next frame.
                Err(HoldError::NotNow(_)) => return,
                Err(error) => {
                    tracing::info!(target: super::LOG_TARGET, %error, "nobody shakes hands");
                    None
                }
                Ok(hold) => Some(hold),
            }
        } else {
            // It's over already if either has left, as whoever falls has.
            hold.map(|hold| self.let_go(hold));
            None
        };
        if let Some(partner) = &mut self.own.partner {
            (partner.is_told, partner.hold) = (shakes, held);
        }
    }
}
