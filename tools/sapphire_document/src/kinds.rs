//! The documents an editor knows by kind: how each reads, and what rules it has beyond reading.
//!
//! There are two kinds of "no" here, and a change record meets them differently. A parse that fails refuses
//! the edit, because a file that won't read is no document: [`EffectLibrary`] checks everything as it
//! reads, so all its rules are of this kind. [`Schema::check`] only reports, because a person is allowed to
//! drag a window somewhere wrong on the way to somewhere right, and `MoveSetDocument::check` is the
//! timeline's red marks.
//!
//! A kind is known by its file's name, but for materials: every family is a `.material.ron`, and its envelope
//! says which, so [`Kind::of`] reads that much of the file. The families with a kind here are the anime
//! character's and the environment's; foliage, sky and fog card materials open as no kind yet.
//!
//! Some kinds' rules need more than the document, and so are a cook's, not a schema's: an assembly's
//! pieces and shapes (the pipeline's geometry), a dialogue's flags (the game's registry), a ramp's images.

use std::path::Path;
use std::sync::Arc;

use bevy_reflect::{FromReflect, GetTypeRegistration, Reflect, TypePath, TypeRegistry, Typed};
use sapphire_assets::AssetId;
use sapphire_assets::cue::Cue;
use sapphire_assets::cue_table::CueTable;
use sapphire_assets::graph::v2::AnimGraph;
use sapphire_assets::material::{
    AnimeCharacterMaterial, EnvironmentMaterial, MaterialDocument, WaterMaterial,
};
use sapphire_assets::ramp::RampMap;
use sapphire_assets::ui::UiDocument;
use sapphire_colliders::ColliderDocument;
use sapphire_dialogue::DialogueDocument;
use sapphire_moves::MoveSetDocument;
use sapphire_reflect::{Versioned, stable_name};
use sapphire_scenario::{DocumentError, ScenarioDocument};
use sapphire_timeline::TimelineDocument;
use sapphire_tod::TodTimeline;
use sapphire_tod::light_rig::LightRigLibrary;
use sapphire_tod::weather::WeatherDocument;
use sapphire_vfx::EffectLibrary;
use sapphire_zone::encounter::EncounterDocument;
use sapphire_zone::foliage::{StrokeTile, edit as foliage_edit};
use sapphire_zone::prefab::Assembly;
use sapphire_zone::probe_grid::{PerCook, ShOrder};
use sapphire_zone::terrain::TileFile;
use sapphire_zone::terrain::tile as terrain_tile;
use sapphire_zone::{FoliageDocument, ProbeGridDocument, TerrainDocument, ZoneDocument, ZoneLayer};

use crate::binary::BinaryKind;
use crate::journal::JournalEntry;
use crate::merge::{Merged, by_path};
use crate::set::{DocumentSet, Noticed, SetError};

/// What a value is held to past serde's read of it ([`Schema::in_place`]): its refusal, in its parse's words.
pub type Rules<T> = fn(&T) -> Result<(), String>;

/// How a type of document reads, and what's wrong with one that does.
pub struct Schema<T> {
    pub parse: fn(&str) -> Result<T, String>,
    pub check: fn(&T) -> Vec<String>,
    /// What `parse` holds a value to past serde's read of it, when that's all it is (M6 T12d): `Some` says that
    /// `parse` is a serde read of the text (a document's through its envelope, [`sapphire_serialize::from_ron`]) and
    /// then this,
    /// so a set of one number the text spans as one literal is made in place, the new value held to this rather
    /// than the whole text read again ([`crate::Document::set_literal`]). `None`: every set reads the whole text.
    pub in_place: Option<Rules<T>>,
    /// The importer a cook gives a new file of this kind, as its sidecar writes it. `None` for a document no
    /// cook reads: see [`crate::identity`].
    pub importer: Option<&'static str>,
}

impl<T> Clone for Schema<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> Copy for Schema<T> {}

fn no_rules<T>(_: &T) -> Vec<String> {
    Vec::new()
}

/// [`Schema::in_place`] for a parse that is serde's read alone: nothing past it.
pub fn serde_alone<T>(_: &T) -> Result<(), String> {
    Ok(())
}

/// Whether an envelope was decoded directly. An upgrade can ignore a field that
/// happens to spell the current default, so a matching number alone proves too little.
/// Unknown envelopes take the whole-read path.
pub(crate) fn direct_read<T: 'static>(version: Option<u32>) -> bool {
    use std::any::TypeId;
    fn current<T: 'static, D: Versioned + 'static>(version: Option<u32>) -> bool {
        TypeId::of::<T>() == TypeId::of::<D>() && version == Some(D::VERSION)
    }
    current::<T, ZoneDocument>(version)
        || current::<T, ZoneLayer>(version)
        || current::<T, Assembly>(version)
        || current::<T, TerrainDocument>(version)
        || current::<T, FoliageDocument>(version)
        || current::<T, ProbeGridDocument>(version)
        || current::<T, AnimeCharacterMaterial>(version)
        || current::<T, EnvironmentMaterial>(version)
        || current::<T, WaterMaterial>(version)
        || current::<T, RampMap>(version)
        || current::<T, AnimGraph>(version)
        || current::<T, Cue>(version)
        || current::<T, TimelineDocument>(version)
        || current::<T, UiDocument>(version)
        || current::<T, EncounterDocument>(version)
        || current::<T, DialogueDocument>(version)
        || current::<T, ScenarioDocument>(version)
}

/// A registry that holds `T` and all it's made of.
#[must_use]
pub fn registry_of<T: GetTypeRegistration>() -> TypeRegistry {
    let mut registry = TypeRegistry::new();
    registry.register::<T>();
    registry
}

/// A `.moves.ron`.
#[must_use]
pub fn moves() -> Schema<MoveSetDocument> {
    Schema {
        parse: |text| MoveSetDocument::parse(text).map_err(|error| error.to_string()),
        check: |document| document.check().iter().map(|issue| move_issue(document, issue)).collect(),
        in_place: None,
        importer: Some("MoveSet(())"),
    }
}

/// A move set's issue as the documents' convention names a field (M6 T6): the track it's on, a field of its move
/// (`moves[2].hitboxes`) or of the set (`intents`), where that's a field of the document; a track that names no
/// field (`phases`, three of them) leaves the issue on the document.
fn move_issue(document: &MoveSetDocument, issue: &sapphire_moves::Issue) -> String {
    // A set's own section (`neutral`, `intents`) already leads its message in the convention; a move's track
    // leads with the move's place in `moves`, where the document has that field.
    let Some(name) = &issue.in_move else { return issue.to_string() };
    let field = document
        .moves
        .iter()
        .position(|mv| mv.name == *name)
        .map(|at| format!("moves[{at}].{}", issue.track));
    let field = field.filter(|field| {
        field.parse::<crate::PropertyPath>().is_ok_and(|path| crate::walk::named(document, &path).is_ok())
    });
    match field {
        Some(field) => format!("`{field}`: {issue}"),
        None => issue.to_string(),
    }
}

