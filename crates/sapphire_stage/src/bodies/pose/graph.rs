//! The pose of a character that plays a graph: a fighter, the stage's own or one of a crowd.
//!
//! The graph, then IK, then the ragdoll if it has one. Of the four sources only this one can fall and be handed
//! back to its graph within one frame, and only this one has a face.

use std::time::Duration;

use sapphire_anim::{CombatInput, FaceLayer, GraphInput, SpringWork, graph_foot_contact};
use sapphire_ecs::prelude::*;
use sapphire_math::{Affine3A, Mat4, Vec3};
use sapphire_ragdoll::{RagdollQuality, RagdollWork};
use sapphire_time::Stopwatch;

use crate::anim_graph::ClipTable;
use crate::animate::{SpringKey, SpringView};
use crate::bodies::drawn::Drawn;
use crate::bodies::finish::{FinishInput, PoseChange, finish};
use crate::bodies::graph::GraphDriver;
use crate::extract::RenderTransform;
use crate::ik::{IkControls, IkDriver};
use crate::ragdolls::RagdollDriver;

impl GraphDriver {
    /// [`Self::pose_joints`], with the rig's constraints and the model pose after it, for whatever reads the pose
    /// before the frame is finished.
    pub(crate) fn pose_frame(&mut self, input: &GraphInput, clips: &ClipTable<'_>, place: Mat4) -> bool {
        let posed = self.pose_joints(input, clips, place);
        if posed {
            self.player.finish();
        }
        posed
    }

    /// The frame's joints, with the character standing at `place` as the ground sees it: the graph, then
    /// IK over what it made. Says whether the pose moved: if so, it's still to be finished
    /// ([`PoseChange::Joints`]).
    ///
    /// When it didn't, the pose already in the character is solved, so nothing's solved again: that
    /// would be a solve over a solve. So a grip moved under a frozen graph waits for the thaw, where
    /// under a clip it shows at once (`IkDriver::wants_evaluation`, which resamples). A freeze is a
    /// few frames, nothing changes grip inside one yet, and hands aren't what a hit's freeze shows.
    /// A game that needs it can ask the player to hand over again. Allocates nothing.
    pub(crate) fn pose_joints(&mut self, input: &GraphInput, clips: &ClipTable<'_>, place: Mat4) -> bool {
        let mut turning = None;
        let mut receiving = None;
        if let Some(ik) = &mut self.ik {
            ik.take_time(input.ticks);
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
                ik.solve_with_contact(self.player.pose_mut(), place, contact, head_look_weight);
            }
            self.posed = true;
        }
        evaluated
    }
}

/// The frame of one character that plays a graph: its driver and everything that follows the skeleton.
pub struct GraphEvaluation<'a> {
    pub driver: Mut<'a, GraphDriver>,
    pub(crate) drawn: Drawn<'a>,
    pub(crate) input: GraphInput,
    /// Where the character is this frame.
    pub(crate) world_from_model: Affine3A,
    /// Where it stands as the ground sees it: on a treadmill, what's drawn rather than how far it's run.
    pub(crate) place: Mat4,
    /// Whether its springs run this frame ([`GraphDriver::springs_run`]).
    pub(crate) springs_run: bool,
    /// Whether its springs lie on the ground under its feet ([`SpringView::floor`]).
    pub(crate) floor: bool,
    /// The air its springs lean into ([`GraphDriver::springs_air`], M6 Y3).
    pub(crate) wind: Vec3,
    pub evaluated: bool,
    pub spring_work: SpringWork,
    pub spring_time: Duration,
    /// Its ragdoll, for a character that can fall as one (M6 A11, [`Self::with_ragdoll`]), and how it steps.
    pub(crate) ragdoll: Option<&'a mut RagdollDriver>,
    pub(crate) ragdoll_quality: RagdollQuality,
    /// What its ragdoll did, and whether it wrote the pose.
    pub ragdoll_work: RagdollWork,
    pub ragdoll_time: Duration,
    pub ragdoll_wrote: bool,
}

