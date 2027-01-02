//! A character that plays a graph, and what it carries from frame to frame. What a frame does with it is
//! [`super::pose`]'s.
//!
//! - **IK** (`--ik on`, [`crate::ik`]) runs between the graph and [`GraphPlayer::finish`], feet off in
//!   the air, and its time comes from the same frame.
//! - **Spring bones** run beside the pose as they do under a clip (`--springs`), after the graph has finished
//!   it, and start over when the player reports a teleport.
//! - **Levels** (M5 C1, [`crate::anim_levels`]): whoever poses a crowd decides each character's level
//!   ([`GraphDriver::level_mut`]) as it lists them. The level it's listed at says whether its springs run
//!   ([`GraphDriver::spring_turn`]), and the caller rests its IK by it (`IkDriver::set_resting`). A character no
//!   one thins is posed at full, as before.
//! - **A graph's replacement** arrives from hot reload or live link through
//!   [`Scene::follow_content`](crate::scene::Scene::follow_content), and takes effect at the next state's
//!   start ([`GraphPlayer::replace`]).

use std::sync::Arc;

use sapphire_anim::{
    AuthoredHeadLook, CharacterPose, ClipSource, CombatInput, FaceClipError, FaceLayer, GraphBinding,
    GraphPlayer, GroundTurn, HitTaken, MAX_HITS, OverrideError, SpringBones,
};
use sapphire_assets::AssetId;
use sapphire_assets::rig::ExpressionBinds;
use sapphire_body::Body;
use sapphire_core::Name;
use sapphire_ecs::prelude::*;
use sapphire_math::{Affine3A, Mat4};

use super::drawn::RenderPose;
use super::finish::BodyParts;
use super::joined::Membership;
use super::list::{Listed, SpringTurn};
use super::pose::FixedBodyRenderer;
use crate::anim_graph::ClipTable;
use crate::anim_levels::{AnimPace, LevelState};
use crate::animate::{SpringKey, SpringView};
use crate::ik::IkDriver;
use crate::lookdev::FigureJoints;
use crate::ragdolls::PosedAt;
use crate::scene::Figure;

/// A pose a character no longer has, with its time and its place: `None` for none since it last jumped.
#[derive(Clone, Debug)]
pub(super) struct PoseBefore {
    pub(super) locals: Vec<sapphire_anim::Transform>,
    pub(super) at: Option<PosedAt>,
}

/// A character playing a graph, with its springs, IK and face. Its player is private to [`bodies`](super): what
/// moves it goes through a method that says what for.
#[derive(Component, Clone, Debug)]
pub struct GraphDriver {
    pub(super) player: GraphPlayer,
    pub(super) joints: FigureJoints,
    /// Where the character stands with its actor at the origin.
    pub(super) base: Mat4,
    /// Its hair and cloth: `None` for a rig with none, or left out by [`Self::with_springs_on`].
    pub(super) springs: Option<SpringBones>,
    /// False for `--springs off`, which a new version of the character keeps to.
    pub(super) springs_on: bool,
    /// The player's teleports its springs and IK have started over for.
    pub(super) teleports: u32,
    /// Its feet, look and hands: `None` without `--ik on` or a fight.
    pub(super) ik: Option<IkDriver>,
    pub(super) turn: Option<GroundTurn>,
    pub(super) prepared_takeoff: bool,
    /// A defeat can start after the ragdoll has already suspended graph evaluation.
    pub(super) suspended_defeat: Option<(CombatInput, f64)>,
    pub(super) authored_head_look: Option<AuthoredHeadLook>,
    /// Its expressions, over the morph weights its pose makes (M5 C5): `None` for a character with no
    /// presets. What owns the character drives it ([`Self::face_mut`]); idle, it changes nothing.
    pub(super) face: Option<FaceLayer>,
    /// When its graph last made a pose, and where it stood: `None` until it has.
    pub(super) posed: Option<PosedAt>,
    /// The pose before that one: what a drop takes the character's motion from.
    pub(super) before: PoseBefore,
    /// Its mesh's body, as it was made ([`Self::with_mesh_body`]).
    pub(super) mesh_body: Option<Arc<Body>>,
    /// That body at the size somebody last asked to hold this character at, if they aren't drawn as it was made.
    pub(super) sized_body: Option<Arc<Body>>,
    /// The playable kind it poses, when it was made for one ([`Self::for_kind`]).
    kind: Option<AssetId>,
    /// Its animation level and what it remembers of it (M5 C1): full unless a crowd's frame thins it.
    pub(super) level: LevelState,
    /// Whether it stood on anything the last frame it was posed.
    pub(super) grounded: bool,
    /// What its owner's clock presented this frame, in ticks, and whether it's out of the fight, as the fight
    /// says ([`Self::set_owner`], M6 Y7): `None` until a fight says, and never cleared after: the fight's last word
    /// stands until it speaks again, so a flow that kept a fighter drawn but stopped posing it would leave it stale.
    pub(super) owner: Option<(f64, bool)>,
    /// What it has of being joined with others.
    pub(super) membership: Membership,
}

