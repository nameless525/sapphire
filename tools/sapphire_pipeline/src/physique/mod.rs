//! Body profiles at cook (M7 I2): what each humanoid mesh's body is made of, for poses that touch.
//!
//! - [`rig`]: its 19 segments, from its skeleton and that skeleton's ragdoll.
//! - [`masses`]: what each of them weighs.
//! - [`skin`]: what of its mesh is its body, as the skeleton rests.
//! - [`fit`]: the 18 capsules in that skin.
//! - [`anchors`]: the 67 places on it that a contact can name.
//! - [`limits`]: how far each segment turns, as far as the kind's own clips turn it.
//! - [`rests`]: where a loose foot comes to rest.
//! - [`parts`]: its measures, its strength, where it gives and which of its parts can meet.
//! - [`report`]: how well it all fits, for whoever tunes it.
//!
//! Every skinned mesh whose skeleton has a humanoid map cooks one beside it (`lady.sphysique` beside `lady.smesh`),
//! whether the skeleton is its own or another source's. The masses and the limits are made here, and
//! nowhere else: the skeleton's ragdoll ([`crate::ragdoll`]) says only where its bodies are. `<name>.body.ron` beside the mesh's source ([`document_path`], a
//! [`PhysiqueOverride`]) changes that mesh's profile alone.
//!
//! - **With no document,** a skeleton that makes no body, or none that the format takes, cooks the "none" and a
//!   warning says why, as a ragdoll does.
//! - **With one,** that is a refusal, and so is a document that doesn't read, that names a slot or a region the mesh
//!   hasn't, or that asks for what the body can't have, each by its field. A document beside a source that plans no
//!   profile is refused when the cook plans ([`PhysiqueCookError::Unplanned`]).
//!
//! All of it is scalar `f64` arithmetic in a fixed order, so every system cooks the same bytes.

use std::io;
use std::path::{Path, PathBuf};

use glam::DVec3;
use sapphire_assets::clip::{ArchivedClip, Clip, ClipError};
use sapphire_assets::physique::{
    PHYSIQUE_DOCUMENT_EXTENSION, PHYSIQUE_EXTENSION, PhysiqueDocumentError, PhysiqueOverride, body_on,
    on_either_side,
};
use sapphire_assets::ragdoll::{CookedRagdoll, RagdollAssetError};
use sapphire_assets::rig::HumanBone;
use sapphire_assets::skeleton::{ArchivedSkeleton, Skeleton, SkeletonError};
use sapphire_body::{
    AnchorId, BodyAnchor, BodyProxy, Capsule, EffectorId, FitSource, JointRest, MAX_SOFT_REGIONS, Physique,
    PhysiqueError, ProxyId, Segment, SegmentBinding, SegmentId, line_distance,
};
use sapphire_reflect::Versioned;
use sapphire_serialize::AssetId;

use crate::cache::Stage;
use crate::cook::Recipe;
use crate::mesh::ImportedMesh;
use crate::ragdoll;
use crate::sources::Sources;

pub mod anchors;
#[cfg(test)]
mod figure;
pub mod fit;
pub mod limits;
pub mod masses;
pub mod parts;
pub mod report;
pub mod rests;
pub mod rig;
pub mod skin;

/// Reading the body document. Bump it whenever the same document changes a profile differently.
pub const IMPORTER: Stage = Stage { name: "body document", version: 3 };
/// The fit and the `.sphysique` writer. Bump it whenever they write other bytes, or another report, for the same
/// mesh, skeleton, ragdoll, clips and document.
pub const COOKER: Stage = Stage { name: "sphysique", version: 5 };

/// A mesh's body profile, beside it.
pub const RECIPE: Recipe =
    Recipe { importer: IMPORTER, cooker: COOKER, format: Physique::VERSION, extension: PHYSIQUE_EXTENSION };

/// Where the body document of the source at `source` is: beside it, by the part of its file name before the first
/// dot (`lady.body.ron` for `lady.glb`).
pub fn document_path(source: &Path) -> PathBuf {
    ragdoll::beside(source, PHYSIQUE_DOCUMENT_EXTENSION)
}

/// The body document's text beside `source`, if there is one.
pub fn read_document(source: &Path, files: &Sources) -> io::Result<Option<String>> {
    ragdoll::read_if_there(&document_path(source), files)
}

/// Where the report of the profile cooked to `output` goes: beside it, `lady.physique.report.json`.
pub fn report_path(output: &Path) -> PathBuf {
    output.with_extension("physique.report.json")
}

/// The profile that the report at `path` is of, if it is a report.
pub fn reported(path: &Path) -> Option<PathBuf> {
    let name = path.file_name()?.to_str()?.strip_suffix(".physique.report.json")?;
    Some(path.with_file_name(format!("{name}.{PHYSIQUE_EXTENSION}")))
}

