//! `.meta` sidecars: each source asset's identity and import settings (spec §5.27).
//!
//! Every source asset has a sidecar beside it, named after the whole source file name
//! (`content/samples/mannequin.glb.meta`). It is a RON document
//! ([`sapphire_serialize::document`]) holding an [`AssetMeta`]:
//!
//! ```ron
//! (
//!     type: "sapphire::assets::AssetMeta",
//!     version: 1,
//!     data: (
//!         id: "4f6b2c1e-8a3d-4e5f-9b7c-0d1e2f3a4b5c",
//!         importer: Gltf((
//!             outline: (
//!                 weld_tolerance: 0.0001,
//!             ),
//!             lods: (
//!                 levels: [
//!                     (
//!                         triangle_ratio: 0.5,
//!                         max_error: 0.002,
//!                     ),
//!                     (
//!                         triangle_ratio: 0.25,
//!                         max_error: 0.01,
//!                     ),
//!                     (
//!                         triangle_ratio: 0.125,
//!                         max_error: 0.03,
//!                     ),
//!                 ],
//!                 mobile_skip: 1,
//!             ),
//!             position_format: Unorm16,
//!             materials: {
//!                 "Skin": "0e1f2a3b-4c5d-4e6f-8a9b-0c1d2e3f4a5b",
//!             },
//!         )),
//!     ),
//! )
//! ```
//!
//! Foliage meshes (M1 W6) add `foliage: (normals: …, slots: […], blend: …)`
//! ([`FoliageSettings`]), written out only when set.
//!
//! FBX files (`.fbx`, M1 A10) have `importer: Fbx((…))`, the same mesh settings.
//!
//! glTF and FBX meshes whose animations should cook (M2 N1) add `clips: (root_motion: (bone:
//! "Hips"))` ([`ClipSettings`]), written out only when set. A mesh that plays another source's
//! skeleton adds `skeleton: Some("<id>")`.
//!
//! Sources wanted for their animations alone (M2 N1) have `importer: GltfClips((…))` or
//! `FbxClips((…))` whatever mesh they also hold, and VRMA files (`.vrma`) `Vrma((…))`, all with
//! [`ClipSettings`]. They cook no asset of their own: only clips and, unless they share another
//! source's rig, a skeleton.
//!
//! BVH motion capture (`.bvh`, M6 A3) has `importer: Bvh((scale: 0.01, calibration: (…), clips: (…)))`
//! ([`BvhSettings`]): the file's unit, the pose its skeleton rests in, and an animation source's
//! [`ClipSettings`] under `clips`.
//!
//! Key-pose documents (`swing.keypose.ron`, M2 N1) have `importer: KeyPose((rig: "<id>"))`, naming
//! the source with a skeleton and a humanoid map they cook for.
//!
//! Ogg Vorbis sounds (`.ogg`, M2 E1) have `importer: Sound(())`, or `Sound((mouth: true))` for a voice's,
//! which cooks its mouth curve (M5 C6), and cue documents (`hit.cue.ron`) `importer: Cue(())`.
//!
//! Fluent sources (`.ftl`, M3 V2) have `importer: Fluent((locale: "ja"))`, the locale they're part of,
//! and locale documents (`ja.locale.ron`) `importer: Locale(())`.
//!
//! UI documents (`menu.ui.ron`, M3 U4) have `importer: Ui(())`.
//!
//! Procedural textures (`bricks.normal.ptex.ron`, M5 B1) have `importer: ProceduralTexture((map: Normal))`:
//! which of the surface's maps the source cooks to ([`crate::procedural`]).
//!
//! Fonts (`.ttf`, `.otf`, M3 U3) have `importer: Font((…))`, saying their license and the packs they
//! go in, and a new font's sidecar has neither, so its cook asks ([`crate::font`]). Font chains
//! documents (`ui.fontchains.ron`) have `importer: FontChains(())`.
//!
//! Material documents (`skin.material.ron`) have sidecars too, with `importer: Material(())`.
//! VRM characters (`alicia.vrm`) have `importer: Vrm((mesh: (…), version: Some(V1)))`: the mesh
//! settings above, and a note of the file's VRM version, read from the file when the sidecar is
//! created ([`ImportSettings::for_new_sidecar`]; M1 A6).
//!
//! [`resolve`] keeps these rules:
//!
//! - **IDs never change.** A missing sidecar is created on first import, with a fresh random
//!   ID and the default settings of the importer for the file's extension, or for a VRM its
//!   character preset's (M6 C5, [`crate::preset::for_cook`]). An existing
//!   sidecar is only ever read; one that doesn't parse is an error, never replaced. A new
//!   sidecar appears whole or not at all, so cooks racing to create it agree on its ID, and a
//!   cook killed while writing it leaves no partial one behind.
//! - **Sidecars are committed with their sources.** A locked run (CI) fails on a missing
//!   sidecar instead of creating one, because an ID made there would be thrown away.
//! - **Identity moves with the sidecar.** Moving or renaming a source keeps its ID when its
//!   sidecar moves too. A run that finds both a source without a sidecar and a sidecar
//!   without a source stops, rather than give a moved source a new ID.
//! - **IDs are unique.** Two sidecars holding one ID (a source copied with its sidecar) are
//!   an error; deleting the copy's sidecar gives it a new ID.
//! - **Sources are real files inside the content root.** A symbolic link under the root is an
//!   error, never followed ([`SourceTree::scan`]), so no cook creates a sidecar outside the root
//!   it was given.
//! - **Sub-assets derive theirs.** A source that cooks to more than one asset (a VRM's rig,
//!   M1 A6) gives each further asset an ID derived from its own and the sub-asset's name
//!   ([`sub_asset_id`]), so those IDs are as stable as the sidecar's and need no storage.
//!
//! A sidecar may leave settings out, and they take their defaults (`#[serde(default)]`), so a
//! new setting needs no schema version. The importer and its settings are part of the
//! asset's [cache key](crate::cache); the ID is not, because no cooked format holds it yet.
//!
//! # Sources that don't cook
//!
//! Everything an importer reads under the content root is a source, and every source cooks into
//! the packs, unless its sidecar says `cook: false` (beside `id` and `importer`):
//!
//! ```ron
//! data: (
//!     id: "…",
//!     importer: Fbx((…)),
//!     cook: false,
//! ),
//! ```
//!
//! Such a source keeps its sidecar, its ID and its settings, under every rule above (a locked cook
//! still needs the sidecar), but no cook imports it, writes an output for it or packs it; a cooked
//! file left from before is removed as stale. It is for sources the game never loads: a
//! third-party original kept byte for byte beside the copy a tool derives from it (M1 X1's
//! pavilion FBX, which a Blender script converts into the town's piece), or reference material.
//! Nothing may reference it: binding or naming it fails a cook as a missing asset does. Setting it
//! back to `true` (or deleting the line) cooks it with the settings it kept. Leaving an asset out
//! of the packs while still cooking it is a different matter, for pack roots (spec §5.10, M2):
//! an asset no zone, character or encounter reaches will stay out of every group then.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, UNIX_EPOCH};

use bevy_reflect::TypePath;
use sapphire_assets::AssetId;
use sapphire_assets::mesh::PositionFormat;
use sapphire_reflect::Versioned;
use sapphire_serialize::{DocumentError, from_ron, to_ron};
use serde::{Deserialize, Serialize};

use crate::ambience::{self, AmbienceSettings};
use crate::anim_graph::{self, AnimGraphSettings};
use crate::assembly;
use crate::audio::{self, CueSettings, MixSettings, ScoreSettings, SoundSettings, VoiceLinesSettings};
use crate::bake::OutlineSettings;
use crate::bake::foliage::FoliageSettings;
use crate::character_maps::{MapKind, MapSettings};
use crate::check::Budget;
use crate::clip::ClipSettings;
use crate::colliders::{self, ColliderSettings};
use crate::dialogue::{self, DialogueSettings};
use crate::effect_sheet::{self, EffectSheetSettings};
use crate::effects::{self, EffectsSettings};
use crate::encounter::{self, EncounterSettings};
use crate::enemy::{self, EnemySettings};
use crate::foliage::{self, FoliageDocumentSettings, FoliageTileSettings};
use crate::font::{self, FontChainsSettings, FontSettings};
use crate::import::bvh::BvhSettings;
use crate::import::vrm::{self, VrmSettings};
use crate::keypose::{self, KeyPoseSettings};
use crate::loc::{self, FluentSettings, LocaleDocumentSettings};
use crate::material::{self, MaterialSettings};
use crate::motion::{self, MotionSettings};
use crate::moves::{self, MoveSetSettings};
use crate::optimize::LodSettings;
use crate::playable::{self, PlayableSettings};
use crate::probes::{self, ProbeGridSettings};
use crate::procedural::{self, ProceduralSettings};
use crate::script::{self, ScriptSettings};
use crate::terrain::{self, TerrainLayersSettings, TerrainSettings, TerrainTileSettings};
use crate::texture::{HdrSettings, MaxSize, TextureClass, TextureSettings};
use crate::timeline::{self, TimelineSettings};
use crate::ui::{self, UiSettings};
use crate::variant::{self, VariantSettings};
use crate::zone::{self, ZoneSettings};