/// An `.animgraph.ron`.
#[must_use]
pub fn graph() -> Schema<AnimGraph> {
    Schema {
        parse: read_document,
        check: |document| document.check().iter().map(ToString::to_string).collect(),
        in_place: Some(serde_alone),
        importer: Some("AnimGraph(())"),
    }
}

/// A `.cue.ron`.
#[must_use]
pub fn cue() -> Schema<Cue> {
    Schema {
        parse: read_document,
        check: |document| document.check().err().map(|error| error.to_string()).into_iter().collect(),
        in_place: Some(serde_alone),
        importer: Some("Cue(())"),
    }
}

/// A `.timeline.ron`.
#[must_use]
pub fn timeline() -> Schema<TimelineDocument> {
    Schema {
        parse: read_document,
        check: |document| document.check().err().map(|error| error.to_string()).into_iter().collect(),
        in_place: Some(serde_alone),
        importer: Some("Timeline(())"),
    }
}

/// A `.foliage.ron` (M6 G1a): a zone's plants' kinds and the rules that place them. Whether a kind's mesh is a
/// static mesh is a cook's to check.
#[must_use]
pub fn foliage() -> Schema<FoliageDocument> {
    Schema {
        parse: read_document,
        check: |document| document.check().err().map(|error| error.to_string()).into_iter().collect(),
        in_place: Some(serde_alone),
        importer: Some("Foliage(())"),
    }
}

/// A `.terrain.ron` (M6 W12a): a zone's heights by tile, its range and its layer table. Its checks are its parse's
/// but one: a cell with no tile yet is an issue, not a refusal (M6 W14), so a terrain whose tiles are still to write
/// opens for the editor's tile writer to name them in (`TerrainDocument::check_entries`); a cook refuses it. Whether
/// its tiles and table are the tree's, and its tiles' sizes against a zone's grid, are a cook's to check.
#[must_use]
pub fn terrain() -> Schema<TerrainDocument> {
    Schema {
        parse: |text| {
            let document: TerrainDocument =
                sapphire_serialize::from_ron(text).map_err(|error| error.to_string())?;
            document.check_entries().map_err(|error| error.to_string())?;
            Ok(document)
        },
        check: |document| {
            (document.cells_without_tiles().into_iter())
                .map(|cell| {
                    format!(
                        "cell ({}, {}) has no tile yet: the editor's tile writer (`TerrainTiles`) writes one",
                        cell.x, cell.z
                    )
                })
                .collect()
        },
        in_place: Some(|document| document.check_entries().map_err(|error| error.to_string())),
        importer: Some("Terrain(())"),
    }
}

/// A `.zone.ron`. Its checks are its parse's: a zone reads only if it's right.
#[must_use]
pub fn zone() -> Schema<ZoneDocument> {
    Schema {
        parse: |text| ZoneDocument::from_ron(text).map_err(|error| error.to_string()),
        check: no_rules,
        in_place: Some(|zone| zone.check().map_err(|error| error.to_string())),
        importer: Some(ZONE_IMPORTER),
    }
}

/// A zone's `.zonelayer.ron` (M6 T8b): more of its placements, instances and lights. Its checks are its parse's: its
/// entries as a zone checks its own. Whether its IDs are unique across its zone, and the colliders it names the zone's,
/// are its zone's cook's to say. No cook reads it as an asset, so its sidecar names no importer.
#[must_use]
pub fn zone_layer() -> Schema<ZoneLayer> {
    Schema {
        parse: |text| ZoneLayer::from_ron(text).map_err(|error| error.to_string()),
        check: no_rules,
        in_place: Some(|layer| layer.check().map_err(|error| error.to_string())),
        importer: None,
    }
}

/// The importer a cook writes in a new zone's sidecar: a zone cooks meshes, so it has their settings, laid out at
/// the depth the sidecar puts them. `tools/sapphire_pipeline/tests/document_sidecars.rs` holds it to the cooker's.
const ZONE_IMPORTER: &str = "Zone((
            outline: (
                weld_tolerance: 0.0001,
            ),
            lods: (
                levels: [],
                mobile_skip: 0,
            ),
            position_format: Float32,
        ))";

/// An effects library: a game's `<name>.effects.ron`, which cooks to `.seffects` (M6 N1), or the compiled-in
/// `default_effects.ron`, whose sidecar names no importer, so no cook reads it. Which files are libraries is
/// the effects crate's rule ([`sapphire_vfx::is_library_file`]), which the cook reads too.
#[must_use]
pub fn effects() -> Schema<EffectLibrary> {
    Schema {
        parse: |text| EffectLibrary::from_ron(text).map_err(|error| error.to_string()),
        check: no_rules,
        in_place: None,
        importer: Some("Effects(())"),
    }
}

/// A screen, `.ui.ron`. What its paths read is its model's to say, and a cook's to check, so here only
/// its own rules run.
#[must_use]
pub fn ui() -> Schema<UiDocument> {
    Schema {
        parse: read_document,
        check: |document| document.issues().iter().map(ToString::to_string).collect(),
        in_place: Some(serde_alone),
        importer: Some("Ui(())"),
    }
}

/// An anime character's `.material.ron`.
#[must_use]
pub fn material() -> Schema<AnimeCharacterMaterial> {
    Schema {
        parse: read_document,
        check: material_rules,
        in_place: Some(serde_alone),
        importer: Some(MATERIAL_IMPORTER),
    }
}

/// An environment's `.material.ron`.
#[must_use]
pub fn environment_material() -> Schema<EnvironmentMaterial> {
    Schema {
        parse: read_document,
        check: material_rules,
        in_place: Some(serde_alone),
        importer: Some(MATERIAL_IMPORTER),
    }
}

/// A body of water's `.material.ron` (M6 H7): its rules are the family's own, its waves' among them, which the one
/// wave model checks (`sapphire_look::water::WaveSet::new`), so a wave past its bound is the document's problem.
#[must_use]
pub fn water_material() -> Schema<WaterMaterial> {
    Schema {
        parse: read_document,
        check: material_rules,
        in_place: Some(serde_alone),
        importer: Some(MATERIAL_IMPORTER),
    }
}

const MATERIAL_IMPORTER: &str = "Material(())";

fn material_rules<T: MaterialDocument>(document: &T) -> Vec<String> {
    document.validate().err().map(|error| error.to_string()).into_iter().collect()
}

/// A `.ramp.ron`. Its images are a cook's to read, so a row past an image's end is a cook's to find.
#[must_use]
pub fn ramp() -> Schema<RampMap> {
    Schema {
        parse: read_document,
        check: |document| document.validate().err().map(|error| error.to_string()).into_iter().collect(),
        in_place: Some(serde_alone),
        importer: Some(RAMP_IMPORTER),
    }
}

/// The importer a cook writes in a new ramp's sidecar, at the depth the sidecar puts it.
const RAMP_IMPORTER: &str = "CharacterMap(Ramp((
            width: 256,
            row_height: 4,
            mips: false,
        )))";

/// An `.assembly.ron`, a zone's prefab. What it places is checked by a cook, which has its kits and the
/// shapes' geometry.
#[must_use]
pub fn assembly() -> Schema<Assembly> {
    Schema {
        parse: read_document,
        check: no_rules,
        in_place: Some(serde_alone),
        importer: Some(ASSEMBLY_IMPORTER),
    }
}

