//! A cook's refusal, for a tool that ran the cook as a process to read (M6 T5): the source it refused, the field of
//! that source's document where the refusal knows one, and why. `cook --refusal <file>` writes one when a cook
//! fails and takes an old one away when a cook succeeds, so the file is there exactly when the last cook failed.
//!
//! The editor reads it after a cook it started from a save fails, and shows it by document and field. It's a
//! document like any (`sapphire::pipeline::CookRefusal`, version 2), written whole through a temporary and a rename,
//! so a reader never sees half of one. The editor can't link a tool, so it reads it by a type of its own under the
//! same name.
//!
//! **Every refusal of a zone's navigation (M6 T11):** a cook stops at its first refusal, but a zone's navigation
//! checks every spawner, checkpoint, seed and patrol point before it fails, and the record holds them all: the
//! first as ever, where it stands ([`Refusal::place`]), and the rest beside it ([`Refusal::further`]), each with its
//! field, message and place. So the editor marks each where it is, and a cook's printed error is still the first.

use std::error::Error;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use bevy_reflect::TypePath;
use sapphire_document::{Kind, problem};
use sapphire_reflect::{Decoder, VersionError, Versioned};
use serde::{Deserialize, Serialize};

use crate::cook::CookError;
use crate::zone::{UnplacedPoint, ZoneCookError};

/// Why a cook stopped.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TypePath)]
#[type_path = "sapphire::pipeline"]
#[type_name = "CookRefusal"]
#[serde(deny_unknown_fields)]
pub struct Refusal {
    /// The source the cook refused, as the cook named it (under its `--source`), if the refusal is one source's.
    pub source: Option<PathBuf>,
    /// The field of that source's document the refusal is about, as a property path (`base_color_map`,
    /// `regions[1].roughness`), where it names one.
    pub field: Option<String>,
    /// What went wrong, then each thing that caused it, a line each.
    pub message: String,
    /// Where in its zone what it refused stands, when that's a place: a spawner, checkpoint, seed or patrol point the
    /// navmesh doesn't hold (M6 T11).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub place: Option<[f32; 3]>,
    /// The cook's other refusals, after this one, each said as this one is (M6 T11): a zone's navigation names
    /// every point it refuses in one cook.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub further: Vec<Further>,
}

/// One of a cook's refusals after its first ([`Refusal::further`]).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Further {
    pub source: Option<PathBuf>,
    pub field: Option<String>,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub place: Option<[f32; 3]>,
}

impl Versioned for Refusal {
    /// 1: M6 T5. 2: M6 T11, `place` and `further`, which a version 1 record has none of.
    const VERSION: u32 = 2;

    fn upgrade<D: Decoder>(version: u32, data: D) -> Result<Self, VersionError<D::Error>> {
        match version {
            1 => data.decode::<Self>().map_err(VersionError::Decode),
            found => Err(VersionError::TooOld { found, oldest: 1 }),
        }
    }
}

impl Refusal {
    /// The refusal a cook's error amounts to: with every point a zone's navigation refused beside the first, each
    /// on its own field and place, under the cook's own line for the zone.
    #[must_use]
    pub fn of_cook(error: &CookError) -> Self {
        let source = source_of(error).map(Path::to_owned);
        let CookError::Zone { source: zone, .. } = error else {
            return Self {
                source,
                field: field_of(error),
                message: chain(error),
                place: None,
                further: Vec::new(),
            };
        };
        let ZoneCookError::Unplaced(unplaced) = &**zone else {
            return Self {
                source,
                field: field_of(error),
                message: chain(error),
                place: None,
                further: Vec::new(),
            };
        };
        let said = |point: &UnplacedPoint| format!("{error}\n{}", chain(&point.error));
        let (first, rest) = (unplaced.first(), unplaced.rest());
        let further = rest
            .iter()
            .map(|point| Further {
                source: source.clone(),
                field: Some(point.field.clone()),
                message: said(point),
                place: Some(point.position),
            })
            .collect();
        Self {
            source,
            field: Some(first.field.clone()),
            message: said(first),
            place: Some(first.position),
            further,
        }
    }

