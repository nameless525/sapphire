//! The pose of a character that plays a graph: a fighter, the stage's own or one of a crowd.
//!
//! The graph, then IK, then the ragdoll if it has one. Of the four sources only this one can fall and be handed
//! back to its graph within one frame, and only this one has a face.

use sapphire_anim::{CombatInput, FaceLayer, GraphInput, graph_foot_contact};
use sapphire_ecs::prelude::*;
use sapphire_ground::Ground;
use sapphire_math::{Mat4, Vec3};
use sapphire_ragdoll::RagdollQuality;
use sapphire_time::Stopwatch;

use crate::anim_graph::ClipTable;
use crate::bodies::drawn::Drawn;
use crate::bodies::finish::{FinishInput, PoseChange, finish};
use crate::bodies::graph::GraphDriver;
use crate::bodies::list::{Listed, SpringTurn};
use crate::bodies::read::Outcome;
use crate::ik::{IkControls, IkDriver};
use crate::ragdolls::{PosedAt, RagdollDriver};

impl GraphDriver {
    /// [`Self::pose_joints`], with the rig's constraints and the model pose after it, for whatever reads the pose
    /// before the frame is finished.
    pub(crate) fn pose_frame(
        &mut self,
        input: &GraphInput,
        clips: &ClipTable<'_>,
        place: Mat4,
        ground: &Ground,
    ) -> bool {
        let posed = self.pose_joints(input, clips, place, ground);
        if posed {
            self.player.finish();
        }
        posed
    }

    /// The frame's joints, with the character standing at `place` as `ground` sees it: the graph, then
    /// IK over what it made. Says whether the pose moved: if so, it's still to be finished
    /// ([`PoseChange::Joints`]).
    ///
    /// When it didn't, the pose already in the character is solved, so nothing's solved again: that
    /// would be a solve over a solve. So a grip moved under a frozen graph waits for the thaw, where
    /// under a clip it shows at once (`IkDriver::wants_evaluation`, which resamples). A freeze is a
    /// few frames, nothing changes grip inside one yet, and hands aren't what a hit's freeze shows.
    /// A game that needs it can ask the player to hand over again. Allocates nothing.
    pub(crate) fn pose_joints(
        &mut self,
        input: &GraphInput,
        clips: &ClipTable<'_>,
        place: Mat4,
        ground: &Ground,
    ) -> bool {
        let mut turning = None;
        let mut receiving = None;
        if let Some(ik) = &mut self.ik {
            ik.take_time(input.ticks);
            ik.stand_on(ground);
            let feet = if input.locomotion.grounded { ik.feet_weight() } else { 0.0 };
            ik.set_controls(IkControls { feet, ..ik.controls() });
            if let Some(turn) = &mut self.turn {
                (turning, receiving) = turn.prepare(&self.player, clips, input, place, || ik.turn_support());
            }
        }
        let support = self.ik.as_ref().and_then(IkDriver::ground_support);
        // What the face's look overrides leave of eyes the rig turns by bone (M6 A22).
        self.player.set_eyes_share(self.face.as_ref().map_or(1.0, FaceLayer::look_kept));
        // Where it faces, for the fit's lean into a turn (M6 A7b).
        self.player.set_facing(sapphire_math::det::yaw_of_direction(place.z_axis.truncate()));
        // What the player has is the pose before, if this frame's is later.
        if self.posed.is_some_and(|posed| input.ticks > posed.ticks) {
            self.before.locals.copy_from_slice(self.player.pose().locals());
            self.before.at = self.posed;
        }
        let evaluated = self.player.evaluate_with_support(input, clips, clips.version(), receiving, support);
        let teleports = self.player.teleports();
        let jumped = teleports != self.teleports;
        if input.locomotion.grounded {
            self.prepared_takeoff =
                input.locomotion.preparing_jump || input.locomotion.moving_jump_preparation.is_some();
        } else if jumped || input.cut {
            self.prepared_takeoff = false;
        }
        if jumped {
            self.teleports = teleports;
            self.membership.jump();
            // It didn't move here from there.
            self.before.at = None;
            if let Some(springs) = &mut self.springs {
                springs.reset();
            }
            if let Some(ik) = &mut self.ik {
                ik.reset();
            }
        }
        if evaluated {
            if let Some(ik) = &mut self.ik {
                let contact = graph_foot_contact(&self.player, clips, place, turning);
                if let Some(turn) = &mut self.turn {
                    turn.apply_spine(self.player.pose_mut(), self.joints.spine(), contact);
                }
                let head_look_weight = self.authored_head_look.as_mut().map_or(1.0, |look| {
                    let sample = self.player.whole_body_combat_position(look.movement(), clips);
                    look.weight(input.ticks, sample, jumped || input.cut)
                });
                ik.set_launch_speed_before(self.player.launch_speed_before());
                ik.set_release(!input.locomotion.grounded, self.prepared_takeoff);
                ik.set_moving_takeoff(input.locomotion.moving_jump_preparation);
                ik.solve_with_contact(self.player.pose_mut(), place, ground, contact, head_look_weight);
            }
            self.posed = Some(PosedAt { ticks: input.ticks, root: place });
        }
        evaluated
    }
}

