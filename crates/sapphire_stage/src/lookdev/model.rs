//! A model on the look-dev stage (`--model`, M3 C2): any skinned mesh whose skeleton names its head
//! joint `head`, as KayKit's do and every generated figure's does, standing where the enemy shot's
//! warrior stands, at scale 1, in its rest pose or in a clip's pose at a tick. It's for looking at a
//! new enemy before anything plays it: no graph, brain or table here names one, so a model is asked
//! for by its mesh's ID alone, and its clip by the clip's.
//!
//! The model's entity holds its assets ([`ModelAssets`]), so they stay loaded while it stands. A clip's
//! root motion moves it from its place, as the contact sheet shows travel.
//!
//! A model cooked from a VRM file has a rig beside its mesh (M5 B3's hero): `+<preset>` shows one of its
//! expression presets at full weight through a face layer, and its spring chains settle under gravity
//! for [`SETTLE_TICKS`] before the pose is drawn, so hair and a skirt hang as they would at rest.

use std::str::FromStr;

use sapphire_anim::{
    CharacterPose, Clip, FaceLayer, FaceOrder, Skeleton, SpringBones, SpringFrame, root_motion,
};
use sapphire_assets::mesh::Mesh;
use sapphire_assets::rig::{CharacterRig, ExpressionBinds, ExpressionPreset};
use sapphire_assets::{AssetId, Handle};
use sapphire_ecs::prelude::*;
use sapphire_math::{Affine3A, Mat4, Quat, Vec3};
use sapphire_platform::AppInitError;
use sapphire_render::{CharacterDetail, FaceExpression, MeshHandle, Renderer};
use sapphire_rhi::GpuContext;
use sapphire_world::light_rig::{CharacterLightRig, LightRigId};

use crate::bodies::RenderPose;
use crate::content::Content;
use crate::extract::{RenderMesh, RenderTransform};
use crate::scene::{CharacterLevels, Figure, Scene};

/// Where a model stands: where the enemy shot's warrior does, facing the character
/// ([`super::Shot::Enemy`]).
const STANDS_AT: Vec3 = Vec3::new(-2.0, 0.0, 0.5);
const FACES_DEGREES: f32 = 52.0;
/// Its head joint's name.
const HEAD: &str = "head";
/// From the head joint to the middle of the skull, and its body capsule's radius, as shares of its
/// height: a model says neither, and these fit a figure in proportion.
const HEAD_CENTER_SHARE: f32 = 0.06;
const BODY_RADIUS_SHARE: f32 = 0.11;

/// How long a model's springs settle before it's drawn, in ticks (60 a second).
pub const SETTLE_TICKS: u32 = 240;

/// The rig a VRM's cook makes beside its mesh: the mesh's sub-asset.
const RIG_SUB_ASSET: &str = "rig";

/// A model to stand on the stage: `<mesh>[:<clip>[@<tick>]][+<preset>]`, by asset IDs and a VRM 1.0
/// expression preset's name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Model {
    pub mesh: AssetId,
    /// The clip whose pose it holds, at `tick`: none holds its rest pose.
    pub clip: Option<AssetId>,
    pub tick: u32,
    /// The expression it shows, through its rig: one is needed for this.
    pub face: Option<ExpressionPreset>,
}

impl FromStr for Model {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, String> {
        let id = |text: &str| text.parse::<AssetId>().map_err(|_| format!("{text:?} isn't an asset ID"));
        let (text, face) = match text.split_once('+') {
            Some((text, name)) => {
                let preset = ExpressionPreset::from_name(name)
                    .ok_or_else(|| format!("{name:?} isn't one of VRM 1.0's expression presets"))?;
                (text, Some(preset))
            }
            None => (text, None),
        };
        let (mesh, clip) = match text.split_once(':') {
            Some((mesh, clip)) => (mesh, Some(clip)),
            None => (text, None),
        };
        let (clip, tick) = match clip.map(|clip| clip.split_once('@').unwrap_or((clip, "0"))) {
            Some((clip, tick)) => {
                let tick = tick.parse().map_err(|_| format!("{tick:?} isn't a tick"))?;
                (Some(id(clip)?), tick)
            }
            None => (None, 0),
        };
        Ok(Self { mesh: id(mesh)?, clip, tick, face })
    }
}