/// Extension of sidecar files, appended to the whole source file name.
pub const SIDECAR_EXTENSION: &str = "meta";

/// A source asset's sidecar document.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TypePath)]
#[type_path = "sapphire::assets"]
pub struct AssetMeta {
    /// The asset's identity, set when the sidecar is created.
    pub id: AssetId,
    /// The importer that reads the source, with its settings.
    pub importer: ImportSettings,
    /// Whether cooks cook the source (the default). `cook: false` keeps a source in the tree, with
    /// its identity and import settings, but out of every cook and so out of every pack (see the
    /// [module docs](self)). Written out only when false.
    #[serde(default = "cooked", skip_serializing_if = "is_cooked")]
    pub cook: bool,
    /// What `sapphire_pipeline check` holds the source to (M6 C1): a mesh's role, whose row of spec §3.4 it
    /// must meet, and the rules it waives, each with its reason (`budget: (role: Hero, waive: [(rule: Slots,
    /// why: "…")])`, [`crate::check`]). Only the check reads it, and a cook lists its waivers: no cook
    /// key holds it, so setting it recooks nothing, and the asset index, which records the check, keys it
    /// with every sidecar. Written out only when set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub budget: Option<Budget>,
}

impl AssetMeta {
    /// A sidecar for a source that cooks.
    pub fn new(id: AssetId, importer: ImportSettings) -> Self {
        Self { id, importer, cook: true, budget: None }
    }
}

fn cooked() -> bool {
    true
}

fn is_cooked(cook: &bool) -> bool {
    *cook
}

impl Versioned for AssetMeta {
    const VERSION: u32 = 1;
}

/// Which importer reads a source, with that importer's settings. A new kind of source joins
/// the pipeline as a variant here and a [`Recipe`](crate::cook::Recipe) that cooks it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum ImportSettings {
    /// glTF 2.0 (`.gltf`, `.glb`), flattened into one mesh, skinned if the scene is.
    Gltf(MeshSettings),
    /// FBX (`.fbx`), binary or ASCII: a mesh as glTF's, with the same settings (M1 A10).
    Fbx(MeshSettings),
    /// PNG, TGA or EXR, cooked as its texture class says (M1 A2).
    Texture(TextureSettings),
    /// An anime character map document (`.facesdf.ron`, `.ramp.ron`, `.ilm.ron`): the map it
    /// describes is generated, then cooked as a texture (M1 A7), capped per cook as a texture is
    /// (M5 M1): `CharacterMap(Ilm((mips: true)), (desktop: None, mobile: Some(1024)))`. The cap is written only
    /// when a cook has one.
    CharacterMap(MapSettings, #[serde(default, skip_serializing_if = "MaxSize::is_none")] MaxSize),
    /// A material document (`.material.ron`) of any family (M1 A3).
    Material(MaterialSettings),
    /// A VRM character (`.vrm`), 1.0 or 0.x: a mesh as glTF's, and its rig (M1 A6).
    Vrm(VrmSettings),
    /// An ambient probe grid document (`.probes.ron`), baked from the meshes it names (M1 W5).
    ProbeGrid(ProbeGridSettings),
    /// An assembly document (`.assembly.ron`): kit pieces placed into one static mesh, in
    /// slots of its own, cooked as glTF's meshes are (M1 X1).
    Assembly(MeshSettings),
    /// A key-pose document (`.keypose.ron`): motion authored as poses at ticks, cooked to a clip
    /// for the character its sidecar names (M2 N1).
    KeyPose(KeyPoseSettings),
    /// A collider document (`.colliders.ron`): a zone's static collision (M2 D3).
    Colliders(ColliderSettings),
    /// An encounter document (`.encounter.ron`), cooked to `.sencounter` (M3 B2).
    Encounter(EncounterSettings),
    /// An enemy document (`.enemy.ron`), cooked to `.senemy` against the moves it names (M3 B3).
    Enemy(EnemySettings),
    /// A playable kind's document (`.playable.ron`), cooked to `.splayable` (M5 C8).
    Playable(PlayableSettings),
    /// A character motion document (`.motion.ron`), cooked to `.smotion` (M5 C4).
    Motion(MotionSettings),
    /// An Ogg Vorbis file (`.ogg`), copied as the target format once it decodes (M2 E1).
    Sound(SoundSettings),
    /// A cue document (`.cue.ron`), naming sounds and how they play (M2 E1).
    Cue(CueSettings),
    /// A score document (`.score.ron`), music as stems by a fight's phase (M3 A1).
    Score(ScoreSettings),
    /// A voice-line document (`.voice.ron`), one language's lines by key (M3 A1).
    VoiceLines(VoiceLinesSettings),
    /// A mix document (`.mix.ron`), a game's buses, snapshots and ducking (M6 U2).
    Mix(MixSettings),
    /// An effects library (`.effects.ron`), what a game's cues and sword trails play (M6 N1).
    Effects(EffectsSettings),
    /// A font file (`.ttf`, `.otf`), cut down for each pack that shows it (M3 U3).
    Font(FontSettings),
    /// A font chains document (`.fontchains.ron`): which fonts answer for each use and script (M3 U3).
    FontChains(FontChainsSettings),
    /// A move set document (`.moves.ron`): frame data and tables the simulation reads (M2 G2).
    MoveSet(MoveSetSettings),
    /// An animation graph document (`.animgraph.ron`): how a character's clips play (M2 N3).
    AnimGraph(AnimGraphSettings),
    /// A script (`.luau`): event hooks for the simulation's VM (M3 L2).
    Script(ScriptSettings),
    /// A Fluent source (`.ftl`): strings of the locale it names, which cook into that locale's table,
    /// with no asset of their own (M3 V2).
    Fluent(FluentSettings),
    /// A locale document (`ja.locale.ron`): its chain and fonts, and the table its `.ftl` sources make
    /// (M3 V2).
    Locale(LocaleDocumentSettings),
    /// A UI document (`.ui.ron`): a screen, which cooks to a `.sui`.
    Ui(UiSettings),
    /// A glTF wanted for its animations alone: clips and a skeleton, and no mesh (M2 N1), whatever
    /// the file holds. No extension picks this: its sidecar does.
    GltfClips(ClipSettings),
    /// [`Self::GltfClips`], for an FBX's animation stacks (M2 N1).
    FbxClips(ClipSettings),
    /// A VRMA (`.vrma`, `VRMC_vrm_animation`): a glTF whose animations name humanoid bones, cooked
    /// to clips (M2 N1). Its map is the file's.
    Vrma(ClipSettings),
    /// A zone document (`.zone.ron`): prefabs merged into a mesh per cell, and what the simulation
    /// reads (M3 W1).
    Zone(ZoneSettings),
    /// A timeline document (`.timeline.ron`, M3 Q1). New variants go last: a key's encoding counts them.
    Timeline(TimelineSettings),
    /// A dialogue document (`.dialogue.ron`, M3 Q2).
    Dialogue(DialogueSettings),
    /// A procedural texture (`.ptex.ron`): a surface the cook rasterizes, cooked as the map its settings
    /// name (M5 B1).
    ProceduralTexture(ProceduralSettings),
    /// A BVH motion capture (`.bvh`): a skeleton and one clip, cooked as an animation source's, with
    /// the pose it calibrates on (M6 A3).
    Bvh(BvhSettings),
    /// A painted effect sheet's document (`.sheet.ron`), naming its painting beside it (M6 N4a).
    EffectSheet(EffectSheetSettings),
    /// A foliage document (`.foliage.ron`): the kinds a zone's scatter sets draw and the rules that place them
    /// (M6 G1a).
    Foliage(FoliageDocumentSettings),
    /// A costume or skin variant document (`.variant.ron`), cooked to `.svariant` against its base (M6 C9).
    Variant(VariantSettings),
    /// A terrain document (`.terrain.ron`): no asset of its own, read by the zone that names it, which cooks its
    /// tiles and heights (M6 W12a).
    Terrain(TerrainSettings),
    /// A terrain tile (`.tile`): no asset of its own, read by its terrain's zone (M6 W12a).
    TerrainTile(TerrainTileSettings),
    /// A terrain layer table (`.terrainlayers.ron`), cooked to `.sterrainlayers` against its textures (M6 W12a).
    TerrainLayers(TerrainLayersSettings),
    /// A tile of foliage strokes (`.foliagetile`): no asset of its own, read by the zone whose foliage document
    /// names it, into that cell's scatter set (M6 G7).
    FoliageTile(FoliageTileSettings),
    /// An ambience document (`.ambience.ron`): a kind of mote and where and when it plays, which a zone and its
    /// volumes name (M6 V9).
    Ambience(AmbienceSettings),
}