/// Why a body profile didn't cook.
#[derive(Debug, thiserror::Error)]
pub enum PhysiqueCookError {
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
        source: PhysiqueDocumentError,
    },
    #[error("the skeleton")]
    Skeleton(#[source] SkeletonError),
    #[error("the skeleton's ragdoll")]
    Ragdoll(#[source] RagdollAssetError),
    #[error("a clip")]
    Clip(#[source] ClipError),
    /// The skeleton makes no body, beside a document that asks for one.
    #[error("{} is beside a source that makes no body", path.display())]
    Body {
        path: PathBuf,
        #[source]
        source: rig::RigError,
    },
    /// The body is one that no reader takes, beside a document.
    #[error("{}: {problem}", path.display())]
    Unusable { path: PathBuf, problem: String },
    #[error("the cooked body profile")]
    Cooked(#[source] PhysiqueError),
}

impl PhysiqueCookError {
    /// The document to blame, if one is.
    pub fn document(&self) -> Option<&Path> {
        match self {
            Self::Unplanned { path, .. }
            | Self::Document { path, .. }
            | Self::Body { path, .. }
            | Self::Unusable { path, .. } => Some(path),
            _ => None,
        }
    }

    /// The document's field to blame, if one is: what a refusal names.
    pub fn field(&self) -> Option<&str> {
        match self {
            Self::Document { source: PhysiqueDocumentError::Invalid { field, .. }, .. } => Some(field),
            _ => None,
        }
    }
}

/// What a body profile cooks from.
pub struct Inputs<'a> {
    /// The skeleton's ID, and its cooked bytes, as the ragdoll's and the clips' 16-byte aligned.
    pub rig: AssetId,
    pub skeleton: &'a [u8],
    /// The skeleton's humanoid map.
    pub bones: &'a [(HumanBone, usize)],
    pub ragdoll: &'a [u8],
    /// The mesh on that skeleton's joints.
    pub mesh: &'a ImportedMesh,
    /// The skeleton's clips, each by the name the report calls it.
    pub clips: &'a [(&'a str, &'a [u8])],
    /// The body document's text, read from its path.
    pub document: Option<(&'a Path, &'a str)>,
}

/// A cooked profile.
#[derive(Debug)]
pub struct Cooked {
    /// The `.sphysique`'s bytes.
    pub bytes: Vec<u8>,
    /// Its report's text and what the cook says of it. None for the cook's "none".
    pub report: Option<report::Report>,
    /// Why it is the cook's "none", if it is.
    pub warning: Option<String>,
}

/// The cook's "none" on the skeleton `rig`, and why it is that.
fn none(rig: AssetId, warning: String) -> Result<Cooked, PhysiqueCookError> {
    let bytes = Physique::none(rig).to_cooked().map_err(PhysiqueCookError::Cooked)?;
    Ok(Cooked { bytes: bytes.into_vec(), report: None, warning: Some(warning) })
}

/// The cooked profile of `inputs`. With no document, a skeleton that makes no body cooks none, with a warning.
pub fn cook(inputs: &Inputs<'_>) -> Result<Cooked, PhysiqueCookError> {
    let skeleton = Skeleton::read(inputs.skeleton).map_err(PhysiqueCookError::Skeleton)?;
    let ragdoll = CookedRagdoll::from_cooked(inputs.ragdoll).map_err(PhysiqueCookError::Ragdoll)?;
    let clips = inputs.clips.iter().map(|&(_, clip)| Clip::read(clip)).collect::<Result<Vec<_>, _>>();
    let clips = clips.map_err(PhysiqueCookError::Clip)?;
    let blame = |path: &Path, source| PhysiqueCookError::Document { path: path.to_owned(), source };
    let document = match inputs.document {
        Some((path, text)) => PhysiqueOverride::parse(text).map_err(|source| blame(path, source))?,
        None => PhysiqueOverride::default(),
    };
    let made = make(&Source {
        rig: inputs.rig,
        skeleton,
        bones: inputs.bones,
        ragdoll: &ragdoll,
        mesh: inputs.mesh,
        clips: &clips,
        document: &document,
    });
    let made = match (made, inputs.document) {
        (Ok(made), _) => made,
        (Err(MakeError::Rig(error)), None) => {
            return none(inputs.rig, format!("its skeleton makes no body: {error}"));
        }
        (Err(MakeError::Rig(source)), Some((path, _))) => {
            return Err(PhysiqueCookError::Body { path: path.to_owned(), source });
        }
        (Err(MakeError::Document(source)), document) => {
            return Err(blame(document.map_or(Path::new(""), |(path, _)| path), source));
        }
    };
    // A reader's checks, so a cook never writes a profile one would refuse.
    let checked = made.physique.to_cooked().and_then(|bytes| {
        body_on(made.physique.clone(), inputs.rig, skeleton)?;
        Ok(bytes)
    });
    let bytes = match checked {
        Ok(bytes) => bytes,
        Err(error) => {
            // Nothing is damaged here: the body itself is past what a reader takes.
            let why = match error {
                PhysiqueError::Damaged(why) => why,
                error => error.to_string(),
            };
            let problem = format!("its body isn't one to use: {why}");
            return match inputs.document {
                None => none(inputs.rig, problem),
                Some((path, _)) => Err(PhysiqueCookError::Unusable { path: path.to_owned(), problem }),
            };
        }
    };
    let report = report::Report::of(&made, &inputs.clips.iter().map(|&(name, _)| name).collect::<Vec<_>>());
    Ok(Cooked { bytes: bytes.into_vec(), report: Some(report), warning: None })
}

/// What a body profile is made from.
#[derive(Clone, Copy)]
pub struct Source<'a> {
    /// The skeleton's ID.
    pub rig: AssetId,
    pub skeleton: &'a ArchivedSkeleton,
    /// The skeleton's humanoid map.
    pub bones: &'a [(HumanBone, usize)],
    /// The skeleton's ragdoll, after its document.
    pub ragdoll: &'a CookedRagdoll,
    /// The mesh, on that skeleton's joints.
    pub mesh: &'a ImportedMesh,
    /// The skeleton's clips.
    pub clips: &'a [&'a ArchivedClip],
    pub document: &'a PhysiqueOverride,
}