/// The importer a cook writes in a new assembly's sidecar: an assembly cooks a mesh, so it has a mesh's
/// settings, laid out at the depth the sidecar puts them.
const ASSEMBLY_IMPORTER: &str = "Assembly((
            outline: (
                weld_tolerance: 0.0001,
            ),
            lods: (
                levels: [
                    (
                        triangle_ratio: 0.5,
                        max_error: 0.002,
                    ),
                    (
                        triangle_ratio: 0.25,
                        max_error: 0.01,
                    ),
                    (
                        triangle_ratio: 0.125,
                        max_error: 0.03,
                    ),
                ],
                mobile_skip: 1,
            ),
            position_format: Unorm16,
            materials: {},
        ))";

/// An `.encounter.ron`. Its spawners and trigger are its zone's to check.
#[must_use]
pub fn encounter() -> Schema<EncounterDocument> {
    Schema {
        parse: read_document,
        check: |document| document.check().err().map(|error| error.to_string()).into_iter().collect(),
        in_place: Some(serde_alone),
        importer: Some("Encounter(())"),
    }
}

/// A `.dialogue.ron`. Its rules need the game's flags, so they're a cook's.
#[must_use]
pub fn dialogue() -> Schema<DialogueDocument> {
    Schema {
        parse: read_document,
        check: no_rules,
        in_place: Some(serde_alone),
        importer: Some("Dialogue(())"),
    }
}

/// A day of time of day's keys, such as `lookdev_day.ron`. It's checked as it reads, and no cook reads it
/// alone: the zone that names it, or the build that compiles it in, does.
#[must_use]
pub fn day() -> Schema<TodTimeline> {
    Schema {
        parse: |text| TodTimeline::from_ron(text).map_err(|error| error.to_string()),
        check: no_rules,
        in_place: None,
        importer: None,
    }
}

/// A library of character light rigs, such as `lookdev_light_rigs.ron`. It's checked as it reads, and no
/// cook reads it alone.
#[must_use]
pub fn light_rigs() -> Schema<LightRigLibrary> {
    Schema {
        parse: |text| LightRigLibrary::from_ron(text).map_err(|error| error.to_string()),
        check: no_rules,
        in_place: None,
        importer: None,
    }
}

/// A library of weather states, `.weather.ron` (M6 Y8), such as `content/weather/presets.weather.ron`. It's checked
/// as it reads, each refusal naming its field (`states[2].precipitation.density`), and no cook reads it alone: the
/// zone whose weather plan names it does.
#[must_use]
pub fn weather() -> Schema<WeatherDocument> {
    Schema {
        parse: |text| WeatherDocument::from_ron(text).map_err(|error| error.to_string()),
        check: no_rules,
        in_place: None,
        importer: None,
    }
}

/// The cue table a fight's cues fire through (`default_cues.ron`, M6 T19). It's checked as it reads; whether the
/// effects, presets and shakes it names are there is the game's to say when it takes one, and no cook reads it.
#[must_use]
pub fn cue_table() -> Schema<CueTable> {
    Schema {
        parse: |text| CueTable::from_ron(text).map_err(|error| error.to_string()),
        check: no_rules,
        in_place: None,
        importer: None,
    }
}

/// A zone's `.colliders.ron`. Its rules are its cook's, which a check runs whole: what it refuses is shown, by
/// the collider it names. What a placement draws is held to the colliders it names by the zone's cook (M4 X1).
#[must_use]
pub fn colliders() -> Schema<ColliderDocument> {
    Schema {
        parse: |text| ColliderDocument::from_ron(text).map_err(|error| error.to_string()),
        check: |document| document.cook().err().map(|error| error.to_string()).into_iter().collect(),
        in_place: None,
        importer: Some("Colliders(())"),
    }
}

/// A scenario, `content/scenarios/<name>.scenario.ron` (M6 T21): the starting world a replay runs from, its zone, its
/// colliders, its encounters, its moves and its cast, each a document by its path from the repository's root. Its
/// rules are those it reads with no other document; the game's build reads it whole, compiled in, and no cook
/// reads it, so its sidecar names no importer.
#[must_use]
pub fn scenario() -> Schema<ScenarioDocument> {
    Schema {
        parse: read_document,
        check: |document| {
            document.check().err().map(|error: DocumentError| error.to_string()).into_iter().collect()
        },
        in_place: Some(serde_alone),
        importer: None,
    }
}

/// A zone's `.probes.ron` (M6 T21b): the box its ambient probes fill, how each cook bakes them and the meshes they
/// see. Its rules are its bake's (a box with room in it, a spacing, enough rays), and whether its meshes are the
/// tree's is a cook's to check.
#[must_use]
pub fn probe_grid() -> Schema<ProbeGridDocument> {
    Schema {
        parse: read_document,
        check: no_rules,
        in_place: Some(serde_alone),
        importer: Some("ProbeGrid(())"),
    }
}

/// The kinds of document there are, which a browser lists and a file's name says. A script names one by its
/// variant (`New(kind: Zone, path: …)`, M6 T21).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize)]
pub enum Kind {
    Moves,
    Graph,
    Cue,
    Effects,
    Timeline,
    Ui,
    Zone,
    ZoneLayer,
    Material,
    EnvironmentMaterial,
    WaterMaterial,
    Ramp,
    Assembly,
    Encounter,
    Dialogue,
    Day,
    LightRigs,
    Colliders,
    Foliage,
    CueTable,
    Terrain,
    Weather,
    Scenario,
    ProbeGrid,
}

/// A tile of foliage strokes (`.foliagetile`, M6 G7): a byte a kind for each 2 m square of a zone's cell, which
/// `sapphire_zone::foliage::edit` reads and paints. Its header, the cell and the size, is never written; its slots'
/// kinds and their bytes are.
pub const FOLIAGE_TILE: BinaryKind = BinaryKind {
    name: "foliage tile",
    suffix: foliage_edit::TILE_SUFFIX,
    layout: &FoliageTileLayout,
    importer: Some("FoliageTile(())"),
};

/// [`FOLIAGE_TILE`]'s layout: what `sapphire_zone`'s reader checks.
struct FoliageTileLayout;

impl crate::binary::Layout for FoliageTileLayout {
    fn check(&self, bytes: &[u8]) -> Result<(), String> {
        StrokeTile::read(bytes).map(|_| ())
    }

    fn writable(&self, bytes: &[u8]) -> std::ops::Range<usize> {
        foliage_edit::HEADER..bytes.len()
    }
}

/// A terrain's tile (`.tile`, M6 W12a, its edits M6 W14): a cell's heights, control map, tint and cover, which
/// `sapphire_zone::terrain::edit` writes. Its header, the format and the side, is never written; a write keeps each
/// control word's spare bits clear and a square's bits off the last row and column, and a tint's spare byte at 255
/// (`sapphire_zone::terrain::tile::check_write`).
pub const TERRAIN_TILE: BinaryKind = BinaryKind {
    name: "terrain tile",
    suffix: terrain_tile::TILE_SUFFIX,
    layout: &TerrainTileLayout,
    importer: Some("TerrainTile(())"),
};