impl ImportSettings {
    /// The default settings for `source`, picked by its extension, or `None` if no importer
    /// reads it.
    pub fn for_source(source: &Path) -> Option<Self> {
        // Map and material documents are known by compound extensions, before the last one is
        // looked at.
        if let Some(kind) = MapKind::for_path(source) {
            return Some(Self::CharacterMap(kind.default_settings(), MaxSize::NONE));
        }
        if material::is_source(source) {
            return Some(Self::Material(MaterialSettings::default()));
        }
        if probes::is_source(source) {
            return Some(Self::ProbeGrid(ProbeGridSettings::default()));
        }
        if assembly::is_source(source) {
            return Some(Self::Assembly(MeshSettings::default()));
        }
        if keypose::is_source(source) {
            return Some(Self::KeyPose(KeyPoseSettings::default()));
        }
        if colliders::is_source(source) {
            return Some(Self::Colliders(ColliderSettings::default()));
        }
        if encounter::is_source(source) {
            return Some(Self::Encounter(EncounterSettings::default()));
        }
        if enemy::is_source(source) {
            return Some(Self::Enemy(EnemySettings::default()));
        }
        if playable::is_source(source) {
            return Some(Self::Playable(PlayableSettings::default()));
        }
        if motion::is_source(source) {
            return Some(Self::Motion(MotionSettings::default()));
        }
        if terrain::is_document_source(source) {
            return Some(Self::Terrain(TerrainSettings::default()));
        }
        if terrain::is_layers_source(source) {
            return Some(Self::TerrainLayers(TerrainLayersSettings::default()));
        }
        if terrain::is_tile_source(source) {
            return Some(Self::TerrainTile(TerrainTileSettings::default()));
        }
        if foliage::is_tile_source(source) {
            return Some(Self::FoliageTile(FoliageTileSettings::default()));
        }
        if variant::is_source(source) {
            return Some(Self::Variant(VariantSettings::default()));
        }
        if ambience::is_source(source) {
            return Some(Self::Ambience(AmbienceSettings::default()));
        }
        if effects::is_source(source) {
            return Some(Self::Effects(EffectsSettings::default()));
        }
        if effect_sheet::is_source(source) {
            return Some(Self::EffectSheet(EffectSheetSettings::default()));
        }
        // A sheet's painting is read through its document, never cooked as a texture of its own.
        if effect_sheet::is_image(source) {
            return None;
        }
        if foliage::is_source(source) {
            return Some(Self::Foliage(FoliageDocumentSettings::default()));
        }
        if zone::is_source(source) {
            return Some(Self::Zone(ZoneSettings::default()));
        }
        if timeline::is_source(source) {
            return Some(Self::Timeline(TimelineSettings::default()));
        }
        if dialogue::is_source(source) {
            return Some(Self::Dialogue(DialogueSettings::default()));
        }
        if procedural::is_source(source) {
            return Some(Self::ProceduralTexture(ProceduralSettings::default()));
        }
        if audio::is_cue_source(source) {
            return Some(Self::Cue(CueSettings::default()));
        }
        if audio::is_score_source(source) {
            return Some(Self::Score(ScoreSettings::default()));
        }
        if audio::is_voice_source(source) {
            return Some(Self::VoiceLines(VoiceLinesSettings::default()));
        }
        if audio::is_mix_source(source) {
            return Some(Self::Mix(MixSettings::default()));
        }
        if font::is_chains_source(source) {
            return Some(Self::FontChains(FontChainsSettings::default()));
        }
        if moves::is_source(source) {
            return Some(Self::MoveSet(MoveSetSettings::default()));
        }
        if anim_graph::is_source(source) {
            return Some(Self::AnimGraph(AnimGraphSettings::default()));
        }
        if script::is_source(source) {
            return Some(Self::Script(ScriptSettings::default()));
        }
        if loc::is_locale_source(source) {
            return Some(Self::Locale(LocaleDocumentSettings::default()));
        }
        if ui::is_source(source) {
            return Some(Self::Ui(UiSettings::default()));
        }
        if loc::is_ftl_source(source) {
            return Some(Self::Fluent(FluentSettings::for_source(source)));
        }
        let extension = source.extension()?.to_str()?.to_ascii_lowercase();
        match extension.as_str() {
            "gltf" | "glb" => Some(Self::Gltf(MeshSettings::default())),
            "fbx" => Some(Self::Fbx(MeshSettings::default())),
            "vrm" => Some(Self::Vrm(VrmSettings::default())),
            "ogg" => Some(Self::Sound(SoundSettings::default())),
            "ttf" | "otf" => Some(Self::Font(FontSettings::default())),
            "vrma" => Some(Self::Vrma(ClipSettings::default())),
            "bvh" => Some(Self::Bvh(BvhSettings::default())),
            // Integer images are colors until their sidecar says otherwise; float images are HDR.
            "png" | "tga" => Some(Self::Texture(TextureSettings::default())),
            "exr" => Some(Self::Texture(TextureSettings::from(TextureClass::Hdr(HdrSettings::default())))),
            _ => None,
        }
    }

    /// The settings a new sidecar for `source` gets: [`Self::for_source`]'s, plus what only the
    /// file can tell: a VRM's version, its sidecar's note. A file that can't be read or isn't a
    /// VRM notes nothing, and its cook reports why.
    pub fn for_new_sidecar(source: &Path) -> Option<Self> {
        let mut settings = Self::for_source(source)?;
        if let Self::Vrm(vrm) = &mut settings {
            vrm.version = fs::read(source).ok().and_then(|bytes| vrm::detect_version(&bytes));
        }
        Some(settings)
    }

    /// Whether `other` names the same importer, whatever its settings: the same variant, and for a
    /// character map the same kind of document. A sidecar made for a source by one importer is no use to
    /// another (M6 C5's presets and scaffold refuse it).
    pub fn same_importer(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::CharacterMap(a, _), Self::CharacterMap(b, _)) => a.kind() == b.kind(),
            _ => std::mem::discriminant(self) == std::mem::discriminant(other),
        }
    }

    /// The importer's name in messages: `glTF`, `VRM`, `material`.
    pub fn importer_name(&self) -> &'static str {
        match self {
            Self::Gltf(_) => "glTF",
            Self::Fbx(_) => "FBX",
            Self::Texture(_) => "texture",
            Self::CharacterMap(settings, _) => settings.kind().name(),
            Self::Material(_) => "material",
            Self::Vrm(_) => "VRM",
            Self::ProbeGrid(_) => "probe grid",
            Self::Assembly(_) => "assembly",
            Self::KeyPose(_) => "key pose",
            Self::Colliders(_) => "colliders",
            Self::Encounter(_) => "encounter",
            Self::Enemy(_) => "enemy",
            Self::Playable(_) => "playable kind",
            Self::Motion(_) => "motion",
            Self::Sound(_) => "sound",
            Self::Cue(_) => "cue",
            Self::Score(_) => "score",
            Self::VoiceLines(_) => "voice lines",
            Self::Mix(_) => "mix",
            Self::Effects(_) => "effects",
            Self::EffectSheet(_) => "effect sheet",
            Self::Font(_) => "font",
            Self::FontChains(_) => "font chains",
            Self::MoveSet(_) => "move set",
            Self::AnimGraph(_) => "animation graph",
            Self::Script(_) => "script",
            Self::Fluent(_) => "Fluent",
            Self::Locale(_) => "locale",
            Self::Ui(_) => "UI",
            Self::GltfClips(_) => "glTF clips",
            Self::FbxClips(_) => "FBX clips",
            Self::Vrma(_) => "VRMA",
            Self::Zone(_) => "zone",
            Self::Timeline(_) => "timeline",
            Self::Dialogue(_) => "dialogue",
            Self::ProceduralTexture(_) => "procedural texture",
            Self::Bvh(_) => "BVH",
            Self::Foliage(_) => "foliage",
            Self::Variant(_) => "variant",
            Self::Terrain(_) => "terrain",
            Self::TerrainTile(_) => "terrain tile",
            Self::TerrainLayers(_) => "terrain layers",
            Self::FoliageTile(_) => "foliage tile",
            Self::Ambience(_) => "ambience",
        }
    }

    /// The settings of a mesh importer, or `None` for other kinds of source.
    pub fn mesh(&self) -> Option<&MeshSettings> {
        match self {
            Self::Gltf(settings) | Self::Fbx(settings) | Self::Assembly(settings) => Some(settings),
            Self::Vrm(settings) => Some(&settings.mesh),
            Self::Texture(_)
            | Self::CharacterMap(..)
            | Self::Material(_)
            | Self::ProbeGrid(_)
            | Self::KeyPose(_)
            | Self::Colliders(_)
            | Self::Encounter(_)
            | Self::Enemy(_)
            | Self::Playable(_)
            | Self::Motion(_)
            | Self::Sound(_)
            | Self::Cue(_)
            | Self::Score(_)
            | Self::VoiceLines(_)
            | Self::Mix(_)
            | Self::Effects(_)
            | Self::EffectSheet(_)
            | Self::Font(_)
            | Self::FontChains(_)
            | Self::MoveSet(_)
            | Self::AnimGraph(_)
            | Self::Fluent(_)
            | Self::Script(_)
            | Self::Locale(_)
            | Self::Ui(_)
            | Self::GltfClips(_)
            | Self::FbxClips(_)
            | Self::Vrma(_)
            | Self::Zone(_)
            | Self::Timeline(_)
            | Self::Dialogue(_)
            | Self::ProceduralTexture(_)
            | Self::Bvh(_)
            | Self::Foliage(_)
            | Self::Variant(_)
            | Self::Terrain(_)
            | Self::TerrainTile(_)
            | Self::FoliageTile(_)
            | Self::Ambience(_)
            | Self::TerrainLayers(_) => None,
        }
    }

    /// [`Self::mesh`], to change.
    pub fn mesh_mut(&mut self) -> Option<&mut MeshSettings> {
        match self {
            Self::Gltf(settings) | Self::Fbx(settings) | Self::Assembly(settings) => Some(settings),
            Self::Vrm(settings) => Some(&mut settings.mesh),
            Self::Texture(_)
            | Self::CharacterMap(..)
            | Self::Material(_)
            | Self::ProbeGrid(_)
            | Self::KeyPose(_)
            | Self::Colliders(_)
            | Self::Encounter(_)
            | Self::Enemy(_)
            | Self::Playable(_)
            | Self::Motion(_)
            | Self::Sound(_)
            | Self::Cue(_)
            | Self::Score(_)
            | Self::VoiceLines(_)
            | Self::Mix(_)
            | Self::Effects(_)
            | Self::EffectSheet(_)
            | Self::Font(_)
            | Self::FontChains(_)
            | Self::MoveSet(_)
            | Self::AnimGraph(_)
            | Self::Fluent(_)
            | Self::Script(_)
            | Self::Locale(_)
            | Self::Ui(_)
            | Self::GltfClips(_)
            | Self::FbxClips(_)
            | Self::Vrma(_)
            | Self::Zone(_)
            | Self::Timeline(_)
            | Self::Dialogue(_)
            | Self::ProceduralTexture(_)
            | Self::Bvh(_)
            | Self::Foliage(_)
            | Self::Variant(_)
            | Self::Terrain(_)
            | Self::TerrainTile(_)
            | Self::FoliageTile(_)
            | Self::Ambience(_)
            | Self::TerrainLayers(_) => None,
        }
    }

    /// How a source's animations cook, if they do: a mesh's `clips`, or an animation source's whole
    /// settings.
    pub fn clips(&self) -> Option<&ClipSettings> {
        match self {
            Self::GltfClips(settings) | Self::FbxClips(settings) | Self::Vrma(settings) => Some(settings),
            Self::Bvh(settings) => Some(&settings.clips),
            _ => self.mesh().and_then(|mesh| mesh.clips.as_ref()),
        }
    }

    /// Whether the source's animations are all it cooks: it has no asset under its own ID.
    pub fn is_animation_only(&self) -> bool {
        matches!(self, Self::GltfClips(_) | Self::FbxClips(_) | Self::Vrma(_) | Self::Bvh(_))
    }

    /// Whether the source cooks an asset under its own ID. Sources wanted for their animations cook
    /// only those, a Fluent source cooks into its locale's table, and a terrain document and its tiles
    /// into their zone's.
    pub fn has_own_asset(&self) -> bool {
        !self.is_animation_only()
            && !matches!(
                self,
                Self::Fluent(_) | Self::Terrain(_) | Self::TerrainTile(_) | Self::FoliageTile(_)
            )
    }

    /// The source whose skeleton this one shares instead of cooking its own, if any.
    pub fn shared_rig(&self) -> Option<AssetId> {
        match self {
            Self::GltfClips(settings) | Self::FbxClips(settings) | Self::Vrma(settings) => settings.rig,
            Self::Bvh(settings) => settings.clips.rig,
            _ => self.mesh().and_then(|mesh| mesh.skeleton),
        }
    }
}