/// Why no body was made.
#[derive(Debug, thiserror::Error)]
pub enum MakeError {
    #[error(transparent)]
    Rig(#[from] rig::RigError),
    /// The document asks for what this body can't have.
    #[error(transparent)]
    Document(PhysiqueDocumentError),
}

fn invalid(field: String, problem: impl Into<String>) -> MakeError {
    MakeError::Document(PhysiqueDocumentError::Invalid { field, problem: problem.into() })
}

/// What `document` leaves out of `mesh`, whose slots and regions it must name.
fn choice(document: &PhysiqueOverride, mesh: &ImportedMesh) -> Result<skin::Choice, MakeError> {
    for (index, slot) in document.skin.slots.iter().enumerate() {
        if !mesh.materials.iter().any(|material| material.name == *slot) {
            return Err(invalid(format!("skin.slots[{index}]"), format!("the mesh has no slot {slot:?}")));
        }
    }
    for (index, region) in document.skin.regions.iter().enumerate() {
        if !mesh.vertices.iter().any(|vertex| vertex.flags.material_id().get() == *region) {
            return Err(invalid(
                format!("skin.regions[{index}]"),
                format!("no vertex of the mesh is in region {region}"),
            ));
        }
    }
    let mut within = [None; rig::SEGMENTS];
    for &id in SegmentId::ALL {
        let entry = on_either_side(&document.skin.within, id, id.mirror(), document.asymmetric);
        within[id.index()] = entry.map(|(&within, _)| f64::from(within));
    }
    Ok(skin::Choice { slots: document.skin.slots.clone(), regions: document.skin.regions.clone(), within })
}

/// Refuses the document's `field` where the length or the way from the bone it is, `far`, is more than `body` is tall:
/// one in centimetres would cook a body the size of a house.
fn in_reach(body: &rig::Body, field: String, far: f64) -> Result<(), MakeError> {
    let tall = body.height();
    if far <= tall {
        return Ok(());
    }
    let problem =
        format!("{far:.2} m from its bone, on a body {tall:.2} m tall: it takes metres in the model's space");
    Err(invalid(field, problem))
}

/// [`in_reach`] of a radius, which is half of the height at most. The height is the bones', so a mascot's big head can
/// come to a third of it. Centimetres written for metres are far past it.
fn thin_enough(body: &rig::Body, field: String, radius: f32) -> Result<(), MakeError> {
    in_reach(body, field.clone(), f64::from(radius))?;
    let most = body.height() * 0.5;
    if f64::from(radius) <= most {
        return Ok(());
    }
    let problem =
        format!("{radius:.2} m, where a body {:.2} m tall has none over {most:.2} m", body.height());
    Err(invalid(field, problem))
}

/// What `document` says a segment weighs, by the side it says it of: the first of `ids` that it sets.
fn set_mass(document: &PhysiqueOverride, ids: &[SegmentId]) -> Option<String> {
    let said = |id: SegmentId| {
        let other = if document.asymmetric { id } else { id.mirror() };
        [id, other].into_iter().find(|side| document.masses.contains_key(side))
    };
    ids.iter().find_map(|&id| said(id)).map(|id| format!("masses.{id:?}"))
}

/// Why `document`'s weights make no body, by the one to blame, or why the skeleton and its ragdoll make none.
fn weights_refused(document: &PhysiqueOverride, error: rig::RigError) -> MakeError {
    use SegmentId as S;
    let field = match error {
        rig::RigError::Ratio { segment, .. } => {
            set_mass(document, &[segment, segment.parent().unwrap_or(segment)])
        }
        rig::RigError::ChestOutside(_) => {
            set_mass(document, &[S::Chest, S::Neck, S::LeftClavicle, S::RightClavicle, S::Abdomen])
        }
        _ => None,
    };
    match field {
        Some(field) => invalid(field, error.to_string()),
        None => MakeError::Rig(error),
    }
}

/// Refuses a weight of `document`'s that throws a hand's middle of mass out of the hand. The hand has what its forearm
/// leaves of the ragdoll's middle for both, which lies in the hand only while the two weigh about as a person's do.
fn hands_hold_their_middles(
    body: &rig::Body,
    document: &PhysiqueOverride,
    capsules: &[Capsule; fit::PROXIES],
) -> Result<(), MakeError> {
    for [forearm, hand] in
        [[SegmentId::LeftForearm, SegmentId::LeftHand], [SegmentId::RightForearm, SegmentId::RightHand]]
    {
        let Some(field) = set_mass(document, &[forearm, hand]) else { continue };
        let own = ProxyId::ALL.iter().zip(capsules).filter(|(id, _)| id.segment() == hand);
        let outside = own.map(|(_, capsule)| capsule.distance(body.segment(hand).center));
        let outside = outside.fold(f64::INFINITY, f64::min);
        if outside > 0.0 {
            let [arm, own] = [forearm, hand].map(|id| body.segment(id).mass);
            let problem = format!(
                "with {arm:.2} kg in the forearm and {own:.2} in the hand, the hand's middle of mass would be \
                 {outside:.2} m outside it: a hand weighs about a quarter of its forearm, so set both"
            );
            return Err(invalid(field, problem));
        }
    }
    Ok(())
}

/// [`in_reach`] of how far the document says each segment's own skin reaches.
fn skin_in_reach(body: &rig::Body, document: &PhysiqueOverride) -> Result<(), MakeError> {
    let mut within = document.skin.within.iter();
    within.try_for_each(|(id, &within)| in_reach(body, format!("skin.within.{id:?}"), f64::from(within)))
}

/// [`in_reach`] of every capsule that `document` sets.
fn proxies_in_reach(body: &rig::Body, document: &PhysiqueOverride) -> Result<(), MakeError> {
    for (id, proxy) in &document.proxies {
        let (from, to) = body.bone(id.segment());
        let away = |end: [f32; 3]| line_distance(glam::Vec3::from(end).as_dvec3(), from, to);
        for (part, end) in [("a", proxy.a), ("b", proxy.b)] {
            in_reach(body, format!("proxies.{id:?}.{part}"), away(end))?;
        }
        for (part, radius) in [("radius_a", proxy.radius_a), ("radius_b", proxy.radius_b)] {
            thin_enough(body, format!("proxies.{id:?}.{part}"), radius)?;
        }
    }
    Ok(())
}

/// [`in_reach`] of every anchor that `document` sets, by the segments that `places` have them on.
fn anchors_in_reach(
    body: &rig::Body,
    document: &PhysiqueOverride,
    places: &[anchors::Place],
) -> Result<(), MakeError> {
    for (name, anchor) in &document.anchors {
        let Some(place) = AnchorId::named(name).and_then(|anchor| places.get(anchor.index())) else {
            continue;
        };
        if let Some(point) = anchor.point {
            let (from, to) = body.bone(place.proxy.segment());
            let far = line_distance(glam::Vec3::from(point).as_dvec3(), from, to);
            in_reach(body, format!("anchors.{name}.point"), far)?;
        }
        if let Some(radius) = anchor.radius {
            thin_enough(body, format!("anchors.{name}.radius"), radius)?;
        }
    }
    Ok(())
}

/// A body profile, and what its report says of how it was made.
pub struct Made {
    pub physique: Physique,
    pub body: rig::Body,
    pub skin: skin::Skin,
    pub capsules: [Capsule; fit::PROXIES],
    /// The standard anchors, by number.
    pub places: Vec<anchors::Place>,
    /// Each segment's limit, by its number.
    pub limits: Vec<limits::Widened>,
}

/// The body profile of `source`.
pub fn make(source: &Source<'_>) -> Result<Made, MakeError> {
    let document = source.document;
    let body = rig::Body::new(source.skeleton, source.bones, source.ragdoll, &masses::masses(document))
        .map_err(|error| weights_refused(document, error))?;
    let rest = rig::rest_frames(source.skeleton)?;
    let alike = !document.asymmetric;
    skin_in_reach(&body, document)?;
    let mut skin = skin::Skin::new(source.mesh, &body, &rest, &choice(document, source.mesh)?);
    let fitted = skin.samples.len().min(skin.points.len()) >= skin::LEAST_SKIN;
    if !fitted {
        let left_out = skin.left_out + skin.points.len();
        skin = skin::Skin::default();
        skin.left_out = left_out;
    }
    let middle = body.landmarks.sockets.x;
    proxies_in_reach(&body, document)?;
    // Those the document sets stay, and the others are fitted around them.
    let set = std::array::from_fn(|index| {
        let id = ProxyId::ALL[index];
        let (proxy, mirrored) = on_either_side(&document.proxies, id, id.mirror(), !alike)?;
        let [a, b] = [proxy.a, proxy.b].map(|end| glam::Vec3::from(end).as_dvec3());
        let [radius_a, radius_b] = [proxy.radius_a, proxy.radius_b].map(f64::from);
        let set = Capsule { a, b, radius_a, radius_b };
        Some(if mirrored { fit::mirrored(set, middle) } else { set })
    });
    let capsules = fit::fit(&body, &skin, alike, &set);
    hands_hold_their_middles(&body, document, &capsules)?;
    let mut places = anchors::place(&body, &skin, &capsules, alike);
    anchors_in_reach(&body, document, &places)?;
    anchors::set(&mut places, document, &capsules, middle);

    let mut bounds = limits::seeds(&body, source.skeleton, source.bones, source.ragdoll, &rest);
    for (id, limit) in &document.limits {
        bounds[id.index()].set(limit).map_err(|problem| invalid(format!("limits.{id:?}"), problem))?;
    }
    let mut widening = limits::Widening::new(bounds);
    for clip in source.clips {
        widening.play(&body, source.skeleton, clip);
    }
    let limits = widening.widened();

    for (id, &wanted) in &document.soft {
        let core = parts::core(&capsules[id.index()]);
        if wanted > core {
            return Err(invalid(
                format!("soft.{id:?}"),
                format!("its capsule can be pressed in {core} m at most"),
            ));
        }
    }
    let soft = parts::soft(&body, &capsules, document);
    if soft.len() > MAX_SOFT_REGIONS {
        return Err(invalid(
            "soft".into(),
            format!("{} soft regions, and a body has at most {MAX_SOFT_REGIONS}", soft.len()),
        ));
    }
    let segments = SegmentId::ALL.iter().map(|&id| {
        let bound = &limits[id.index()].bound;
        Ok(segment(&body, &capsules, id, bound, rests::rest(&body, id, bound, document)?))
    });
    let physique = Physique {
        rig: source.rig,
        joint_count: source.skeleton.len() as u16,
        fit: if fitted { FitSource::Mesh } else { FitSource::RigOnly },
        measures: parts::measures(&body, &skin, &capsules, &places),
        segments: segments.collect::<Result<_, MakeError>>()?,
        joint_paths: body.joint_paths.clone(),
        proxies: ProxyId::ALL.iter().map(|&id| proxy(&body, id, &capsules[id.index()])).collect(),
        anchors: places
            .iter()
            .zip(AnchorId::standard())
            .map(|(place, id)| anchor(&body, &soft, id, place))
            .collect(),
        self_pairs: parts::self_pairs(&capsules, &soft),
        soft,
    };
    Ok(Made { physique, body, skin, capsules, places, limits })
}

fn array(v: DVec3) -> [f32; 3] {
    v.as_vec3().to_array()
}

fn segment(
    body: &rig::Body,
    capsules: &[Capsule; fit::PROXIES],
    id: SegmentId,
    limit: &limits::Bound,
    rest: Option<JointRest>,
) -> Segment {
    let part = body.segment(id);
    let binding = match part.moves {
        rig::Moves::Joint { joint, helpers } => SegmentBinding::Joint { joint, helpers },
        rig::Moves::Parent => {
            let parent = id.parent().expect("only segments with a parent ride one");
            let local = body.segment(parent).frame.inverse().then(part.frame);
            SegmentBinding::FixedParent {
                translation: array(local.position),
                rotation: local.rotation.to_array().map(|part| part as f32),
            }
        }
    };
    let (inertia, turn) = parts::inertia(body, capsules, id);
    Segment {
        id,
        parent: id.parent(),
        binding,
        has_solved_translation: id == SegmentId::Pelvis,
        strength: parts::strength(id),
        mass: part.mass as f32,
        inertia: inertia.map(|about| about as f32),
        inertia_turn: turn.to_array().map(|part| part as f32),
        com_offset: array(part.frame.local(part.center)),
        limit: limit.cooked(),
        rest,
        pose_weight: parts::pose_weight(id),
    }
}

fn proxy(body: &rig::Body, id: ProxyId, capsule: &Capsule) -> BodyProxy {
    let frame = body.segment(id.segment()).frame;
    BodyProxy {
        id,
        segment: id.segment(),
        a: array(frame.local(capsule.a)),
        b: array(frame.local(capsule.b)),
        radius_a: capsule.radius_a as f32,
        radius_b: capsule.radius_b as f32,
    }
}

fn anchor(
    body: &rig::Body,
    soft: &[sapphire_body::SoftRegion],
    id: AnchorId,
    place: &anchors::Place,
) -> BodyAnchor {
    let segment = place.proxy.segment();
    let frame = body.segment(segment).frame;
    BodyAnchor {
        id: id.number(),
        effector: EffectorId::standard(id).expect("a standard anchor").anchor().number(),
        segment,
        proxy: place.proxy,
        point: array(frame.local(place.point)),
        normal: array(frame.local_direction(place.normal)),
        tangent: array(frame.local_direction(place.tangent)),
        offset: place.offset as f32,
        radius: place.radius as f32,
        region: soft.iter().position(|region| region.proxy == place.proxy).map(|region| region as u8),
    }
}

#[cfg(test)]
mod tests {
    use sapphire_assets::skeleton::Skeleton;
    use sapphire_body::JointLimit;

