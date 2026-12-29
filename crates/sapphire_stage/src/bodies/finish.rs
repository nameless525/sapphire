//! From a final pose to everything drawn of a character. The [module above](super) says why in this order.

use std::time::Duration;

use sapphire_anim::{CharacterPose, FaceLayer, SpringBones, SpringFrame, SpringPace, SpringWork};
use sapphire_ecs::prelude::*;
use sapphire_math::{Affine3A, Mat4, Vec3};
use sapphire_time::Stopwatch;
use sapphire_world::light_rig::CharacterLightRig;

use crate::extract::RenderPose;
use crate::ik::IkDriver;
use crate::lookdev::FigureJoints;
use crate::scene::Figure;

/// What a source did to a character's pose this frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PoseChange {
    /// Nothing: the pose is the last frame's, springs and all.
    None,
    /// Its joints moved. The rig's constraints and the model pose are still to follow them.
    Joints,
    /// It moved, and its constraints have run already: a body the simulation solved, which they must not turn
    /// again, or a pose that was finished early for a ragdoll to read.
    Whole,
}

/// What one source says of a character's frame, for [`finish()`]: only what differs between sources and can't be
/// read off the character itself. Plain values, so it can be kept while the pose is borrowed elsewhere.
#[derive(Clone, Copy, Debug)]
pub(crate) struct FinishInput {
    pub(crate) pose: PoseChange,
    /// Where its springs' motion is measured from. Where it's drawn, except on a treadmill, where hair must feel
    /// the distance run.
    pub(crate) springs_root: Affine3A,
    /// Its springs' clock, in ticks. Its owner's, except for a body let go after an impact, whose springs
    /// catch up over the release.
    pub(crate) springs_ticks: f64,
    /// Whether its springs run this frame. Each pass shares the frame's spring work out in turns, so a source
    /// asks its own view, once a frame.
    pub(crate) springs_run: bool,
    /// The air its springs lean into: zero while they don't run.
    pub(crate) wind: Vec3,
    /// Where the ground sees it stand, if its springs lie on that ground: `None` in the air, where the view lays
    /// springs on no floor, and for a cut-in's stand.
    pub(crate) floor: Option<Mat4>,
    /// Whether hair is kept off the torso as the head comes down to the ground: a grounded fighter's fall. A
    /// clip and a cut-in's stand don't ask for it.
    pub(crate) torso_contact: bool,
}

/// The parts of a character that [`finish()`] works on, lent by whichever component holds its pose.
pub(crate) struct BodyParts<'a> {
    pub(crate) pose: &'a mut CharacterPose,
    pub(crate) joints: &'a FigureJoints,
    pub(crate) springs: Option<&'a mut SpringBones>,
    /// Finds the ground its springs lie on. Without it they have no floor.
    pub(crate) ik: Option<&'a IkDriver>,
    /// Drawn over the pose's morphs, on a clock of its own. A clip's character has none.
    pub(crate) face: Option<&'a mut FaceLayer>,
}

/// What a character is drawn with. Extraction watches the pose for changes, so [`finish()`] borrows it mutably
/// only when it has something to write.
pub struct Drawn<'a> {
    pub(crate) render: Mut<'a, RenderPose>,
    pub(crate) figure: Mut<'a, Figure>,
    pub(crate) rig: Mut<'a, CharacterLightRig>,
}

impl<'a> Drawn<'a> {
    /// One character's components.
    #[must_use]
    pub fn new(
        render: Mut<'a, RenderPose>,
        figure: Mut<'a, Figure>,
        rig: Mut<'a, CharacterLightRig>,
    ) -> Self {
        Self { render, figure, rig }
    }
}

/// What a character's springs did in [`finish()`], for the frame's statistics.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct FinishWork {
    pub(crate) springs: SpringWork,
    pub(crate) spring_time: Duration,
}

/// Turns a character's final pose into what's drawn of it. Allocates nothing.
pub(crate) fn finish(body: BodyParts<'_>, drawn: &mut Drawn<'_>, input: &FinishInput) -> FinishWork {
    let BodyParts { pose, joints, springs, ik, mut face } = body;
    if input.pose == PoseChange::Joints {
        pose.finish();
    }
    let posed = input.pose != PoseChange::None;
    let face_moved = face.as_deref_mut().is_some_and(FaceLayer::take_moved);
    if posed {
        let mut figure = joints.moving(pose);
        if let Some(face) = &face {
            figure.binds = face.binds();
        }
        drawn.rig.head = figure.head;
        *drawn.figure = figure;
    } else if face_moved && let Some(face) = &face {
        drawn.figure.binds = face.binds();
    }
    let work = springs
        .map_or_else(FinishWork::default, |springs| run_springs(springs, pose, ik, drawn.figure.head, input));
    // A face that moved on its own clock changes the morphs of a pose that stands still.
    let wrote_pose = posed || work.springs.wrote_pose;
    if wrote_pose || face_moved {
        let render = &mut *drawn.render;
        if wrote_pose {
            pose.write_palette(&mut render.palette);
        }
        // The face goes over what's drawn, never into the pose: a fighter's weights are the simulation's.
        render.morph_weights.copy_from_slice(pose.weights());
        if let Some(face) = &face {
            face.apply(&mut render.morph_weights);
        }
    }
    work
}