/// [`TERRAIN_TILE`]'s layout: what `sapphire_zone`'s reader checks.
struct TerrainTileLayout;

impl crate::binary::Layout for TerrainTileLayout {
    fn check(&self, bytes: &[u8]) -> Result<(), String> {
        TileFile::read(bytes).map(|_| ()).map_err(|error| error.to_string())
    }

    fn writable(&self, bytes: &[u8]) -> std::ops::Range<usize> {
        terrain_tile::HEADER_LEN..bytes.len()
    }

    fn check_write(&self, bytes: &[u8], at: usize, new: &[u8]) -> Result<(), String> {
        terrain_tile::check_write(bytes, at, new).map_err(|error| error.to_string())
    }
}

/// The binary kinds (M6 T13a), each a suffix, its layout and its importer ([`BinaryKind`]): foliage's tiles of
/// strokes (G7) and terrain's tiles (W14); the lib's own tests register a test tile.
#[cfg(not(test))]
const BINARY: &[BinaryKind] = &[FOLIAGE_TILE, TERRAIN_TILE];
#[cfg(test)]
const BINARY: &[BinaryKind] = &[crate::binary::test_kind::KIND, FOLIAGE_TILE, TERRAIN_TILE];

/// The binary kinds registered: what [`BinaryKind::of`] looks a file's name up in.
#[must_use]
pub const fn binary() -> &'static [BinaryKind] {
    BINARY
}

/// What every material family's file name ends with.
const MATERIAL_SUFFIX: &str = ".material.ron";

impl Kind {
    pub const ALL: [Self; 24] = [
        Self::Moves,
        Self::Graph,
        Self::Cue,
        Self::Effects,
        Self::Timeline,
        Self::Ui,
        Self::Zone,
        Self::ZoneLayer,
        Self::Material,
        Self::EnvironmentMaterial,
        Self::WaterMaterial,
        Self::Ramp,
        Self::Assembly,
        Self::Encounter,
        Self::Dialogue,
        Self::Day,
        Self::LightRigs,
        Self::Colliders,
        Self::Foliage,
        Self::CueTable,
        Self::Terrain,
        Self::Weather,
        Self::Scenario,
        Self::ProbeGrid,
    ];

    /// What a file is, if it's a document this crate knows: by its name, and for a material by the family its
    /// envelope names, which this reads from the file ([`Self::of_material`]); a material that can't be read
    /// is no kind. An effects library is one by the effects crate's rule ([`sapphire_vfx::is_library_file`]: a
    /// `.effects.ron`, or the compiled-in `default_effects.ron`), the one the cook reads. A day, a library of light
    /// rigs and a cue table have no suffix of their own beyond their names, as `lookdev_day.ron`,
    /// `lookdev_light_rigs.ron` and `default_cues.ron` show.
    #[must_use]
    pub fn of(path: &Path) -> Option<Self> {
        Self::of_text(path, || std::fs::read_to_string(path).ok())
    }

    /// [`Self::of`], with a material's text from `text` rather than its file: an open document's, say, which
    /// reads nothing. `text` is called only for a material. A name is matched as the cook matches it, kind by kind
    /// ([`Self::names`]): `Hit.CUE.RON` is a cue, and `Menu.UI.RON` is no screen.
    pub fn of_text(path: &Path, text: impl FnOnce() -> Option<String>) -> Option<Self> {
        let name = path.file_name()?.to_str()?;
        if name.to_ascii_lowercase().ends_with(MATERIAL_SUFFIX) {
            return Self::of_material(&text()?);
        }
        if sapphire_vfx::is_library_file(name) {
            return Some(Self::Effects);
        }
        Self::ALL.into_iter().find(|kind| kind.names(name))
    }

    /// Whether a file named `name` is of this kind by its name, as the cook's rule for the kind has it: in any
    /// case but for a screen (the pipeline's `ui::is_source` matches `.ui.ron` exactly), and for a ramp or an
    /// assembly only with a stem before the suffix. A material is known by its envelope and an effects library by
    /// the effects crate's rule, so this names neither.
    #[must_use]
    pub fn names(self, name: &str) -> bool {
        self.stem_of(name).is_some()
    }

    /// The file name at `path` without this kind's suffix, if the name is of this kind ([`Self::names`]): `Town`
    /// of `Town.ZONE.RON`, as the cook names the zone's pack. The editor strips a suffix only by this.
    #[must_use]
    pub fn stem(self, path: &Path) -> Option<&str> {
        self.stem_of(path.file_name()?.to_str()?)
    }

    fn stem_of(self, name: &str) -> Option<&str> {
        let suffix = self.suffix()?;
        let at = name.len().checked_sub(suffix.len())?;
        let tail = name.get(at..)?;
        let matches = if self == Self::Ui { tail == suffix } else { tail.eq_ignore_ascii_case(suffix) };
        let stemmed = at > 0 || !matches!(self, Self::Ramp | Self::Assembly);
        (matches && stemmed).then(|| &name[..at])
    }

    /// Why [`Self::of_text`] gives no kind for this file, for a refusal to say: a material of a family with no kind
    /// here, a material whose envelope doesn't read, or a name no kind ends with.
    pub fn why_none(path: &Path, text: impl FnOnce() -> Result<String, String>) -> String {
        let named = path.file_name().and_then(|name| name.to_str()).unwrap_or_default();
        if !named.to_ascii_lowercase().ends_with(MATERIAL_SUFFIX) {
            return format!("{}: no kind of document this editor edits has a name like it", path.display());
        }
        match text().and_then(|text| {
            sapphire_serialize::document::type_name(&text).map_err(|error| error.to_string())
        }) {
            Ok(family) => {
                format!(
                    "{}: a material of `{family}`, which is no kind of document this editor edits",
                    path.display()
                )
            }
            Err(why) => format!(
                "{}: a material whose envelope doesn't read, so no kind of document this editor edits: {why}",
                path.display()
            ),
        }
    }

    /// The kind of a material document's text, by the family its envelope names: `None` for a family with
    /// no kind here.
    #[must_use]
    pub fn of_material(text: &str) -> Option<Self> {
        let family = sapphire_serialize::document::type_name(text).ok()?;
        [
            (Self::Material, stable_name::<AnimeCharacterMaterial>()),
            (Self::EnvironmentMaterial, stable_name::<EnvironmentMaterial>()),
            (Self::WaterMaterial, stable_name::<WaterMaterial>()),
        ]
        .into_iter()
        .find_map(|(kind, name)| (family == name).then_some(kind))
    }