    /// A refusal that names no source: what went wrong after the assets cooked (the audit, the index, the packs).
    #[must_use]
    pub fn of_other(error: &(dyn Error + 'static)) -> Self {
        Self { source: None, field: None, message: chain(error), place: None, further: Vec::new() }
    }

    /// Every refusal it holds, the first first, each as a [`Further`] says it.
    pub fn all(&self) -> impl Iterator<Item = Further> + '_ {
        let first = Further {
            source: self.source.clone(),
            field: self.field.clone(),
            message: self.message.clone(),
            place: self.place,
        };
        std::iter::once(first).chain(self.further.iter().cloned())
    }

    /// Writes it to `path` whole, through a temporary beside it and a rename.
    pub fn write(&self, path: &Path) -> io::Result<()> {
        let text = sapphire_serialize::to_ron(self).map_err(io::Error::other)?;
        crate::meta::replace_file(path, text.as_bytes())
    }

    /// Takes away a refusal an earlier cook left at `path`, if there's one.
    pub fn clear(path: &Path) -> io::Result<()> {
        match fs::remove_file(path) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        }
    }
}

/// An error and what caused it, a line each.
pub fn chain(error: &(dyn Error + 'static)) -> String {
    let mut message = error.to_string();
    let mut cause = error.source();
    while let Some(error) = cause {
        message.push('\n');
        message.push_str(&error.to_string());
        cause = error.source();
    }
    message
}

/// The source a cook's error is about, if it's one source's.
fn source_of(error: &CookError) -> Option<&Path> {
    use CookError as E;
    match error {
        E::NonFiniteUv { path, .. }
        | E::UnsupportedSource { path, .. }
        | E::SourceChanged { path, .. }
        | E::StaleStage { path, .. }
        | E::Import { path, .. }
        | E::Fbx { path, .. }
        | E::AuthoredLevels { path, .. }
        | E::AuthoredLevelsUnsupported { path, .. }
        | E::Assembly { path, .. }
        | E::Vrm { path, .. }
        | E::Clip { path, .. }
        | E::InvalidRig { path, .. }
        | E::Skeleton { path, .. }
        | E::Texture { path, .. }
        | E::Map { path, .. }
        | E::Procedural { path, .. }
        | E::Invalid { path, .. }
        | E::Merge { path, .. }
        | E::Material { path, .. }
        | E::Foliage { path, .. }
        | E::ProbeGrid { path, .. }
        | E::Reflections { path, .. }
        | E::Shelter { path, .. }
        | E::Ambience { path, .. }
        | E::Colliders { path, .. }
        | E::Encounter { path, .. }
        | E::Enemy { path, .. }
        | E::EnemyReference { path, .. }
        | E::Playable { path, .. }
        | E::PlayableReference { path, .. }
        | E::PlayableLookBase { path, .. }
        | E::Variant { path, .. }
        | E::Ragdoll { path, .. }
        | E::Physique { path, .. }
        | E::TerrainLayers { path, .. }
        | E::HeldJointCut { path, .. }
        | E::Motion { path, .. }
        | E::Effects { path, .. }
        | E::EffectSheet { path, .. }
        | E::NotASheet { path, .. }
        | E::FoliageDocument { path, .. }
        | E::FoliageReference { path, .. }
        | E::Locale { path, .. }
        | E::Timeline { path, .. }
        | E::TimelineKey { path, .. }
        | E::Dialogue { path, .. }
        | E::Ui { path, .. }
        | E::Audio { path, .. }
        | E::NotASound { path, .. }
        | E::NotAStem { path, .. }
        | E::NotAStinger { path, .. }
        | E::NotALine { path, .. }
        | E::LineWithoutMouth { path, .. }
        | E::Zone { path, .. }
        | E::ZoneReference { path, .. }
        | E::ZoneLayer { layer: path, .. }
        | E::Font { path, .. }
        | E::NotAFont { path, .. }
        | E::MoveSet { path, .. }
        | E::Script { path, .. }
        | E::AnimGraph { path, .. }
        | E::NotAClip { path, .. }
        | E::MaterialSlot { path, .. }
        | E::NotAMaterial { path, .. }
        | E::Panicked { path, .. }
        | E::Read { path, .. }
        | E::Write { path, .. } => Some(path),
        E::Meta(_)
        | E::Localization(_)
        | E::Registry(_)
        | E::DialogueKey(_)
        | E::Screen(_)
        | E::OutputCollision { .. }
        | E::CaseCollision { .. }
        | E::Cache(_) => None,
    }
}

/// The field of the source's document a cook's error is about, where it knows one (M6 T6): a material's texture
/// binding or a reference to another asset by its error's own field, else the first error of the chain that names one by the documents' convention
/// (`` `placements[2].scale`: … ``, [`problem::named_field`]), else, if the source's own text doesn't read as its
/// kind, where its parser says it stopped ([`problem::locate`]). A RON position in the chain itself is never
/// read: it may be another document's, one the source names (an assembly's part, an effect library's sheet). So
/// a new refusal names its field by its message alone, as the zone's, the effect sheets' and the foliage's do;
/// one that doesn't is the whole document's.
fn field_of(error: &CookError) -> Option<String> {
    match error {
        CookError::Material { source, .. } if let Some(field) = source.field() => {
            return Some(field.to_owned());
        }
        CookError::Ragdoll { source, .. } if let Some(field) = source.field() => {
            return Some(field.to_owned());
        }
        CookError::Physique { source, .. } if let Some(field) = source.field() => {
            return Some(field.to_owned());
        }
        CookError::EnemyReference { field, .. } => {
            return Some((*field).to_owned());
        }
        CookError::PlayableReference { field, .. }
        | CookError::PlayableLookBase { field, .. }
        | CookError::FoliageReference { field, .. }
        | CookError::ZoneReference { field, .. } => {
            return Some(field.clone());
        }
        _ => {}
    }
    let mut cause: Option<&(dyn Error + 'static)> = Some(error);
    while let Some(error) = cause {
        if let Some(field) = problem::named_field(&error.to_string()) {
            return Some(field.to_owned());
        }
        cause = error.source();
    }
    let path = source_of(error)?;
    let text = fs::read_to_string(path).ok()?;
    let failure = Kind::of(path)?.read(&text).err()?;
    problem::locate(&failure, Some(&text)).field().map(ToOwned::to_owned)
}

#[cfg(test)]
mod tests {
    use sapphire_assets::AssetId;

    use super::*;
    use crate::material::MaterialCookError;

    fn fixture(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../sapphire_document/test_content/problems").join(name)
    }

    #[test]
    fn simultaneous_refusals_publish_one_complete_record() {
        let dir = crate::test_util::TempDir::new("refusals");
        let path = dir.path().join("editor.ron");
        let sibling = dir.path().join("editor.ron.tmp");
        fs::write(&sibling, "unrelated").unwrap();
        let records = ["one", "another"].map(|message| Refusal::of_other(&io::Error::other(message)));
        let start = std::sync::Barrier::new(2);
        std::thread::scope(|scope| {
            for record in &records {
                scope.spawn(|| {
                    start.wait();
                    record.write(&path).unwrap();
                });
            }
        });
        let read: Refusal = sapphire_serialize::from_ron(&fs::read_to_string(path).unwrap()).unwrap();
        assert!(records.contains(&read));
        assert_eq!(fs::read_to_string(sibling).unwrap(), "unrelated");
    }

    /// The errors that carry their field as data name it; a cause that leads with a path names that; with
    /// neither, a source whose own text doesn't read is on the field its parser stopped at.
    #[test]
    fn a_refusal_names_its_field_by_its_data_its_chain_or_its_own_parse() {
        let id = AssetId::from_bytes([3; 16]);
        let path = PathBuf::from("content/zones/a.zone.ron");
        let zone = CookError::ZoneReference {
            path: path.clone(),
            field: "kinds[1].prefab".into(),
            what: "a prefab",
            id,
        };
        assert_eq!(Refusal::of_cook(&zone).field.as_deref(), Some("kinds[1].prefab"));
        let foliage = CookError::FoliageReference { path: path.clone(), field: "rules[0].model".into(), id };
        assert_eq!(Refusal::of_cook(&foliage).field.as_deref(), Some("rules[0].model"));
        let enemy = CookError::EnemyReference { path: path.clone(), field: "moves", what: "a move set", id };
        assert_eq!(Refusal::of_cook(&enemy).field.as_deref(), Some("moves"));
        let playable = CookError::PlayableReference {
            path: path.clone(),
            field: "brain".to_owned(),
            what: "a brain",
            id,
        };
        assert_eq!(Refusal::of_cook(&playable).field.as_deref(), Some("brain"));

        let chain = CookError::Read {
            path: path.clone(),
            source: io::Error::other("`placements[0].scale`: is zero"),
        };
        assert_eq!(Refusal::of_cook(&chain).field.as_deref(), Some("placements[0].scale"));

        // M6 T16a: a subtitle no table holds is its timeline's, on its field.
        let timeline = PathBuf::from("content/zones/a/gate.timeline.ron");
        let missing = crate::timeline::MissingString {
            field: "subtitles[1].key".into(),
            key: "unwritten".into(),
            locale: "en".into(),
        };
        let subtitle = CookError::TimelineKey { path: timeline.clone(), source: Box::new(missing) };
        let refusal = Refusal::of_cook(&subtitle);
        assert_eq!(
            (refusal.source.as_deref(), refusal.field.as_deref()),
            (Some(&*timeline), Some("subtitles[1].key"))
        );

        let broken = fixture("unknown_field.zone.ron");
        let own = CookError::Read { path: broken, source: io::Error::other("it stopped") };
        assert_eq!(Refusal::of_cook(&own).field.as_deref(), Some("placements[0].colour"), "its own parse");
    }

    /// A RON position in a refusal of a source that reads is another document's (one it names, whose text
    /// failed), so it lands on no field of the source's.
    #[test]
    fn a_nested_documents_position_is_not_the_sources() {
        let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../content/zones/square/square.zone.ron");
        let source = source.canonicalize().expect("a shipped zone");
        let nested = CookError::Read {
            path: source,
            source: io::Error::other("its prefab doesn't read: 7:12: expected a float"),
        };
        let refusal = Refusal::of_cook(&nested);
        assert_eq!(refusal.field, None, "{}", refusal.message);
    }

    #[test]
    fn a_material_refusal_names_its_source_and_field_and_reads_back() {
        let id = AssetId::from_bytes([7; 16]);
        let error = CookError::Material {
            path: PathBuf::from("content/samples/broken.material.ron"),
            source: Box::new(MaterialCookError::MissingTexture {
                slot: "base_color",
                field: "base_color_map",
                id,
            }),
        };
        let refusal = Refusal::of_cook(&error);
        assert_eq!(refusal.source.as_deref(), Some(Path::new("content/samples/broken.material.ron")));
        assert_eq!(refusal.field.as_deref(), Some("base_color_map"));
        let lines: Vec<&str> = refusal.message.lines().collect();
        assert_eq!(lines.len(), 2, "the error, then its cause: {}", refusal.message);
        assert!(lines[1].contains("texture slot `base_color`"), "{}", refusal.message);

        let dir = std::env::temp_dir().join(format!("sapphire_pipeline_refusal_{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("editor.refusal.ron");
        refusal.write(&file).unwrap();
        let text = fs::read_to_string(&file).unwrap();
        assert!(text.contains("sapphire::pipeline::CookRefusal"), "{text}");
        let read: Refusal = sapphire_serialize::from_ron(&text).unwrap();
        assert_eq!(read, refusal);
        Refusal::clear(&file).unwrap();
        assert!(!file.exists());
        Refusal::clear(&file).expect("nothing to take away is no error");
        fs::remove_dir_all(dir).unwrap();
    }

    /// A version 1 record (M6 T5's) reads as a refusal with no place and nothing further; a record with places and
    /// further refusals reads back as it was written (M6 T11).
    #[test]
    fn a_first_version_refusal_reads_and_a_second_keeps_its_further_refusals() {
        let old = r#"(type: "sapphire::pipeline::CookRefusal", version: 1, data: (source: None, field: Some("spawners[0]"), message: "off"))"#;
        let read: Refusal = sapphire_serialize::from_ron(old).expect("version 1 reads");
        assert_eq!((read.field.as_deref(), read.place, read.further.len()), (Some("spawners[0]"), None, 0));

        let further = Further {
            source: Some(PathBuf::from("a.zone.ron")),
            field: Some("splines[0].points[1]".to_owned()),
            message: "far".to_owned(),
            place: Some([1.0, 2.0, 3.0]),
        };
        let refusal = Refusal { place: Some([4.0, 5.0, 6.0]), further: vec![further.clone()], ..read };
        let text = sapphire_serialize::to_ron(&refusal).expect("writes");
        assert!(text.contains("version: 2"), "{text}");
        let back: Refusal = sapphire_serialize::from_ron(&text).expect("reads");
        assert_eq!(back, refusal);
        let all: Vec<Option<String>> = back.all().map(|each| each.field).collect();
        assert_eq!(all, [Some("spawners[0]".to_owned()), further.field]);
    }
}
