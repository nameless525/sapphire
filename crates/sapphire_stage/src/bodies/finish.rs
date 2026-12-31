//! From a final pose to everything drawn of a character. The [module above](super) says why in this order.

use std::time::Duration;

use sapphire_anim::{CharacterPose, FaceLayer, SpringBones, SpringFrame, SpringPace, SpringWork};
use sapphire_ground::Ground;
use sapphire_math::{Affine3A, Mat4, Vec3, Vec3A};
use sapphire_time::Stopwatch;

use super::drawn::Drawn;
use crate::ik::IkDriver;
use crate::lookdev::FigureJoints;

/// What a source did to a character's pose this frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PoseChange {
    /// Nothing: the pose is the last frame's, springs and all.
    None,
    /// Its joints moved. The rig's constraints and the model pose are still to follow them.
    Joints,
    /// Its joints were moved by those it's joined with, and its source did nothing: its hair and cloth are still
    /// where its springs drew them last.
    Carried,
    /// It moved, and its constraints have run already: a body the simulation solved, which they must not turn
    /// again, or a pose that was finished early for a ragdoll to read.
    Whole,
}

/// What one source says of a character's frame, for [`finish()`]: only what differs between sources and can't be
/// read off the character itself. Plain values, so it can be kept while the pose is borrowed elsewhere. Where the
/// character stands isn't among them: that's read off the list as it's finished, since what joins characters may
/// have moved it since the pose.
#[derive(Clone, Copy, Debug)]
pub(super) struct FinishInput {
    pub(super) pose: PoseChange,
    /// How far it has run on a treadmill, which it's drawn without and its springs feel: zero anywhere else.
    pub(super) travel: Vec3,
    /// Its springs' clock, in ticks. Its owner's, except for a body let go after an impact, whose springs
    /// catch up over the release.
    pub(super) springs_ticks: f64,
    /// Whether its springs run this frame. Each pass shares the frame's spring work out in turns, so a source
    /// asks its own view, once a frame.
    pub(super) springs_run: bool,
    /// The air its springs lean into: zero while they don't run.
    pub(super) wind: Vec3,
    /// Whether its springs lie on the ground under it: not in the air, where the view lays springs on no floor, nor
    /// for a cut-in's stand.
    pub(super) on_ground: bool,
    /// Whether hair is kept off the torso as the head comes down to the ground: a grounded fighter's fall. A
    /// clip and a cut-in's stand don't ask for it.
    pub(super) torso_contact: bool,
}

/// The parts of a character that [`finish()`] works on, lent by whichever component holds its pose.
pub(super) struct BodyParts<'a> {
    pub(super) pose: &'a mut CharacterPose,
    pub(super) joints: &'a FigureJoints,
    pub(super) springs: Option<&'a mut SpringBones>,
    /// Finds the floor its springs lie on. Without it they have no floor.
    pub(super) ik: Option<&'a IkDriver>,
    /// Drawn over the pose's morphs, on a clock of its own. A clip's character has none.
    pub(super) face: Option<&'a mut FaceLayer>,
}

/// What [`finish()`] did, for the frame's statistics and for what follows the pose drawn.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct FinishWork {
    /// Whether the pose it was given had moved.
    pub(super) moved: bool,
    pub(super) springs: SpringWork,
    pub(super) spring_time: Duration,
}

/// Turns the final pose of a character standing at `root` on `ground` into what's drawn of it. Allocates nothing.
pub(super) fn finish(
    body: BodyParts<'_>,
    drawn: &mut Drawn<'_>,
    root: &Mat4,
    input: &FinishInput,
    ground: &Ground,
) -> FinishWork {
    let BodyParts { pose, joints, springs, ik, mut face } = body;
    if matches!(input.pose, PoseChange::Joints | PoseChange::Carried) {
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
    let place = (root, drawn.figure.head, ground);
    let (springs, spring_time) =
        springs.map_or_else(Default::default, |springs| run_springs(springs, pose, ik, place, input));
    // A face that moved on its own clock changes the morphs of a pose that stands still.
    let wrote_pose = posed || springs.wrote_pose;
    if wrote_pose || face_moved {
        let (palette, morph_weights) = drawn.render.parts_mut();
        if wrote_pose {
            pose.write_palette(palette);
        }
        // The face goes over what's drawn, never into the pose: a fighter's weights are the simulation's.
        morph_weights.copy_from_slice(pose.weights());
        if let Some(face) = &face {
            face.apply(morph_weights);
        }
    }
    FinishWork { moved: posed, springs, spring_time }
}

/// Runs `springs` over the finished pose of a character standing at `root` on `ground`, its head at `head` in its own
/// space, and says what they did and how long it took.
fn run_springs(
    springs: &mut SpringBones,
    pose: &mut CharacterPose,
    ik: Option<&IkDriver>,
    (root, head, ground): (&Mat4, Vec3, &Ground),
    input: &FinishInput,
) -> (SpringWork, Duration) {
    let started = Stopwatch::start();
    if input.pose == PoseChange::Carried {
        springs.read_again();
    }
    let mut world_from_model = Affine3A::from_mat4(*root);
    world_from_model.translation += Vec3A::from(input.travel);
    let frame = SpringFrame {
        world_from_model,
        ticks: input.springs_ticks,
        pose_moved: matches!(input.pose, PoseChange::Joints | PoseChange::Whole),
        active: input.springs_run,
        wind: input.wind,
    };
    // A waiting frame steps nothing, and a resting one does nothing, so they need no ground.
    let due = frame.pose_moved || springs.is_due(frame.ticks, &frame.world_from_model, frame.wind);
    if frame.active && due && springs.pace() != SpringPace::Wait {
        let feet = ik.filter(|_| input.on_ground);
        springs.set_floor(feet.and_then(|ik| ik.spring_floor(pose, *root, ground)));
    }
    // Eased in as a fall lowers the head into the body's reach.
    let torso_contact = if input.torso_contact { ((0.70 - head.y) / 0.36).clamp(0.0, 1.0) } else { 0.0 };
    let springs = springs.update_with_torso_contact(pose, &frame, torso_contact);
    (springs, started.elapsed())
}

#[cfg(test)]
mod tests {
    use sapphire_anim::Skeleton;
    use sapphire_assets::skeleton::{Joint, JointTransform};
    use sapphire_ecs::prelude::*;
    use sapphire_world::light_rig::CharacterLightRig;

    use super::*;
    use crate::bodies::RenderPose;
    use crate::scene::Figure;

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
            let entity = world.spawn((RenderPose::new(palette, Vec::new()), figure, rig)).id();
            Self { world, entity, pose, joints }
        }

        /// Finishes a frame whose source says `change`, and says which of the pose, figure and rig it touched.
        fn finish(&mut self, change: PoseChange) -> [bool; 3] {
            let input = FinishInput {
                pose: change,
                travel: Vec3::ZERO,
                springs_ticks: 0.0,
                springs_run: false,
                wind: Vec3::ZERO,
                on_ground: false,
                torso_contact: false,
            };
            self.world.clear_trackers();
            let mut query = self.world.query::<(&mut RenderPose, &mut Figure, &mut CharacterLightRig)>();
            let (render, figure, rig) = query.get_mut(&mut self.world, self.entity).expect("spawned");
            let mut drawn = Drawn::new(render, figure, rig);
            let body =
                BodyParts { pose: &mut self.pose, joints: &self.joints, springs: None, ik: None, face: None };
            finish(body, &mut drawn, &Mat4::IDENTITY, &input, &Ground::default());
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