impl GraphDriver {
    /// Binds presentation to the simulator's body buffer, without creating a second owner.
    pub fn simulation_body_renderer(
        &mut self,
        clips: &ClipTable<'_>,
        versions: Option<(u32, u32, u32)>,
        sample: sapphire_anim::BodySample,
    ) -> Result<FixedBodyRenderer, String> {
        FixedBodyRenderer::bind_simulation(self, clips, versions, sample)
    }

    pub fn new(player: GraphPlayer, joints: FigureJoints) -> Self {
        let locals = player.pose().rest().to_vec();
        Self {
            player,
            joints,
            base: Mat4::IDENTITY,
            springs: None,
            springs_on: true,
            teleports: 0,
            ik: None,
            turn: None,
            prepared_takeoff: false,
            suspended_defeat: None,
            authored_head_look: None,
            face: None,
            posed: None,
            before: PoseBefore { locals, at: None },
            mesh_body: None,
            sized_body: None,
            kind: None,
            level: LevelState::default(),
            grounded: true,
            owner: None,
            membership: Membership::default(),
        }
    }

    /// Its owner's clock's presented time this frame, in ticks with a fraction, and whether it's out of the fight
    /// for good (M6 Y7): what the breath reads its speed on, and whom it leaves out.
    pub fn set_owner(&mut self, ticks: f64, defeated: bool) {
        self.owner = Some((ticks, defeated));
    }

    /// What [`Self::set_owner`] last said.
    #[must_use]
    pub fn owner(&self) -> Option<(f64, bool)> {
        self.owner
    }

    /// Whether it stands on anything, as what drives it last said: false in a jump, a fall, a climb or the water.
    #[must_use]
    pub fn grounded(&self) -> bool {
        self.grounded
    }

    /// Its animation level, for the frame that decides it (M5 C1): what its springs and IK keep to.
    pub fn level_mut(&mut self) -> &mut LevelState {
        &mut self.level
    }

    /// Holds its pose off screen (M5 C1): its springs sleep, to wake from the pose when it's back in
    /// sight. Nothing else of it moves.
    pub fn rest_off_screen(&mut self) {
        if let Some(springs) = &mut self.springs {
            springs.sleep();
        }
    }

    /// This driver, with its mesh's body, by which it can take hold of others ([`Scene::hold`](crate::Scene::hold)). None
    /// for a mesh that has none, as one that isn't a humanoid's.
    #[must_use]
    pub fn with_mesh_body(self, mesh_body: Option<Arc<Body>>) -> Self {
        Self { mesh_body, sized_body: None, ..self }
    }

    /// Whether it has its mesh's body.
    pub(crate) fn has_mesh_body(&self) -> bool {
        self.mesh_body.is_some()
    }

    /// This driver, posing the playable kind `kind` (M5 C8).
    #[must_use]
    pub(crate) fn for_kind(self, kind: AssetId) -> Self {
        Self { kind: Some(kind), ..self }
    }

    /// The playable kind it poses, if it was made for one.
    pub(crate) fn kind(&self) -> Option<AssetId> {
        self.kind
    }

    /// Its springs' clearance fit, given up for springs of its kind made again later (M5 C8): `None` with no
    /// springs, `Some(None)` for springs it doesn't fit.
    pub(crate) fn take_clearance(&mut self) -> Option<Option<sapphire_anim::HeroineClearance>> {
        self.springs.as_mut().map(SpringBones::take_clearance)
    }

    /// This driver, finding the right hand at `joint`.
    pub fn with_right_hand(self, joint: usize) -> Self {
        Self { joints: self.joints.with_right_hand(joint), ..self }
    }

    /// What its graph played, whether or not a frame's finished, for tests that pose it alone.
    #[cfg(test)]
    pub(crate) fn graph_player(&self) -> &GraphPlayer {
        &self.player
    }

