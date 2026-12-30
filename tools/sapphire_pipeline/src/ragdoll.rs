//! Ragdoll profiles at cook (M6 A13): every skinned source that cooks its own skeleton and has a humanoid map
//! (a VRM's rig, or a glTF's or an FBX's sidecar's `clips.humanoid`) cooks a [`CookedRagdoll`] beside that
//! skeleton (`warrior.sragdoll` beside `warrior.sskel`), its ID the skeleton's sub-asset, so a mesh sharing
//! the skeleton (`skeleton:` in its sidecar) finds it too. A source sharing another's skeleton cooks none of
//! its own, and one with no map cooks none: its kinds play their authored defeats.
//!
//! The cook reads the skeleton and the map as this cook made them (the rig and the skeleton after a mobile
//! skeleton cut), so it runs after them, generates the profile with
//! [`RagdollProfile::humanoid`](sapphire_anim::ragdoll::RagdollProfile::humanoid), the same scalar rules and the
//! same bytes on every architecture, and changes it by the override document beside the source,
//! `<name>.ragdoll.ron` ([`document_path`]), if there is one: a [`RagdollOverride`].
//!
//! - **With no document,** a map the generator can't make a ragdoll of (a VRM whose rig names no humanoid
//!   bone, or one joint named for two bones) cooks none: a profile with no bodies, which the stage reads
//!   as none, and a cook warning naming the source and why ([`Cooked::warning`]).
//!   The fault is the source's, and its kinds play their authored defeats, as before M6 A13.
//! - **With one,** that is a refusal, since the fault is the document's to fix; so is a document that doesn't
//!   read, names a bone with no body or joint, gives a box a radius, a joint limits of the other kind, or leaves
//!   a profile the solver would refuse, each by its field. A document beside a source that plans no profile
//!   is refused when the cook plans ([`RagdollCookError::Unplanned`]): one sharing another's skeleton (its
//!   document is the owner's), one with no skin, and one with no humanoid map ([`RagdollCookError::NoMap`]).
//!
//! The document isn't a source of its own: no sidecar, no asset, read only by its source's ragdoll.

use std::io;
use std::path::{Path, PathBuf};

use sapphire_anim::ragdoll::{RagdollError, RagdollProfile};
use sapphire_assets::ragdoll::{
    CookedRagdoll, RAGDOLL_DOCUMENT_EXTENSION, RAGDOLL_EXTENSION, RagdollAssetError, RagdollOverride,
};
use sapphire_assets::rig::HumanBone;
use sapphire_assets::skeleton::Skeleton;
use sapphire_reflect::Versioned;

use crate::cache::Stage;
use crate::cook::Recipe;
use crate::sources::Sources;

/// Reading the override document. Bump it whenever the same document changes a profile differently.
pub const IMPORTER: Stage = Stage { name: "ragdoll override", version: 1 };
/// The generator and the `.sragdoll` writer. Bump it whenever they write other bytes for the same skeleton,
/// map and document.
pub const COOKER: Stage = Stage { name: "sragdoll", version: 3 };

/// A skeleton's ragdoll profile, beside it.
pub const RECIPE: Recipe = Recipe {
    importer: IMPORTER,
    cooker: COOKER,
    format: CookedRagdoll::VERSION,
    extension: RAGDOLL_EXTENSION,
};

/// Where the override document of the source at `source` is: beside it, by the part of its file name before
/// the first dot (`warrior.ragdoll.ron` for `warrior.glb`).
pub fn document_path(source: &Path) -> PathBuf {
    beside(source, RAGDOLL_DOCUMENT_EXTENSION)
}

/// The file beside `source` named by the part of its file name before the first dot, and `extension`.
pub(crate) fn beside(source: &Path, extension: &str) -> PathBuf {
    let name = source.file_name().and_then(|name| name.to_str()).unwrap_or_default();
    let stem = name.split('.').next().unwrap_or_default();
    source.with_file_name(format!("{stem}.{extension}"))
}