    /// What its files' names end with: `None` for the materials, whose envelope says which they are, and for
    /// effects libraries, whose rule is the effects crate's.
    const fn suffix(self) -> Option<&'static str> {
        Some(match self {
            Self::Moves => ".moves.ron",
            Self::Graph => ".animgraph.ron",
            Self::Cue => ".cue.ron",
            Self::Timeline => ".timeline.ron",
            Self::Ui => ".ui.ron",
            Self::Zone => ".zone.ron",
            Self::ZoneLayer => ".zonelayer.ron",
            Self::Material | Self::EnvironmentMaterial | Self::WaterMaterial | Self::Effects => return None,
            Self::Ramp => ".ramp.ron",
            Self::Assembly => ".assembly.ron",
            Self::Encounter => ".encounter.ron",
            Self::Dialogue => ".dialogue.ron",
            Self::Day => "_day.ron",
            Self::LightRigs => "_rigs.ron",
            Self::Colliders => ".colliders.ron",
            Self::Foliage => ".foliage.ron",
            Self::CueTable => "_cues.ron",
            Self::Terrain => ".terrain.ron",
            Self::Weather => ".weather.ron",
            Self::Scenario => ".scenario.ron",
            Self::ProbeGrid => ".probes.ron",
        })
    }

    /// Its heading in a list.
    #[must_use]
    pub const fn title(self) -> &'static str {
        match self {
            Self::Moves => "Moves",
            Self::Graph => "Animation graphs",
            Self::Cue => "Cues",
            Self::Effects => "Effects",
            Self::Timeline => "Timelines",
            Self::Ui => "Screens",
            Self::Zone => "Zones",
            Self::ZoneLayer => "Zone layers",
            Self::Material => "Character materials",
            Self::EnvironmentMaterial => "Environment materials",
            Self::WaterMaterial => "Water materials",
            Self::Ramp => "Ramps",
            Self::Assembly => "Prefabs",
            Self::Encounter => "Encounters",
            Self::Dialogue => "Dialogues",
            Self::Day => "Days",
            Self::LightRigs => "Light rigs",
            Self::Colliders => "Colliders",
            Self::Foliage => "Foliage",
            Self::CueTable => "Cue tables",
            Self::Terrain => "Terrain",
            Self::Weather => "Weather",
            Self::Scenario => "Scenarios",
            Self::ProbeGrid => "Probe grids",
        }
    }

    /// Opens the document at `path` as this kind.
    pub fn open(self, set: &mut DocumentSet, path: &Path) -> Result<AssetId, SetError> {
        match self {
            Self::Moves => set.open(path, moves(), Arc::new(registry_of::<MoveSetDocument>())),
            Self::Graph => set.open(path, graph(), Arc::new(registry_of::<AnimGraph>())),
            Self::Cue => set.open(path, cue(), Arc::new(registry_of::<Cue>())),
            Self::Effects => set.open(path, effects(), Arc::new(registry_of::<EffectLibrary>())),
            Self::Timeline => set.open(path, timeline(), Arc::new(registry_of::<TimelineDocument>())),
            Self::Ui => set.open(path, ui(), Arc::new(registry_of::<UiDocument>())),
            Self::Zone => set.open(path, zone(), Arc::new(registry_of::<ZoneDocument>())),
            Self::ZoneLayer => set.open(path, zone_layer(), Arc::new(registry_of::<ZoneLayer>())),
            Self::Material => set.open(path, material(), Arc::new(registry_of::<AnimeCharacterMaterial>())),
            Self::EnvironmentMaterial => {
                set.open(path, environment_material(), Arc::new(registry_of::<EnvironmentMaterial>()))
            }
            Self::WaterMaterial => set.open(path, water_material(), Arc::new(registry_of::<WaterMaterial>())),
            Self::Ramp => set.open(path, ramp(), Arc::new(registry_of::<RampMap>())),
            Self::Assembly => set.open(path, assembly(), Arc::new(registry_of::<Assembly>())),
            Self::Encounter => set.open(path, encounter(), Arc::new(registry_of::<EncounterDocument>())),
            Self::Dialogue => set.open(path, dialogue(), Arc::new(registry_of::<DialogueDocument>())),
            Self::Day => set.open(path, day(), Arc::new(registry_of::<TodTimeline>())),
            Self::LightRigs => set.open(path, light_rigs(), Arc::new(registry_of::<LightRigLibrary>())),
            Self::Colliders => set.open(path, colliders(), Arc::new(registry_of::<ColliderDocument>())),
            Self::Foliage => set.open(path, foliage(), Arc::new(registry_of::<FoliageDocument>())),
            Self::CueTable => set.open(path, cue_table(), Arc::new(registry_of::<CueTable>())),
            Self::Terrain => set.open(path, terrain(), Arc::new(registry_of::<TerrainDocument>())),
            Self::Weather => set.open(path, weather(), Arc::new(registry_of::<WeatherDocument>())),
            Self::Scenario => set.open(path, scenario(), Arc::new(registry_of::<ScenarioDocument>())),
            Self::ProbeGrid => set.open(path, probe_grid(), Arc::new(registry_of::<ProbeGridDocument>())),
        }
    }

    /// Reads `text` as this kind with no editor behind it (M6 T6): the issues its rules find, or why it doesn't
    /// read. What `content-check` asks of every document of a tree.
    pub fn read(self, text: &str) -> Result<Vec<String>, String> {
        fn read<T>(schema: Schema<T>, text: &str) -> Result<Vec<String>, String> {
            Ok((schema.check)(&(schema.parse)(text)?))
        }
        match self {
            Self::Moves => read(moves(), text),
            Self::Graph => read(graph(), text),
            Self::Cue => read(cue(), text),
            Self::Effects => read(effects(), text),
            Self::Timeline => read(timeline(), text),
            Self::Ui => read(ui(), text),
            Self::Zone => read(zone(), text),
            Self::ZoneLayer => read(zone_layer(), text),
            Self::Material => read(material(), text),
            Self::EnvironmentMaterial => read(environment_material(), text),
            Self::WaterMaterial => read(water_material(), text),
            Self::Ramp => read(ramp(), text),
            Self::Assembly => read(assembly(), text),
            Self::Encounter => read(encounter(), text),
            Self::Dialogue => read(dialogue(), text),
            Self::Day => read(day(), text),
            Self::LightRigs => read(light_rigs(), text),
            Self::Colliders => read(colliders(), text),
            Self::Foliage => read(foliage(), text),
            Self::CueTable => read(cue_table(), text),
            Self::Terrain => read(terrain(), text),
            Self::Weather => read(weather(), text),
            Self::Scenario => read(scenario(), text),
            Self::ProbeGrid => read(probe_grid(), text),
        }
    }

    /// The value `text` reads as, as this kind, if it reads (M6 T6): what a problem's field is a path of.
    #[must_use]
    pub fn value(self, text: &str) -> Option<Box<dyn bevy_reflect::PartialReflect>> {
        fn value<T: bevy_reflect::PartialReflect>(
            schema: Schema<T>,
            text: &str,
        ) -> Option<Box<dyn bevy_reflect::PartialReflect>> {
            Some(Box::new((schema.parse)(text).ok()?))
        }
        match self {
            Self::Moves => value(moves(), text),
            Self::Graph => value(graph(), text),
            Self::Cue => value(cue(), text),
            Self::Effects => value(effects(), text),
            Self::Timeline => value(timeline(), text),
            Self::Ui => value(ui(), text),
            Self::Zone => value(zone(), text),
            Self::ZoneLayer => value(zone_layer(), text),
            Self::Material => value(material(), text),
            Self::EnvironmentMaterial => value(environment_material(), text),
            Self::WaterMaterial => value(water_material(), text),
            Self::Ramp => value(ramp(), text),
            Self::Assembly => value(assembly(), text),
            Self::Encounter => value(encounter(), text),
            Self::Dialogue => value(dialogue(), text),
            Self::Day => value(day(), text),
            Self::LightRigs => value(light_rigs(), text),
            Self::Colliders => value(colliders(), text),
            Self::Foliage => value(foliage(), text),
            Self::CueTable => value(cue_table(), text),
            Self::Terrain => value(terrain(), text),
            Self::Weather => value(weather(), text),
            Self::Scenario => value(scenario(), text),
            Self::ProbeGrid => value(probe_grid(), text),
        }
    }

    /// Merges `ours` and `theirs`, each a change of `base`, as documents of this kind (M6 T7): by property path, or
    /// by lines where the model can't say ([`crate::merge`]).
    #[must_use]
    pub fn merge(self, base: &str, ours: &str, theirs: &str) -> Merged {
        match self {
            Self::Moves => by_path(self, moves(), base, ours, theirs),
            Self::Graph => by_path(self, graph(), base, ours, theirs),
            Self::Cue => by_path(self, cue(), base, ours, theirs),
            Self::Effects => by_path(self, effects(), base, ours, theirs),
            Self::Timeline => by_path(self, timeline(), base, ours, theirs),
            Self::Ui => by_path(self, ui(), base, ours, theirs),
            Self::Zone => by_path(self, zone(), base, ours, theirs),
            Self::ZoneLayer => by_path(self, zone_layer(), base, ours, theirs),
            Self::Material => by_path(self, material(), base, ours, theirs),
            Self::EnvironmentMaterial => by_path(self, environment_material(), base, ours, theirs),
            Self::WaterMaterial => by_path(self, water_material(), base, ours, theirs),
            Self::Ramp => by_path(self, ramp(), base, ours, theirs),
            Self::Assembly => by_path(self, assembly(), base, ours, theirs),
            Self::Encounter => by_path(self, encounter(), base, ours, theirs),
            Self::Dialogue => by_path(self, dialogue(), base, ours, theirs),
            Self::Day => by_path(self, day(), base, ours, theirs),
            Self::LightRigs => by_path(self, light_rigs(), base, ours, theirs),
            Self::Colliders => by_path(self, colliders(), base, ours, theirs),
            Self::Foliage => by_path(self, foliage(), base, ours, theirs),
            Self::CueTable => by_path(self, cue_table(), base, ours, theirs),
            Self::Terrain => by_path(self, terrain(), base, ours, theirs),
            Self::Weather => by_path(self, weather(), base, ours, theirs),
            Self::Scenario => by_path(self, scenario(), base, ours, theirs),
            Self::ProbeGrid => by_path(self, probe_grid(), base, ours, theirs),
        }
    }

    /// Opens a journal's entry as a document of this kind ([`DocumentSet::recover`]).
    pub fn recover(self, set: &mut DocumentSet, entry: &JournalEntry) -> Result<Vec<Noticed>, SetError> {
        match self {
            Self::Moves => set.recover(entry, moves(), Arc::new(registry_of::<MoveSetDocument>())),
            Self::Graph => set.recover(entry, graph(), Arc::new(registry_of::<AnimGraph>())),
            Self::Cue => set.recover(entry, cue(), Arc::new(registry_of::<Cue>())),
            Self::Effects => set.recover(entry, effects(), Arc::new(registry_of::<EffectLibrary>())),
            Self::Timeline => set.recover(entry, timeline(), Arc::new(registry_of::<TimelineDocument>())),
            Self::Ui => set.recover(entry, ui(), Arc::new(registry_of::<UiDocument>())),
            Self::Zone => set.recover(entry, zone(), Arc::new(registry_of::<ZoneDocument>())),
            Self::ZoneLayer => set.recover(entry, zone_layer(), Arc::new(registry_of::<ZoneLayer>())),
            Self::Material => {
                set.recover(entry, material(), Arc::new(registry_of::<AnimeCharacterMaterial>()))
            }
            Self::EnvironmentMaterial => {
                set.recover(entry, environment_material(), Arc::new(registry_of::<EnvironmentMaterial>()))
            }
            Self::WaterMaterial => {
                set.recover(entry, water_material(), Arc::new(registry_of::<WaterMaterial>()))
            }
            Self::Ramp => set.recover(entry, ramp(), Arc::new(registry_of::<RampMap>())),
            Self::Assembly => set.recover(entry, assembly(), Arc::new(registry_of::<Assembly>())),
            Self::Encounter => set.recover(entry, encounter(), Arc::new(registry_of::<EncounterDocument>())),
            Self::Dialogue => set.recover(entry, dialogue(), Arc::new(registry_of::<DialogueDocument>())),
            Self::Day => set.recover(entry, day(), Arc::new(registry_of::<TodTimeline>())),
            Self::LightRigs => set.recover(entry, light_rigs(), Arc::new(registry_of::<LightRigLibrary>())),
            Self::Colliders => set.recover(entry, colliders(), Arc::new(registry_of::<ColliderDocument>())),
            Self::Foliage => set.recover(entry, foliage(), Arc::new(registry_of::<FoliageDocument>())),
            Self::CueTable => set.recover(entry, cue_table(), Arc::new(registry_of::<CueTable>())),
            Self::Terrain => set.recover(entry, terrain(), Arc::new(registry_of::<TerrainDocument>())),
            Self::Weather => set.recover(entry, weather(), Arc::new(registry_of::<WeatherDocument>())),
            Self::Scenario => set.recover(entry, scenario(), Arc::new(registry_of::<ScenarioDocument>())),
            Self::ProbeGrid => set.recover(entry, probe_grid(), Arc::new(registry_of::<ProbeGridDocument>())),
        }
    }

    /// A new document of this kind, blank, as its file holds it (M6 T21): its type's envelope at the kind's newest
    /// version, every field at its empty value ([`crate::blank`]: zeros, empties, first variants, nothing in an
    /// `Option`), but where an empty value can't be (a zone's grid's cell, [`ZONE_CELL`]), and what a person
    /// leaves out left out. `Err` says why there's none: a kind whose blank its own reading refuses.
    pub fn blank(self) -> Result<String, String> {
        fn none<T>(_: &mut T) {}
        match self {
            Self::Moves => blank_of::<MoveSetDocument>(moves(), none),
            Self::Graph => blank_of::<AnimGraph>(graph(), none),
            Self::Cue => blank_of::<Cue>(cue(), none),
            Self::Effects => blank_of::<EffectLibrary>(effects(), none),
            Self::Timeline => blank_of::<TimelineDocument>(timeline(), none),
            Self::Ui => blank_of::<UiDocument>(ui(), none),
            Self::Zone => blank_of::<ZoneDocument>(zone(), |zone| zone.grid.cell_size = ZONE_CELL),
            Self::ZoneLayer => blank_of::<ZoneLayer>(zone_layer(), none),
            Self::Material => blank_of::<AnimeCharacterMaterial>(material(), none),
            Self::EnvironmentMaterial => blank_of::<EnvironmentMaterial>(environment_material(), none),
            Self::WaterMaterial => blank_of::<WaterMaterial>(water_material(), none),
            Self::Ramp => blank_of::<RampMap>(ramp(), none),
            Self::Assembly => blank_of::<Assembly>(assembly(), none),
            Self::Encounter => blank_of::<EncounterDocument>(encounter(), none),
            Self::Dialogue => blank_of::<DialogueDocument>(dialogue(), none),
            Self::Day => blank_of::<TodTimeline>(day(), none),
            Self::LightRigs => blank_of::<LightRigLibrary>(light_rigs(), none),
            Self::Colliders => blank_of::<ColliderDocument>(colliders(), none),
            Self::Foliage => blank_of::<FoliageDocument>(foliage(), none),
            Self::CueTable => blank_of::<CueTable>(cue_table(), none),
            Self::Terrain => blank_of::<TerrainDocument>(terrain(), none),
            Self::Weather => blank_of::<WeatherDocument>(weather(), none),
            Self::Scenario => blank_of::<ScenarioDocument>(scenario(), none),
            Self::ProbeGrid => blank_of::<ProbeGridDocument>(probe_grid(), start_grid),
        }
    }

    /// Makes a new document of this kind at `path`, blank ([`Self::blank`]), and its sidecar with the ID `id` or a
    /// fresh one, and opens it (M6 T21): [`DocumentSet::create_as`], refusing a path anything's at, an ID a sidecar
    /// has and a name that isn't this kind's.
    pub fn create(
        self,
        set: &mut DocumentSet,
        path: &Path,
        id: Option<AssetId>,
    ) -> Result<AssetId, SetError> {
        let text = self.blank().map_err(|why| SetError::DoesNotRead { path: path.to_owned(), why })?;
        if Self::of_text(path, || Some(text.clone())) != Some(self) {
            let why =
                format!("a new {} is named as one ({}), and this name isn't", self.title(), self.named_as());
            return Err(SetError::DoesNotRead { path: path.to_owned(), why });
        }
        match self {
            Self::Moves => {
                set.create_as(path, &text, moves(), Arc::new(registry_of::<MoveSetDocument>()), id)
            }
            Self::Graph => set.create_as(path, &text, graph(), Arc::new(registry_of::<AnimGraph>()), id),
            Self::Cue => set.create_as(path, &text, cue(), Arc::new(registry_of::<Cue>()), id),
            Self::Effects => {
                set.create_as(path, &text, effects(), Arc::new(registry_of::<EffectLibrary>()), id)
            }
            Self::Timeline => {
                set.create_as(path, &text, timeline(), Arc::new(registry_of::<TimelineDocument>()), id)
            }
            Self::Ui => set.create_as(path, &text, ui(), Arc::new(registry_of::<UiDocument>()), id),
            Self::Zone => set.create_as(path, &text, zone(), Arc::new(registry_of::<ZoneDocument>()), id),
            Self::ZoneLayer => {
                set.create_as(path, &text, zone_layer(), Arc::new(registry_of::<ZoneLayer>()), id)
            }
            Self::Material => {
                set.create_as(path, &text, material(), Arc::new(registry_of::<AnimeCharacterMaterial>()), id)
            }
            Self::EnvironmentMaterial => set.create_as(
                path,
                &text,
                environment_material(),
                Arc::new(registry_of::<EnvironmentMaterial>()),
                id,
            ),
            Self::WaterMaterial => {
                set.create_as(path, &text, water_material(), Arc::new(registry_of::<WaterMaterial>()), id)
            }
            Self::Ramp => set.create_as(path, &text, ramp(), Arc::new(registry_of::<RampMap>()), id),
            Self::Assembly => set.create_as(path, &text, assembly(), Arc::new(registry_of::<Assembly>()), id),
            Self::Encounter => {
                set.create_as(path, &text, encounter(), Arc::new(registry_of::<EncounterDocument>()), id)
            }
            Self::Dialogue => {
                set.create_as(path, &text, dialogue(), Arc::new(registry_of::<DialogueDocument>()), id)
            }
            Self::Day => set.create_as(path, &text, day(), Arc::new(registry_of::<TodTimeline>()), id),
            Self::LightRigs => {
                set.create_as(path, &text, light_rigs(), Arc::new(registry_of::<LightRigLibrary>()), id)
            }
            Self::Colliders => {
                set.create_as(path, &text, colliders(), Arc::new(registry_of::<ColliderDocument>()), id)
            }
            Self::Foliage => {
                set.create_as(path, &text, foliage(), Arc::new(registry_of::<FoliageDocument>()), id)
            }
            Self::CueTable => {
                set.create_as(path, &text, cue_table(), Arc::new(registry_of::<CueTable>()), id)
            }
            Self::Terrain => {
                set.create_as(path, &text, terrain(), Arc::new(registry_of::<TerrainDocument>()), id)
            }
            Self::Weather => {
                set.create_as(path, &text, weather(), Arc::new(registry_of::<WeatherDocument>()), id)
            }
            Self::Scenario => {
                set.create_as(path, &text, scenario(), Arc::new(registry_of::<ScenarioDocument>()), id)
            }
            Self::ProbeGrid => {
                set.create_as(path, &text, probe_grid(), Arc::new(registry_of::<ProbeGridDocument>()), id)
            }
        }
    }

    /// How a file of this kind is named, for a refusal to say: its suffix, or what says what it is.
    fn named_as(self) -> String {
        match (self.suffix(), self) {
            (Some(suffix), _) => format!("`<name>{suffix}`"),
            (None, Self::Effects) => "`<name>.effects.ron`".to_owned(),
            (None, _) => format!("`<name>{MATERIAL_SUFFIX}`, its envelope naming its family"),
        }
    }
}