/// Import settings for meshes.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MeshSettings {
    /// How outline normals are baked where the source doesn't author them.
    pub outline: OutlineSettings,
    /// The LOD chain, and how much of it the mobile cook drops.
    pub lods: LodSettings,
    /// How positions are stored: quantized to 16 bits across the bounds (the default), or as
    /// f32 for meshes too large for that or whose edges must meet a neighbor's exactly.
    pub position_format: PositionFormat,
    /// Material assets bound to the source's material slots, by slot name (the glTF material's
    /// name): `materials: {"Skin": "<id>"}`. Unbound slots embed the material the importer
    /// generates from the source.
    pub materials: BTreeMap<String, AssetId>,
    /// Foliage (M1 W6): volume normals transferred onto leaf cards and the foliage stream's wind
    /// and gradient data (`foliage: (normals: Hull(count: 6), slots: ["Leaves"])`). Meshes
    /// without it cook no foliage stream; written out only when set, so other sidecars stay as
    /// they were.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub foliage: Option<FoliageSettings>,
    /// Animation clips (M2 N1), for glTF and FBX sources: the file's animations cook to clips,
    /// sub-assets beside the mesh, and every node they move joins the skeleton. Sources without it
    /// ignore their animations; written out only when set, so other sidecars stay as they were.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub clips: Option<ClipSettings>,
    /// The source whose skeleton this mesh plays on instead of cooking its own (M2 N1): its joints
    /// match by name, parent and rest, in any order, and a name two joints share is an error. Written
    /// out only when set.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skeleton: Option<AssetId>,
    /// Groups of slots the cook merges into one, atlasing their maps (M5 L15, [`crate::merge`]):
    /// `merge: [(name: "body", slots: ["skin", "top", "gear"], cooks: Every)]`. Written out only when
    /// set, so other sidecars, and what they cook to, stay as they were.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub merge: Vec<crate::merge::MergeGroup>,
}

/// The source's name without the compound extension recognized by the importer. Keep
/// unexpected names intact when an output helper is called outside source discovery.
pub(crate) fn source_stem<'a>(source: &'a Path, suffix: &str) -> &'a str {
    let name = source.file_name().and_then(|name| name.to_str()).unwrap_or_default();
    let split = name.len().saturating_sub(suffix.len());
    match name.split_at_checked(split) {
        Some((stem, found)) if found.eq_ignore_ascii_case(suffix) => stem,
        _ => name,
    }
}

/// The sidecar of `source`: its whole file name with `.meta` appended.
pub fn sidecar_path(source: &Path) -> PathBuf {
    let mut path = source.as_os_str().to_owned();
    path.push(".");
    path.push(SIDECAR_EXTENSION);
    PathBuf::from(path)
}

/// The source a sidecar belongs to.
fn source_path(sidecar: &Path) -> PathBuf {
    sidecar.with_extension("")
}

fn is_sidecar(path: &Path) -> bool {
    path.extension().is_some_and(|extension| extension.eq_ignore_ascii_case(SIDECAR_EXTENSION))
}

/// A fresh random asset ID, laid out as a version 4 UUID (RFC 9562 §5.4).
pub fn new_id() -> Result<AssetId, getrandom::Error> {
    let mut bytes = [0; 16];
    getrandom::fill(&mut bytes)?;
    bytes[6] = 0x40 | (bytes[6] & 0x0f);
    bytes[8] = 0x80 | (bytes[8] & 0x3f);
    Ok(AssetId::from_bytes(bytes))
}

/// Where the IDs of new sidecars come from (M6 C5): every command that makes sidecars draws from one,
/// so a test can make the same IDs on every run and compare what was written byte for byte.
#[derive(Clone, Debug)]
pub enum IdSource {
    /// The OS's randomness, [`new_id`]: what every command uses.
    Random,
    /// A sequence fixed by `seed`, the same on every run and machine, for tests: each ID is the start of
    /// blake3 over the seed and its place in the sequence, laid out as a version 4 UUID as [`new_id`]'s are.
    Seeded { seed: u64, next: u64 },
}

impl IdSource {
    /// A sequence fixed by `seed` ([`Self::Seeded`]).
    pub fn seeded(seed: u64) -> Self {
        Self::Seeded { seed, next: 0 }
    }

    /// The next fresh ID.
    pub fn next_id(&mut self) -> Result<AssetId, MetaError> {
        match self {
            Self::Random => new_id().map_err(MetaError::Entropy),
            Self::Seeded { seed, next } => {
                let mut hasher = blake3::Hasher::new();
                hasher.update(b"sapphire seeded asset id");
                hasher.update(&seed.to_le_bytes());
                hasher.update(&next.to_le_bytes());
                *next += 1;
                let hash = hasher.finalize();
                let mut bytes: [u8; 16] = hash.as_bytes()[..16].try_into().expect("16 of 32 bytes");
                bytes[6] = 0x40 | (bytes[6] & 0x0f);
                bytes[8] = 0x80 | (bytes[8] & 0x3f);
                Ok(AssetId::from_bytes(bytes))
            }
        }
    }
}

/// The ID of sub-asset `name` of the source whose ID is `parent`: [`AssetId::sub_asset`].
pub fn sub_asset_id(parent: AssetId, name: &str) -> AssetId {
    parent.sub_asset(name)
}

