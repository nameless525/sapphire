//! A source's animations, imported once for all its clips: a file of 15 clips would otherwise parse
//! and read its buffers 15 times, and the cook visits a source's parts one after another
//! (`ClipSources` keeps the last).

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use glam::Quat;
use gltf::Document;
use sapphire_assets::skeleton::{Joint, Skeleton};
use sapphire_math::det;

use super::retarget::HumanMap;
use super::{ClipCookError, ClipSettings, SampledClip};
use crate::import::bvh::Capture;
use crate::import::fbx::clips::FbxClips;
use crate::import::gltf::Beside;
use crate::import::gltf::clips::{self as gltf_clips, ClipImportError, ClipScene};
use crate::import::vrma;
use crate::meta::ImportSettings;
use crate::sources::Sources;

/// How far a shared skeleton's rest may be from a source's before they aren't one rig: well over
/// an exporter's rounding, well under anything a pose would show.
const REST_TOLERANCE: f32 = 1e-4;

/// One file's animations and the rig they move.
pub struct ClipSource {
    /// The file's own joints, in its own order. Empty for a mesh of morph targets alone.
    pub joints: Vec<Joint>,
    /// The default weight of each of the mesh's morph targets.
    pub morph_defaults: Vec<f32>,
    /// A VRMA's humanoid map, which is the file's own.
    pub map: Option<HumanMap>,
    animations: Animations,
}

enum Animations {
    Gltf(Box<GltfAnimations>),
    Fbx(Box<FbxClips>),
    Bvh(Box<Capture>),
}

struct GltfAnimations {
    document: Document,
    buffers: Vec<Vec<u8>>,
    joint_of_node: HashMap<usize, u16>,
    targets_of_node: HashMap<(usize, usize), u32>,
}

impl ClipSource {
    /// Imports the file at `path`, whose contents are `bytes`, as `importer` reads it. A mesh
    /// source imports its mesh too, since its targets are clips' to drive; an animation source reads
    /// no geometry. What it names beside it is read through `files`.
    pub fn import(
        path: &Path,
        bytes: &[u8],
        importer: &ImportSettings,
        files: &Sources,
    ) -> Result<Self, ClipCookError> {
        match importer {
            ImportSettings::Gltf(_) => {
                let (document, buffers, scene) = gltf_clips::import_scene(bytes, Beside::of(path, files))?;
                let morph_defaults =
                    scene.mesh.morph_targets.iter().map(|target| target.default_weight).collect();
                let joints = scene.mesh.skin.map(|skin| skin.joints).unwrap_or_default();
                Ok(Self {
                    joints,
                    morph_defaults,
                    map: None,
                    animations: Animations::Gltf(Box::new(GltfAnimations {
                        document,
                        buffers,
                        joint_of_node: scene.joint_of_node,
                        targets_of_node: scene.targets_of_node,
                    })),
                })
            }
            ImportSettings::GltfClips(_) | ImportSettings::Vrma(_) => {
                let is_vrma = matches!(importer, ImportSettings::Vrma(_));
                let rig = gltf_clips::import_rig(bytes, Beside::of(path, files), |document| {
                    if is_vrma { vrma::humanoid_nodes(document) } else { Ok(Vec::new()) }
                })?;
                let map =
                    is_vrma.then(|| vrma::humanoid_map(&rig.document, &rig.joint_of_node)).transpose()?;
                Ok(Self {
                    joints: rig.joints,
                    morph_defaults: Vec::new(),
                    map,
                    animations: Animations::Gltf(Box::new(GltfAnimations {
                        document: rig.document,
                        buffers: rig.buffers,
                        joint_of_node: rig.joint_of_node,
                        targets_of_node: HashMap::new(),
                    })),
                })
            }
            ImportSettings::Fbx(_) | ImportSettings::FbxClips(_) => {
                let with_mesh = matches!(importer, ImportSettings::Fbx(_));
                let clips = FbxClips::import(bytes, with_mesh)?;
                Ok(Self {
                    joints: clips.joints().to_vec(),
                    morph_defaults: clips.morph_defaults().to_vec(),
                    map: None,
                    animations: Animations::Fbx(Box::new(clips)),
                })
            }
            ImportSettings::Bvh(settings) => {
                let capture = Capture::import(path, bytes, settings).map_err(ClipImportError::from)?;
                Ok(Self {
                    joints: capture.joints.clone(),
                    morph_defaults: Vec::new(),
                    map: None,
                    animations: Animations::Bvh(Box::new(capture)),
                })
            }
            _ => Err(ClipCookError::Settings),
        }
    }

