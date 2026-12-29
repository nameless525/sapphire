//! The pose of a character that plays one clip, on a look-dev stage.
//!
//! A drop lost in the air is handed back to the clip within the frame, where the clip has got to by then: the one
//! place a pose moves a root that's listed. The ragdoll goes before the sample, which it replaces rather than follows. The
//! clip's own morphs are drawn, with no face over them.

use std::time::Duration;

use sapphire_anim::{ArchivedClip, SpringWork};
use sapphire_ecs::prelude::*;
use sapphire_math::Affine3A;
use sapphire_ragdoll::{RagdollQuality, RagdollWork};
use sapphire_time::Stopwatch;

use crate::bodies::clip::ClipPlayer;
use crate::bodies::drawn::Drawn;
use crate::bodies::finish::{FinishInput, PoseChange, finish};
use crate::bodies::list::Listed;
use crate::extract::RenderTransform;
use crate::ragdolls::RagdollSlots;

/// The frame of one character that plays a clip: its player and everything that follows the skeleton.
pub(crate) struct ClipEvaluation<'a> {
    player: Mut<'a, ClipPlayer>,
    drawn: Drawn<'a>,
    transform: Mut<'a, RenderTransform>,
    /// Its line on the frame's list, moved with it by a drop that's handed back.
    listed: &'a mut Listed,
    /// Where to sample the clip: `None` on a frame only its springs or its ragdoll have work in.
    position: Option<f32>,
    /// The time this frame draws on the entity's clock, in ticks.
    ticks: f64,
    /// How its ragdoll steps, and the stage's ragdolls against the tier's cap (M6 A10).
    ragdoll_quality: RagdollQuality,
    ragdoll_slots: &'a mut RagdollSlots,
    /// What its springs did.
    pub(crate) spring_work: SpringWork,
    pub(crate) spring_time: Duration,
    /// What its ragdoll did.
    pub(crate) ragdoll_work: RagdollWork,
    pub(crate) ragdoll_time: Duration,
}

impl<'a> ClipEvaluation<'a> {
    /// The frame of the character `listed` lists, at `position` of its clip and `ticks` on its clock.
    pub(crate) fn new(
        player: Mut<'a, ClipPlayer>,
        drawn: Drawn<'a>,
        transform: Mut<'a, RenderTransform>,
        listed: &'a mut Listed,
        (position, ticks): (Option<f32>, f64),
        (ragdoll_quality, ragdoll_slots): (RagdollQuality, &'a mut RagdollSlots),
    ) -> Self {
        Self {
            player,
            drawn,
            transform,
            listed,
            position,
            ticks,
            ragdoll_quality,
            ragdoll_slots,
            spring_work: SpringWork::default(),
            spring_time: Duration::ZERO,
            ragdoll_work: RagdollWork::default(),
            ragdoll_time: Duration::ZERO,
        }
    }

    /// Samples `clip`, or steps the ragdoll that holds the pose instead, and finishes the frame
    /// ([`super::super`]). Allocates nothing.
    pub(crate) fn run(&mut self, clip: &ArchivedClip) {
        let player = &mut *self.player;
        let mut pose = PoseChange::None;
        let was_held = player.ragdoll_holds();
        let mut position = self.position;
        let drawn = player.drawn.map(|(position, _)| f32::from_bits(position));
        // A new drop inherits this sample's travel, which the list has already. Once it starts, the fall's in control.
        if let Some(ragdoll) = player.ragdoll.as_mut().filter(|ragdoll| ragdoll.is_due(&self.listed.root)) {
            let started = Stopwatch::start();
            let (wrote, work) = ragdoll.frame(
                &mut player.pose,
                clip,
                self.position.or(drawn),
                self.ticks,
                &self.listed.root,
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
            if let Some(root) = position.and_then(|at| player.root_at(clip, at)) {
                self.listed.root = root;
                self.listed.draw_at_root(&mut self.transform);
            }
        }
        let root = self.listed.root;
        if let Some(ragdoll) = player.ragdoll.as_mut() {
            ragdoll.note_place(self.ticks, &root);
        }
        if let Some(position) = position.filter(|_| !held) {
            pose = PoseChange::Joints;
            player.pose.sample(clip, position);
            if let Some(ik) = &mut player.ik {
                ik.solve(&mut player.pose, root);
            }
        }
        // On the ground its IK's feet stand on, while they show at all (M5 C2).
        let springs = self.listed.springs;
        let on_ground = springs.floor && player.ik.as_ref().is_some_and(|ik| ik.feet_weight() > 0.0);
        let input = FinishInput {
            pose,
            springs_root: Affine3A::from_mat4(root),
            springs_ticks: self.ticks,
            springs_run: springs.run,
            wind: springs.wind,
            floor: on_ground.then_some(root),
            torso_contact: false,
        };
        let done = finish(player.body(), &mut self.drawn, &input);
        (self.spring_work, self.spring_time) = (done.springs, done.spring_time);
    }
}