/// Sidecars that can't be read, written or trusted.
#[derive(Debug, thiserror::Error)]
pub enum MetaError {
    #[error("{} is not a regular source file", path.display())]
    NotFile { path: PathBuf },
    #[error("sidecar extension must be lowercase: keep exactly one sidecar named {} for {}",
        expected.display(), list(found))]
    SidecarCase { expected: PathBuf, found: Vec<PathBuf> },
    #[error("failed to read {}", path.display())]
    Read {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("{} is not a valid sidecar", path.display())]
    Parse {
        path: PathBuf,
        /// Boxed: RON's errors are large, and every cook result carries this type.
        #[source]
        source: Box<DocumentError>,
    },
    #[error("failed to write {}", path.display())]
    Write {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error(
        "{} and {} hold the same ID {id}; delete the sidecar of the copy to give it a new ID",
        first.display(),
        second.display()
    )]
    DuplicateId { id: AssetId, first: PathBuf, second: PathBuf },
    #[error(
        "no sidecar for {}: create it with an unlocked cook and commit it with its source",
        list(sources)
    )]
    Missing { sources: Vec<PathBuf> },
    #[error(
        "{} {} no sidecar, and {} {} no source. If a source was moved or renamed, move its \
         sidecar with it to keep its ID; otherwise delete the orphaned sidecar",
        list(sources),
        has(sources),
        list(orphaned),
        has(orphaned)
    )]
    Moved { sources: Vec<PathBuf>, orphaned: Vec<PathBuf> },
    #[error(
        "{} is a symbolic link: content must be real files and directories inside the content \
         root, so copy in what it points to",
        path.display()
    )]
    Symlink { path: PathBuf },
    #[error("failed to get randomness for a new asset ID")]
    Entropy(#[source] getrandom::Error),
}

fn list(paths: &[PathBuf]) -> String {
    paths.iter().map(|path| path.display().to_string()).collect::<Vec<_>>().join(", ")
}

fn has(paths: &[PathBuf]) -> &'static str {
    if paths.len() == 1 { "has" } else { "have" }
}

/// Reads a sidecar.
pub fn read(path: &Path) -> Result<AssetMeta, MetaError> {
    let text =
        fs::read_to_string(path).map_err(|source| MetaError::Read { path: path.to_owned(), source })?;
    from_ron(&text).map_err(|source| MetaError::Parse { path: path.to_owned(), source: Box::new(source) })
}

/// Writes `meta` as a new sidecar at `path`. Never replaces a file: returns `false` if one
/// is already there (another cook created it first).
///
/// The sidecar appears whole or not at all (review AP-006). Its text is written to a hidden
/// sibling ([`staging_path`]) that is then hard-linked to `path`: a link, unlike a rename, fails
/// rather than replace a file, so a cook racing another never changes an ID, and the loser reads
/// the winner's complete sidecar. A cook killed mid-write leaves at most the hidden file, which
/// scans skip, never a partial sidecar that every later cook would refuse.
pub(crate) fn create(path: &Path, meta: &AssetMeta) -> Result<bool, MetaError> {
    let text = to_ron(meta).expect("an AssetMeta always serializes");
    create_with(path, text.as_bytes(), |file, bytes| file.write_all(bytes))
}

/// [`create`], writing the staged file's bytes with `write` (a test stands in a writer that
/// dies).
fn create_with(
    path: &Path,
    bytes: &[u8],
    write: impl FnOnce(&mut File, &[u8]) -> io::Result<()>,
) -> Result<bool, MetaError> {
    create_file_with(path, |file| write(file, bytes), |from, to| fs::hard_link(from, to))
        .map_err(|source| MetaError::Write { path: path.to_owned(), source })
}

/// Publishes complete bytes without replacing a concurrent winner. Filesystems must support
/// hard links: an unsupported publication fails without exposing a partial destination.
pub(crate) fn create_file(path: &Path, bytes: &[u8]) -> io::Result<bool> {
    create_file_with(path, |file| file.write_all(bytes), |from, to| fs::hard_link(from, to))
}

fn create_file_with(
    path: &Path,
    write: impl FnOnce(&mut File) -> io::Result<()>,
    publish: impl FnOnce(&Path, &Path) -> io::Result<()>,
) -> io::Result<bool> {
    let (staged, mut file) = staged_file(path)?;
    let written = write(&mut file);
    drop(file);
    let result = written.and_then(|()| match publish(&staged, path) {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => Ok(false),
        Err(error) => Err(error),
    });
    let _ = fs::remove_file(staged);
    result
}

/// Reserves a unique sibling. `create_new` also protects against files left by an earlier
/// process whose PID has since been reused, including hard links to published files.
pub(crate) fn staged_file(path: &Path) -> io::Result<(PathBuf, File)> {
    staged_file_with(path, staging_path)
}

fn staged_file_with(path: &Path, mut next: impl FnMut(&Path) -> PathBuf) -> io::Result<(PathBuf, File)> {
    loop {
        let staged = next(path);
        match OpenOptions::new().write(true).create_new(true).open(&staged) {
            Ok(file) => return Ok((staged, file)),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }
}

/// Atomically replaces a file using a uniquely reserved sibling.
pub(crate) fn replace_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
    replace_file_with(path, |file| file.write_all(bytes))
}

/// Replaces a file after the complete staged write succeeds, cleaning up on every error.
pub(crate) fn replace_file_with(
    path: &Path,
    write: impl FnOnce(&mut File) -> io::Result<()>,
) -> io::Result<()> {
    let (staged, mut file) = staged_file(path)?;
    let written = write(&mut file);
    drop(file);
    let result = written.and_then(|()| fs::rename(&staged, path));
    let _ = fs::remove_file(staged);
    result
}

/// A hidden sibling of `path` to stage a new file in before it takes `path`'s name:
/// `.<name>.<process>-<count>.tmp`. Hidden, so [`SourceTree::scan`] skips it, and unique to the
/// process and the call, so concurrent writers never share one.
pub(crate) fn staging_path(path: &Path) -> PathBuf {
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let mut name = OsString::from(".");
    name.push(path.file_name().unwrap_or_default());
    name.push(format!(".{}-{}.tmp", std::process::id(), COUNT.fetch_add(1, Ordering::Relaxed)));
    path.with_file_name(name)
}

/// How old a staged file is before its writer is taken to be dead: far longer than writing one takes.
const ABANDONED_AFTER: Duration = Duration::from_secs(24 * 60 * 60);

/// Removes the staged file `entry` ([`staging_path`]) if its writer died and left it. Never fails: another cook
/// may have it, and the next sweep comes by.
pub(crate) fn remove_abandoned(entry: &fs::DirEntry) {
    let name = entry.file_name();
    let staged = name.to_str().is_some_and(|name| {
        let made = name.strip_prefix('.').and_then(|name| name.strip_suffix(".tmp"));
        made.and_then(|made| made.rsplit_once('.')?.1.split_once('-')).is_some_and(|(process, count)| {
            [process, count].iter().all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
        })
    });
    let now = UNIX_EPOCH + Duration::from_secs(sapphire_time::calendar_seconds());
    let written = || entry.metadata()?.modified();
    if staged && written().is_ok_and(|written| written + ABANDONED_AFTER < now) {
        let _ = fs::remove_file(entry.path());
    }
}

/// Replaces a test sidecar. Commands splice changes into existing sidecars to preserve comments.
#[cfg(test)]
pub(crate) fn rewrite(path: &Path, meta: &AssetMeta) -> Result<(), MetaError> {
    let text = to_ron(meta).expect("an AssetMeta always serializes");
    let write_error = |source| MetaError::Write { path: path.to_owned(), source };
    replace_file(path, text.as_bytes()).map_err(write_error)
}

/// The source assets and sidecars under a content root.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SourceTree {
    /// Files an importer reads, in path order.
    pub sources: Vec<PathBuf>,
    /// `.meta` files, in path order.
    pub sidecars: Vec<PathBuf>,
}

impl SourceTree {
    /// Walks `root`, skipping hidden files and directories. Files that are neither sources
    /// nor sidecars are ignored.
    ///
    /// A symbolic link under `root`, to a file or a directory, is an error
    /// ([`MetaError::Symlink`]), never followed (review AP-004): a cook reads and creates
    /// sidecars only inside the content root it was given, and a link out of it, or round to
    /// itself, would let it create sidecars elsewhere, cook a tree twice or walk a cycle. Content
    /// from elsewhere is copied in (as `content/third_party/` is). `root` itself may be a link.
    pub fn scan(root: &Path) -> Result<Self, MetaError> {
        let mut tree = Self::default();
        tree.walk(root)?;
        // Validate spelling from directory entries, even if this host would open an uppercase
        // sidecar using its lowercase name. A second spelling could carry a different ID.
        if let Some(path) =
            tree.sidecars.iter().find(|path| path.extension().is_some_and(|ext| ext != SIDECAR_EXTENSION))
        {
            let expected = path.with_extension(SIDECAR_EXTENSION);
            let found = tree
                .sidecars
                .iter()
                .filter(|path| path.with_extension(SIDECAR_EXTENSION) == expected)
                .cloned()
                .collect();
            return Err(MetaError::SidecarCase { expected, found });
        }
        Ok(tree)
    }