/// What a new probe grid bakes by ([`Kind::blank`]): the shipped zones' grids' settings (the Lantern Ward's and the
/// proving hub's), whose zeros the bake would refuse: a probe every 3 m on the desktop and 6 m on phones (spec
/// §5.27), the sky's visibility to L2 and L1, 128 and 64 rays a probe, surfels a metre apart casting 32, and two
/// bounces at full strength, under the default day. Its box and its meshes are its zone's, and left empty.
fn start_grid(grid: &mut ProbeGridDocument) {
    grid.spacing = PerCook { desktop: 3.0, mobile: 6.0 };
    grid.visibility = PerCook { desktop: ShOrder::L2, mobile: ShOrder::L1 };
    grid.rays = PerCook { desktop: 128, mobile: 64 };
    grid.surfel_rays = 32;
    grid.surfel_spacing = 1.0;
    grid.bounces = 2;
    grid.bounce_strength = 1.0;
}

/// A new zone's cell, in metres: what [`Kind::blank`] gives its grid, which can't be 0. The size a small zone's
/// cells are, as the zone module's own example has it.
pub const ZONE_CELL: f32 = 32.0;

/// A blank `T` ([`crate::blank`]), as `start` leaves it, written as a document and read back by `schema`, which
/// has to take it.
fn blank_of<T>(schema: Schema<T>, start: impl FnOnce(&mut T)) -> Result<String, String>
where
    T: Versioned + serde::Serialize + TypePath + Typed + Reflect + FromReflect + GetTypeRegistration,
{
    let registry = registry_of::<T>();
    let value = crate::blank::blank(T::type_info(), &registry).map_err(|error| error.to_string())?;
    let mut value =
        T::from_reflect(&*value).ok_or_else(|| format!("a blank `{}` isn't one", T::type_path()))?;
    start(&mut value);
    let text = sapphire_serialize::to_ron(&value).map_err(|error| error.to_string())?;
    (schema.parse)(&text).map_err(|why| format!("a blank `{}` doesn't read: {why}", stable_name::<T>()))?;
    Ok(text)
}