/// The frame of one character that plays a graph: its driver and everything that follows the skeleton.
pub struct GraphEvaluation<'a> {
    pub driver: Mut<'a, GraphDriver>,
    drawn: Drawn<'a>,
    input: GraphInput,
    /// Where it's drawn, and stands as the ground sees it.
    root: Mat4,
    /// How far it has run on a treadmill ([`Self::on_treadmill`]).
    travel: Vec3,
    springs: SpringTurn,
    /// Its ragdoll, for a character that can fall as one (M6 A11, [`Self::with_ragdoll`]), and how it steps.
    ragdoll: Option<&'a mut RagdollDriver>,
    ragdoll_quality: RagdollQuality,
    outcome: Outcome,
}

impl<'a> GraphEvaluation<'a> {
    /// The frame of the character `listed` lists, playing `input`.
    #[must_use]
    pub fn new(driver: Mut<'a, GraphDriver>, drawn: Drawn<'a>, input: GraphInput, listed: &Listed) -> Self {
        Self {
            driver,
            drawn,
            input,
            root: listed.root,
            travel: Vec3::ZERO,
            springs: SpringTurn::REST,
            ragdoll: None,
            ragdoll_quality: RagdollQuality::DESKTOP_HIGH,
            outcome: Outcome::default(),
        }
    }

    /// This frame, its springs on their `turn` ([`GraphDriver::spring_turn`]). Without one they rest.
    #[must_use]
    pub fn with_springs(self, turn: SpringTurn) -> Self {
        Self { springs: turn, ..self }
    }

    /// This frame, `travel` run on a treadmill: drawn in place, with its springs feeling the distance.
    #[must_use]
    pub(crate) fn on_treadmill(self, travel: Vec3) -> Self {
        Self { travel, ..self }
    }

    /// This frame, with the character's ragdoll stepped at `quality` (M6 A11): a drop asked for, holding its
    /// slot, starts from the graph's pose, and while it holds the pose the graph and its IK wait. A powered
    /// reaction (M6 A12) starts the same way, but the graph and its IK go on, every frame, as its target.
    #[must_use]
    pub fn with_ragdoll(self, ragdoll: Option<&'a mut RagdollDriver>, quality: RagdollQuality) -> Self {
        Self { ragdoll, ragdoll_quality: quality, ..self }
    }

    /// What its frame did, once it has run.
    #[must_use]
    pub fn outcome(&self) -> Outcome {
        self.outcome
    }

    /// Plays `input` before this frame, for a character whose first pose starts part of the way through a stride.
    pub(crate) fn start_from(&mut self, input: &GraphInput, clips: &ClipTable<'_>, ground: &Ground) {
        self.driver.pose_frame(input, clips, self.root, ground);
    }

    /// The character's whole frame on `ground`: its pose, then what's drawn of it ([`super::super`]). For one in a
    /// group that's the pose alone, as the group moves it before it's finished. Allocates nothing.
    pub fn run(&mut self, clips: &ClipTable<'_>, ground: &Ground) {
        let input = self.pose(clips, ground);
        if self.driver.membership.leave_finish(input) {
            return;
        }
        self.outcome.finished(finish(self.driver.body(), &mut self.drawn, &self.root, &input, ground));
    }