/// What keeps a model's assets loaded: its entity holds them.
#[derive(Component, Debug)]
pub struct ModelAssets {
    model: Model,
    mesh: Handle<Mesh>,
    skeleton: Handle<Skeleton>,
    clip: Option<Handle<Clip>>,
    rig: Option<Handle<CharacterRig>>,
    /// Last attempt, successful or not. A partial cook is retried as soon as another input changes.
    versions: [u32; 4],
}

/// A model loaded and posed, ready to [`spawn`].
#[derive(Debug)]
pub struct HeldModel {
    pub mesh: MeshHandle,
    pub pose: RenderPose,
    pub figure: Figure,
    /// Its model space to the world: its place, and its clip's root motion at the tick.
    pub place: Mat4,
    assets: ModelAssets,
}

/// Finishes the mesh on a candidate renderer before the sandbox commits a device or tier switch.
pub fn upload(
    content: &mut Content,
    renderer: &mut Renderer,
    gpu: &GpuContext,
    model: Model,
) -> Result<Handle<Mesh>, AppInitError> {
    content.keep_mesh_copy(model.mesh);
    let mesh = content.hold(model.mesh, renderer, gpu)?;
    if content.mesh_on_renderer(model.mesh).is_none() {
        return Err(AppInitError::msg(format!("the model {} did not upload", model.mesh)));
    }
    Ok(mesh)
}

/// Loads `model`'s mesh, the skeleton its skin names and its clip, and poses it.
pub fn hold(
    content: &mut Content,
    renderer: &mut Renderer,
    gpu: &GpuContext,
    model: Model,
) -> Result<HeldModel, AppInitError> {
    let failed = |error: String| AppInitError::msg(format!("the model {} didn't load: {error}", model.mesh));
    let mesh = upload(content, renderer, gpu, model)?;
    let copy =
        content.mesh_copy(model.mesh).ok_or_else(|| failed("its mesh copy isn't available".to_owned()))?;
    let skeleton_id = copy.skin.as_ref().and_then(|skin| skin.skeleton);
    let skeleton_id = skeleton_id.ok_or_else(|| failed("its mesh has no skin with a skeleton".to_owned()))?;
    let skeleton: Handle<Skeleton> = content.hold(skeleton_id, renderer, gpu)?;
    let clip: Option<Handle<Clip>> = model.clip.map(|id| content.hold(id, renderer, gpu)).transpose()?;
    // A rig is held only for an expression, and before the reads below borrow `content`.
    let rig: Option<Handle<CharacterRig>> =
        model.face.map(|_| content.hold(model.mesh.sub_asset(RIG_SUB_ASSET), renderer, gpu)).transpose()?;
    let mut assets = ModelAssets { model, mesh, skeleton, clip, rig, versions: [0; 4] };
    assets.versions = assets.versions(content);
    let (pose, figure, place) = assets.pose(content)?;
    let mesh = content.mesh_on_renderer(model.mesh).expect("a ready mesh was uploaded here");
    Ok(HeldModel { mesh, pose, figure, place, assets })
}

impl ModelAssets {
    fn versions(&self, content: &Content) -> [u32; 4] {
        [
            content.version_of(&self.mesh),
            content.version_of(&self.skeleton),
            self.clip.as_ref().map_or(0, |clip| content.version_of(clip)),
            self.rig.as_ref().map_or(0, |rig| content.version_of(rig)),
        ]
    }