    use super::figure::{Figure, RIG, Shape, figure, figure_of};
    use super::*;

    #[test]
    fn a_body_is_a_profile_its_format_takes() {
        let figure = figure();
        let made = figure.make(&[]);
        let bytes = made.physique.to_cooked().expect("the format takes it");
        let again = figure.make(&[]).physique.to_cooked().expect("cooks");
        assert_eq!(bytes.as_slice(), again.as_slice(), "twice the same");
        let read = Physique::from_cooked(&bytes).expect("reads");
        assert_eq!(read, made.physique);
        let worn = body_on(read.clone(), RIG, Skeleton::read(&figure.skeleton).expect("reads"));
        assert!(worn.expect("its own skeleton").is_some());
        assert_eq!(read.fit, FitSource::Mesh);

        let measures = read.measures;
        for (name, value, near) in [
            ("stature", measures.stature, 1.7),
            ("hip height", measures.hip_height, 0.85),
            ("shoulders", measures.shoulder_width, 0.34),
            ("hips", measures.hip_width, 0.18),
            ("upper arm", measures.upper_arm, 0.26),
            ("shin", measures.shin, 0.4),
        ] {
            assert!((value - near).abs() < 0.04, "{name} {value}");
        }
        // Heavier parts are harder to turn, and an arm turns most easily about itself.
        let inertia = |id: SegmentId| read.segments[id.index()].inertia;
        assert!(inertia(SegmentId::Chest)[0] > inertia(SegmentId::LeftForearm)[0] * 5.0);
        let [x, y, z] = inertia(SegmentId::LeftForearm);
        assert!(y < x * 0.5 && y < z * 0.5, "{x} {y} {z}");
        // The legs hold their stance harder than the rest of it reels.
        let pulls = |id: SegmentId| {
            let strength = read.segments[id.index()].strength;
            (strength.frequency_hz, strength.damping_ratio)
        };
        use SegmentId as S;
        let legs = [S::LeftThigh, S::RightThigh, S::LeftShin, S::RightShin, S::LeftFoot, S::RightFoot];
        for &id in SegmentId::ALL {
            assert_eq!(pulls(id), (if legs.contains(&id) { 6.0 } else { 4.0 }, 1.0), "{id:?}");
        }
        // Only what has flesh has a region, so a reader takes every other part as hard.
        let gives: Vec<_> = read.soft.iter().map(|region| (region.proxy, region.compression_m)).collect();
        let flesh = [
            (ProxyId::Pelvis, 0.012),
            (ProxyId::Abdomen, 0.012),
            (ProxyId::LowerChest, 0.008),
            (ProxyId::UpperChest, 0.008),
            (ProxyId::LeftUpperArm, 0.006),
            (ProxyId::RightUpperArm, 0.006),
            (ProxyId::LeftThigh, 0.012),
            (ProxyId::RightThigh, 0.012),
        ];
        assert_eq!(gives, flesh);
        // Its thighs lie apart and are kept so; its upper arms start in its chest.
        let pair = |a, b| read.self_pairs.iter().find(|pair| (pair.a, pair.b) == (a, b)).expect("a pair");
        let arm = pair(ProxyId::UpperChest, ProxyId::LeftUpperArm);
        assert!(arm.deform && !arm.keep_out);
        assert!(pair(ProxyId::LeftHand, ProxyId::RightHand).keep_out);
    }