/// The text at `path`, if there is a file.
pub(crate) fn read_if_there(path: &Path, files: &Sources) -> io::Result<Option<String>> {
    match files.text(path) {
        Ok(text) => Ok(Some(text)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

/// The override document's text beside `source`, if there is one.
pub fn read_document(source: &Path, files: &Sources) -> io::Result<Option<String>> {
    read_if_there(&document_path(source), files)
}

/// Why a ragdoll profile didn't cook.
#[derive(Debug, thiserror::Error)]
pub enum RagdollCookError {
    #[error("{} is beside a source that has no humanoid map to make a ragdoll from", path.display())]
    NoMap { path: PathBuf },
    /// A document beside a source that plans no profile, and why it plans none.
    #[error("{} is beside a source that {why}", path.display())]
    Unplanned { path: PathBuf, why: String },
    #[error("can't read {}", path.display())]
    Read {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("{}", path.display())]
    Document {
        path: PathBuf,
        #[source]
        source: RagdollAssetError,
    },
    #[error("the skeleton")]
    Skeleton(#[source] sapphire_assets::skeleton::SkeletonError),
    /// The generator's refusal, or one by the document's field ([`RagdollError::Override`]).
    #[error("the ragdoll")]
    Profile(#[source] RagdollError),
    #[error("the cooked ragdoll")]
    Cooked(#[source] RagdollAssetError),
}

impl RagdollCookError {
    /// The document's field to blame, if the document is: what a refusal names.
    pub fn field(&self) -> Option<&str> {
        match self {
            Self::Document { source: RagdollAssetError::Invalid { field, .. }, .. }
            | Self::Profile(RagdollError::Override { field, .. }) => Some(field),
            _ => None,
        }
    }
}

/// A cooked profile, and the warning to give if it is the cook's none.
#[derive(Debug)]
pub struct Cooked {
    /// The `.sragdoll`'s bytes.
    pub bytes: Vec<u8>,
    /// Why it holds no bodies, if it doesn't: the generator's refusal of a map with no document to blame.
    pub warning: Option<String>,
}

impl Cooked {
    /// The cook's none (a profile with no bodies), for `why`.
    pub fn none(why: impl Into<String>) -> Result<Self, RagdollCookError> {
        let bytes = CookedRagdoll::default().to_cooked().map_err(RagdollCookError::Cooked)?;
        Ok(Self { bytes: bytes.into_vec(), warning: Some(why.into()) })
    }
}

/// The cooked profile of `skeleton` (its cooked bytes, 16-byte aligned), whose humanoid map is `bones`,
/// changed by `document` (the override's text, read from `document_path`) if given. With no document, a map
/// the generator refuses cooks none, with a warning.
pub fn cook(
    skeleton: &[u8],
    bones: &[(HumanBone, usize)],
    document: Option<(&Path, &str)>,
) -> Result<Cooked, RagdollCookError> {
    let skeleton = Skeleton::read(skeleton).map_err(RagdollCookError::Skeleton)?;
    let joints = skeleton.len();
    let generated = RagdollProfile::humanoid(skeleton, bones).and_then(|profile| {
        // The runtime's checks, so a cook never writes a profile the stage would refuse.
        profile.check(joints)?;
        Ok(profile)
    });
    let mut profile = match (generated, document) {
        (Ok(profile), _) => profile,
        (Err(error), None) => return Cooked::none(format!("its humanoid map makes no ragdoll: {error}")),
        (Err(error), Some(_)) => return Err(RagdollCookError::Profile(error)),
    };
    if let Some((path, text)) = document {
        let document = RagdollOverride::parse(text)
            .map_err(|source| RagdollCookError::Document { path: path.to_owned(), source })?;
        profile.apply(&document, bones, joints).map_err(RagdollCookError::Profile)?;
    }
    let cooked = profile.to_cooked().to_cooked().map_err(RagdollCookError::Cooked)?;
    let read = CookedRagdoll::read(&cooked).map_err(RagdollCookError::Cooked)?;
    RagdollProfile::from_cooked(read, joints).map_err(RagdollCookError::Profile)?;
    Ok(Cooked { bytes: cooked.into_vec(), warning: None })
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use sapphire_assets::skeleton::{Joint, JointTransform};

    use super::*;

    /// A humanoid's skeleton and its map, its left toes `toes` from its left ankle.
    fn humanoid(toes: [f32; 3]) -> (Vec<u8>, Vec<(HumanBone, usize)>) {
        let mut joints = Vec::new();
        let mut bones = Vec::new();
        let mut joint = |bone: HumanBone, parent: Option<usize>, at: [f32; 3]| {
            let rest = JointTransform { translation: at, ..JointTransform::IDENTITY };
            joints.push(Joint { name: bone.name().to_owned(), parent: parent.map(|p| p as u16), rest });
            bones.push((bone, joints.len() - 1));
            joints.len() - 1
        };
        let hips = joint(HumanBone::Hips, None, [0.0, 1.0, 0.0]);
        let spine = joint(HumanBone::Spine, Some(hips), [0.0, 0.1, 0.0]);
        let chest = joint(HumanBone::Chest, Some(spine), [0.0, 0.15, 0.0]);
        let neck = joint(HumanBone::Neck, Some(chest), [0.0, 0.15, 0.0]);
        joint(HumanBone::Head, Some(neck), [0.0, 0.1, 0.0]);
        for (side, x) in [(0, 1.0_f32), (1, -1.0)] {
            let pick = |left: HumanBone, right: HumanBone| if side == 0 { left } else { right };
            let upper = joint(
                pick(HumanBone::LeftUpperLeg, HumanBone::RightUpperLeg),
                Some(hips),
                [0.1 * x, -0.05, 0.0],
            );
            let lower =
                joint(pick(HumanBone::LeftLowerLeg, HumanBone::RightLowerLeg), Some(upper), [0.0, -0.4, 0.0]);
            let foot = joint(pick(HumanBone::LeftFoot, HumanBone::RightFoot), Some(lower), [0.0, -0.4, 0.0]);
            let at = if side == 0 { toes } else { [0.0, -0.05, 0.1] };
            joint(pick(HumanBone::LeftToes, HumanBone::RightToes), Some(foot), at);
            let arm = joint(
                pick(HumanBone::LeftUpperArm, HumanBone::RightUpperArm),
                Some(chest),
                [0.15 * x, 0.1, 0.0],
            );
            let forearm = joint(
                pick(HumanBone::LeftLowerArm, HumanBone::RightLowerArm),
                Some(arm),
                [0.25 * x, 0.0, 0.0],
            );
            joint(pick(HumanBone::LeftHand, HumanBone::RightHand), Some(forearm), [0.25 * x, 0.0, 0.0]);
        }
        let bytes = Skeleton::new(&joints).to_cooked().expect("it cooks");
        (bytes.into_vec(), bones)
    }

    fn aligned(bytes: &[u8]) -> sapphire_serialize::cooked::AlignedVec {
        let mut aligned = sapphire_serialize::cooked::AlignedVec::with_capacity(bytes.len());
        aligned.extend_from_slice(bytes);
        aligned
    }

    fn document() -> (&'static Path, &'static str) {
        (
            Path::new("warrior.ragdoll.ron"),
            "(type: \"sapphire::assets::RagdollOverride\", version: 1, data: ())",
        )
    }

    #[test]
    fn a_vertical_toe_still_cooks_a_ragdoll() {
        for z in [0.0, 0.1] {
            let (skeleton, bones) = humanoid([0.0, -0.05, z]);
            let skeleton = aligned(&skeleton);
            for overrides in [None, Some(document())] {
                let made = cook(&skeleton, &bones, overrides).expect("it cooks");
                assert!(made.warning.is_none());
                assert_eq!(CookedRagdoll::read(&aligned(&made.bytes)).expect("it reads").bodies.len(), 14);
            }
        }
    }

    /// With no document, a map the generator refuses cooks none, with a warning.
    /// With a document the same map is the document's refusal.
    #[test]
    fn a_map_with_no_ragdoll_cooks_none_and_says_why() {
        let (skeleton, bones) = humanoid([0.0, -0.05, 0.1]);
        let skeleton = aligned(&skeleton);
        let mut repeated = bones.clone();
        repeated.iter_mut().find(|(bone, _)| *bone == HumanBone::RightToes).expect("toes").0 =
            HumanBone::LeftToes;
        let mut twice = bones.clone();
        let foot = bones.iter().find(|(bone, _)| *bone == HumanBone::LeftFoot).expect("a foot").1;
        twice.iter_mut().find(|(bone, _)| *bone == HumanBone::LeftToes).expect("toes").1 = foot;
        for (case, bones) in [
            ("no humanoid bone", Vec::new()),
            ("a repeated bone", repeated),
            ("a joint named for two bones", twice),
        ] {
            let none = cook(&skeleton, &bones, None).unwrap_or_else(|error| panic!("{case}: {error}"));
            let warning = none.warning.unwrap_or_else(|| panic!("{case}: no warning"));
            assert!(warning.starts_with("its humanoid map makes no ragdoll: "), "{case}: {warning}");
            let none = aligned(&none.bytes);
            let read = CookedRagdoll::read(&none).expect("the cook's none reads");
            assert!(read.bodies.is_empty(), "{case}");
            assert!(
                matches!(cook(&skeleton, &bones, Some(document())), Err(RagdollCookError::Profile(_))),
                "{case}: with a document it is refused"
            );
        }
    }

    #[test]
    fn a_documents_path_is_its_sources_stem() {
        assert_eq!(
            document_path(Path::new("combat/enemy/warrior.glb")),
            Path::new("combat/enemy/warrior.ragdoll.ron")
        );
        assert_eq!(document_path(Path::new("character.vrm")), Path::new("character.ragdoll.ron"));
        assert!(
            crate::meta::ImportSettings::for_source(Path::new("warrior.ragdoll.ron")).is_none(),
            "a document is no source of its own"
        );
    }
}