fn read_document<T>(text: &str) -> Result<T, String>
where
    T: Versioned + serde::de::DeserializeOwned + TypePath,
{
    sapphire_serialize::from_ron(text).map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A new ramp's sidecar bakes at the width the bake and the editor's preview take by default (M6 T15b): the
    /// importer is text, so it can't name the constant.
    #[test]
    fn a_new_ramps_sidecar_bakes_at_the_default_width() {
        let width = format!("width: {},", sapphire_assets::ramp::DEFAULT_WIDTH);
        assert!(RAMP_IMPORTER.contains(&width), "{RAMP_IMPORTER}");
    }

    /// A terrain's tile opens as a binary document by its name (M6 W14), takes writes past its header, and refuses
    /// by its sample a write of a hole on its last row or a tint's spare byte, and its header by range, with
    /// nothing changed.
    #[test]
    fn a_terrain_tile_takes_edits_past_its_header_and_refuses_what_a_tile_cant_hold() {
        use crate::binary::{BinaryDocument, WriteRefused};
        use sapphire_zone::grid::Grid;
        use sapphire_zone::terrain::{HeightRange, edit};
        let path = Path::new("hills/hills.0.-1.tile");
        assert_eq!(BinaryKind::of(path).map(|kind| kind.name), Some("terrain tile"));
        assert_eq!(
            BinaryKind::of(Path::new("g/grove.0.0.foliagetile")).map(|kind| kind.name),
            Some("foliage tile")
        );
        let range = HeightRange { min: 0.0, max: 64.0 };
        let fresh = edit::new_tile(Grid { cell_size: 4.0 }, range, 1.0, 0).expect("a tile");
        let mut document = BinaryDocument::open(&TERRAIN_TILE, fresh.clone()).expect("opens");
        assert_eq!(document.writable(), terrain_tile::HEADER_LEN..fresh.len());
        let [control, tint, heights, _] = terrain_tile::channel_offsets(5);
        let header = document.write("w", 8, &[9, 0, 0, 0]);
        assert!(matches!(header, Err(WriteRefused::NotWritable { .. })), "{header:?}");
        let hole = sapphire_zone::terrain::Control::HOLE.to_le_bytes();
        let last_row = document.write("w", control + 4 * 22, &hole).expect_err("a last row's hole");
        assert!(last_row.to_string().contains("sample (2, 4)"), "{last_row}");
        let spare = document.write("w", tint + 3, &[7]).expect_err("a spare byte");
        assert!(spare.to_string().contains("sample (0, 0)"), "{spare}");
        assert_eq!(document.bytes(), fresh, "refused writes change nothing");
        document.write("w", control + 4 * 6, &hole).expect("a square's own hole");
        document.write("w", heights, &[1, 2, 3, 4]).expect("heights");
        assert!(document.undo() && document.undo());
        assert_eq!(document.bytes(), fresh);
    }

    /// A name's kind is matched as the cook matches it: in any case but for a screen. The pipeline's
    /// `document_sidecars` test holds every kind to the cook's own rule.
    #[test]
    fn a_kind_is_known_by_its_name_as_the_cook_knows_it() {
        for (name, kind) in [
            ("Hit.CUE.RON", Some(Kind::Cue)),
            ("hit.Cue.ron", Some(Kind::Cue)),
            ("Player.MOVES.RON", Some(Kind::Moves)),
            ("Town_DAY.ron", Some(Kind::Day)),
            ("Presets.WEATHER.ron", Some(Kind::Weather)),
            ("Default_Cues.RON", Some(Kind::CueTable)),
            ("Sparks.EFFECTS.ron", Some(Kind::Effects)),
            ("menu.ui.ron", Some(Kind::Ui)),
            ("Menu.ui.ron", Some(Kind::Ui)),
            ("menu.UI.RON", None),
            ("menu.Ui.ron", None),
            (".ramp.ron", None),
            (".assembly.ron", None),
            (".zone.ron", Some(Kind::Zone)),
            ("Market.ZoneLayer.ron", Some(Kind::ZoneLayer)),
            ("market.zonelayer.ron.meta", None),
            ("Hub.PROBES.ron", Some(Kind::ProbeGrid)),
            ("probes.ron", None),
            ("hit.cue.ron.meta", None),
        ] {
            assert_eq!(Kind::of_text(Path::new(name), || None), kind, "{name}");
        }
        assert_eq!(Kind::Zone.stem(Path::new("zones/Town.ZONE.RON")), Some("Town"));
        assert_eq!(Kind::Zone.stem(Path::new("zones/town.zone.ron")), Some("town"));
        assert_eq!(Kind::Zone.stem(Path::new("zones/town.cue.ron")), None);
        assert_eq!(Kind::Ui.stem(Path::new("Menu.UI.RON")), None);
        assert_eq!(Kind::Cue.stem(Path::new("h\u{e9}llo.Cue.Ron")), Some("h\u{e9}llo"));
    }

    /// Each kind's blank reads back as the kind, at its newest version, or is refused saying why (M6 T21). The
    /// kinds a zone made from nothing takes all make one, and a zone's checks clean; what another's rules say of
    /// its blank (a set of colliders holds none, an encounter starts on nothing) is a problem to fix, as any is. The
    /// kinds refused: those whose reading wants an entry (an effect, a key, a preset, a state), and those holding
    /// a value [`crate::blank`] can't make (an ID, a map).
    #[test]
    fn a_blank_of_each_kind_reads_back_or_says_why_not() {
        let mut made = std::collections::BTreeMap::new();
        for kind in Kind::ALL {
            let issues = kind.blank().map(|text| {
                assert!(text.contains("    version: "), "{kind:?}: {text}");
                kind.read(&text).unwrap_or_else(|why| panic!("{kind:?}: {why}\n{text}"))
            });
            made.insert(kind, issues);
        }
        let table = format!("{made:#?}");
        assert_eq!(made[&Kind::Zone], Ok(Vec::new()), "{table}");
        assert_eq!(made[&Kind::WaterMaterial], Ok(Vec::new()), "{table}");
        let refused: Vec<Kind> =
            made.iter().filter(|(_, made)| made.is_err()).map(|(kind, _)| *kind).collect();
        let refusing = [
            Kind::Cue,
            Kind::Effects,
            Kind::Assembly,
            Kind::Day,
            Kind::LightRigs,
            Kind::Terrain,
            Kind::Weather,
        ];
        assert_eq!(refused, refusing, "{table}");
        let zone = Kind::Zone.blank().expect("a blank zone");
        assert!(zone.contains(&format!("version: {}", <ZoneDocument as Versioned>::VERSION)), "{zone}");
    }
}