    #[test]
    fn a_mesh_with_no_skin_keeps_the_skeletons_proportions_and_says_so() {
        let mut figure = figure();
        figure.mesh.materials[0].name = "Hair".into();
        let made = figure.make(&[]);
        assert_eq!(made.physique.fit, FitSource::RigOnly);
        made.physique.to_cooked().expect("still a profile");
        assert_eq!(made.capsules[0].radius_a, fit::ratios(&figure.body)[0].radius_a);
    }

    /// A mascot's body is one too, with hands or with none that show.
    #[test]
    fn a_small_body_is_a_profile_its_format_takes() {
        for size in [0.1, 1.0 / 3.0, 0.5] {
            for bare in [&[][..], &[ProxyId::LeftHand, ProxyId::RightHand]] {
                let made = figure_of(Shape { size, bare, ..Shape::T_POSE }).make(&[]);
                made.physique.to_cooked().unwrap_or_else(|error| panic!("{size} {bare:?}: {error}"));
                let stature = f64::from(made.physique.measures.stature);
                assert!((stature / size - 1.7).abs() < 0.2, "{size} {bare:?}: {stature} m");
            }
        }
    }

    /// `figure`'s profile, cooked beside the body document `document`.
    fn cooked(figure: &Figure, document: Option<&str>) -> Result<Cooked, PhysiqueCookError> {
        let ragdoll = figure.ragdoll.to_cooked().expect("cooks");
        cook(&Inputs {
            rig: RIG,
            skeleton: &figure.skeleton,
            bones: &figure.bones,
            ragdoll: &ragdoll,
            mesh: &figure.mesh,
            clips: &[],
            document: document.map(|text| (Path::new("giant.body.ron"), text)),
        })
    }

