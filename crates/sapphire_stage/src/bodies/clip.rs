//! A clip playing on a character (M2 N2): `--clip`, one clip with nothing choosing, which contact
//! sheets and benches want. A game's characters play a graph (N3, [`super::graph`]).
//!
//! - **[`ClipPlayer`]** is a component: a character's [`CharacterPose`], where the clip started on
//!   its [`EntityClock`], and which joints its [`Figure`] follows. A character
//!   without one holds whatever [`RenderPose`] it has, and nothing here touches it.
//! - **Time is the owner's.** A character's position comes from its clock's presented time
//!   ([`LocalClock::presented_ticks`](sapphire_time::LocalClock::presented_ticks)): `alpha` of the
//!   way from its previous fixed step to its latest, where transforms draw. A clock that didn't
//!   advance (hitstop, pause) gives the position it gave before, and a position already drawn is
//!   not evaluated again: the [`RenderPose`] isn't written, so it isn't extracted and the renderer
//!   doesn't skin. Hitstop freezes a pose at no cost, as it does the turntable.
//! - **Looping** is this harness's: the position wraps at the clip's end, and root motion starts
//!   over with it, so a loop's first frame teleports back, which resets the springs. A graph (N3)
//!   chooses what plays next.
//! - **Spring bones** ([`SpringBones`], M2 N5) live beside the pose and have their own key: they run
//!   whenever their clock moved, whether or not the clip's position did, so hair goes on settling
//!   after a clip holds, until it has stopped. Their time is the pose's too, presented time, so hair
//!   never leads the body. `--springs off` leaves them out.
//! - **IK** ([`IkDriver`], `--ik on`, M2 N4) runs between sampling and the finish, so the rig's helpers
//!   and the springs follow it, and everything [`Figure`] reads does too. It has a say in what's
//!   evaluated at all.

use sapphire_anim::{ArchivedClip, CharacterPose, SpringBones, root_motion};
use sapphire_ecs::prelude::*;
use sapphire_ground::Ground;
use sapphire_math::{Affine3A, Mat4, Vec3};
use sapphire_time::TICK_HZ;

use super::drawn::RenderPose;
use super::finish::BodyParts;
use super::list::SpringTurn;
use crate::animate::{SpringAir, SpringKey, SpringView};
use crate::ik::IkDriver;
use crate::lookdev::FigureJoints;
use crate::ragdolls::{PosedAt, RagdollDriver};
use crate::scene::Figure;

/// Whether a new lap of `clip` jumps the character: a run in place, as KayKit's are, doesn't, so its hair
/// swings on through the loop.
fn loop_teleports(clip: &ArchivedClip) -> bool {
    /// How far counts as a jump, in meters and radians.
    const JUMP: f32 = 0.01;
    let end = f32::from(clip.ticks.to_native());
    root_motion(clip, 0.0).zip(root_motion(clip, end)).is_some_and(|(start, end)| {
        start.translation.distance(end.translation) > JUMP
            || start.rotation.angle_between(end.rotation) > JUMP
    })
}

/// Plays a clip on its entity, and what it carries from frame to frame.
#[derive(Component, Debug)]
pub struct ClipPlayer {
    pub(super) pose: CharacterPose,
    pub(super) joints: FigureJoints,
    /// Where the clip started on the entity's clock, in ticks.
    start: f64,
    /// Where the entity stood then, which root motion goes on top of.
    pub(super) base: Mat4,
    /// Whether its transform follows the clip's root motion.
    pub(super) root_motion: bool,
    /// The position and clip version last evaluated: `None` before the first.
    pub(super) drawn: Option<(u32, u32)>,
    /// How many times the clip has come round since it started.
    lap: i64,
    /// Its hair and cloth: `None` for a rig with none, or left out by [`Self::with_springs_on`].
    pub(super) springs: Option<SpringBones>,
    /// False for `--springs off`, which a new version of the character keeps to.
    springs_on: bool,
    /// Loops whose first frame jumped the character back ([`Self::teleports`]).
    teleports: u32,
    /// Its IK, with `--ik on`.
    pub(super) ik: Option<IkDriver>,
    /// Its ragdoll (M6 A10), with `--ragdoll-drop`: while it holds a slot it poses the character, and the
    /// clip, IK and root motion wait.
    pub(super) ragdoll: Option<RagdollDriver>,
    /// When it was last posed or held, and where it stood, for a drop to carry travel that isn't its clip's. A frame
    /// with nothing due leaves it.
    pub(super) stood: Option<PosedAt>,
}

