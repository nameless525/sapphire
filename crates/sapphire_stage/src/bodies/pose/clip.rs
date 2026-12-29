//! The pose of a character that plays one clip, on a look-dev stage.
//!
//! Root motion places it here, since a drop lost in the air is handed back to the clip within the frame, at
//! where the clip has got to. The ragdoll goes before the sample, which it replaces rather than follows. The
//! clip's own morphs are drawn, with no face over them.

use std::time::Duration;

use sapphire_anim::{ArchivedClip, SpringWork, root_motion};
use sapphire_ecs::prelude::*;
use sapphire_math::{Affine3A, Mat4, Vec3};
use sapphire_ragdoll::{RagdollQuality, RagdollWork};
use sapphire_time::Stopwatch;

use crate::bodies::clip::ClipPlayer;
use crate::bodies::drawn::Drawn;
use crate::bodies::finish::{FinishInput, PoseChange, finish};
use crate::extract::RenderTransform;
use crate::ragdolls::RagdollSlots;

/// The frame of one character that plays a clip: its player and everything that follows the skeleton.
pub(crate) struct ClipEvaluation<'a> {
    pub(crate) player: Mut<'a, ClipPlayer>,
    pub(crate) drawn: Drawn<'a>,
    pub(crate) transform: Mut<'a, RenderTransform>,
    /// Where to evaluate the clip: `None` on a frame only the springs have work in.
    pub(crate) position: Option<f32>,
    /// The time this frame draws on the entity's clock, in ticks.
    pub(crate) ticks: f64,
    /// Whether its springs run this frame ([`ClipPlayer::springs_run`]).
    pub(crate) springs_run: bool,
    /// Whether its springs lie on the ground under its feet ([`SpringView::floor`](crate::animate::SpringView::floor)).
    pub(crate) floor: bool,
    /// The air its springs lean into ([`ClipPlayer::springs_air`], M6 Y3).
    pub(crate) wind: Vec3,
    /// What its springs did.
    pub(crate) spring_work: SpringWork,
    pub(crate) spring_time: Duration,
    /// How its ragdoll steps, and the stage's ragdolls against the tier's cap (M6 A10).
    pub(crate) ragdoll_quality: RagdollQuality,
    pub(crate) ragdoll_slots: &'a mut RagdollSlots,
    /// What its ragdoll did.
    pub(crate) ragdoll_work: RagdollWork,
    pub(crate) ragdoll_time: Duration,
}

impl ClipEvaluation<'_> {
    /// Samples `clip`, or steps the ragdoll that holds the pose instead, and finishes the frame
    /// ([`super::super`]). Allocates nothing.
    pub(crate) fn run(&mut self, clip: &ArchivedClip) {
        let player = &mut *self.player;
        let mut pose = PoseChange::None;
        let was_held = player.ragdoll_holds();
        let mut position = self.position;
        let drawn = player.drawn.map(|(position, _)| f32::from_bits(position));
        let place = |at| {
            let root = root_motion(clip, at).map_or(Mat4::IDENTITY, |root| root.to_mat4());
            RenderTransform(player.base * root)
        };
        // A new drop inherits this sample's travel. Once it starts, leave the fall in control.
        if !was_held
            && player.root_motion
            && let Some(at) = position
        {
            self.transform.set_if_neq(place(at));
        }
        if let Some(ragdoll) = player.ragdoll.as_mut().filter(|ragdoll| ragdoll.is_due(&self.transform.0)) {
            let started = Stopwatch::start();
            let (wrote, work) = ragdoll.frame(
                &mut player.pose,
                clip,
                self.position.or(drawn),
                self.ticks,
                &self.transform.0,
                self.ragdoll_quality,
                self.ragdoll_slots,
            );
            self.ragdoll_work = work;
            self.ragdoll_time = started.elapsed();
            if wrote {
                pose = PoseChange::Joints;
            }
        }
        let held = player.ragdoll_holds();
        if was_held && !held {
            // A lost fall last wrote the pose even when the clip's cached sample hasn't moved.
            position = position.or(drawn);
            if player.root_motion
                && let Some(at) = position
            {
                self.transform.set_if_neq(place(at));
            }
        }
        if let Some(ragdoll) = player.ragdoll.as_mut() {
            ragdoll.note_place(self.ticks, &self.transform.0);
        }
        if let Some(position) = position.filter(|_| !held) {
            pose = PoseChange::Joints;
            player.pose.sample(clip, position);
            if let Some(ik) = &mut player.ik {
                ik.solve(&mut player.pose, self.transform.0);
            }
        }
        // On the ground its IK's feet stand on, while they show at all (M5 C2).
        let on_ground = self.floor && player.ik.as_ref().is_some_and(|ik| ik.feet_weight() > 0.0);
        let input = FinishInput {
            pose,
            springs_root: Affine3A::from_mat4(self.transform.0),
            springs_ticks: self.ticks,
            springs_run: self.springs_run,
            wind: self.wind,
            floor: on_ground.then_some(self.transform.0),
            torso_contact: false,
        };
        let done = finish(player.body(), &mut self.drawn, &input);
        (self.spring_work, self.spring_time) = (done.springs, done.spring_time);
    }
}