    /// A body 160 m tall is past what the format takes: the cook's none, with a warning, and a refusal beside a
    /// document.
    #[test]
    fn a_body_its_format_refuses_cooks_none_and_says_why() {
        assert!(cooked(&figure(), None).expect("cooks").warning.is_none());
        let giant = figure_of(Shape { size: 100.0, ..Shape::T_POSE });
        let none = cooked(&giant, None).expect("cooks the none");
        let warning = none.warning.expect("a warning");
        assert!(
            warning.starts_with("its body isn't one to use: ") && warning.contains("over 100 m"),
            "{warning}"
        );
        assert!(none.report.is_none());
        let mut bytes = sapphire_serialize::cooked::AlignedVec::<16>::new();
        bytes.extend_from_slice(&none.bytes);
        assert!(Physique::from_cooked(&bytes).expect("reads").is_none());

        let error = cooked(&giant, Some(&text(""))).expect_err("a refusal");
        assert_eq!(error.document(), Some(Path::new("giant.body.ron")), "{error}");
        assert_eq!(error.to_string(), format!("giant.body.ron: {warning}"));
        assert!(!warning.contains("damaged"), "no file is: {warning}");
    }

    /// A hand that rests bent on its wrist is told, by the report and by the cook's own word on the body, and one that
    /// rests a little bent, as every hand's skin does, isn't.
    #[test]
    fn a_hand_that_rests_bent_is_told() {
        for (bent, told) in [(0.0, false), (15.0, false), (40.0, true)] {
            let bare = &[ProxyId::LeftHand];
            let mut figure = figure_of(Shape { bare, ..Shape::T_POSE });
            let (wrist, straight) = figure.body.bone(SegmentId::LeftHand);
            let turn = glam::DQuat::from_rotation_z(-f64::to_radians(bent));
            let hand = figure.capsules[ProxyId::LeftHand.index()];
            let [a, b] = [hand.a, hand.b].map(|end| wrist + turn * (end - wrist));
            assert!((straight - wrist).normalize().x > 0.99, "it rests straight out");
            figure.cover("Body_00_SKIN", SegmentId::LeftHand, &Capsule { a, b, ..hand });
            let report = cooked(&figure, None).expect("cooks").report.expect("a report");
            let named = report.to_json().contains("\"hands_bent\": {\n    \"LeftHand\": ");
            let note = report.note().is_some_and(|note| note.contains("LeftHand rests"));
            assert_eq!((named, note), (told, told), "{bent}: {:?}\n{}", report.note(), report.to_json());
        }
    }

    /// The report names the parts of an arm whose palm is a guess, as an arm that rests pointing ahead has.
    #[test]
    fn a_guessed_palm_is_told() {
        for (arms_ahead, told) in [(0.0, false), (85.0, true)] {
            let figure = figure_of(Shape { arms_ahead, ..Shape::T_POSE });
            let cooked = cooked(&figure, None).expect("cooks");
            let report = cooked.report.expect("a report").to_json();
            let list = report.split_once("\"palms_guessed\": [").expect("the field").1.split(']').next();
            let list = list.expect("its end");
            let arms =
                ["LeftUpperArm", "RightUpperArm", "LeftForearm", "RightForearm", "LeftHand", "RightHand"];
            assert!(arms.iter().all(|arm| list.contains(arm) == told), "{arms_ahead}: {list}");
        }
    }

    fn text(data: &str) -> String {
        format!("(type: \"sapphire::assets::PhysiqueOverride\", version: 1, data: ({data}))")
    }

    fn document(data: &str) -> PhysiqueOverride {
        PhysiqueOverride::parse(&text(data)).unwrap_or_else(|error| panic!("{data}: {error:?}"))
    }