impl ClipPlayer {
    /// A clip player for a character with this `pose`, its figure found by `joints`.
    pub fn new(pose: CharacterPose, joints: FigureJoints) -> Self {
        Self {
            pose,
            joints,
            start: 0.0,
            base: Mat4::IDENTITY,
            root_motion: true,
            drawn: None,
            lap: 0,
            springs: None,
            springs_on: true,
            teleports: 0,
            ik: None,
            ragdoll: None,
            stood: None,
        }
    }

    /// Runs its hair and cloth and its IK by `motion` from now on, wherever they've got to: its sheets of
    /// cloth too, given `rig`, the rig its springs were made from (M5 C4).
    pub(crate) fn set_motion(
        &mut self,
        motion: &sapphire_anim::CharacterMotion,
        rig: Option<&sapphire_assets::rig::ArchivedCharacterRig>,
    ) {
        if let Some(springs) = &mut self.springs {
            match rig {
                Some(rig) => crate::lookdev::wear_motion(springs, motion, rig),
                None => springs.set_tuning(motion.springs),
            }
        }
        if let Some(ik) = &mut self.ik {
            ik.set_motion(motion);
        }
    }

    /// Solves its IK by `body` from now on, wherever its feet and gaze have got to.
    pub(crate) fn set_body(&mut self, body: &sapphire_anim::BodyTuning) {
        if let Some(ik) = &mut self.ik {
            ik.set_body(body);
        }
    }

    /// This player, simulating `springs` beside its pose.
    #[must_use]
    pub(crate) fn with_springs(self, springs: Option<SpringBones>) -> Self {
        Self { springs, ..self }
    }

    /// This player, leaving its springs out if `on` is false (`--springs off`).
    #[must_use]
    pub fn with_springs_on(self, on: bool) -> Self {
        Self { springs_on: on, springs: self.springs.filter(|_| on), ..self }
    }

    /// This player, moving its entity by the clip's root motion or not (`--clip-in-place`).
    #[must_use]
    pub fn with_root_motion(self, root_motion: bool) -> Self {
        Self { root_motion, ..self }
    }

    /// This player, solving IK over its clip.
    #[must_use]
    pub fn with_ik(self, ik: IkDriver) -> Self {
        Self { ik: Some(ik), ..self }
    }

    /// Its IK, for whatever drives it.
    pub(crate) fn ik_mut(&mut self) -> Option<&mut IkDriver> {
        self.ik.as_mut()
    }

    /// Whether it solves IK.
    pub(crate) fn has_ik(&self) -> bool {
        self.ik.is_some()
    }

    /// This player, able to fall as a ragdoll ([`RagdollDriver::ask`]).
    #[must_use]
    pub fn with_ragdoll(self, ragdoll: RagdollDriver) -> Self {
        Self { ragdoll: Some(ragdoll), ..self }
    }

    /// Its ragdoll, for whatever asks for a drop or hands the pose back.
    pub fn ragdoll_mut(&mut self) -> Option<&mut RagdollDriver> {
        self.ragdoll.as_mut()
    }

    /// Whether its ragdoll has work this frame, standing at `transform` on `ground`, whatever the clip's
    /// position does.
    pub(crate) fn ragdoll_due(&self, transform: &Mat4, ground: &Ground) -> bool {
        self.ragdoll.as_ref().is_some_and(|ragdoll| ragdoll.is_due(transform, ground))
    }

    /// Whether its ragdoll holds the pose, so the clip and its IK wait.
    pub(crate) fn ragdoll_holds(&self) -> bool {
        self.ragdoll.as_ref().is_some_and(RagdollDriver::is_active)
    }

    /// Its pose, for fitting what goes with it (IK, springs, a ragdoll) while that's being made, between frames.
    /// What it has drawn is a [`Finished`](super::Finished) frame's to say: a debug build panics if this is asked
    /// while a frame is listed or posed.
    #[must_use]
    #[track_caller]
    pub fn pose_to_fit(&self) -> &CharacterPose {
        super::midway::assert_settled(super::midway::POSE_READ);
        &self.pose
    }

    /// Starts the clip now: at `ticks` on the entity's clock, with the entity at `base`.
    pub(crate) fn start_at(&mut self, ticks: f64, base: Mat4) {
        self.start = ticks;
        self.base = base;
        self.drawn = None;
        self.lap = 0;
        self.stood = None;
    }