    /// Samples animation `index`, its root motion lifted as `settings` say.
    pub fn sample(&self, index: usize, settings: &ClipSettings) -> Result<SampledClip, ClipCookError> {
        match &self.animations {
            Animations::Gltf(gltf) => {
                let scene = ClipScene {
                    joints: &self.joints,
                    joint_of_node: &gltf.joint_of_node,
                    targets_of_node: &gltf.targets_of_node,
                };
                Ok(gltf_clips::sample(&gltf.document, &gltf.buffers, scene, index, settings)?)
            }
            Animations::Fbx(clips) => Ok(clips.sample(index, settings)?),
            // A capture is one clip.
            Animations::Bvh(capture) => Ok(capture.sample(settings)?),
        }
    }
}

/// The cook's one remembered import: a source's parts cook one after another, and only one source's
/// data is ever held.
#[derive(Default)]
pub(crate) struct ClipSources {
    last: RefCell<Option<(PathBuf, Rc<ClipSource>)>>,
}

impl ClipSources {
    /// The import of the file at `path`. Its buffers are held to this import for the cook ([`crate::sources`]), so
    /// every clip sampled from it is of the files its key hashed.
    pub fn get(
        &self,
        path: &Path,
        bytes: &[u8],
        importer: &ImportSettings,
        files: &Sources,
    ) -> Result<Rc<ClipSource>, ClipCookError> {
        if let Some((last, source)) = &*self.last.borrow()
            && last == path
        {
            return Ok(Rc::clone(source));
        }
        let source = Rc::new(ClipSource::import(path, bytes, importer, files)?);
        *self.last.borrow_mut() = Some((path.to_owned(), Rc::clone(&source)));
        Ok(source)
    }
}

/// Why a source's joints can't play on a skeleton they say they share.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum RigMismatch {
    #[error("joint {joint:?} isn't in the skeleton it shares")]
    MissingJoint { joint: String },
    #[error("two joints are called {joint:?}, so its name can't say which of them is shared")]
    AmbiguousName { joint: String },
    #[error("joint {joint:?} is under {found:?} here and {expected:?} in the skeleton it shares")]
    Parent { joint: String, found: Option<String>, expected: Option<String> },
    #[error("joint {joint:?} rests elsewhere in the skeleton it shares")]
    Rest { joint: String },
}

/// Each of `joints`' index in `shared`, by name: the same rig in another order, as two exports of
/// one armature may be. Every joint must be there, once on each side, under the same parent, at the
/// same rest; `shared` may have more. glTF lets names repeat, and a skeleton of its own has no trouble
/// with that, but here a repeated name would land two joints on one, or one on the wrong one.
pub fn joint_remap(joints: &[Joint], shared: &Skeleton) -> Result<Vec<u16>, RigMismatch> {
    // `None`: more than one joint has the name.
    let mut by_name: HashMap<&str, Option<usize>> = HashMap::with_capacity(shared.names.len());
    for (index, name) in shared.names.iter().enumerate() {
        by_name.entry(name).and_modify(|found| *found = None).or_insert(Some(index));
    }
    let mut seen: HashSet<&str> = HashSet::with_capacity(joints.len());
    joints
        .iter()
        .map(|joint| {
            let name = || joint.name.clone();
            let found = *by_name
                .get(joint.name.as_str())
                .ok_or_else(|| RigMismatch::MissingJoint { joint: name() })?;
            let index = found
                .filter(|_| seen.insert(joint.name.as_str()))
                .ok_or_else(|| RigMismatch::AmbiguousName { joint: name() })?;
            let found = joint.parent.map(|parent| joints[usize::from(parent)].name.clone());
            let expected = (shared.parents[index] != sapphire_assets::skeleton::NO_PARENT)
                .then(|| shared.names[usize::from(shared.parents[index])].clone());
            if found != expected {
                return Err(RigMismatch::Parent { joint: name(), found, expected });
            }
            let (own, theirs) = (&joint.rest, &shared.rest[index]);
            let near = |a: &[f32], b: &[f32]| a.iter().zip(b).all(|(a, b)| (a - b).abs() <= REST_TOLERANCE);
            // Match ArchivedSkeleton::validate before normalizing. A zero quaternion would
            // otherwise become the identity even though it isn't a valid rest.
            for rotation in [own.rotation, theirs.rotation] {
                let squared = rotation.iter().map(|x| x * x).sum::<f32>();
                if !squared.is_finite() || squared < 1e-6 {
                    return Err(RigMismatch::Rest { joint: name() });
                }
            }
            let ours = det::quat_normalize(Quat::from_array(own.rotation)).to_array();
            let other = super::rest_rotation(shared, index).to_array();
            let flipped = other.map(|value| -value);
            let same = near(&own.translation, &theirs.translation)
                && near(&own.scale, &theirs.scale)
                && (near(&ours, &other) || near(&ours, &flipped));
            if !same {
                return Err(RigMismatch::Rest { joint: name() });
            }
            Ok(index as u16)
        })
        .collect()
}