    #[test]
    fn a_document_changes_what_it_names() {
        let figure = figure();
        let plain = figure.make(&[]);
        let made = |data: &str| {
            let made = figure.try_make(&[], &document(data)).unwrap_or_else(|error| panic!("{error}"));
            made.physique.to_cooked().expect("still a profile");
            made
        };
        let (left, right) = (ProxyId::LeftThigh.index(), ProxyId::RightThigh.index());

        // One side stands for both, on the other side mirrored.
        let thigh = "a: (0.1, 0.8, 0.0), b: (0.1, 0.5, 0.0), radius_a: 0.08, radius_b: 0.06";
        let set = made(&format!("proxies: {{LeftThigh: ({thigh})}}"));
        assert!((set.capsules[left].a - DVec3::new(0.1, 0.8, 0.0)).length() < 1e-6);
        assert!((set.capsules[right].a - DVec3::new(-0.1, 0.8, 0.0)).length() < 1e-6);
        // The others are fitted around it, so they move a little.
        let moved = |id: ProxyId| {
            let (now, before) = (set.capsules[id.index()], plain.capsules[id.index()]);
            (now.a - before.a).length() + (now.b - before.b).length() + (now.radius_a - before.radius_a).abs()
        };
        assert!(ProxyId::ALL.iter().all(|&id| [left, right].contains(&id.index()) || moved(id) < 0.03));
        let one = made(&format!("asymmetric: true, proxies: {{LeftThigh: ({thigh})}}"));
        assert!((one.capsules[right].a - DVec3::new(-0.1, 0.8, 0.0)).length() > 1e-3);

        let at = |made: &Made, name: &str| made.places[AnchorId::named(name).expect("known").index()];
        let set = made("anchors: {\"palm_l\": (point: (0.7, 1.3, 0.1), radius: 0.04)}");
        assert!((at(&set, "palm_l").point - DVec3::new(0.7, 1.3, 0.1)).length() < 1e-6);
        assert!((at(&set, "palm_r").point - DVec3::new(-0.7, 1.3, 0.1)).length() < 1e-6);
        assert_eq!(at(&set, "palm_l").normal, at(&plain, "palm_l").normal, "what it leaves out stays");
        assert_eq!(set.physique.anchors[AnchorId::named("palm_r").expect("known").index()].radius, 0.04);

        let soft = |made: &Made, id| {
            made.physique.soft.iter().find(|region| region.proxy == id).map(|region| region.compression_m)
        };
        let set = made("soft: {Abdomen: 0.0, LeftForearm: 0.01}");
        assert!(soft(&plain, ProxyId::Abdomen).is_some() && soft(&set, ProxyId::Abdomen).is_none());
        assert_eq!(soft(&set, ProxyId::LeftForearm), Some(0.01));
        assert_eq!(soft(&set, ProxyId::RightForearm), Some(0.01));

        // One as thin as a body can be has nothing to give.
        let thin = "a: (0.2, 1.34, 0.0), b: (0.4, 1.34, 0.0), radius_a: 0.012, radius_b: 0.02";
        let set = made(&format!("proxies: {{LeftUpperArm: ({thin})}}"));
        assert!(soft(&plain, ProxyId::LeftUpperArm).is_some() && soft(&set, ProxyId::LeftUpperArm).is_none());

        let set = made("limits: {LeftShin: Hinge(range: (0.0, 90.0))}");
        let limit = |made: &Made, id: SegmentId| made.physique.segments[id.index()].limit;
        let JointLimit::Hinge { range, .. } = limit(&set, SegmentId::LeftShin) else { panic!("a hinge") };
        assert!((range[1] - 90.0_f32.to_radians()).abs() < 1e-6);
        let other = SegmentId::RightShin;
        assert_eq!(limit(&set, other), limit(&plain, other), "a limit is its own joint's");

        // An elbow's bend by itself leaves its turn the cook's, and a wrist takes a limit of its own kind.
        let rolls = |made: &Made| match limit(made, SegmentId::LeftForearm) {
            JointLimit::Hinge { range, turn, .. } => (range, turn),
            other => panic!("{other:?}"),
        };
        let bend = made("limits: {LeftForearm: Hinge(range: (0.0, 90.0))}");
        assert_eq!((rolls(&bend).0, rolls(&bend).1), ([0.0, 90.0_f32.to_radians()], rolls(&plain).1));
        let both = made("limits: {LeftForearm: Hinge(range: (0.0, 90.0), turn: (-90.0, 0.0))}");
        assert_eq!(rolls(&both).1, [-90.0_f32.to_radians(), 0.0]);
        let set = made("limits: {LeftHand: Wrist(swing: (0.0, 90.0, 0.0, 0.0), twist: (0.0, 90.0))}");
        let JointLimit::Wrist { swing, twist, .. } = limit(&set, SegmentId::LeftHand) else {
            panic!("a wrist")
        };
        let right_angle = 90.0_f32.to_radians();
        assert_eq!((swing, twist), ([0.0, right_angle, 0.0, 0.0], [0.0, right_angle]));
    }

    /// How far down each foot of `made` rests, in degrees, and its spring's stiffness.
    fn feet(made: &Made) -> [Option<(f64, f32)>; 2] {
        [SegmentId::LeftFoot, SegmentId::RightFoot].map(|id| {
            let foot = &made.physique.segments[id.index()];
            let rest = foot.rest?;
            // Against how it stands, where its toes point ahead: the skeleton's own rest.
            let [stands, rests] = [made.body.segment(id).frame.rotation, {
                let shin = made.body.segment(id.parent().expect("a shin")).frame.rotation;
                shin * glam::DQuat::from_array(rest.turn.map(f64::from))
            }];
            let toes = rests * stands.conjugate() * DVec3::Z;
            Some((libm::atan2(-toes.y, toes.z).to_degrees(), rest.stiffness))
        })
    }

    /// Both feet hang by 22.5° on a spring that lets none sag by over a tenth of a radian, and nothing else rests anywhere.
    /// A document sets either number, for both sides unless they differ.
    #[test]
    fn a_foot_comes_to_rest_with_its_toes_down() {
        let figure = figure();
        let made = |data: &str| {
            let made = figure.try_make(&[], &document(data)).unwrap_or_else(|error| panic!("{error}"));
            made.physique.to_cooked().expect("still a profile");
            made
        };
        let near = |foot: Option<(f64, f32)>, down: f64, stiffness: f64| {
            let foot = foot.expect("it rests");
            assert!((foot.0 - down).abs() < 0.01 && (f64::from(foot.1) - stiffness).abs() < 1e-3, "{foot:?}");
        };
        let plain = made("");
        let resting: Vec<_> =
            plain.physique.segments.iter().filter(|segment| segment.rest.is_some()).collect();
        assert_eq!(
            resting.iter().map(|segment| segment.id).collect::<Vec<_>>(),
            [SegmentId::LeftFoot, SegmentId::RightFoot]
        );
        let pull = |made: &Made, id: SegmentId| {
            let foot = made.body.segment(id);
            foot.mass * 9.81 * (foot.center - made.body.pivot(id)).length()
        };
        let own = pull(&plain, SegmentId::LeftFoot) * 10.0;
        feet(&plain).into_iter().for_each(|foot| near(foot, 22.5, own));

        feet(&made("masses: {LeftFoot: 3.0}")).into_iter().for_each(|foot| near(foot, 22.5, 3.0 * own));
        feet(&made("resting: {LeftFoot: (down: 10.0)}")).into_iter().for_each(|foot| near(foot, 10.0, own));
        feet(&made("resting: {RightFoot: (stiffness: 2.0)}"))
            .into_iter()
            .for_each(|foot| near(foot, 22.5, 2.0));
        assert_eq!(feet(&made("resting: {LeftFoot: (stiffness: 0.0)}")), [None; 2]);
        let [left, right] = feet(&made("asymmetric: true, resting: {LeftFoot: (down: -5.0)}"));
        near(left, -5.0, own);
        near(right, 22.5, own);
        // One that may not go so far rests at its limit.
        let stiff = "SwingTwist(swing: (-10.0, 8.0, -10.0, 10.0), twist: (-5.0, 5.0))";
        let [left, right] = feet(&made(&format!("limits: {{LeftFoot: {stiff}}}")));
        near(left, 8.0, own);
        near(right, 22.5, own);
    }