    /// Evaluates the graph, or steps the ragdoll that holds the pose instead, and says what the frame is
    /// finished with. A drop lost hands the pose back to the graph on the same frame, posed afresh as after a
    /// cut, where its defeat has got to. A powered reaction steps after the graph, toward its pose (M6 A12).
    /// Allocates nothing.
    pub(in crate::bodies) fn pose(&mut self, clips: &ClipTable<'_>, ground: &Ground) -> FinishInput {
        let driver = &mut *self.driver;
        driver.grounded = self.input.locomotion.grounded;
        let last = driver.posed;
        if let Some(ragdoll) = self.ragdoll.as_deref_mut() {
            // As it moved to where it was last drawn: this frame's pose already plays what the blow set going.
            let at = driver.before.at.zip(driver.posed).filter(|_| !self.input.cut);
            ragdoll.keep_motion(self.input.ticks, at, |before, last| {
                before.copy_from_slice(&driver.before.locals);
                last.copy_from_slice(driver.player.pose().locals());
            });
        }
        let held =
            self.ragdoll.as_deref().is_some_and(|ragdoll| ragdoll.is_active() && !ragdoll.is_powered());
        if !held || !self.input.defeated || self.input.cut {
            driver.suspended_defeat = None;
        }
        if held
            && self.input.defeated
            && let Some(movement) = self.input.combat
        {
            driver.suspended_defeat = Some((movement, self.input.ticks - movement.position));
        }
        let waits = self.ragdoll.as_deref().is_some_and(RagdollDriver::waits);
        self.outcome.evaluated = !held && driver.pose_joints(&self.input, clips, self.root, ground);
        let moved = !held && driver.join_pose(self.outcome.evaluated, self.input.ticks, &self.root, waits);
        let mut pose = match (self.outcome.evaluated, moved) {
            (true, _) => PoseChange::Joints,
            (false, true) => PoseChange::Carried,
            (false, false) => PoseChange::None,
        };
        // On a frozen clock a drop waits for it to move.
        let frozen = !self.input.cut && last.is_some_and(|last| last.ticks == self.input.ticks);
        if let Some(ragdoll) = self.ragdoll.as_deref_mut().filter(|ragdoll| !(frozen && ragdoll.waits())) {
            // It starts from the finished pose, and is driven toward it.
            if self.outcome.evaluated {
                driver.player.finish();
                pose = PoseChange::Whole;
            }
            let started = Stopwatch::start();
            // Where it's drawn: a treadmill's travel is the springs', not the ground's.
            let (joints, ticks) = (driver.player.pose_mut(), self.input.ticks);
            let posed = (self.outcome.evaluated, self.input.combat);
            let place = (&self.root, ground);
            let (wrote, work) = ragdoll.frame_posed(joints, posed, ticks, place, self.ragdoll_quality);
            if wrote {
                pose = PoseChange::Joints;
            }
            let outcome = &mut self.outcome;
            (outcome.ragdoll_wrote, outcome.ragdoll, outcome.ragdoll_time) = (wrote, work, started.elapsed());
            if held && !ragdoll.is_active() {
                if let Some((movement, started)) = driver.suspended_defeat.take() {
                    self.input.combat =
                        Some(CombatInput { position: self.input.ticks - started, ..movement });
                }
                self.input.cut = true;
                self.outcome.evaluated = driver.pose_joints(&self.input, clips, self.root, ground);
                if self.outcome.evaluated {
                    pose = PoseChange::Joints;
                }
            }
        }
        self.outcome.ragdoll_holds = self.ragdoll.as_deref().is_some_and(RagdollDriver::is_active);
        let grounded = self.input.locomotion.grounded;
        FinishInput {
            pose,
            travel: self.travel,
            springs_ticks: self.input.ticks,
            springs_run: self.springs.run,
            wind: self.springs.wind,
            on_ground: self.springs.floor && grounded,
            torso_contact: grounded,
        }
    }
}