impl<'a> GraphEvaluation<'a> {
    /// `driver`'s frame, for the character `key` names, drawn at `place` and playing `input`, where
    /// `view` sees it.
    pub fn new(
        mut driver: Mut<'a, GraphDriver>,
        drawn: Drawn<'a>,
        input: GraphInput,
        place: Mat4,
        view: &SpringView,
        key: SpringKey,
    ) -> Self {
        let springs_run = driver.springs_run(view, &RenderTransform(place), &drawn.figure, key);
        let wind = if springs_run { driver.springs_air(view, &place, &drawn.figure) } else { Vec3::ZERO };
        Self {
            driver,
            drawn,
            input,
            world_from_model: Affine3A::from_mat4(place),
            place,
            springs_run,
            floor: view.floor(),
            wind,
            evaluated: false,
            spring_work: SpringWork::default(),
            spring_time: Duration::ZERO,
            ragdoll: None,
            ragdoll_quality: RagdollQuality::DESKTOP_HIGH,
            ragdoll_work: RagdollWork::default(),
            ragdoll_time: Duration::ZERO,
            ragdoll_wrote: false,
        }
    }

    /// This frame, with the character's ragdoll stepped at `quality` (M6 A11): a drop asked for, holding its
    /// slot, starts from the graph's pose, and while it holds the pose the graph and its IK wait. A powered
    /// reaction (M6 A12) starts the same way, but the graph and its IK go on, every frame, as its target.
    #[must_use]
    pub fn with_ragdoll(self, ragdoll: Option<&'a mut RagdollDriver>, quality: RagdollQuality) -> Self {
        Self { ragdoll, ragdoll_quality: quality, ..self }
    }

    /// Where the character is this frame: what its clip events' contacts are carried by (M6 A6).
    #[must_use]
    pub fn world_from_model(&self) -> Affine3A {
        self.world_from_model
    }

    /// Whether its ragdoll holds the pose (M6 A11): what the graph last sent isn't shown.
    #[must_use]
    pub fn ragdoll_holds(&self) -> bool {
        self.ragdoll.as_deref().is_some_and(RagdollDriver::is_active)
    }

    /// The character's whole frame: its pose, then what's drawn of it ([`super::super`]). Allocates
    /// nothing.
    pub fn run(&mut self, clips: &ClipTable<'_>) {
        let input = self.pose(clips);
        let done = finish(self.driver.body(), &mut self.drawn, &input);
        (self.spring_work, self.spring_time) = (done.springs, done.spring_time);
    }

    /// Evaluates the graph, or steps the ragdoll that holds the pose instead, and says what the frame is
    /// finished with. A drop lost hands the pose back to the graph on the same frame, posed afresh as after a
    /// cut, where its defeat has got to. A powered reaction steps after the graph, toward its pose (M6 A12).
    /// Allocates nothing.
    fn pose(&mut self, clips: &ClipTable<'_>) -> FinishInput {
        let driver = &mut *self.driver;
        driver.grounded = self.input.locomotion.grounded;
        if let Some(ragdoll) = self.ragdoll.as_deref_mut() {
            ragdoll.keep_before(driver.player.pose());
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
        self.evaluated = !held && driver.pose_joints(&self.input, clips, self.place);
        let mut pose = if self.evaluated { PoseChange::Joints } else { PoseChange::None };
        if let Some(ragdoll) = self.ragdoll.as_deref_mut() {
            // It starts from the finished pose, and is driven toward it.
            if self.evaluated {
                driver.player.finish();
                pose = PoseChange::Whole;
            }
            let started = Stopwatch::start();
            // Where it's drawn: a treadmill's travel is the springs', not the ground's.
            let (joints, ticks) = (driver.player.pose_mut(), self.input.ticks);
            let posed = (self.evaluated, self.input.combat);
            let (wrote, work) = ragdoll.frame_posed(joints, posed, ticks, &self.place, self.ragdoll_quality);
            if wrote {
                pose = PoseChange::Joints;
            }
            (self.ragdoll_wrote, self.ragdoll_work, self.ragdoll_time) = (wrote, work, started.elapsed());
            if held && !ragdoll.is_active() {
                if let Some((movement, started)) = driver.suspended_defeat.take() {
                    self.input.combat =
                        Some(CombatInput { position: self.input.ticks - started, ..movement });
                }
                self.input.cut = true;
                self.evaluated = driver.pose_joints(&self.input, clips, self.place);
                if self.evaluated {
                    pose = PoseChange::Joints;
                }
            }
        }
        let grounded = self.input.locomotion.grounded;
        FinishInput {
            pose,
            springs_root: self.world_from_model,
            springs_ticks: self.input.ticks,
            springs_run: self.springs_run,
            wind: self.wind,
            floor: (self.floor && grounded).then_some(self.place),
            torso_contact: grounded,
        }
    }
}