    /// The clips its graph may still read.
    pub(crate) fn clips_in_use(&self) -> impl Iterator<Item = AssetId> + '_ {
        self.player.clips_in_use()
    }

    /// Each parameter of its graph that's pinned, with its value.
    pub fn overrides(&self) -> impl Iterator<Item = (Name, f32)> + '_ {
        self.player.overrides()
    }

    /// Its pose, for fitting what goes with it (IK, springs, a ragdoll) while that's being made, between frames.
    /// What it has drawn is a [`Finished`](super::Finished) frame's to say: a debug build panics if this is asked
    /// while a frame is listed or posed.
    #[must_use]
    #[track_caller]
    pub fn pose_to_fit(&self) -> &CharacterPose {
        super::midway::assert_settled(super::midway::POSE_READ);
        self.player.pose()
    }

    /// Plays `binding`, a new version of its graph or one with a clip changed, from its next state's start
    /// ([`GraphPlayer::replace`]).
    pub fn replace_graph(&mut self, binding: Arc<GraphBinding>) {
        self.player.replace(binding);
    }

    /// The hits its character took, on its own clock, for its moves' side variants and its impact (M6 A8).
    pub fn set_hits(&mut self, hits: [Option<HitTaken>; MAX_HITS]) {
        self.player.set_hits(hits);
    }

    /// Gathers its feet under it as it stops, while `gather` holds ([`GraphPlayer::request_grounded_gather`]).
    pub fn request_grounded_gather(&mut self, gather: bool) {
        self.player.request_grounded_gather(gather);
    }

    /// Takes its pose back from the body the simulation solved for it, so its graph poses it again.
    pub fn leave_solved_body(&mut self) {
        self.player.pose_mut().clear_body_presentation();
    }

    /// Whether its graph would take [`Self::override_parameter`], changing nothing.
    pub fn check_override(&self, parameter: Name, value: f32) -> Result<(), OverrideError> {
        self.player.check_override(parameter, value)
    }

    /// Pins a parameter of its graph, whatever the game says of it, for live tuning (M6 A9).
    pub fn override_parameter(&mut self, parameter: Name, value: f32) -> Result<(), OverrideError> {
        self.player.set_override(parameter, value)
    }

    /// Lets every parameter that was pinned go.
    pub fn clear_overrides(&mut self) {
        self.player.clear_overrides();
    }

    /// The right hand's joint in the character's space, as its pose has it now. `None` for a rig without
    /// one, and before its graph has made a pose: until then the character holds what it has.
    pub(super) fn right_hand(&self) -> Option<Mat4> {
        self.joint(self.joints.right_hand()?)
    }

    /// The joint `joint` in the character's space, as its pose has it now: where a part worn on it sits
    /// (M6 W19b). `None` for a joint its skeleton lacks, and before its graph has made a pose.
    pub(super) fn joint(&self, joint: usize) -> Option<Mat4> {
        let model = self.player.pose().model().get(joint).filter(|_| self.posed.is_some())?;
        Some(Mat4::from(*model))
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

    /// This driver, simulating `springs` beside its pose.
    #[must_use]
    pub fn with_springs(self, springs: Option<SpringBones>) -> Self {
        Self { springs, ..self }
    }

    /// This driver, leaving its springs out if `on` is false (`--springs off`).
    #[must_use]
    pub fn with_springs_on(self, on: bool) -> Self {
        Self { springs_on: on, springs: self.springs.filter(|_| on), ..self }
    }

    /// This driver, solving `ik` over what the graph makes.
    #[must_use]
    pub fn with_ik(self, ik: IkDriver) -> Self {
        Self { ik: Some(ik), ..self }
    }

    /// This driver, showing `face`'s expressions over its pose's morph weights (M5 C5).
    #[must_use]
    pub fn with_face(self, face: Option<FaceLayer>) -> Self {
        Self { face, ..self }
    }

    /// Its face, for whatever decides what it shows to ask, and to move its clock.
    pub fn face_mut(&mut self) -> Option<&mut FaceLayer> {
        self.face.as_mut()
    }

    #[must_use]
    pub fn face(&self) -> Option<&FaceLayer> {
        self.face.as_ref()
    }

    /// Its face plays the clip block of its graph `clip` names, `seconds` into it, or none (M6 A23): a timeline's
    /// face clip, over whatever the body plays. Refused, the face plays none, and the reason is the caller's to
    /// count. A driver with no face has nothing to refuse it with. Allocates nothing.
    pub fn set_face_clip(
        &mut self,
        clip: Option<(Name, f32)>,
        clips: &(impl ClipSource + ?Sized),
    ) -> Result<(), FaceClipError> {
        let Some(face) = self.face.as_mut() else { return Ok(()) };
        let Some((name, seconds)) = clip else { return face.set_clip(None) };
        let cooked = self.player.graph().clip_named(name).and_then(|id| clips.clip(id));
        match cooked {
            Some(cooked) => face.set_clip(Some((cooked, seconds))),
            None => face.set_clip(None).and(Err(FaceClipError::Missing)),
        }
    }

    /// Coordinates the hero's solved foot and chest response to fast grounded steering.
    #[must_use]
    pub fn with_ground_turn(self) -> Self {
        Self { turn: Some(GroundTurn::default()), ..self }
    }

    /// Retains the sampled head pose through a whole-body move. The four source ticks mark the
    /// start and end of the rise into authored control, and the start and end of the release.
    /// Eyes keep tracking their target throughout.
    #[must_use]
    pub fn with_authored_head_look(self, movement: Name, retained: f32, source_ticks: [f32; 4]) -> Self {
        let authored_head_look = Some(AuthoredHeadLook::new(movement, retained, source_ticks));
        Self { authored_head_look, ..self }
    }

    /// What the groups call it: `None` if it's in none, and was in none lately.
    #[cfg(test)]
    pub(crate) fn who(&self) -> Option<sapphire_interaction::Who> {
        self.membership.who()
    }

    /// Its IK, for whatever drives it.
    pub fn ik_mut(&mut self) -> Option<&mut IkDriver> {
        self.ik.as_mut()
    }

    /// Its IK, to read.
    pub fn ik(&self) -> Option<&IkDriver> {
        self.ik.as_ref()
    }

    /// Whether it solves IK.
    pub fn has_ik(&self) -> bool {
        self.ik.is_some()
    }

    /// Stands the character at `base` when its actor is at the origin.
    pub(crate) fn at(self, base: Mat4) -> Self {
        Self { base, ..self }
    }

    /// Where the character stands with its actor at the origin.
    pub(crate) fn base(&self) -> Mat4 {
        self.base
    }

    /// Whether it can play into `render`. It may not for a moment, when a new version of the character
    /// lands before the others: the character keeps the pose it has until they fit.
    pub fn fits(&self, render: &RenderPose) -> bool {
        render.palette().len() == self.player.pose().palette_len()
            && render.morph_weights().len() == self.player.pose().weights().len()
    }

    /// The lighting/capsule shape of the same pose published with `render_pose`.
    pub(crate) fn render_figure(&self) -> Figure {
        let figure = self.joints.moving(self.player.pose());
        Figure { binds: self.face.as_ref().map_or(ExpressionBinds::NONE, FaceLayer::binds), ..figure }
    }

    /// The parts of it that [`finish()`](super::finish::finish) works on. Whoever is in no group has nobody that its hair keeps
    /// out of, and may have been in one until now.
    pub(super) fn body(&mut self) -> BodyParts<'_> {
        if !self.membership.is_in()
            && let Some(springs) = &mut self.springs
        {
            springs.set_others(&[]);
        }
        BodyParts {
            pose: self.player.pose_mut(),
            joints: &self.joints,
            springs: self.springs.as_mut(),
            ik: self.ik.as_ref(),
            face: self.face.as_mut(),
        }
    }

    /// What the character's pose looks like now, in the shape its [`RenderPose`] takes.
    pub(crate) fn render_pose(&self) -> RenderPose {
        let pose = self.player.pose();
        let mut palette = vec![Affine3A::IDENTITY; pose.palette_len()];
        pose.write_palette(&mut palette);
        RenderPose::new(palette, pose.weights().to_vec())
    }

    /// Takes over another driver's place, for a new version of the character under a graph that keeps
    /// playing.
    pub fn continue_from(&mut self, other: &Self) {
        self.player.continue_from(&other.player);
        self.base = other.base;
        self.grounded = other.grounded;
        self.teleports = other.teleports;
        self.springs_on = other.springs_on;
        self.authored_head_look = other.authored_head_look;
        let compatible = self.player.pose().compatible_with(other.player.pose());
        self.turn =
            other.turn.as_ref().map(|turn| if compatible { turn.clone() } else { GroundTurn::default() });
        if let Some(look) = &mut self.authored_head_look
            && !compatible
        {
            look.reset();
        }
        match (&mut self.springs, &other.springs) {
            (Some(springs), Some(old)) if compatible => springs.continue_from(old),
            (springs, _) if !other.springs_on => *springs = None,
            _ => {}
        }
    }

    #[cfg(test)]
    pub(crate) fn turns_on_ground(&self) -> bool {
        self.turn.is_some()
    }

    /// The teleports its springs have started over for, for tests.
    #[cfg(test)]
    pub(crate) fn springs_saw(&self) -> u32 {
        self.teleports
    }

    /// What its springs do this frame where `view` sees it, posed as it's `listed`: see [`SpringView::turn`].
    pub fn spring_turn(
        &mut self,
        view: &SpringView,
        listed: &Listed,
        figure: &Figure,
        key: SpringKey,
    ) -> SpringTurn {
        let (Some(springs), AnimPace::Update(level)) = (&mut self.springs, listed.pace) else {
            return SpringTurn::REST;
        };
        view.turn(springs, &listed.root, figure, key, level.springs)
    }

    /// Whether it has springs, which a frame enters in its rotation ([`SpringView::enter`]).
    pub fn has_springs(&self) -> bool {
        self.springs.is_some()
    }

    /// Its springs, for the stage's tests.
    #[cfg(all(test, feature = "dev"))]
    pub(crate) fn springs(&self) -> Option<&SpringBones> {
        self.springs.as_ref()
    }
}