    #[test]
    fn a_document_that_a_body_cannot_have_is_refused_by_its_field() {
        let figure = figure();
        for (data, field) in [
            ("skin: (slots: [\"Cape\"])", "skin.slots[0]"),
            ("skin: (regions: [0, 9])", "skin.regions[1]"),
            ("skin: (within: {LeftThigh: 9.0})", "skin.within.LeftThigh"),
            // In centimetres.
            (
                "proxies: {LeftFoot: (a: (9.0, 7.0, 0.0), b: (0.09, 0.05, 0.1), radius_a: 0.04, radius_b: 0.03)}",
                "proxies.LeftFoot.a",
            ),
            (
                "proxies: {Head: (a: (0.0, 1.5, 0.0), b: (0.0, 160.0, 0.0), radius_a: 0.1, radius_b: 0.1)}",
                "proxies.Head.b",
            ),
            (
                "proxies: {Head: (a: (0.0, 1.5, 0.0), b: (0.0, 1.6, 0.0), radius_a: 0.1, radius_b: 10.0)}",
                "proxies.Head.radius_b",
            ),
            ("anchors: {\"palm_l\": (point: (74.0, 130.0, 0.0))}", "anchors.palm_l.point"),
            ("anchors: {\"palm_r\": (radius: 3.0)}", "anchors.palm_r.radius"),
            // Within the body's height, and thicker than any part of one.
            ("anchors: {\"palm_r\": (radius: 0.9)}", "anchors.palm_r.radius"),
            (
                "proxies: {Head: (a: (0.0, 1.5, 0.0), b: (0.0, 1.6, 0.0), radius_a: 0.9, radius_b: 0.1)}",
                "proxies.Head.radius_a",
            ),
            ("soft: {Abdomen: 0.5}", "soft.Abdomen"),
            (
                "limits: {LeftShin: SwingTwist(swing: (0.0, 1.0, 0.0, 1.0), twist: (0.0, 0.0))}",
                "limits.LeftShin",
            ),
            ("limits: {Head: Hinge(range: (0.0, 1.0))}", "limits.Head"),
            (
                "limits: {LeftHand: SwingTwist(swing: (0.0, 1.0, 0.0, 1.0), twist: (0.0, 0.0))}",
                "limits.LeftHand",
            ),
            ("limits: {Head: Wrist(swing: (0.0, 1.0, 0.0, 1.0), twist: (0.0, 0.0))}", "limits.Head"),
            // It rides the chest: this skeleton has no joint for it.
            (
                "limits: {LeftClavicle: SwingTwist(swing: (0.0, 1.0, 0.0, 1.0), twist: (0.0, 0.0))}",
                "limits.LeftClavicle",
            ),
            // The hand's middle of mass would be out in the air, whichever of the two is off and whichever side says it.
            ("masses: {LeftForearm: 3.0}", "masses.LeftForearm"),
            ("masses: {RightForearm: 3.0}", "masses.RightForearm"),
            ("asymmetric: true, masses: {RightForearm: 3.0}", "masses.RightForearm"),
            ("masses: {LeftHand: 0.1}", "masses.LeftHand"),
            ("masses: {LeftForearm: 1.0, RightHand: 0.05}", "masses.LeftForearm"),
            // The chest's, and one far off the segment it hangs from.
            ("masses: {LeftClavicle: 20.0}", "masses.LeftClavicle"),
            ("masses: {Head: 60.0}", "masses.Head"),
            // Past what a foot goes, or past what the document lets it.
            ("resting: {LeftFoot: (down: 60.0)}", "resting.LeftFoot.down"),
            ("resting: {RightFoot: (down: -60.0)}", "resting.RightFoot.down"),
            // Weaker than the foot's weight, which 0 for none isn't.
            ("resting: {LeftFoot: (stiffness: 0.1)}", "resting.LeftFoot.stiffness"),
        ] {
            match figure.try_make(&[], &document(data)).map(|_| ()) {
                Err(MakeError::Document(PhysiqueDocumentError::Invalid { field: named, .. })) => {
                    assert_eq!(named, field, "{data}");
                }
                other => panic!("{data}: {other:?}"),
            }
        }
        // A heavy arm whose hand weighs a quarter of its forearm, as a person's does.
        let heavy = figure.try_make(&[], &document("masses: {LeftForearm: 3.0, LeftHand: 0.75}"));
        assert_eq!(heavy.expect("a heavy arm").physique.segments[SegmentId::RightHand.index()].mass, 0.75);
        // A mascot's head, a third of its height.
        let third = figure.body.height() / 3.0;
        let head =
            format!("a: (0.0, 1.5, 0.0), b: (0.0, 1.6, 0.0), radius_a: {third:.3}, radius_b: {third:.3}");
        let set = figure.try_make(&[], &document(&format!("proxies: {{Head: ({head})}}")));
        assert!((set.expect("a big head").capsules[ProxyId::Head.index()].radius_a - third).abs() < 1e-3);
    }
}