    /// Takes over another player's start, for a new version of the character under a clip that
    /// keeps playing.
    pub(crate) fn continue_from(&mut self, other: &Self) {
        self.start = other.start;
        self.base = other.base;
        self.root_motion = other.root_motion;
        self.lap = other.lap;
        self.springs_on = other.springs_on;
        match (&mut self.springs, &other.springs) {
            (Some(springs), Some(old)) if self.pose.compatible_with(&other.pose) => {
                springs.continue_from(old)
            }
            (springs, _) if !other.springs_on => *springs = None,
            _ => {}
        }
        self.teleports = other.teleports;
    }

    /// How many times the character has jumped rather than moved: a loop of a clip with root motion
    /// on whose lap really moves its root, which starts its motion over and resets its springs.
    /// [`GraphPlayer::teleports`](sapphire_anim::GraphPlayer::teleports) says the same of a graph.
    pub(crate) fn teleports(&self) -> u32 {
        self.teleports
    }

    /// The right hand's joint in the character's space, as its pose has it now. `None` for a rig
    /// without one.
    pub(super) fn right_hand(&self) -> Option<Mat4> {
        self.joints.right_hand().and_then(|joint| self.joint(joint))
    }

    /// The joint `joint` in the character's space, as its pose has it now: where a part worn on it sits
    /// (M6 W19b). `None` for a joint its skeleton lacks.
    pub(super) fn joint(&self, joint: usize) -> Option<Mat4> {
        self.pose.model().get(joint).copied().map(Mat4::from)
    }

