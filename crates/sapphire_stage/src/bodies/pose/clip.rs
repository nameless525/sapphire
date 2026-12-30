//! The pose of a character that plays one clip, on a look-dev stage.
//!
//! A drop lost in the air is handed back to the clip within the frame, where the clip has got to by then: the one
//! place a pose moves a root that's listed. The ragdoll goes before the sample, which it replaces rather than follows. The
//! clip's own morphs are drawn, with no face over them.

use sapphire_anim::ArchivedClip;
use sapphire_ecs::prelude::*;
use sapphire_ground::Ground;
use sapphire_math::{Mat4, Vec3};
use sapphire_ragdoll::RagdollQuality;
use sapphire_time::Stopwatch;

use crate::bodies::clip::ClipPlayer;
use crate::bodies::drawn::Drawn;
use crate::bodies::finish::{FinishInput, PoseChange, finish};
use crate::bodies::list::{Listed, SpringTurn};
use crate::bodies::read::Outcome;
use crate::extract::RenderTransform;
use crate::ragdolls::{PosedAt, RagdollDriver};

/// The frame of one character that plays a clip: its player and everything that follows the skeleton.
pub(crate) struct ClipEvaluation<'a> {
    player: Mut<'a, ClipPlayer>,
    drawn: Drawn<'a>,
    transform: Mut<'a, RenderTransform>,
    listed: Listed,
    /// Where to sample the clip: `None` on a frame only its springs or its ragdoll have work in.
    position: Option<f32>,
    /// The time this frame draws on the entity's clock, in ticks.
    ticks: f64,
    springs: SpringTurn,
    ragdoll_quality: RagdollQuality,
    /// Where a drop that's handed back has moved it.
    moved_to: Option<Mat4>,
    outcome: Outcome,
}

impl<'a> ClipEvaluation<'a> {
    /// The frame of the character `listed` lists, at `position` of its clip and `ticks` on its clock.
    pub(crate) fn new(
        player: Mut<'a, ClipPlayer>,
        drawn: Drawn<'a>,
        transform: Mut<'a, RenderTransform>,
        listed: Listed,
        (position, ticks, springs): (Option<f32>, f64, SpringTurn),
        ragdoll_quality: RagdollQuality,
    ) -> Self {
        let (moved_to, outcome) = (None, Outcome::default());
        Self {
            player,
            drawn,
            transform,
            listed,
            position,
            ticks,
            springs,
            ragdoll_quality,
            moved_to,
            outcome,
        }
    }

    /// Whether its drop was lost in the air, for whoever counts the stage's ragdolls. Said once.
    pub(crate) fn take_lost(&mut self) -> bool {
        self.player.ragdoll.as_mut().is_some_and(RagdollDriver::take_lost)
    }

    /// The character's whole frame: its pose, then what's drawn of it ([`super::super`]). Says what that did, and
    /// where a drop that's handed back has moved it. Allocates nothing.
    pub(crate) fn run(&mut self, clip: &ArchivedClip, ground: &Ground) -> (Outcome, Option<Mat4>) {
        let input = self.pose(clip, ground);
        let (body, root) = (self.player.body(), &self.listed.root);
        self.outcome.finished(finish(body, &mut self.drawn, root, &input, ground));
        (self.outcome, self.moved_to)
    }

    /// Samples `clip`, or steps the ragdoll that holds the pose instead, and says what the frame is finished with.
    /// Allocates nothing.
    pub(in crate::bodies) fn pose(&mut self, clip: &ArchivedClip, ground: &Ground) -> FinishInput {
        let player = &mut *self.player;
        let mut pose = PoseChange::None;
        let was_held = player.ragdoll_holds();
        let mut position = self.position;
        let drawn = player.drawn.map(|(position, _)| f32::from_bits(position));
        // A drop asked for waits for somewhere to fall from.
        let falls = player.ragdoll.as_ref().is_some_and(RagdollDriver::waits);
        let fall_from = position.or(drawn).filter(|_| falls);
        if let Some(at) = fall_from {
            player.pose.sample(clip, at);
            player.keep_motion(clip, at, (self.ticks, &self.listed.root));
        }
        // A new drop inherits this sample's travel, which the list has already. Once it starts, the fall's in control.
        let due = |ragdoll: &&mut RagdollDriver| {
            ragdoll.is_due(&self.listed.root, ground) && (fall_from.is_some() || !falls)
        };
        if let Some(ragdoll) = player.ragdoll.as_mut().filter(due) {
            let started = Stopwatch::start();
            let posed = (fall_from.is_some(), None);
            let (wrote, work) = ragdoll.frame_posed(
                &mut player.pose,
                posed,
                self.ticks,
                (&self.listed.root, ground),
                self.ragdoll_quality,
            );
            let outcome = &mut self.outcome;
            (outcome.ragdoll_wrote, outcome.ragdoll, outcome.ragdoll_time) = (wrote, work, started.elapsed());
            if wrote {
                pose = PoseChange::Joints;
            }
        }
        let held = player.ragdoll_holds();
        if was_held && !held {
            // A lost fall last wrote the pose even when the clip's cached sample hasn't moved.
            position = position.or(drawn);
            if let Some(root) = position.and_then(|at| player.root_at(clip, at)) {
                self.listed.root = root;
                self.listed.draw_at_root(&mut self.transform);
                self.moved_to = Some(root);
            }
        }
        let root = self.listed.root;
        player.stood = Some(PosedAt { ticks: self.ticks, root });
        if let Some(position) = position.filter(|_| !held) {
            pose = PoseChange::Joints;
            player.pose.sample(clip, position);
            if let Some(ik) = &mut player.ik {
                ik.solve(&mut player.pose, root, ground);
            }
        }
        // A drop that starts samples the clip too, to fall from.
        self.outcome.evaluated = position.is_some() && !(was_held && held);
        self.outcome.ragdoll_holds = held;
        // On the ground its IK's feet stand on, while they show at all (M5 C2).
        let on_ground = self.springs.floor && player.ik.as_ref().is_some_and(|ik| ik.feet_weight() > 0.0);
        FinishInput {
            pose,
            travel: Vec3::ZERO,
            springs_ticks: self.ticks,
            springs_run: self.springs.run,
            wind: self.springs.wind,
            on_ground,
            torso_contact: false,
        }
    }
}