    fn pose(&self, content: &Content) -> Result<(RenderPose, Figure, Mat4), AppInitError> {
        let model = self.model;
        let failed =
            |error: String| AppInitError::msg(format!("the model {} didn't load: {error}", model.mesh));
        let copy = content
            .mesh_copy(model.mesh)
            .ok_or_else(|| failed("its mesh copy isn't available".to_owned()))?;
        let skin = copy
            .skin
            .as_ref()
            .filter(|skin| skin.skeleton == Some(self.skeleton.id()))
            .ok_or_else(|| failed("its skin doesn't name its skeleton".to_owned()))?;
        let skeleton_view =
            content.read(&self.skeleton).ok_or_else(|| failed("its skeleton isn't resident".to_owned()))?;
        let head = skeleton_view.find(HEAD).ok_or_else(|| failed(format!("its skeleton has no {HEAD:?}")))?;
        if skin.joint_count as usize != skeleton_view.len() {
            return Err(failed("its skin and skeleton disagree on the number of joints".to_owned()));
        }
        let weights = copy.morph_targets.iter().map(|target| target.default_weight).collect();
        let mut pose = CharacterPose::try_new(skeleton_view, &skin.binds, &[], weights)
            .map_err(|error| failed(error.to_string()))?;
        let mut root = Mat4::IDENTITY;
        if let Some(clip) = &self.clip {
            let clip = content.read(clip).ok_or_else(|| failed("its clip isn't resident".to_owned()))?;
            clip.check_skeleton(skeleton_view).map_err(|error| failed(error.to_string()))?;
            let targets = clip.morph_target_count.to_native() as usize;
            if !clip.weights.is_empty() && targets != copy.morph_targets.len() {
                return Err(failed(format!(
                    "its clip expects {targets} morph targets, its mesh has {}",
                    copy.morph_targets.len()
                )));
            }
            let position = model.tick as f32;
            pose.sample(clip, position);
            root = root_motion(clip, position).map_or(Mat4::IDENTITY, |root| root.to_mat4());
        }
        pose.finish();
        let place =
            Mat4::from_rotation_translation(Quat::from_rotation_y(FACES_DEGREES.to_radians()), STANDS_AT);
        let mut morph_weights = pose.weights().to_vec();
        let binds = match (model.face, &self.rig) {
            (Some(preset), Some(rig)) => {
                let rig_view =
                    content.read(rig).ok_or_else(|| failed("its rig isn't resident".to_owned()))?;
                super::check_counts(rig_view, skeleton_view, copy).map_err(failed)?;
                if let Some(mut springs) = SpringBones::new(rig_view, &pose) {
                    let world_from_model = Affine3A::from_mat4(place * root);
                    for tick in 0..=SETTLE_TICKS {
                        // Settled once for a portrait that never moves again, before any frame has air: calm, so the
                        // face is drawn as it was authored (M6 Y3).
                        let frame = SpringFrame {
                            world_from_model,
                            ticks: f64::from(tick),
                            pose_moved: tick == 0,
                            active: true,
                            wind: Vec3::ZERO,
                        };
                        springs.update(&mut pose, &frame);
                    }
                }
                let mut face = FaceLayer::new(rig_view, morph_weights.len(), None)
                    .ok_or_else(|| failed("its rig has no expression presets".to_owned()))?;
                let expression = sapphire_core::Name::new(preset.name());
                face.show(FaceOrder { key: 1, expression, weight: 1.0, blend: 0.0, since: 0.0 });
                face.apply(&mut morph_weights);
                face.binds()
            }
            _ => ExpressionBinds::NONE,
        };
        let height = copy.streams.bounds.max[1].max(0.1);
        let (joint, center, face) = head_of(&pose, head, height);
        let figure = Figure {
            head: center,
            feet: Vec3::new(joint.x, 0.0, joint.z),
            floor: 0.0,
            body_radius: BODY_RADIUS_SHARE * height,
            face,
            expression: FaceExpression { blush: 0.0, gloom: 0.0 },
            binds,
        };
        let mut palette = vec![Affine3A::IDENTITY; pose.palette_len()];
        pose.write_palette(&mut palette);
        Ok((RenderPose::new(palette, morph_weights), figure, place * root))
    }
}

/// Where the head joint `head` of a figure `height` tall is, the middle of its skull, and its turn from rest. The
/// skull is over the joint at rest, whichever way the joint's own axes point.
fn head_of(pose: &CharacterPose, head: usize, height: f32) -> (Vec3, Vec3, Quat) {
    let (_, rotation, joint) = pose.model()[head].to_scale_rotation_translation();
    let face = (rotation * pose.rest_rotation(head).inverse()).normalize();
    (joint, joint + face * Vec3::new(0.0, HEAD_CENTER_SHARE * height, 0.0), face)
}

pub(crate) fn follow(world: &mut World, entity: Entity, content: &mut Content) {
    let Some(mut assets) = world.get_mut::<ModelAssets>(entity) else { return };
    let versions = assets.versions(content);
    let Some(mesh) = content.mesh_on_renderer(assets.model.mesh) else { return };
    if assets.versions == versions {
        // The renderer may have changed without an asset changing. The sandbox resends all poses.
        if world.get::<RenderMesh>(entity).is_none_or(|drawn| drawn.0 != mesh) {
            world.entity_mut(entity).insert(RenderMesh(mesh));
        }
        return;
    }
    if let Some(id) = content.mesh_copy(assets.model.mesh).and_then(|mesh| mesh.skin.as_ref()?.skeleton)
        && assets.skeleton.id() != id
    {
        // A skin's new skeleton is one of its mesh's dependencies.
        let Some(skeleton) = content.model_skeleton(id) else { return };
        assets.skeleton = skeleton;
    }
    assets.versions = assets.versions(content);
    match assets.pose(content) {
        Ok((pose, figure, place)) => {
            let rig = CharacterLightRig { rig: LightRigId::DEFAULT, head: figure.head };
            world.entity_mut(entity).insert((RenderMesh(mesh), RenderTransform(place), rig, figure, pose));
        }
        Err(error) => tracing::warn!(target: crate::LOG_TARGET, %error, "the preview model keeps its pose"),
    }
}