    /// The parts of it that [`finish()`](super::finish::finish) works on.
    pub(super) fn body(&mut self) -> BodyParts<'_> {
        BodyParts {
            pose: &mut self.pose,
            joints: &self.joints,
            springs: self.springs.as_mut(),
            ik: self.ik.as_ref(),
            face: None,
        }
    }

    /// Where joint `joint` is in the character's space, as its pose has it now.
    pub(crate) fn joint_position(&self, joint: usize) -> Option<Vec3> {
        self.pose.model().get(joint).map(|joint| Vec3::from(joint.translation))
    }

    /// How many joints its pose has.
    pub(crate) fn joint_count(&self) -> usize {
        self.pose.joint_count()
    }

    /// Whether it can play `clip` into `render`. Neither holds for a moment when a new version of
    /// the character or the clip lands before the others: the character keeps the pose it has until
    /// they fit.
    pub(crate) fn fits(&self, clip: &ArchivedClip, render: &RenderPose) -> bool {
        clip.joint_count.to_native() as usize == self.pose.joint_count()
            && render.palette().len() == self.pose.palette_len()
            && render.morph_weights().len() == self.pose.weights().len()
    }

    /// The lighting/capsule shape of the same pose published with `render_pose`.
    pub(crate) fn render_figure(&self) -> Figure {
        self.joints.moving(&self.pose)
    }

    /// What the character's pose looks like now, in the shape its [`RenderPose`] takes.
    pub(crate) fn render_pose(&self) -> RenderPose {
        let mut palette = vec![Affine3A::IDENTITY; self.pose.palette_len()];
        self.pose.write_palette(&mut palette);
        RenderPose::new(palette, self.pose.weights().to_vec())
    }

    /// Where `clip` is at `ticks` on the entity's clock, in the clip's own ticks, and how many times
    /// it has come round by then: looping, so it wraps at the clip's end. A clip of no ticks is a
    /// held pose.
    fn position(&self, clip: &ArchivedClip, ticks: f64) -> (f32, i64) {
        let end = f64::from(clip.ticks.to_native());
        if end <= 0.0 {
            return (0.0, 0);
        }
        let position = (ticks - self.start) * f64::from(clip.rate.to_native()) / f64::from(TICK_HZ);
        (position.rem_euclid(end) as f32, position.div_euclid(end) as i64)
    }

    /// The position to evaluate at `ticks` for `clip` at `version`, with the character at
    /// `transform` on `ground`, or `None` if that is what the character already draws, so nothing need move. A
    /// loop's first frame teleports the character back to where the clip started, if root motion moved
    /// it, so its springs and its IK start over.
    pub(crate) fn next_position(
        &mut self,
        clip: &ArchivedClip,
        version: u32,
        ticks: f64,
        transform: Mat4,
        ground: &Ground,
    ) -> Option<f32> {
        let (position, lap) = self.position(clip, ticks);
        if lap != self.lap {
            self.lap = lap;
            // Not while a ragdoll holds the pose: the clip's laps run on under it, and a lying body's
            // springs would start over on each.
            if self.root_motion && loop_teleports(clip) && !self.ragdoll_holds() {
                self.teleports += 1;
                if let Some(springs) = &mut self.springs {
                    springs.reset();
                }
                if let Some(ik) = &mut self.ik {
                    ik.reset();
                }
            }
        }
        let drawing = Some((position.to_bits(), version));
        let solve = self.ik.as_mut().is_some_and(|ik| ik.wants_evaluation(ticks, transform, ground));
        if self.drawn == drawing && !solve {
            return None;
        }
        self.drawn = drawing;
        Some(position)
    }

    /// What its springs do this frame where `view` sees it, standing at `root`: see [`SpringView::turn`].
    pub(crate) fn spring_turn(
        &mut self,
        view: &SpringView,
        root: &Mat4,
        figure: &Figure,
        key: SpringKey,
    ) -> SpringTurn {
        // A clip plays on a look-dev scene's character, which is never thinned.
        let springs = self.springs.as_mut();
        springs.map_or(SpringTurn::REST, |springs| view.turn(springs, root, figure, key, true))
    }

    /// It isn't drawing what [`Self::next_position`] last gave after all, so the next frame samples the clip. It stands
    /// at `root` at `ticks` all the same: a drop after that sets off as its owner has just moved it, not as it has on
    /// average since it was last posed.
    pub(crate) fn hold(&mut self, ticks: f64, root: Mat4) {
        self.drawn = None;
        self.stood = Some(PosedAt { ticks, root });
    }

    /// Whether its springs, on their `turn`, have anything to do at `ticks` on a frame whose pose didn't move.
    pub(crate) fn springs_due(&mut self, ticks: f64, root: &Mat4, turn: &SpringTurn) -> bool {
        let springs = self.springs.as_mut().filter(|_| turn.run);
        springs.is_some_and(|springs| springs.schedule(ticks, &Affine3A::from_mat4(*root), turn.wind))
    }

    /// Where `clip`'s root motion has it at `position`: `None` for a character it doesn't move.
    pub(crate) fn root_at(&self, clip: &ArchivedClip, position: f32) -> Option<Mat4> {
        let root = || root_motion(clip, position).map_or(Mat4::IDENTITY, |root| root.to_mat4());
        self.root_motion.then(|| self.base * root())
    }

    /// Tells a drop that waits how `clip` moves the character: from a key before `position`, or as far back as it goes,
    /// to there, for a frame `ticks` on its clock that stands it at `root` and has its pose already.
    pub(super) fn keep_motion(&mut self, clip: &ArchivedClip, position: f32, (ticks, root): (f64, &Mat4)) {
        let before = position - position.clamp(0.0, 1.0);
        let gone = f64::from((position - before) / clip.rate.to_native() as f32) * f64::from(TICK_HZ);
        // Its clip's own travel where its clip is what stands it there, or else how its owner has moved it.
        let by_clip = self.root_at(clip, position).filter(|by_clip| by_clip == root);
        let stood = match (by_clip.and_then(|_| self.root_at(clip, before)), self.stood) {
            (Some(stood), _) => stood,
            (None, Some(last)) if ticks > last.ticks => {
                let mut stood = *root;
                stood.w_axis -= (root.w_axis - last.root.w_axis) * (gone / (ticks - last.ticks)) as f32;
                stood
            }
            _ => *root,
        };
        let at = (PosedAt { ticks: ticks - gone, root: stood }, PosedAt { ticks, root: *root });
        let (rest, now) = (self.pose.rest(), self.pose.locals());
        if let Some(ragdoll) = &mut self.ragdoll {
            ragdoll.keep_motion(ticks, Some(at), |locals, last| {
                sapphire_anim::sample(clip, before, rest, locals);
                last.copy_from_slice(now);
            });
        }
    }

    /// The air its springs lean into, of `air`, for a stand no view decides (a cut-in's): zero without springs.
    pub(crate) fn springs_air_at(&self, air: &SpringAir, transform: &Mat4, figure: &Figure) -> Vec3 {
        self.springs.as_ref().map_or(Vec3::ZERO, |springs| air.on(springs, transform, figure))
    }

    /// How many sub-steps a tick its springs run: `None` without any.
    #[cfg(test)]
    pub(crate) fn spring_substeps(&self) -> Option<sapphire_anim::Substeps> {
        self.springs.as_ref().map(SpringBones::substeps)
    }

    /// Its springs, for tests that look at their tails.
    #[cfg(test)]
    pub(crate) fn springs(&self) -> Option<&SpringBones> {
        self.springs.as_ref()
    }
}