/// Runs `springs` over the finished pose, for a character whose head is at `head` in its own space.
fn run_springs(
    springs: &mut SpringBones,
    pose: &mut CharacterPose,
    ik: Option<&IkDriver>,
    head: Vec3,
    input: &FinishInput,
) -> FinishWork {
    let started = Stopwatch::start();
    let frame = SpringFrame {
        world_from_model: input.springs_root,
        ticks: input.springs_ticks,
        pose_moved: input.pose != PoseChange::None,
        active: input.springs_run,
        wind: input.wind,
    };
    // A waiting frame steps nothing, and a resting one does nothing, so they need no ground.
    let due = frame.pose_moved || springs.is_due(frame.ticks, &frame.world_from_model, frame.wind);
    if frame.active && due && springs.pace() != SpringPace::Wait {
        let ground = input.floor.zip(ik);
        springs.set_floor(ground.and_then(|(place, ik)| ik.spring_floor(pose, place)));
    }
    // Eased in as a fall lowers the head into the body's reach.
    let torso_contact = if input.torso_contact { ((0.70 - head.y) / 0.36).clamp(0.0, 1.0) } else { 0.0 };
    let springs = springs.update_with_torso_contact(pose, &frame, torso_contact);
    FinishWork { springs, spring_time: started.elapsed() }
}

#[cfg(test)]
mod tests {
    use sapphire_anim::Skeleton;
    use sapphire_assets::skeleton::{Joint, JointTransform};

    use super::*;

    /// A character of three joints, a hip with two feet, drawn as it rests.
    struct Body {
        world: World,
        entity: Entity,
        pose: CharacterPose,
        joints: FigureJoints,
    }

    impl Body {
        fn new() -> Self {
            let joint = |parent, translation| Joint {
                name: String::new(),
                parent,
                rest: JointTransform { translation, ..JointTransform::IDENTITY },
            };
            let joints = [
                joint(None, [0.0, 1.0, 0.0]),
                joint(Some(0), [0.1, -0.9, 0.0]),
                joint(Some(0), [-0.1, -0.9, 0.0]),
            ];
            let bytes = Skeleton::new(&joints).to_cooked().expect("cooked");
            let skeleton = Skeleton::read(&bytes).expect("a valid skeleton");
            let pose = CharacterPose::new(skeleton, &[], &[], Vec::new());
            let joints = FigureJoints::of_joints(&pose, 0, 0.0, [1, 2]);
            let figure = joints.moving(&pose);
            let mut palette = vec![Affine3A::IDENTITY; pose.palette_len()];
            pose.write_palette(&mut palette);
            let rig = CharacterLightRig { rig: sapphire_world::light_rig::LightRigId(0), head: figure.head };
            let mut world = World::new();
            let entity = world.spawn((RenderPose { palette, morph_weights: Vec::new() }, figure, rig)).id();
            Self { world, entity, pose, joints }
        }

        /// Finishes a frame whose source says `change`, and says which of the pose, figure and rig it touched.
        fn finish(&mut self, change: PoseChange) -> [bool; 3] {
            let input = FinishInput {
                pose: change,
                springs_root: Affine3A::IDENTITY,
                springs_ticks: 0.0,
                springs_run: false,
                wind: Vec3::ZERO,
                floor: None,
                torso_contact: false,
            };
            self.world.clear_trackers();
            let mut query = self.world.query::<(&mut RenderPose, &mut Figure, &mut CharacterLightRig)>();
            let (render, figure, rig) = query.get_mut(&mut self.world, self.entity).expect("spawned");
            let mut drawn = Drawn::new(render, figure, rig);
            let body =
                BodyParts { pose: &mut self.pose, joints: &self.joints, springs: None, ik: None, face: None };
            finish(body, &mut drawn, &input);
            [drawn.render.is_changed(), drawn.figure.is_changed(), drawn.rig.is_changed()]
        }

        fn head(&self) -> f32 {
            self.world.get::<Figure>(self.entity).expect("spawned").head.y
        }
    }

    /// Extraction sends a pose marked changed, and the renderer skins it: a character that stood still is
    /// neither.
    #[test]
    fn a_pose_that_did_not_move_touches_nothing_drawn() {
        let mut body = Body::new();
        assert_eq!(body.finish(PoseChange::None), [false; 3]);
        assert_eq!(body.finish(PoseChange::Joints), [true; 3]);
        assert_eq!(body.finish(PoseChange::None), [false; 3]);
    }

    /// Joints a source moved are followed by the model pose, and so by everything read off it. A pose that says
    /// it's whole is drawn as it was solved, and nothing works it out again.
    #[test]
    fn a_whole_pose_is_drawn_as_it_is() {
        let mut body = Body::new();
        let rest = body.head();
        body.pose.locals_mut()[0].translation.y += 0.5;
        assert_eq!(body.finish(PoseChange::Whole), [true; 3]);
        assert_eq!(body.head(), rest, "the model pose is the source's");
        body.finish(PoseChange::Joints);
        assert_eq!(body.head(), rest + 0.5);
    }
}