/// A name used for a dropped joint must identify one joint on each side. Check this
/// before removing anything, while both the kept and dropped names are still known.
pub(crate) fn check_cut_names(
    joints: &[Joint],
    shared: &Skeleton,
    cut: &[String],
) -> Result<(), RigMismatch> {
    if cut.is_empty() {
        return Ok(());
    }
    let mut dropped = HashMap::new();
    for name in cut {
        dropped.entry(name).and_modify(|unique| *unique = false).or_insert(true);
    }
    for name in &shared.names {
        if let Some(unique) = dropped.get_mut(name) {
            *unique = false;
        }
    }
    for joint in joints {
        if let Some(unique) = dropped.get_mut(&joint.name)
            && !std::mem::take(unique)
        {
            return Err(RigMismatch::AmbiguousName { joint: joint.name.clone() });
        }
    }
    Ok(())
}

/// [`joint_remap`] onto a skeleton its cook cut (M6 C8, [`crate::skeleton`]): a joint named in `cut`,
/// the joints that cook's cut dropped from the owner, maps to `None` and its keys are ignored
/// ([`remap_cut_tracks`]). Everything else is held as [`joint_remap`] holds it, so a joint of the source
/// missing for any other reason is still an error, and with nothing cut this is [`joint_remap`].
pub fn joint_remap_cut(
    joints: &[Joint],
    shared: &Skeleton,
    cut: &[String],
) -> Result<Vec<Option<u16>>, RigMismatch> {
    check_cut_names(joints, shared, cut)?;
    let dropped: Vec<bool> = joints.iter().map(|joint| cut.contains(&joint.name)).collect();
    // The rest, as a skeleton of their own: a kept joint under a dropped one keeps that parent's name, so
    // its parent is wrong in the shared skeleton, as it would be anyway.
    let mut index_of = vec![None; joints.len()];
    let mut kept = Vec::with_capacity(joints.len());
    for (index, joint) in joints.iter().enumerate().filter(|&(index, _)| !dropped[index]) {
        let parent = match joint.parent.map(usize::from) {
            Some(parent) if dropped[parent] => {
                let Some(at) = shared.names.iter().position(|name| *name == joint.name) else {
                    return Err(RigMismatch::MissingJoint { joint: joint.name.clone() });
                };
                let expected = (shared.parents[at] != sapphire_assets::skeleton::NO_PARENT)
                    .then(|| shared.names[usize::from(shared.parents[at])].clone());
                let found = Some(joints[parent].name.clone());
                return Err(RigMismatch::Parent { joint: joint.name.clone(), found, expected });
            }
            parent => parent.map(|parent| index_of[parent].expect("parents come first")),
        };
        index_of[index] = Some(kept.len() as u16);
        kept.push(Joint { parent, ..joint.clone() });
    }
    let remap = joint_remap(&kept, shared)?;
    Ok(index_of.into_iter().map(|index| index.map(|index| remap[usize::from(index)])).collect())
}

/// `sampled` with the keys of the joints `remap` maps to `None` left out, and the rest renumbered as
/// [`remap_tracks`] does. A root on a joint the cut dropped is refused by that joint, one of `joints`:
/// root motion needs the joint it moves.
pub fn remap_cut_tracks(
    mut sampled: SampledClip,
    remap: &[Option<u16>],
    joints: &[Joint],
) -> Result<SampledClip, RigMismatch> {
    if let Some(root) = &sampled.root
        && remap[usize::from(root.joint)].is_none()
    {
        return Err(RigMismatch::MissingJoint { joint: joints[usize::from(root.joint)].name.clone() });
    }
    let kept = |joint: &u16| remap[usize::from(*joint)].is_some();
    sampled.rotations.retain(|(joint, _)| kept(joint));
    sampled.translations.retain(|(joint, _)| kept(joint));
    sampled.scales.retain(|(joint, _)| kept(joint));
    let dense: Vec<u16> = remap.iter().map(|joint| joint.unwrap_or(u16::MAX)).collect();
    Ok(remap_tracks(sampled, &dense))
}

/// `sampled`, with its joints renumbered by `remap`, each list back in joint order.
pub fn remap_tracks(mut sampled: SampledClip, remap: &[u16]) -> SampledClip {
    fn renumber<T>(tracks: &mut [(u16, T)], remap: &[u16]) {
        for (joint, _) in tracks.iter_mut() {
            *joint = remap[usize::from(*joint)];
        }
        tracks.sort_by_key(|(joint, _)| *joint);
    }
    renumber(&mut sampled.rotations, remap);
    renumber(&mut sampled.translations, remap);
    renumber(&mut sampled.scales, remap);
    if let Some(root) = &mut sampled.root {
        root.joint = remap[usize::from(root.joint)];
    }
    sampled
}