    fn walk(&mut self, dir: &Path) -> Result<(), MetaError> {
        let read_error = |source| MetaError::Read { path: dir.to_owned(), source };
        let mut entries =
            fs::read_dir(dir).map_err(read_error)?.collect::<Result<Vec<_>, _>>().map_err(read_error)?;
        entries.sort_by_key(fs::DirEntry::path);
        for entry in entries {
            let path = entry.path();
            let hidden = path.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with('.'));
            if hidden {
                continue;
            }
            // The entry itself, not what a link points to.
            let kind = entry.file_type().map_err(|source| MetaError::Read { path: path.clone(), source })?;
            if kind.is_symlink() {
                return Err(MetaError::Symlink { path });
            }
            if kind.is_dir() {
                self.walk(&path)?;
            } else if !kind.is_file() {
                if is_sidecar(&path) || ImportSettings::for_source(&path).is_some() {
                    return Err(MetaError::NotFile { path });
                }
            } else if is_sidecar(&path) {
                self.sidecars.push(path);
            } else if ImportSettings::for_source(&path).is_some() {
                self.sources.push(path);
            }
        }
        Ok(())
    }
}

/// A source asset and its sidecar.
#[derive(Clone, Debug, PartialEq)]
pub struct SourceAsset {
    pub path: PathBuf,
    pub meta: AssetMeta,
}

/// A source tree's sidecars, as [`resolve`] found and made them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Resolved {
    /// Every source with its sidecar, in the tree's order.
    pub assets: Vec<SourceAsset>,
    /// Sidecars this run created.
    pub created: Vec<PathBuf>,
    /// Sidecars whose source doesn't exist.
    pub orphaned: Vec<PathBuf>,
}

/// Reads the sidecar of every source in `tree`, creating missing ones unless `locked`, and
/// checks the rules in the [module docs](self).
pub fn resolve(tree: &SourceTree, locked: bool) -> Result<Resolved, MetaError> {
    let present: HashSet<&Path> = tree.sidecars.iter().map(PathBuf::as_path).collect();
    // A sidecar whose source exists but no importer reads is left alone: it may belong to an
    // importer this build doesn't have.
    let orphaned: Vec<PathBuf> =
        tree.sidecars.iter().filter(|sidecar| !source_path(sidecar).exists()).cloned().collect();

    let mut metas = Vec::with_capacity(tree.sources.len());
    let mut missing = Vec::new();
    let sidecars: Vec<Option<PathBuf>> = (tree.sources.iter())
        .map(|source| Some(sidecar_path(source)).filter(|sidecar| present.contains(sidecar.as_path())))
        .collect();
    let mut sidecars_read = read_all(sidecars.iter().flatten()).into_iter();
    for (source, sidecar) in tree.sources.iter().zip(&sidecars) {
        if sidecar.is_some() {
            metas.push(Some(sidecars_read.next().expect("one read a sidecar")?));
        } else {
            metas.push(None);
            missing.push(source.clone());
        }
    }
    let mut owners: HashMap<AssetId, PathBuf> = HashMap::new();
    for (source, meta) in tree.sources.iter().zip(&metas) {
        if let Some(meta) = meta {
            claim(&mut owners, meta.id, sidecar_path(source))?;
        }
    }

    if !missing.is_empty() {
        if locked {
            return Err(MetaError::Missing { sources: missing });
        }
        if !orphaned.is_empty() {
            return Err(MetaError::Moved { sources: missing, orphaned });
        }
    }
    let mut created = Vec::new();
    let mut ids = IdSource::Random;
    let mut assets = Vec::with_capacity(tree.sources.len());
    for (source, meta) in tree.sources.iter().zip(metas) {
        let meta = match meta {
            Some(meta) => meta,
            None => {
                let sidecar = sidecar_path(source);
                // From its kind's preset, if a cook gives it one (M6 C5).
                let fresh = crate::preset::for_cook(source, ids.next_id()?)
                    .expect("scanned sources have an importer");
                let meta = if create(&sidecar, &fresh)? {
                    created.push(sidecar.clone());
                    fresh
                } else {
                    read(&sidecar)?
                };
                claim(&mut owners, meta.id, sidecar)?;
                meta
            }
        };
        assets.push(SourceAsset { path: source.clone(), meta });
    }
    Ok(Resolved { assets, created, orphaned })
}

/// Each of `sidecars` read ([`read`]), in their order, on up to eight threads (M6 C11c): the `budget` benchmark's
/// tree has about 4,700, which one thread took a tenth of a second to read and parse in a cook of nothing new.
fn read_all<'a>(sidecars: impl Iterator<Item = &'a PathBuf>) -> Vec<Result<AssetMeta, MetaError>> {
    let sidecars: Vec<&PathBuf> = sidecars.collect();
    let threads = std::thread::available_parallelism().map_or(1, usize::from).min(8);
    let chunk = sidecars.len().div_ceil(threads).max(256);
    std::thread::scope(|scope| {
        let readers: Vec<_> = (sidecars.chunks(chunk))
            .map(|chunk| scope.spawn(move || chunk.iter().map(|sidecar| read(sidecar)).collect::<Vec<_>>()))
            .collect();
        readers.into_iter().flat_map(|reader| reader.join().expect("a sidecar's reader panicked")).collect()
    })
}