/// Stands `model` on the stage, lit by the default rig.
pub fn spawn(scene: &mut Scene, model: HeldModel) {
    scene.extract_poses();
    let rig = CharacterLightRig { rig: LightRigId::DEFAULT, head: model.figure.head };
    let entity = scene
        .world_mut()
        .spawn((
            RenderMesh(model.mesh),
            RenderTransform(model.place),
            rig,
            model.figure,
            model.pose,
            model.assets,
            // A new enemy, drawn as a fight would draw it (M5 D5).
            CharacterLevels(CharacterDetail::ByError),
        ))
        .id();
    scene.preview_models.push(entity);
}

#[cfg(test)]
mod tests {
    use super::*;

    const MESH: &str = "41e229ad-28a3-41f9-aeb8-ba214e06be6a";
    const CLIP: &str = "0853fc78-9a5d-4f9d-bcfe-1c8a485a0db4";

    #[test]
    fn a_model_reads_as_a_mesh_and_maybe_a_clip_at_a_tick() {
        let mesh = AssetId::from_text(MESH);
        let clip = AssetId::from_text(CLIP);
        assert_eq!(MESH.parse(), Ok(Model { mesh, clip: None, tick: 0, face: None }));
        assert_eq!(
            format!("{MESH}:{CLIP}").parse(),
            Ok(Model { mesh, clip: Some(clip), tick: 0, face: None })
        );
        assert_eq!(
            format!("{MESH}:{CLIP}@19").parse(),
            Ok(Model { mesh, clip: Some(clip), tick: 19, face: None })
        );
        let happy = Some(ExpressionPreset::Happy);
        assert_eq!(format!("{MESH}+happy").parse(), Ok(Model { mesh, clip: None, tick: 0, face: happy }));
        assert_eq!(
            format!("{MESH}:{CLIP}@3+happy").parse(),
            Ok(Model { mesh, clip: Some(clip), tick: 3, face: happy })
        );
        assert!(format!("{MESH}+grin").parse::<Model>().unwrap_err().contains("expression presets"));
        assert!("lancer".parse::<Model>().unwrap_err().contains("asset ID"));
        assert!(format!("{MESH}:{CLIP}@soon").parse::<Model>().unwrap_err().contains("tick"));
    }

    /// A rig whose bones lie along their own Z, as some tools export them: its head joint is turned at rest, and the
    /// skull is over it all the same.
    #[test]
    fn a_skull_is_over_a_head_joint_turned_at_rest() {
        use sapphire_assets::skeleton::{Joint, JointTransform, SkinBind};

        let lies = Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2);
        for rest in [Quat::IDENTITY, lies] {
            let skeleton = Skeleton::new(&[Joint {
                name: HEAD.to_owned(),
                parent: None,
                rest: JointTransform {
                    translation: [0.2, 1.5, 0.0],
                    rotation: rest.to_array(),
                    ..JointTransform::IDENTITY
                },
            }]);
            let cooked = skeleton.to_cooked().expect("cooks");
            let view = Skeleton::read(&cooked).expect("reads");
            let bind = SkinBind { joint: 0, inverse_bind_matrix: Mat4::IDENTITY.to_cols_array_2d() };
            let mut pose = CharacterPose::try_new(view, &[bind], &[], Vec::new()).expect("a pose");
            pose.finish();
            let (joint, center, face) = head_of(&pose, 0, 2.0);
            assert!(joint.abs_diff_eq(Vec3::new(0.2, 1.5, 0.0), 1e-5), "{joint}");
            assert!(
                center.abs_diff_eq(joint + Vec3::Y * 0.12, 1e-5),
                "{center} over {joint}, resting {rest}"
            );
            assert!(face.angle_between(Quat::IDENTITY) < 1e-3, "{face}");
        }
    }
}