/// Records that `sidecar` holds `id`, failing if another sidecar already does.
fn claim(owners: &mut HashMap<AssetId, PathBuf>, id: AssetId, sidecar: PathBuf) -> Result<(), MetaError> {
    match owners.get(&id) {
        Some(first) => Err(MetaError::DuplicateId { id, first: first.clone(), second: sidecar }),
        None => {
            owners.insert(id, sidecar);
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::samples;
    use crate::test_util::TempDir;

    const ID: &str = "4f6b2c1e-8a3d-4e5f-9b7c-0d1e2f3a4b5c";

    fn meta(weld_tolerance: f32) -> AssetMeta {
        let outline = OutlineSettings::with_weld_tolerance(weld_tolerance).unwrap();
        let settings = MeshSettings { outline, ..MeshSettings::default() };
        AssetMeta::new(ID.parse().unwrap(), ImportSettings::Gltf(settings))
    }

    /// Two mesh sources, `a.glb` and `nested/b.gltf`; neither has a sidecar.
    fn tree(dir: &Path) -> [PathBuf; 2] {
        let a = dir.join("a.glb");
        let b = dir.join("nested/b.gltf");
        fs::create_dir_all(b.parent().unwrap()).unwrap();
        fs::write(&a, samples::mannequin_glb()).unwrap();
        fs::write(&b, "{}").unwrap();
        [a, b]
    }

    fn resolve_dir(dir: &Path, locked: bool) -> Result<Resolved, MetaError> {
        resolve(&SourceTree::scan(dir).unwrap(), locked)
    }

    /// The names in `dir`, sorted.
    fn listing(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn mixed_case_sidecars_are_diagnosed_before_resolving_or_creating_ids() {
        let dir = TempDir::new("meta_case");
        let source = dir.path().join("a.glb");
        let upper = dir.path().join("a.glb.META");
        let lower = sidecar_path(&source);
        fs::write(&source, b"").unwrap();
        assert!(create(&upper, &meta(0.002)).unwrap());
        let check = |paths: &[PathBuf]| {
            let error = SourceTree::scan(dir.path()).unwrap_err();
            assert!(
                matches!(&error, MetaError::SidecarCase { expected, found }
                if expected == &lower && found == paths),
                "{error}"
            );
        };
        check(std::slice::from_ref(&upper));
        assert_eq!(listing(dir.path()), ["a.glb", "a.glb.META"]);
        assert_eq!(read(&upper).unwrap(), meta(0.002));
        // On case-sensitive hosts both spellings can be present.
        if create(&lower, &meta(0.003)).unwrap() {
            check(&[upper.clone(), lower.clone()]);
        }
    }

    #[test]
    fn sidecars_are_versioned_documents() {
        let text = to_ron(&meta(0.002)).unwrap();
        let level = |ratio: &str, error: &str| {
            format!(
                "                    (\n                        triangle_ratio: {ratio},\n                        \
                 max_error: {error},\n                    ),\n"
            )
        };
        let expected = format!(
            "(\n    type: \"sapphire::assets::AssetMeta\",\n    version: 1,\n    data: (\n        id: \
             \"{ID}\",\n        importer: Gltf((\n            outline: (\n                \
             weld_tolerance: 0.002,\n            ),\n            lods: (\n                levels: [\n{}{}{}                \
             ],\n                mobile_skip: 1,\n            ),\n            position_format: Unorm16,\n            materials: {{}},\n        )),\n    \
             ),\n)\n",
            level("0.5", "0.002"),
            level("0.25", "0.01"),
            level("0.125", "0.03"),
        );
        assert_eq!(text, expected);
        assert_eq!(from_ron::<AssetMeta>(&text).unwrap(), meta(0.002));

        // Settings may be left out, and must be valid.
        let short = format!(
            r#"(type: "sapphire::assets::AssetMeta", version: 1, data: (id: "{ID}", importer: Gltf(())))"#
        );
        assert_eq!(
            from_ron::<AssetMeta>(&short).unwrap().importer,
            ImportSettings::Gltf(MeshSettings::default())
        );
        let invalid = short.replace("Gltf(())", "Gltf((outline: (weld_tolerance: -1.0)))");
        let error = from_ron::<AssetMeta>(&invalid).unwrap_err();
        assert!(error.to_string().contains("positive, finite"), "{error}");

        // Mesh settings beyond the bake: LODs and the position format.
        let custom = short.replace(
            "Gltf(())",
            "Gltf((lods: (levels: [(triangle_ratio: 0.3, max_error: 0.05)], mobile_skip: 0), \
             position_format: Float32))",
        );
        let settings =
            from_ron::<AssetMeta>(&custom).unwrap().importer.mesh().expect("mesh settings").clone();
        assert_eq!(settings.position_format, PositionFormat::Float32);
        assert_eq!(settings.lods.levels().len(), 1);
        assert_eq!(settings.lods.mobile_skip(), 0);
        assert!(!settings.lods.locks_border(), "borders simplify unless a sidecar locks them");
        let locked = short.replace("Gltf(())", "Gltf((lods: (lock_border: true)))");
        let settings =
            from_ron::<AssetMeta>(&locked).unwrap().importer.mesh().expect("mesh settings").clone();
        assert_eq!(settings.lods, LodSettings::default().lock_border(true));
        assert!(to_ron(&from_ron::<AssetMeta>(&locked).unwrap()).unwrap().contains("lock_border: true"));
        let no_lods = short.replace("Gltf(())", "Gltf((lods: (levels: [])))");
        let settings =
            from_ron::<AssetMeta>(&no_lods).unwrap().importer.mesh().expect("mesh settings").clone();
        assert_eq!(settings.lods, LodSettings::none(), "no levels: nothing for mobile to skip");
        let too_many = short.replace("Gltf(())", "Gltf((lods: (levels: [], mobile_skip: 1)))");
        let error = from_ron::<AssetMeta>(&too_many).unwrap_err();
        assert!(error.to_string().contains("mobile_skip"), "{error}");
        let rising = short.replace(
            "Gltf(())",
            "Gltf((lods: (levels: [(triangle_ratio: 0.5, max_error: 0.1), (triangle_ratio: 0.6, max_error: 0.2)])))",
        );
        assert!(from_ron::<AssetMeta>(&rising).is_err(), "ratios must fall level by level");
    }

    #[test]
    fn output_helpers_only_strip_the_expected_suffix_at_a_character_boundary() {
        type Output = fn(&Path, &str) -> PathBuf;
        let cases: [(&str, Output); 6] = [
            (".variant.ron", variant::output_path),
            (".keypose.ron", keypose::output_path),
            (".material.ron", material::output_path),
            (".moves.ron", moves::output_path),
            (".dialogue.ron", dialogue::output_path),
            (".locale.ron", loc::output_path),
        ];
        for (suffix, output) in cases {
            let valid = format!("森{}", suffix.to_ascii_uppercase());
            assert_eq!(output(Path::new(&valid), "out"), Path::new("森.out"));
            let unexpected = format!("森{}", "x".repeat(suffix.len() - 2));
            assert_eq!(output(Path::new(&unexpected), "out"), PathBuf::from(format!("{unexpected}.out")));
        }
    }

    #[test]
    fn sidecars_sit_next_to_their_source() {
        let source = Path::new("content/samples/mannequin.glb");
        assert_eq!(sidecar_path(source), Path::new("content/samples/mannequin.glb.meta"));
        assert_eq!(source_path(&sidecar_path(source)), source);
        assert!(ImportSettings::for_source(Path::new("model.GLB")).is_some());
        assert_eq!(
            ImportSettings::for_source(Path::new("albedo.png")),
            Some(ImportSettings::Texture(TextureSettings::default()))
        );
        assert!(matches!(
            ImportSettings::for_source(Path::new("sky.EXR")),
            Some(ImportSettings::Texture(TextureSettings { class: TextureClass::Hdr(_), .. }))
        ));
        assert_eq!(
            ImportSettings::for_source(Path::new("characters/skin.material.ron")),
            Some(ImportSettings::Material(MaterialSettings::default()))
        );
        assert!(ImportSettings::for_source(Path::new("tiers.ron")).is_none(), "other RON is not a material");
        assert!(ImportSettings::for_source(Path::new("notes.txt")).is_none());
        assert!(ImportSettings::for_source(Path::new("model.glb.meta")).is_none());
    }

    #[test]
    fn new_ids_are_random_version_4_uuids() {
        let (a, b) = (new_id().unwrap(), new_id().unwrap());
        assert_ne!(a, b);
        for id in [a, b] {
            let text = id.to_string();
            assert_eq!(&text[14..15], "4", "version: {text}");
            assert!("89ab".contains(&text[19..20]), "variant: {text}");
        }
    }

    #[test]
    fn a_seeded_id_source_repeats_and_makes_version_4_uuids() {
        let ids = |seed| {
            let mut source = IdSource::seeded(seed);
            [(); 3].map(|()| source.next_id().unwrap())
        };
        assert_eq!(ids(7), ids(7), "a seed makes the same sequence on every run");
        assert_ne!(ids(7), ids(8));
        let [a, b, c] = ids(7);
        assert!(a != b && b != c && a != c, "a sequence repeats no ID");
        for id in [a, b, c] {
            let text = id.to_string();
            assert_eq!(&text[14..15], "4", "version: {text}");
            assert!("89ab".contains(&text[19..20]), "variant: {text}");
        }
    }

    #[test]
    fn missing_sidecars_are_created_and_existing_ids_never_change() {
        let dir = TempDir::new("meta_create");
        let [a, b] = tree(dir.path());
        let kept = to_ron(&meta(0.002)).unwrap();
        fs::write(sidecar_path(&b), &kept).unwrap();
        fs::write(dir.path().join("notes.txt"), "not an asset").unwrap();
        fs::write(dir.path().join(".hidden.glb"), "skipped").unwrap();

        let first = resolve_dir(dir.path(), false).unwrap();
        assert_eq!(first.created, [sidecar_path(&a)]);
        assert!(first.orphaned.is_empty());
        let [asset_a, asset_b] = &first.assets[..] else { panic!("two assets") };
        assert_eq!((&asset_a.path, &asset_b.path), (&a, &b));
        assert_eq!(asset_b.meta, meta(0.002));
        assert_eq!(asset_a.meta.importer, ImportSettings::Gltf(MeshSettings::default()));
        assert_eq!(read(&sidecar_path(&a)).unwrap(), asset_a.meta, "written as returned");
        assert_eq!(fs::read_to_string(sidecar_path(&b)).unwrap(), kept, "existing sidecars aren't rewritten");

        let second = resolve_dir(dir.path(), true).unwrap();
        assert!(second.created.is_empty());
        assert_eq!(second.assets, first.assets, "IDs are stable across runs");
    }

    #[test]
    fn locked_runs_never_create_sidecars() {
        let dir = TempDir::new("meta_locked");
        let [a, b] = tree(dir.path());
        let Err(MetaError::Missing { sources }) = resolve_dir(dir.path(), true) else {
            panic!("a locked run needs every sidecar");
        };
        assert_eq!(sources, [a.clone(), b]);
        assert!(!sidecar_path(&a).exists());
    }

    #[test]
    fn broken_and_duplicate_sidecars_are_errors() {
        let dir = TempDir::new("meta_errors");
        let [a, b] = tree(dir.path());
        fs::write(sidecar_path(&a), "(type: \"sapphire::assets::AssetMeta\", version: 1, data: (id: \"x\"))")
            .unwrap();
        assert!(
            matches!(resolve_dir(dir.path(), false), Err(MetaError::Parse { path, .. }) if path == sidecar_path(&a))
        );
        assert!(!sidecar_path(&b).exists(), "nothing is created before every sidecar reads");

        let copy = to_ron(&meta(0.002)).unwrap();
        fs::write(sidecar_path(&a), &copy).unwrap();
        fs::write(sidecar_path(&b), &copy).unwrap();
        let Err(MetaError::DuplicateId { id, first, second }) = resolve_dir(dir.path(), false) else {
            panic!("one ID in two sidecars");
        };
        assert_eq!((id.to_string(), first, second), (ID.to_owned(), sidecar_path(&a), sidecar_path(&b)));
        assert_eq!(fs::read_to_string(sidecar_path(&b)).unwrap(), copy, "never rewritten");
    }

    #[test]
    fn moving_a_source_without_its_sidecar_stops_the_cook() {
        let dir = TempDir::new("meta_moved");
        let [a, b] = tree(dir.path());
        resolve_dir(dir.path(), false).unwrap();
        let moved = dir.path().join("renamed.glb");
        fs::rename(&a, &moved).unwrap();

        let Err(MetaError::Moved { sources, orphaned }) = resolve_dir(dir.path(), false) else {
            panic!("a source without a sidecar next to a sidecar without a source");
        };
        assert_eq!((sources, orphaned), (vec![moved.clone()], vec![sidecar_path(&a)]));
        assert!(!sidecar_path(&moved).exists());

        // Moving the sidecar too keeps the ID.
        let id = read(&sidecar_path(&a)).unwrap().id;
        fs::rename(sidecar_path(&a), sidecar_path(&moved)).unwrap();
        let resolved = resolve_dir(dir.path(), true).unwrap();
        assert_eq!(resolved.assets.iter().find(|asset| asset.path == moved).unwrap().meta.id, id);

        // An orphan alone is reported, not an error.
        fs::remove_file(&b).unwrap();
        let resolved = resolve_dir(dir.path(), true).unwrap();
        assert_eq!(resolved.orphaned, [sidecar_path(&b)]);
        assert_eq!(resolved.assets.len(), 1);
    }

    #[test]
    fn concurrent_cooks_agree_on_one_complete_sidecar() {
        // Review AP-006: eight cooks race to create one sidecar, a hundred times over. Before, the
        // losers could read the winner's sidecar before its bytes were written, and fail.
        let dir = TempDir::new("meta_race");
        for round in 0..100 {
            let root = dir.path().join(round.to_string());
            fs::create_dir_all(&root).unwrap();
            let source = root.join("a.glb");
            fs::write(&source, "{}").unwrap();
            let tree = SourceTree::scan(&root).unwrap();
            let start = std::sync::Barrier::new(8);
            let results: Vec<Resolved> = std::thread::scope(|scope| {
                let cooks: Vec<_> = (0..8)
                    .map(|_| {
                        scope.spawn(|| {
                            start.wait();
                            resolve(&tree, false)
                        })
                    })
                    .collect();
                cooks.into_iter().map(|cook| cook.join().unwrap().unwrap()).collect()
            });
            let id = read(&sidecar_path(&source)).unwrap().id;
            assert!(results.iter().all(|resolved| resolved.assets[0].meta.id == id), "round {round}");
            let creators = results.iter().filter(|resolved| !resolved.created.is_empty()).count();
            assert_eq!(creators, 1, "round {round}: one cook creates it");
            assert_eq!(listing(&root), ["a.glb", "a.glb.meta"], "round {round}: no staged file is left");
        }
    }

    #[test]
    fn a_sidecar_write_that_dies_leaves_no_sidecar() {
        // Review AP-006: a cook that dies while writing a new sidecar must not leave a partial
        // one, which every later cook would refuse.
        let dir = TempDir::new("meta_dying_write");
        let [a, b] = tree(dir.path());
        let sidecar = sidecar_path(&a);
        let text = to_ron(&meta(0.002)).unwrap();
        let half = &text.as_bytes()[..text.len() / 2];
        let result = create_with(&sidecar, text.as_bytes(), |file, _| {
            file.write_all(half)?;
            Err(io::Error::other("killed"))
        });
        assert!(matches!(&result, Err(MetaError::Write { path, .. }) if *path == sidecar), "{result:?}");
        assert_eq!(listing(dir.path()), ["a.glb", "nested"], "nothing partial is published or left");

        // A cook killed there leaves its staged file, which scans skip: the next cook creates the
        // sidecar whole.
        let staged = staging_path(&sidecar);
        assert!(staged.file_name().unwrap().to_str().unwrap().starts_with(".a.glb.meta."));
        fs::write(&staged, half).unwrap();
        let resolved = resolve_dir(dir.path(), false).unwrap();
        assert_eq!(resolved.created, [sidecar.clone(), sidecar_path(&b)]);
        assert_eq!(read(&sidecar).unwrap(), resolved.assets[0].meta);
        assert_eq!(resolve_dir(dir.path(), true).unwrap().assets, resolved.assets);
    }

    #[cfg(unix)]
    #[test]
    fn symbolic_links_are_refused_not_followed() {
        // Review AP-004: a link under the root, out of it or round to it, is an error, so nothing
        // outside the root is scanned or gets a sidecar, and no cycle is walked.
        let dir = TempDir::new("meta_symlinks");
        let root = dir.path().join("content");
        let outside = dir.path().join("outside");
        let source = root.join("nested/a.glb");
        fs::create_dir_all(source.parent().unwrap()).unwrap();
        fs::write(&source, "{}").unwrap();
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("external.tga"), "never read").unwrap();
        let links = [
            ("linked", "../outside"),
            ("external.tga", "../outside/external.tga"),
            ("loop", "."),
            ("parent", ".."),
            ("nested/up", ".."),
        ];
        for (name, target) in links {
            let link = root.join(name);
            std::os::unix::fs::symlink(target, &link).unwrap();
            let result = SourceTree::scan(&root);
            assert!(
                matches!(&result, Err(MetaError::Symlink { path }) if *path == link),
                "{name}: {result:?}"
            );
            assert!(result.unwrap_err().to_string().contains("is a symbolic link"));
            fs::remove_file(&link).unwrap();
        }
        assert_eq!(listing(&outside), ["external.tga"], "nothing is created outside the root");

        // Real directories scan as before, a hidden link is skipped as any hidden entry is, and
        // the root itself may be a link.
        std::os::unix::fs::symlink("../outside", root.join(".hidden")).unwrap();
        assert_eq!(SourceTree::scan(&root).unwrap().sources, [source]);
        let alias = dir.path().join("alias");
        std::os::unix::fs::symlink("content", &alias).unwrap();
        assert_eq!(SourceTree::scan(&alias).unwrap().sources, [alias.join("nested/a.glb")]);
    }

    #[test]
    fn a_reused_staging_name_never_truncates_a_published_inode() {
        let dir = TempDir::new("meta_stale_link");
        let published = dir.path().join("published.meta");
        let stale = dir.path().join(".stale.tmp");
        let fresh = dir.path().join(".fresh.tmp");
        fs::write(&published, b"published identity").unwrap();
        fs::hard_link(&published, &stale).unwrap();
        let mut paths = [stale.clone(), fresh.clone()].into_iter();
        let (staged, mut file) = staged_file_with(&published, |_| paths.next().unwrap()).unwrap();
        assert_eq!(staged, fresh);
        file.write_all(b"new identity").unwrap();
        drop(file);
        assert_eq!(fs::read(&published).unwrap(), b"published identity");
        assert_eq!(fs::read(&stale).unwrap(), b"published identity");
    }

    #[test]
    fn unsupported_no_replace_publication_leaves_no_partial_destination() {
        let dir = TempDir::new("meta_unsupported_link");
        let path = dir.path().join("new.meta");
        let error = create_file_with(
            &path,
            |file| file.write_all(b"complete"),
            |staged, target| {
                assert_eq!(fs::read(staged).unwrap(), b"complete");
                assert!(!target.exists());
                Err(io::Error::from(io::ErrorKind::Unsupported))
            },
        )
        .unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::Unsupported);
        assert!(!path.exists());
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn overlapping_replacements_publish_only_complete_distinct_stages() {
        let dir = TempDir::new("meta_overlapping_replace");
        let path = dir.path().join("output");
        fs::write(&path, b"old").unwrap();
        let staged = std::sync::Barrier::new(3);
        let publish = std::sync::Barrier::new(3);
        std::thread::scope(|scope| {
            for byte in [1, 2] {
                let (path, staged, publish) = (&path, &staged, &publish);
                scope.spawn(move || {
                    replace_file_with(path, |file| {
                        file.write_all(&[byte; 32])?;
                        staged.wait();
                        publish.wait();
                        file.write_all(&[byte; 32])
                    })
                    .unwrap()
                });
            }
            staged.wait();
            assert_eq!(fs::read(&path).unwrap(), b"old");
            publish.wait();
        });
        let output = fs::read(&path).unwrap();
        assert!(output == [1; 64] || output == [2; 64]);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[cfg(unix)]
    #[test]
    fn recognized_non_regular_sources_are_rejected_during_scan() {
        let dir = TempDir::new("sock");
        let path = dir.path().join("a.glb");
        let _listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
        assert!(
            matches!(SourceTree::scan(dir.path()), Err(MetaError::NotFile { path: found }) if found == path)
        );
        assert!(!sidecar_path(&path).exists());
    }

    #[test]
    fn creating_a_sidecar_never_replaces_one() {
        let dir = TempDir::new("meta_no_replace");
        let sidecar = dir.path().join("a.glb.meta");
        let kept = to_ron(&meta(0.002)).unwrap();
        fs::write(&sidecar, &kept).unwrap();
        let other = AssetMeta::new(new_id().unwrap(), ImportSettings::Gltf(MeshSettings::default()));
        assert!(!create(&sidecar, &other).unwrap(), "another cook made it first");
        assert_eq!(fs::read_to_string(&sidecar).unwrap(), kept);

        let fresh = dir.path().join("b.glb.meta");
        assert!(create(&fresh, &other).unwrap());
        assert_eq!(read(&fresh).unwrap(), other);
        assert_eq!(listing(dir.path()), ["a.glb.meta", "b.glb.meta"]);

        // Rewriting (explicit commands only) replaces it, staged as creating is.
        rewrite(&sidecar, &other).unwrap();
        assert_eq!(read(&sidecar).unwrap(), other);
        assert_eq!(listing(dir.path()), ["a.glb.meta", "b.glb.meta"], "no staged file is left");
    }
}
