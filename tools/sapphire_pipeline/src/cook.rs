//! Cooking: source assets and their sidecars in, the runtime's cooked files out, through the
//! content cache (spec §5.27).
//!
//! [`cook_dir`] cooks a content tree:
//!
//! 1. Finds the source assets, leaving out the images that map documents read (they are
//!    part of those assets), and resolves their sidecars ([`meta`]), creating missing ones.
//!    Sources whose sidecars say `cook: false` go no further: the report lists them. A map
//!    document that doesn't cook isn't checked, but still leaves out the images it names, so
//!    they don't become textures of their own; if its document doesn't parse, nothing says
//!    which images those are.
//! 2. Plans each asset's output: its path under the content root, mirrored under the output
//!    directory with the cooked format's extension (`samples/mannequin.glb` →
//!    `samples/mannequin.smesh`). Tools read cooked files by these paths; the runtime reads
//!    packs ([`crate::pack`], the stage after this one) and addresses assets by ID. Two assets
//!    may not cook to one path, nor to paths that differ only in case (`tex.png` and `TEX.tga`),
//!    which are one file on macOS's and Windows' default file systems: case is folded with
//!    Unicode's lowercase mapping, and Unicode normalization is left out. The cook fails, naming
//!    both sources, before it changes any output.
//! 3. Removes stale files from the output directory: cooked files no source produces any
//!    more, and temporary files from an interrupted run. Other files are left alone.
//! 4. Keys each asset ([`CacheKey`]) and takes its output from the [`Cache`], or imports,
//!    bakes, validates and cooks it and stores the result. An output is written only when its
//!    bytes change, so a file watcher (hot reload, A8) sees exactly the assets that changed.
//!    Materials read the cooked textures they reference, so they cook after every other asset
//!    but probe grids, which read cooked meshes and materials; their keys depend on those
//!    assets' keys.
//!
//! Each kind of source cooks through a [`Recipe`]: the importer, the cooker and the cooked
//! format, whose versions are part of the cache key:
//!
//! - **Meshes** cook glTF and FBX → `.smesh` (A1, A5, A10): import, outline bake,
//!   [optimization and LODs](crate::optimize), packing, then a read-back of the cooked bytes
//!   through the runtime's own checks. The two cooks differ in the LOD chain: the mobile cook
//!   drops its first levels, for a lower-detail LOD0 and fewer LODs (spec §5.27).
//! - **Textures** cook PNG, TGA and EXR → `.ktx2` (A2), BCn on desktop and ASTC on mobile
//!   ([`texture`]).
//! - **Anime character maps** cook `.facesdf.ron`, `.ramp.ron` and `.ilm.ron` documents →
//!   `.ktx2` (A7): the map a document describes is generated, then cooked as its texture
//!   class ([`character_maps`]).
//! - **Procedural textures** cook `.ptex.ron` documents → `.ktx2` (M5 B1): the surface a document
//!   describes is rasterized as the map its sidecar names, then cooked as that map's texture class
//!   ([`procedural`]).
//! - **Materials** cook `.material.ron` documents → `.smat` (A3), checked against the textures
//!   they reference ([`material`]). A mesh's slots embed the materials the importer generated,
//!   or name the material assets its sidecar binds them to, which must be materials of the same
//!   tree.
//! - **VRM characters** cook `.vrm` → `.smesh` like glTF meshes, plus a `.srig` rig (A6,
//!   [`vrm`]).
//! - **Ambient probe grids** cook `.probes.ron` documents → `.sprobe` (W5, [`probes`]): a bake of
//!   the meshes the document names, lit by their materials under time of day's keys. They read
//!   cooked meshes and materials' sources, so they cook last; their keys depend on those assets'
//!   keys.
//! - **Assemblies** cook `.assembly.ron` documents → `.smesh` like glTF meshes: kit pieces
//!   placed into one mesh in slots of the document's own (M1 X1, [`assembly`]). The pieces'
//!   files are dependencies of the key.
//! - **Skeletons** cook beside every skinned mesh → `.sskel` (M2 N1): the import's joints, which
//!   the mesh's skin names by a derived ID, as a clip does. A mesh or an animation source may share
//!   another source's instead (`skeleton:`, `rig:`).
//! - **Ragdoll profiles** cook beside every skinned source's own skeleton that has a humanoid map → `.sragdoll`
//!   (M6 A13, [`ragdoll`]): bodies, masses and joint limits from that map and the skeleton's rest, changed by
//!   the source's `<name>.ragdoll.ron` if it has one. They read the skeleton and the rig as this cook made
//!   them, so they cook with the meshes sharing a skeleton.
//! - **Body profiles** cook beside every skinned mesh whose skeleton, its own or a shared one, has a humanoid map →
//!   `.sphysique` (M7 I2, [`physique`]): the body's segments, thickness, skin anchors and limits, for contacts and
//!   the solver, changed by the source's `<name>.body.ron` if it has one. They read the skeleton, its ragdoll and
//!   its clips as this cook made them, so they cook after the clips. Each writes a report beside it.
//! - **Clips** cook a glTF's or an FBX's animations and a VRMA's → `.sclip` when its sidecar asks
//!   (M2 N1, [`clip`]), one per animation chosen (`run.glb` → `run.Walk.sclip`) and one more per rig
//!   it retargets to, its target's ID in the file name (`run.Walk.6f8a81b6-29c4-485f-b161-847b001d561f.sclip`). Sources wanted
//!   for their animations alone cook no asset of their own.
//! - **Key-pose documents** cook `.keypose.ron` → `.sclip` (M2 N1, [`keypose`]), for the rigs
//!   their sidecar names.
//! - Key-pose documents, every clip and a mesh sharing a skeleton read skeletons and rigs that
//!   other sources cook, so they cook after every other asset but materials and probe grids; their
//!   keys depend on those assets' keys. Such a mesh cooks before the clips, since a key-pose document
//!   for its rig reads its morph targets.
//! - **Encounter documents** cook `.encounter.ron` → `.sencounter` (M3 B2, [`encounter`]): a zone's fights.
//! - **Enemy documents** cook `.enemy.ron` → `.senemy` (M3 B3, [`enemy`]): one kind of enemy, its brains
//!   compiled against the `.moves.ron` it names, which is its one input besides itself.
//! - **Playable kinds** cook `.playable.ron` → `.splayable` (M5 C8, [`playable`]): one playable kind's
//!   look, reading nothing besides itself, but what it names must be of the right kinds.
//! - **Variants** cook `.variant.ron` → `.svariant` (M6 C9, [`variant`]): a character's costume or skin over its
//!   base mesh, resolved against the base as this cook made it (its slots, its skeleton after the mobile cut, its
//!   slots' materials), so they cook after the materials, before the probe grids.
//! - **Character motions** cook `.motion.ron` → `.smotion` (M5 C4, [`motion`]): a kind's own springs'
//!   tuning, IK weights and cloth, reading nothing besides itself.
//! - **Collider documents** cook `.colliders.ron` → `.scol` (M2 D3, [`colliders`]): a zone's static
//!   collision, checked entry by entry, reading nothing besides themselves.
//! - **Timelines** cook `.timeline.ron` → `.stimeline` (M3 Q1, [`timeline`]), reading nothing besides
//!   themselves: what they play, they name.
//! - **Sounds and cues** cook `.ogg` → `.ssound` and `.cue.ron` documents → `.scue` (M2 E1,
//!   [`audio`]). A cue holds its sounds' IDs, so it reads none of their contents, but they must be
//!   sounds of the tree.
//! - **Fonts** cook `.ttf` and `.otf` → an `.sfont` for each pack that shows them, and `.fontchains.ron`
//!   documents → `.sfontc` (M3 U3, [`font`]). A font reads its license and character sets; chains hold
//!   IDs, so they read no font, but they must be fonts of the tree.
//! - **Move sets** cook `.moves.ron` documents → `.smoves` (M2 G2, [`moves`]): frame data and tables
//!   the simulation reads, checked by move and track. A move that names a clip reads what that clip's
//!   own cook read, its source and its rig (M2 N1), so a set cooks after every clip, and its key depends
//!   on their keys.
//! - **Zones** cook `.zone.ron` documents → `.szone`, a `.smesh` per cell and, if they ask for one, a
//!   `.snav` baked from their colliders (M3 W1 and P1, [`zone`], [`nav`]). Their
//!   cells' meshes merge prefabs, assemblies by their sidecars' IDs, and are keyed by what's in each, so
//!   a save to one placed piece recooks the cells it's in. A `.szone` reads its meshes' bounds, so it
//!   cooks last of all; its key depends on those assets' keys.
//! - **Scripts** cook `.luau` → `.sscript` (M3 L2, [`script`]): one chunk's bytecode, compiled once with a
//!   pinned compiler and refused if it breaks a rule. A `.d.luau` is an editor's, and cooks to nothing.
//! - **Dialogues** cook `.dialogue.ron` → `.sdialogue` (M3 Q2, [`dialogue`]): the graph, its effects and
//!   its conditions' chunk, against the content root's `flags.ron`, which is in each dialogue's key. After
//!   every asset has cooked, the keys they show are checked against every locale's table.
//! - **Localized strings** cook `.ftl` sources and `.locale.ron` documents → `.sloc`, one table per
//!   locale (M3 V2, [`loc`]), reading nothing another asset cooks. After every asset has cooked, the
//!   tables are checked against each other, whatever came from the cache, and the report lists what's
//!   untranslated.
//!
//! A source may cook to more than one asset: its own, and sub-assets, each with its own recipe,
//! output beside the source's (`alicia.smesh`, `alicia.sskel`, `alicia.srig`) and an ID derived
//! from the source's ([`meta::sub_asset_id`]). Each is planned, keyed and cached as an asset of its
//! own, so a report lists it and a pack (A4) can address it; each imports the source itself, but
//! for clips, which share one import (`clip::source`). Which ones a glTF or an FBX has depends on
//! the file (is it skinned? what animations?), so planning reads those.
//!
//! # Threads
//!
//! Assets that read nothing another asset cooks (textures, maps, meshes of their own, a zone's cells,
//! sounds, and the documents that only name others) cook first, on up to four threads (`COOK_WORKERS`),
//! a source's parts together but for a zone's cells, each of which is a whole mesh's work; the rest cook
//! after them, one after another, in the order above. To those first assets nothing has cooked, so one
//! that came to read another's output would fail the same way every time rather than race it. Their
//! keys all come first, so a key's first asset in plan order is the one that cooks, and the others take
//! its output from the cache, as on one thread. Neither a cooked file nor the report depends on the
//! worker count, and a cook fails with the first failure in plan order. A key can come seconds before
//! its cook, and a plan before its keys, so every file a cook reads is held to the first version of it any of them
//! read, to the cook's end and its audit's ([`crate::sources`]): a save in between that a later read meets fails
//! the cook (`SourceChanged`, naming the file) rather than store one version's output under another's key. A save
//! after the last read of a file isn't refused, and the next cook recooks what it went into.
//!
//! Texture encoding is what a cold cook spends its time on, 58% of 17.6 s on the M5. Each worker's
//! encoders cut a large level into strips of whole block rows and encode them on threads of their own
//! (`texture::kernels::strips`, M5 B1), the same bytes as one thread, since every block is fitted from
//! its own texels; four workers alone left most of a ten-core machine idle on the benchmark's 2K maps.
//! astcenc shares two things: it rewrites its angle tables with the same values at every context, a
//! race as C++ counts them, and a pointer to the preset table of a block size, whose value does reach
//! the output; so configs and contexts are made under a write lock, and compression runs under a read
//! lock ([`texture`]'s `encode`). Six cold cooks of each target on four workers under load matched one
//! thread's bytes. Medians of six alternating rounds at a load of 13 to 20 take the desktop cook from
//! 25.4 s to 12.2 s and the mobile cook from 12.3 s to 5.6 s, for the same CPU (OPT-025).
//!
//! What it costs is memory: a texture's cook holds several expanded copies of its image, so besides the
//! worker count what they hold at once is limited (`COOK_MEMORY`). Peak resident size goes from about
//! 680 MiB to about 1040 MiB; eight workers took it to 1328 MiB for a tenth less time.

use std::cell::{OnceCell, RefCell};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;
use std::fs;
use std::io;
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::str::FromStr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock, PoisonError};
use std::thread;

use sapphire_assets::clip::{CLIP_EXTENSION, Clip};
use sapphire_assets::cue::{CUE_EXTENSION, Cue};
use sapphire_assets::effect_sheet::{EffectSheet, SHEET_EXTENSION};
use sapphire_assets::effects::{EFFECTS_EXTENSION, Effects};
use sapphire_assets::font::{FONT_CHAINS_EXTENSION, FONT_EXTENSION, Font, FontChains, UI_FONT_CHAINS};
use sapphire_assets::graph::GRAPH_EXTENSION;
use sapphire_assets::graph::v2::GraphProgram;
use sapphire_assets::material::{AnyMaterialDocument, EnvironmentMaterial, MATERIAL_EXTENSION, Material};
use sapphire_assets::mesh::{MESH_EXTENSION, Mesh, MeshError};
use sapphire_assets::mix::{MIX_EXTENSION, Mix};
use sapphire_assets::motion::{MOTION_EXTENSION, Motion};
use sapphire_assets::probes::{PROBE_GRID_EXTENSION, ProbeGrid};
use sapphire_assets::ragdoll::CookedRagdoll;
use sapphire_assets::reflections::{REFLECTIONS_EXTENSION, ReflectionProbes};
use sapphire_assets::rig::{CharacterRig, HumanBone, RigError};
use sapphire_assets::score::{SCORE_EXTENSION, Score};
use sapphire_assets::skeleton::{Joint, NO_PARENT, SKELETON_EXTENSION, Skeleton};
use sapphire_assets::sound::{SOUND_EXTENSION, Sound};
use sapphire_assets::texture::{TEXTURE_EXTENSION, TEXTURE_VERSION};
use sapphire_assets::texture_level::{TEXTURE_LEVEL_EXTENSION, TextureLevel};
use sapphire_assets::ui::{UI_EXTENSION, UiDocument};
use sapphire_assets::variant::{VARIANT_EXTENSION, Variant};
use sapphire_assets::voice::{VOICE_LINES_EXTENSION, VoiceLines};
use sapphire_assets::{AssetId, AssetKind};
use sapphire_body::Physique;
use sapphire_bytecode::{SCRIPT_EXTENSION, ScriptChunk};
use sapphire_colliders::{COLLIDERS_EXTENSION, ColliderSet};
use sapphire_dialogue::{DIALOGUE_EXTENSION, Dialogue};
use sapphire_moves::{
    BakedTables, ClipMotionDocument, ENEMY_EXTENSION, Enemy, MOVE_SET_EXTENSION, MoveSet, PLAYABLE_EXTENSION,
    Playable,
};
use sapphire_navmesh::{NAVMESH_EXTENSION, NavMesh};
use sapphire_reflect::Versioned;
use sapphire_strings::{STRINGS_EXTENSION, StringTable};
use sapphire_time::Stopwatch;
use sapphire_timeline::{TIMELINE_EXTENSION, Timeline};
use sapphire_zone::grid::CellCoord;
use sapphire_zone::{
    AMBIENCE_EXTENSION, AMBIENT_EXTENSION, Ambience, Ambient, ENCOUNTER_EXTENSION, Encounter,
    FOLIAGE_EXTENSION, Foliage, Place, SCATTER_EXTENSION, SHELTER_EXTENSION, ScatterSet, ShelterTile,
    TERRAIN_LAYERS_EXTENSION, TERRAIN_TILE_EXTENSION, TerrainLayers, TerrainTile, WATER_MESH_EXTENSION,
    WaterMesh, ZONE_EXTENSION, Zone, ZoneDocument, ZoneError,
};

use crate::ambience::{self, AmbienceCookError};
use crate::anim_graph::{self, AnimGraphCookError};
use crate::assembly::{self, AssemblyError, CheckAssembly};
use crate::audio::{self, AudioCookError, SoundSettings};
use crate::authored_levels::{self, LevelError};
use crate::bake::foliage::FoliageError;
use crate::cache::{Cache, CacheError, CacheKey, Dependency, Hashing, KeyInputs, Role, Stage};
use crate::character_maps::{self, MapError, MapKind};
use crate::check::{self, Waived};
use crate::clip::contacts::ContactSettings;
use crate::clip::hinge::{self, HingeOutcome, HingeReport};
use crate::clip::retarget::{self, HumanMap, RetargetOptions, Rig};
use crate::clip::source::{
    ClipSource, ClipSources, joint_remap, joint_remap_cut, remap_cut_tracks, remap_tracks,
};
use crate::clip::{
    self, ClipCookError, ClipOptions, ClipSettings, ClipTarget, EventSettings, ReductionError, SampledClip,
    foot_lock, mirror,
};
use crate::colliders::{self, ColliderCookError};
use crate::dialogue::{self, DialogueCookError, MissingKey, Registry, RegistryError};
use crate::effect_sheet::{self, EffectSheetDocument, SheetCookError};
use crate::effects::{self, EffectsCookError};
use crate::encounter::{self, EncounterCookError};
use crate::enemy::{self, EnemyCookError};
use crate::foliage::{self, FoliageCookError};
use crate::font::{self, FontCookError};
use crate::import::bvh::{self, Capture};
use crate::import::fbx::{self, FbxImportError};
use crate::import::gltf::{self, GltfImportError};
use crate::import::image;
use crate::import::vrm::{self, VrmImportError, VrmSettings};
use crate::import::vrma;
use crate::keypose::{self, KeyPoseError};
use crate::loc::{self, FluentFile, FluentFiles, LocCheckError, LocCookError, LocReport};
use crate::material::{self, MaterialCookError, Referenced, TextureKind};
use crate::merge::{self, GroupPlan, Layout, MergeError, MergeGroup};
use crate::mesh::ImportedMesh;
use crate::mesh::MaterialSlotError;
use crate::meta::{self, ImportSettings, MeshSettings, MetaError, SourceAsset, SourceTree};
use crate::motion::{self, MotionCookError};
use crate::moves::{self, BakeError, MoveSetCookError, TableInput};
use crate::nav;
use crate::physique::{self, PhysiqueCookError};
use crate::playable::{self, PlayableCookError};
use crate::probes::{self, PerCook, ProbeCookError, ProbeInput};
use crate::procedural::{self, ProceduralError};
use crate::ragdoll::{self, RagdollCookError};
use crate::reflections::{self, ReflectionCookError};
use crate::script::{self, ScriptCookError};
use crate::skeleton::{self, JointCap};
use crate::sources::{HeldSource, Sources};
use crate::terrain::{self, LayersCookError};
use crate::texture::{self, CookedTexture, TextureError};
use crate::timeline::{self, MissingString, TimelineCookError};
use crate::timing::{AssetClocks, AssetTime, CookTimings, Phase, Step};
use crate::ui::{self, ScreenCharacters, ScreenError, Screens, UiCookError};
use crate::variant::{self, Attachment, Takes, VariantCookError};
use crate::zone::{self, CookedPlace, ZoneCookError, ZonePlan};
use crate::{bake, optimize};

/// A target cook (spec §2): `desktop` for macOS, Windows and Linux, `mobile` for iOS and
/// Android. A sidecar names one as `Desktop` or `Mobile` (a waiver's `cook`, [`check`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum Cook {
    Desktop,
    Mobile,
}

impl Cook {
    /// Every cook, in a stable order.
    pub const ALL: [Self; 2] = [Self::Desktop, Self::Mobile];

    /// The name used on command lines, in output directories and in cache keys.
    pub fn name(self) -> &'static str {
        match self {
            Self::Desktop => "desktop",
            Self::Mobile => "mobile",
        }
    }

    /// This cook's value of a document's values per cook (a probe grid's spacing, say).
    pub fn pick<T: Copy>(self, value: PerCook<T>) -> T {
        match self {
            Self::Desktop => value.desktop,
            Self::Mobile => value.mobile,
        }
    }
}

impl fmt::Display for Cook {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// Returned when parsing an unknown cook name.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
#[error("unknown cook {0:?}; expected `desktop` or `mobile`")]
pub struct UnknownCook(pub String);

impl FromStr for Cook {
    type Err = UnknownCook;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::ALL.into_iter().find(|cook| cook.name() == s).ok_or_else(|| UnknownCook(s.to_owned()))
    }
}

/// How one kind of source is cooked: the stages that run, and the file they write.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Recipe {
    pub importer: Stage,
    pub cooker: Stage,
    /// The cooked format's own version, so a format change recooks its assets even without a
    /// stage bump.
    pub format: u32,
    /// The cooked file's extension.
    pub extension: &'static str,
}

/// Bake, optimization and LODs, packing and the `.smesh` writer. Bump its version whenever
/// they change output for the same imported mesh. 3: deformation-aware LODs (the review's
/// AP-005): what morph targets move is locked, and skinned meshes simplify in test poses too.
/// 4: a shared skeleton's repeated joint name is an error, where the palette aliased two joints (the
/// review's IMP-001).
/// 5: reject non-finite UV components and overflowing UV extents before quantization.
/// 6: the LOD test poses and the foliage bake turn through `sapphire_math::det`, and generated
/// materials pack through its cosines (M4 C3).
/// 7: meshoptimizer builds without floating-point contraction, the test poses' pivots invert through
/// `sapphire_math::det::mat4_inverse`, and bounds take their zeros' signs from `det::min` and `max`, so a
/// mesh cooks to the same bytes on x86-64 and AArch64 (M4 C6).
/// 8: a hanging vertex of foliage carries its depth below its hang point (M6 G11).
/// 9: distinguish a merged mesh by the generated material IDs it binds.
/// 10: check dropped joint names before cutting a shared skin.
/// 11: keep only the base level when simplification lacks a finite scale or finite attributes.
/// 12: measure collapsed authored triangles as segments and match both signs of zero in rig poses.
pub const MESH_COOKER: Stage = Stage { name: "smesh", version: 12 };

/// What a source's skeleton's ID is derived from.
pub const SKELETON: &str = sapphire_assets::skeleton::SKELETON_SUB_ASSET;

/// An asset every source of a kind cooks to besides its own (see the [module docs](self)).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SubAsset {
    /// Unique among the source's sub-assets, and never changed: the sub-asset's ID is derived
    /// from it.
    pub name: &'static str,
    pub recipe: Recipe,
}

/// Extension of the temporary files outputs are written through.
const TEMP_EXTENSION: &str = "tmp";

impl Recipe {
    /// The recipe for sources read with `settings`.
    pub fn for_settings(settings: &ImportSettings) -> Self {
        match settings {
            ImportSettings::Gltf(_) => Self {
                importer: gltf::IMPORTER,
                cooker: MESH_COOKER,
                format: Mesh::VERSION,
                extension: MESH_EXTENSION,
            },
            ImportSettings::Fbx(_) => Self {
                importer: fbx::IMPORTER,
                cooker: MESH_COOKER,
                format: Mesh::VERSION,
                extension: MESH_EXTENSION,
            },
            ImportSettings::Texture(_) => Self {
                importer: image::IMPORTER,
                cooker: texture::COOKER,
                format: TEXTURE_VERSION,
                extension: TEXTURE_EXTENSION,
            },
            // The importer generates the map as an image, which the texture cooker cooks.
            ImportSettings::CharacterMap(settings, _) => Self {
                importer: settings.kind().importer(),
                cooker: texture::COOKER,
                format: TEXTURE_VERSION,
                extension: TEXTURE_EXTENSION,
            },
            // The rasterizer makes the map as an image, which the texture cooker cooks.
            ImportSettings::ProceduralTexture(_) => Self {
                importer: procedural::IMPORTER,
                cooker: texture::COOKER,
                format: TEXTURE_VERSION,
                extension: TEXTURE_EXTENSION,
            },
            ImportSettings::Material(_) => Self {
                importer: material::IMPORTER,
                cooker: material::COOKER,
                format: Material::VERSION,
                extension: MATERIAL_EXTENSION,
            },
            ImportSettings::Vrm(_) => Self {
                importer: vrm::IMPORTER,
                cooker: MESH_COOKER,
                format: Mesh::VERSION,
                extension: MESH_EXTENSION,
            },
            ImportSettings::ProbeGrid(_) => Self {
                importer: probes::IMPORTER,
                cooker: probes::COOKER,
                format: ProbeGrid::VERSION,
                extension: PROBE_GRID_EXTENSION,
            },
            ImportSettings::Assembly(_) => Self {
                importer: assembly::IMPORTER,
                cooker: MESH_COOKER,
                format: Mesh::VERSION,
                extension: MESH_EXTENSION,
            },
            ImportSettings::KeyPose(_) => Self {
                importer: keypose::IMPORTER,
                cooker: clip::COOKER,
                format: Clip::VERSION,
                extension: CLIP_EXTENSION,
            },
            ImportSettings::Colliders(_) => Self {
                importer: colliders::IMPORTER,
                cooker: colliders::COOKER,
                format: ColliderSet::VERSION,
                extension: COLLIDERS_EXTENSION,
            },
            ImportSettings::Timeline(_) => Self {
                importer: timeline::IMPORTER,
                cooker: timeline::COOKER,
                format: Timeline::VERSION,
                extension: TIMELINE_EXTENSION,
            },
            ImportSettings::Dialogue(_) => Self {
                importer: dialogue::IMPORTER,
                cooker: dialogue::COOKER,
                format: Dialogue::VERSION,
                extension: DIALOGUE_EXTENSION,
            },
            ImportSettings::Encounter(_) => Self {
                importer: encounter::IMPORTER,
                cooker: encounter::COOKER,
                format: Encounter::VERSION,
                extension: ENCOUNTER_EXTENSION,
            },
            ImportSettings::Enemy(_) => Self {
                importer: enemy::IMPORTER,
                cooker: enemy::COOKER,
                format: Enemy::VERSION,
                extension: ENEMY_EXTENSION,
            },
            ImportSettings::Playable(_) => Self {
                importer: playable::IMPORTER,
                cooker: playable::COOKER,
                format: Playable::VERSION,
                extension: PLAYABLE_EXTENSION,
            },
            ImportSettings::Motion(_) => Self {
                importer: motion::IMPORTER,
                cooker: motion::COOKER,
                format: Motion::VERSION,
                extension: MOTION_EXTENSION,
            },
            ImportSettings::Effects(_) => Self {
                importer: effects::IMPORTER,
                cooker: effects::COOKER,
                format: Effects::VERSION,
                extension: EFFECTS_EXTENSION,
            },
            ImportSettings::EffectSheet(_) => Self {
                importer: effect_sheet::IMPORTER,
                cooker: effect_sheet::COOKER,
                format: EffectSheet::VERSION,
                extension: SHEET_EXTENSION,
            },
            ImportSettings::Ambience(_) => Self {
                importer: ambience::IMPORTER,
                cooker: ambience::COOKER,
                format: Ambience::VERSION,
                extension: AMBIENCE_EXTENSION,
            },
            ImportSettings::Foliage(_) => Self {
                importer: foliage::IMPORTER,
                cooker: foliage::COOKER,
                format: Foliage::VERSION,
                extension: FOLIAGE_EXTENSION,
            },
            ImportSettings::Variant(_) => Self {
                importer: variant::IMPORTER,
                cooker: variant::COOKER,
                format: Variant::VERSION,
                extension: VARIANT_EXTENSION,
            },
            // A terrain document and its tiles have no asset of their own: this is what their zone cooks of them.
            ImportSettings::Terrain(_) => {
                Self { importer: terrain::DOCUMENT_IMPORTER, ..Self::zone_terrain_tile() }
            }
            ImportSettings::TerrainTile(_) => {
                Self { importer: terrain::TILE_IMPORTER, ..Self::zone_terrain_tile() }
            }
            // A tile of foliage strokes has no asset of its own either: what its zone cooks of it is a scatter set.
            ImportSettings::FoliageTile(_) => {
                Self { importer: foliage::TILE_IMPORTER, ..Self::zone_scatter() }
            }
            ImportSettings::TerrainLayers(_) => Self {
                importer: terrain::LAYERS_IMPORTER,
                cooker: terrain::LAYERS_COOKER,
                format: TerrainLayers::VERSION,
                extension: TERRAIN_LAYERS_EXTENSION,
            },
            ImportSettings::Sound(_) => Self {
                importer: audio::SOUND_IMPORTER,
                cooker: audio::SOUND_COOKER,
                format: Sound::VERSION,
                extension: SOUND_EXTENSION,
            },
            ImportSettings::Cue(_) => Self {
                importer: audio::CUE_IMPORTER,
                cooker: audio::CUE_COOKER,
                format: Cue::VERSION,
                extension: CUE_EXTENSION,
            },
            ImportSettings::Score(_) => Self {
                importer: audio::SCORE_IMPORTER,
                cooker: audio::SCORE_COOKER,
                format: Score::VERSION,
                extension: SCORE_EXTENSION,
            },
            ImportSettings::VoiceLines(_) => Self {
                importer: audio::VOICE_IMPORTER,
                cooker: audio::VOICE_COOKER,
                format: VoiceLines::VERSION,
                extension: VOICE_LINES_EXTENSION,
            },
            ImportSettings::Mix(_) => Self {
                importer: audio::MIX_IMPORTER,
                cooker: audio::MIX_COOKER,
                format: Mix::VERSION,
                extension: MIX_EXTENSION,
            },
            ImportSettings::Font(_) => Self {
                importer: font::IMPORTER,
                cooker: font::COOKER,
                format: Font::VERSION,
                extension: FONT_EXTENSION,
            },
            ImportSettings::FontChains(_) => Self {
                importer: font::CHAINS_IMPORTER,
                cooker: font::CHAINS_COOKER,
                format: FontChains::VERSION,
                extension: FONT_CHAINS_EXTENSION,
            },
            ImportSettings::MoveSet(_) => Self {
                importer: moves::IMPORTER,
                cooker: moves::COOKER,
                format: MoveSet::VERSION,
                extension: MOVE_SET_EXTENSION,
            },
            ImportSettings::AnimGraph(_) => Self {
                importer: anim_graph::IMPORTER,
                cooker: anim_graph::COOKER,
                format: GraphProgram::VERSION,
                extension: GRAPH_EXTENSION,
            },
            ImportSettings::Ui(_) => Self {
                importer: ui::IMPORTER,
                cooker: ui::COOKER,
                format: UiDocument::VERSION,
                extension: UI_EXTENSION,
            },
            // Fluent sources have no asset of their own: this is their locale's table.
            ImportSettings::Fluent(_) | ImportSettings::Locale(_) => Self {
                importer: loc::IMPORTER,
                cooker: loc::COOKER,
                format: StringTable::VERSION,
                extension: STRINGS_EXTENSION,
            },
            ImportSettings::Script(_) => Self {
                importer: script::IMPORTER,
                cooker: script::COOKER,
                format: ScriptChunk::VERSION,
                extension: SCRIPT_EXTENSION,
            },
            ImportSettings::GltfClips(_) => Self::gltf_clip(),
            ImportSettings::FbxClips(_) => Self::fbx_clip(),
            ImportSettings::Vrma(_) => Self { importer: vrma::IMPORTER, ..Self::gltf_clip() },
            ImportSettings::Bvh(_) => Self { importer: bvh::IMPORTER, ..Self::gltf_clip() },
            ImportSettings::Zone(_) => Self {
                importer: zone::IMPORTER,
                cooker: zone::COOKER,
                format: Zone::VERSION,
                extension: ZONE_EXTENSION,
            },
        }
    }

    /// The recipe of a skeleton beside a mesh cooked with this recipe.
    fn skeleton(self) -> Self {
        Self {
            importer: self.importer,
            cooker: clip::SKELETON_COOKER,
            format: Skeleton::VERSION,
            extension: SKELETON_EXTENSION,
        }
    }

    /// The recipe of a level above a texture's tail, beside the texture cooked with this recipe.
    fn texture_level(self) -> Self {
        Self { format: TextureLevel::VERSION, extension: TEXTURE_LEVEL_EXTENSION, ..self }
    }

    /// The recipe of a merge group's atlas beside a mesh (M5 L15).
    fn merged_map() -> Self {
        Self {
            importer: merge::ATLAS_IMPORTER,
            cooker: texture::COOKER,
            format: TEXTURE_VERSION,
            extension: TEXTURE_EXTENSION,
        }
    }

    /// The recipe of a map of a tree kind's impostor atlas beside its foliage document (M6 W16).
    fn impostor_map() -> Self {
        Self {
            importer: foliage::ATLAS_IMPORTER,
            cooker: texture::COOKER,
            format: TEXTURE_VERSION,
            extension: TEXTURE_EXTENSION,
        }
    }

    /// The recipe of a merge group's material beside a mesh (M5 L15).
    fn merged_material() -> Self {
        Self {
            importer: merge::MATERIAL_IMPORTER,
            cooker: material::COOKER,
            format: Material::VERSION,
            extension: MATERIAL_EXTENSION,
        }
    }

    /// The recipe of a zone's proxy for a cell (M6 J7b).
    fn zone_proxy() -> Self {
        Self {
            importer: zone::proxy::PROXY_IMPORTER,
            cooker: MESH_COOKER,
            format: Mesh::VERSION,
            extension: MESH_EXTENSION,
        }
    }

    /// The recipe of a palette of a zone's proxies' material (M6 J7b).
    fn proxy_palette() -> Self {
        Self {
            importer: zone::proxy::PALETTE_IMPORTER,
            cooker: texture::COOKER,
            format: TEXTURE_VERSION,
            extension: TEXTURE_EXTENSION,
        }
    }

    /// The recipe of a zone's proxies' material (M6 J7b).
    fn proxy_material() -> Self {
        Self {
            importer: zone::proxy::MATERIAL_IMPORTER,
            cooker: material::COOKER,
            format: Material::VERSION,
            extension: MATERIAL_EXTENSION,
        }
    }

    /// The recipe of a zone's merged mesh for a place.
    fn zone_cell() -> Self {
        Self {
            importer: zone::CELL_IMPORTER,
            cooker: MESH_COOKER,
            format: Mesh::VERSION,
            extension: MESH_EXTENSION,
        }
    }

    /// The recipe of a zone's reflection probes.
    fn zone_reflections() -> Self {
        Self {
            importer: reflections::IMPORTER,
            cooker: reflections::COOKER,
            format: ReflectionProbes::VERSION,
            extension: REFLECTIONS_EXTENSION,
        }
    }

    /// The recipe of a zone's ambient characters (M5 C10).
    fn zone_ambient() -> Self {
        Self {
            importer: zone::IMPORTER,
            cooker: zone::AMBIENT_COOKER,
            format: Ambient::VERSION,
            extension: AMBIENT_EXTENSION,
        }
    }

    /// The recipe of a zone's scatter set for a cell (M6 G1a).
    fn zone_scatter() -> Self {
        Self {
            importer: foliage::IMPORTER,
            cooker: zone::scatter::SCATTER_COOKER,
            format: ScatterSet::VERSION,
            extension: SCATTER_EXTENSION,
        }
    }

    /// The recipe of a zone's shelter tile for a cell (M6 W6).
    fn zone_shelter() -> Self {
        Self {
            importer: zone::IMPORTER,
            cooker: zone::shelter::SHELTER_COOKER,
            format: ShelterTile::VERSION,
            extension: SHELTER_EXTENSION,
        }
    }

    /// The recipe of a zone's tile for a cell of its terrain (M6 W12a).
    fn zone_terrain_tile() -> Self {
        Self {
            importer: terrain::TILE_IMPORTER,
            cooker: zone::terrain::TERRAIN_COOKER,
            format: TerrainTile::VERSION,
            extension: TERRAIN_TILE_EXTENSION,
        }
    }

    /// The recipe of a zone's colliders with its trees' trunks joined (M6 G1b).
    fn zone_trunks() -> Self {
        Self {
            importer: colliders::IMPORTER,
            cooker: zone::trunks::TRUNKS_COOKER,
            format: ColliderSet::VERSION,
            extension: COLLIDERS_EXTENSION,
        }
    }

    /// The recipe of a zone's drawn surface of a lake or a river (M6 W3a).
    fn zone_water() -> Self {
        Self {
            importer: zone::IMPORTER,
            cooker: zone::water::WATER_COOKER,
            format: WaterMesh::VERSION,
            extension: WATER_MESH_EXTENSION,
        }
    }

    /// The recipe of a zone's navmesh.
    fn zone_navigation() -> Self {
        Self {
            importer: nav::IMPORTER,
            cooker: nav::COOKER,
            format: NavMesh::VERSION,
            extension: NAVMESH_EXTENSION,
        }
    }

    /// The recipe of a clip from a glTF's animation.
    fn gltf_clip() -> Self {
        Self {
            importer: gltf::clips::IMPORTER,
            cooker: clip::COOKER,
            format: Clip::VERSION,
            extension: CLIP_EXTENSION,
        }
    }

    /// The recipe of a clip from an FBX's animation stack.
    fn fbx_clip() -> Self {
        Self { importer: fbx::clips::IMPORTER, ..Self::gltf_clip() }
    }

    /// This recipe of a clip, retargeted onto another rig.
    fn retargeted(self) -> Self {
        Self { cooker: retarget::COOKER, ..self }
    }

    /// Where a source at `relative` cooks to, relative to the output root: its path with the
    /// cooked extension in place of the source's (`samples/mannequin.glb` →
    /// `samples/mannequin.smesh`, `skin.material.ron` → `skin.smat`, `courtyard.probes.ron` →
    /// `courtyard.sprobe`, `arena.colliders.ron` → `arena.scol`, `fighter.moves.ron` → `fighter.smoves`,
    /// `ui.fontchains.ron` → `ui.sfontc`, `brick.color.ptex.ron` → `brick.color.ktx2`).
    pub fn output_path(&self, relative: &Path) -> PathBuf {
        if material::is_source(relative) {
            material::output_path(relative, self.extension)
        } else if probes::is_source(relative) {
            probes::output_path(relative, self.extension)
        } else if assembly::is_source(relative) {
            assembly::output_path(relative, self.extension)
        } else if keypose::is_source(relative) {
            keypose::output_path(relative, self.extension)
        } else if colliders::is_source(relative) {
            colliders::output_path(relative, self.extension)
        } else if encounter::is_source(relative) {
            encounter::output_path(relative, self.extension)
        } else if enemy::is_source(relative) {
            enemy::output_path(relative, self.extension)
        } else if playable::is_source(relative) {
            playable::output_path(relative, self.extension)
        } else if motion::is_source(relative) {
            motion::output_path(relative, self.extension)
        } else if variant::is_source(relative) {
            variant::output_path(relative, self.extension)
        } else if terrain::is_layers_source(relative) {
            terrain::layers_output_path(relative, self.extension)
        } else if effects::is_source(relative) {
            effects::output_path(relative, self.extension)
        } else if effect_sheet::is_source(relative) {
            effect_sheet::output_path(relative, self.extension)
        } else if foliage::is_source(relative) {
            foliage::output_path(relative, self.extension)
        } else if ambience::is_source(relative) {
            ambience::output_path(relative, self.extension)
        } else if audio::is_cue_source(relative) {
            audio::cue_output_path(relative, self.extension)
        } else if audio::is_score_source(relative) {
            audio::score_output_path(relative, self.extension)
        } else if audio::is_voice_source(relative) {
            audio::voice_output_path(relative, self.extension)
        } else if audio::is_mix_source(relative) {
            audio::mix_output_path(relative, self.extension)
        } else if font::is_chains_source(relative) {
            font::chains_output_path(relative, self.extension)
        } else if ui::is_source(relative) {
            ui::output_path(relative, self.extension)
        } else if moves::is_source(relative) {
            moves::output_path(relative, self.extension)
        } else if anim_graph::is_source(relative) {
            anim_graph::output_path(relative, self.extension)
        } else if zone::is_source(relative) {
            zone::output_path(relative, self.extension)
        } else if loc::is_locale_source(relative) {
            loc::output_path(relative, self.extension)
        } else if timeline::is_source(relative) {
            timeline::output_path(relative, self.extension)
        } else if dialogue::is_source(relative) {
            dialogue::output_path(relative, self.extension)
        } else if procedural::is_source(relative) {
            procedural::output_path(relative, self.extension)
        } else {
            relative.with_extension(self.extension)
        }
    }
}

/// Errors from cooking. Each names the file it concerns.
#[derive(Debug, thiserror::Error)]
pub enum CookError {
    #[error("{} has non-finite UV coordinates at vertex {vertex}", path.display())]
    NonFiniteUv { path: PathBuf, vertex: usize },
    #[error("{} is not a supported mesh source (expected .gltf, .glb, .fbx or .vrm)", path.display())]
    UnsupportedSource { path: PathBuf },
    #[error(transparent)]
    Meta(#[from] MetaError),
    /// A file was saved between two reads of it ([`crate::sources`]): the next cook starts over with what's there.
    #[error("{} changed during the cook; cook again", path.display())]
    SourceChanged { path: PathBuf },
    #[error(
        "{} recooked from {} isn't what the cache holds under its key: importer `{}` (version {}) or cooker `{}` \
         (version {}) may have a missing key input or a missing version bump",
        output.display(),
        path.display(),
        importer.name,
        importer.version,
        cooker.name,
        cooker.version
    )]
    StaleStage { path: PathBuf, output: PathBuf, importer: Stage, cooker: Stage },
    #[error("failed to import {}", path.display())]
    Import {
        path: PathBuf,
        #[source]
        source: GltfImportError,
    },
    #[error("failed to import FBX {}", path.display())]
    Fbx {
        path: PathBuf,
        /// Boxed, as VRM errors are.
        #[source]
        source: Box<FbxImportError>,
    },
    #[error("{}'s authored LODs can't cook", path.display())]
    AuthoredLevels {
        path: PathBuf,
        #[source]
        source: Box<LevelError>,
    },
    #[error("{} can't cook authored LODs (`lods: (authored: true)`): {why}", path.display())]
    AuthoredLevelsUnsupported { path: PathBuf, why: &'static str },
    #[error("failed to assemble {}", path.display())]
    Assembly {
        path: PathBuf,
        /// Boxed: document and glTF errors are large, and every cook result carries this type.
        #[source]
        source: Box<AssemblyError>,
    },
    #[error("failed to import VRM {}", path.display())]
    Vrm {
        path: PathBuf,
        /// Boxed: glTF and JSON errors are large, and every cook result carries this type.
        #[source]
        source: Box<VrmImportError>,
    },
    #[error("can't cut the skeleton of {} to its cap", path.display())]
    Skeleton {
        path: PathBuf,
        #[source]
        source: skeleton::CutError,
    },
    #[error("failed to cook clip or skeleton from {}", path.display())]
    Clip {
        path: PathBuf,
        /// Boxed, as VRM errors are.
        #[source]
        source: Box<ClipCookError>,
    },
    #[error("cooked rig from {} is invalid", path.display())]
    InvalidRig {
        path: PathBuf,
        #[source]
        source: RigError,
    },
    #[error("failed to cook texture {}", path.display())]
    Texture {
        path: PathBuf,
        /// Boxed: decoder and encoder errors are large, and every cook result carries this type.
        #[source]
        source: Box<TextureError>,
    },
    #[error("failed to cook character map {}", path.display())]
    Map {
        path: PathBuf,
        /// Boxed, as texture errors are.
        #[source]
        source: Box<MapError>,
    },
    #[error("failed to cook procedural texture {}", path.display())]
    Procedural {
        path: PathBuf,
        /// Boxed, as texture errors are.
        #[source]
        source: Box<ProceduralError>,
    },
    #[error("cooked mesh from {} is invalid", path.display())]
    Invalid {
        path: PathBuf,
        #[source]
        source: MeshError,
    },
    #[error("failed to merge the materials of {}", path.display())]
    Merge {
        path: PathBuf,
        #[source]
        source: Box<MergeError>,
    },
    #[error("failed to cook material {}", path.display())]
    Material {
        path: PathBuf,
        /// Boxed: document errors are large, and every cook result carries this type.
        #[source]
        source: Box<MaterialCookError>,
    },
    #[error("failed to bake the foliage of {}", path.display())]
    Foliage {
        path: PathBuf,
        #[source]
        source: FoliageError,
    },
    #[error("failed to bake probe grid {}", path.display())]
    ProbeGrid {
        path: PathBuf,
        /// Boxed, as material errors are.
        #[source]
        source: Box<ProbeCookError>,
    },
    #[error("failed to read what the shelter of zone {} measures", path.display())]
    Shelter {
        path: PathBuf,
        #[source]
        source: Box<ProbeCookError>,
    },
    #[error("failed to bake the reflection probes of zone {}", path.display())]
    Reflections {
        path: PathBuf,
        #[source]
        source: Box<ReflectionCookError>,
    },
    #[error("failed to cook collider document {}", path.display())]
    Colliders {
        path: PathBuf,
        /// Boxed, as material errors are.
        #[source]
        source: Box<ColliderCookError>,
    },
    #[error("failed to cook encounter document {}", path.display())]
    Encounter {
        path: PathBuf,
        /// Boxed, as material errors are.
        #[source]
        source: Box<EncounterCookError>,
    },
    #[error("failed to cook enemy document {}", path.display())]
    Enemy {
        path: PathBuf,
        /// Boxed, as material errors are.
        #[source]
        source: Box<EnemyCookError>,
    },
    #[error("enemy {} names {id} in `{field}`, which is not {what} of this content tree that cooks", path.display())]
    EnemyReference { path: PathBuf, field: &'static str, what: &'static str, id: AssetId },
    #[error("failed to cook playable kind {}", path.display())]
    Playable {
        path: PathBuf,
        /// Boxed, as material errors are.
        #[source]
        source: Box<PlayableCookError>,
    },
    #[error("playable kind {} names {id} in `{field}`, which is not {what} of this content tree that cooks", path.display())]
    PlayableReference { path: PathBuf, field: String, what: &'static str, id: AssetId },
    #[error(
        "playable kind {} names variant {id} in `{field}`, whose base {base} isn't the kind's `look.mesh` {mesh}: a \
         kind's looks are variants of its own mesh",
        path.display()
    )]
    PlayableLookBase { path: PathBuf, field: String, id: AssetId, base: AssetId, mesh: AssetId },
    #[error("failed to cook the ragdoll profile of {}", path.display())]
    Ragdoll {
        /// The source's, or its override document's where that is to blame.
        path: PathBuf,
        /// Boxed, as material errors are.
        #[source]
        source: Box<RagdollCookError>,
    },
    #[error("failed to cook the body profile of {}", path.display())]
    Physique {
        /// The source's, or its body document's where that is to blame.
        path: PathBuf,
        /// Boxed, as material errors are.
        #[source]
        source: Box<PhysiqueCookError>,
    },
    #[error("failed to cook variant {} on the {cook} cook", path.display())]
    Variant {
        path: PathBuf,
        cook: Cook,
        /// Boxed, as material errors are.
        #[source]
        source: Box<VariantCookError>,
    },
    #[error("failed to cook terrain layer table {} on the {cook} cook", path.display())]
    TerrainLayers {
        path: PathBuf,
        cook: Cook,
        /// Boxed, as material errors are.
        #[source]
        source: Box<LayersCookError>,
    },
    #[error(
        "{} holds its mesh on joint {joint:?} in `look.held.joint`, which this cook's skeleton cut drops from \
         `look.mesh` (its sidecar's `joints.{cook}`): hold it on a joint that isn't a spring joint",
        path.display()
    )]
    HeldJointCut { path: PathBuf, joint: String, cook: Cook },
    #[error("failed to cook character motion {}", path.display())]
    Motion {
        path: PathBuf,
        /// Boxed, as material errors are.
        #[source]
        source: Box<MotionCookError>,
    },
    #[error("failed to cook effects library {}", path.display())]
    Effects {
        path: PathBuf,
        /// Boxed, as material errors are.
        #[source]
        source: Box<EffectsCookError>,
    },
    #[error("failed to cook effect sheet {}", path.display())]
    EffectSheet {
        path: PathBuf,
        /// Boxed, as material errors are.
        #[source]
        source: Box<SheetCookError>,
    },
    /// An effects library's emitter names an asset that isn't an effect sheet (M6 N4a).
    #[error(
        "effects library {}: emitter `{emitter}` names {id} as its sheet, which is no effect sheet's document",
        path.display()
    )]
    NotASheet { path: PathBuf, emitter: String, id: AssetId },
    #[error("failed to cook ambience document {}", path.display())]
    Ambience {
        path: PathBuf,
        #[source]
        source: Box<AmbienceCookError>,
    },
    #[error("failed to cook foliage document {}", path.display())]
    FoliageDocument {
        path: PathBuf,
        /// Boxed, as material errors are.
        #[source]
        source: Box<FoliageCookError>,
    },
    #[error("foliage document {} names {id} in `{field}`, which must be a static mesh baked with `foliage` and drawing a foliage material on LOD0", path.display())]
    FoliageReference { path: PathBuf, field: String, id: AssetId },
    #[error("failed to cook locale {}", path.display())]
    Locale {
        path: PathBuf,
        /// Boxed, as material errors are.
        #[source]
        source: Box<LocCookError>,
    },
    #[error("localized strings can't ship as they are")]
    Localization(#[from] Box<LocCheckError>),
    #[error("failed to cook timeline {}", path.display())]
    Timeline {
        path: PathBuf,
        /// Boxed, as material errors are.
        #[source]
        source: Box<TimelineCookError>,
    },
    #[error("timeline {} shows a string no table holds", path.display())]
    TimelineKey {
        path: PathBuf,
        /// Boxed, as material errors are.
        #[source]
        source: Box<MissingString>,
    },
    #[error("failed to cook dialogue {}", path.display())]
    Dialogue {
        path: PathBuf,
        /// Boxed, as material errors are.
        #[source]
        source: Box<DialogueCookError>,
    },
    #[error(transparent)]
    Registry(#[from] Box<RegistryError>),
    #[error("a dialogue can't ship as it is")]
    DialogueKey(#[from] Box<MissingKey>),
    #[error("failed to cook UI document {}", path.display())]
    Ui {
        path: PathBuf,
        /// Boxed, as material errors are.
        #[source]
        source: Box<UiCookError>,
    },
    #[error("a screen can't ship as it is")]
    Screen(#[from] Box<ScreenError>),
    #[error("failed to cook sound, cue, score or voice lines {}", path.display())]
    Audio {
        path: PathBuf,
        /// Boxed, as material errors are.
        #[source]
        source: Box<AudioCookError>,
    },
    #[error("cue {} names {id}, which is not a sound of this content tree that cooks", path.display())]
    NotASound { path: PathBuf, id: AssetId },
    #[error("score {} has segment `{segment}`'s stem `{stem}` play {id}, which is not a sound of this content tree that cooks", path.display())]
    NotAStem { path: PathBuf, segment: String, stem: String, id: AssetId },
    #[error("score {} has a transition's stinger play {id}, which is not a cue of this content tree that cooks", path.display())]
    NotAStinger { path: PathBuf, id: AssetId },
    #[error("voice lines {} say `{key}` with {id}, which is not a cue of this content tree that cooks", path.display())]
    NotALine { path: PathBuf, key: String, id: AssetId },
    #[error(
        "voice lines {} say `{key}` with sound {id}, which has no mouth curve: its sidecar needs `importer: Sound((mouth: true))`",
        path.display()
    )]
    LineWithoutMouth { path: PathBuf, key: String, id: AssetId },
    #[error("failed to cook zone {}", path.display())]
    Zone {
        path: PathBuf,
        /// Boxed, as material errors are.
        #[source]
        source: Box<ZoneCookError>,
    },
    #[error("zone {} names {id} in `{field}`, which is not {what} of this content tree that cooks", path.display())]
    ZoneReference { path: PathBuf, field: String, what: &'static str, id: AssetId },
    /// What an entry one of a zone's layers holds can't cook (M6 T8b): refused by the layer's file, the field by
    /// the entry's own index there, the zone named too.
    #[error("failed to cook zone {}, by its layer {named:?}", zone.display())]
    ZoneLayer {
        zone: PathBuf,
        /// As the zone names it.
        named: String,
        layer: PathBuf,
        #[source]
        source: Box<ZoneCookError>,
    },
    #[error("failed to cook font or font chains {}", path.display())]
    Font {
        path: PathBuf,
        /// Boxed, as material errors are.
        #[source]
        source: Box<FontCookError>,
    },
    #[error("font chains {} name {id}, which is not a font of this content tree that cooks", path.display())]
    NotAFont { path: PathBuf, id: AssetId },
    #[error("failed to cook move set {}", path.display())]
    MoveSet {
        path: PathBuf,
        /// Boxed, as material errors are.
        #[source]
        source: Box<MoveSetCookError>,
    },
    #[error("failed to cook script {}", path.display())]
    Script {
        path: PathBuf,
        /// Boxed, as material errors are.
        #[source]
        source: Box<ScriptCookError>,
    },
    #[error("failed to cook animation graph {}", path.display())]
    AnimGraph {
        path: PathBuf,
        /// Boxed, as material errors are.
        #[source]
        source: Box<AnimGraphCookError>,
    },
    #[error(
        "animation graph {} names {id} (`{name}`), which is not a clip of this content tree that cooks \
         (on a key-pose document, `target` names a rig of its sidecar's `also`, and no `target` its `rig`)",
        path.display()
    )]
    NotAClip { path: PathBuf, name: String, id: AssetId },
    #[error("failed to resolve the material slots of {}", path.display())]
    MaterialSlot {
        path: PathBuf,
        #[source]
        source: MaterialSlotError,
    },
    #[error(
        "{} binds material slot {slot:?} to {id}, which is not a material document of this content tree",
        path.display()
    )]
    NotAMaterial { path: PathBuf, slot: String, id: AssetId },
    #[error("{} and {} would both cook to {}", first.display(), second.display(), output.display())]
    OutputCollision { first: PathBuf, second: PathBuf, output: PathBuf },
    #[error(
        "{} and {} would cook to {} and {}, which differ only in case: one file where case doesn't \
         count (macOS's and Windows' default file systems), so rename one of the sources",
        first.display(),
        second.display(),
        outputs[0].display(),
        outputs[1].display()
    )]
    CaseCollision { first: PathBuf, second: PathBuf, outputs: [PathBuf; 2] },
    #[error("cooking {} panicked: {message}", path.display())]
    Panicked { path: PathBuf, message: String },
    #[error("failed to read {}", path.display())]
    Read {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error("failed to write {}", path.display())]
    Write {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
    #[error(transparent)]
    Cache(#[from] CacheError),
}

/// Options for [`cook_dir`].
#[derive(Clone, Copy, Debug)]
pub struct CookOptions<'a> {
    pub cook: Cook,
    /// The content cache's directory. Without one, every asset is cooked.
    pub cache: Option<&'a Path>,
    /// Fail on a source without a sidecar instead of creating one (CI; see [`meta`]).
    pub locked: bool,
    /// Also cook what only an editor reads: each zone's shapes (`zone`'s "Shapes"). Never for the packs an app
    /// ships, which stay as they are without it.
    pub editor: bool,
}

/// What a cook did with one asset.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CookStatus {
    /// Cooked from its source: a cache miss, or no cache.
    Cooked,
    /// Taken from the cache and written to its output.
    Cached,
    /// The output already held the cached bytes, so nothing was written.
    UpToDate,
}

/// One asset of a [`CookReport`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CookedAsset {
    pub id: AssetId,
    pub source: PathBuf,
    pub output: PathBuf,
    pub key: CacheKey,
    /// blake3 of the cooked file's bytes, as written: what the packer keys its encoding by.
    pub output_hash: blake3::Hash,
    pub status: CookStatus,
    /// What its author calls it: a clip's name, or else its source's file name up to the first dot. Only
    /// some kinds carry it into a pack (`crate::pack`).
    pub name: String,
    /// Which texture it is or holds a level of, if any, and what that cooks as: what the cook audit
    /// counts a map's bytes by ([`crate::audit`]).
    pub texture: Option<TextureOf>,
    /// What goes in its pack with it though it reads none of it: a zone's trunks' document colliders (M6 G1b),
    /// which they're joined from and which its `.szone` no longer names, so they ship with their zone and not
    /// in the shared pack ([`crate::pack`]).
    pub ships_with: Vec<AssetId>,
    /// What the cook warns of it that its bytes leave out, on every cook of it, cooked, cached or up to date:
    /// why a ragdoll profile is the cook's none, so its kinds play their authored defeats (M6 A13), or a body
    /// profile is (M7 I2), or what a zone's day or a material breaks of the look rule (M6 W23,
    /// [`zone::look_rule`]), or a spawner that cannot reach its patrol, or which knees and elbows a retarget
    /// can't keep from bending backward, since one of its rigs rests with them bent so
    /// ([`crate::clip::hinge`]). `cook` prints it as
    /// `warning: <source>: <this>`.
    pub warning: Option<String>,
    /// What the cook did to it past its source, when it cooked it here (neither from the cache nor up to
    /// date): how far a probe grid's bake grew its box past its bounds (M6 E3a), or that a body profile holds too
    /// little of its skin (M7 I2), or which knees and elbows a retarget kept from bending past straight
    /// ([`crate::clip::hinge`]). `cook` prints it as `note: <source>: <this>`.
    pub note: Option<String>,
}

/// The texture a cooked asset is, or holds a level of (M5 M3), and its class.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextureOf {
    /// The texture's own asset: the tail of a texture split into levels.
    pub texture: AssetId,
    pub class: TextureKind,
}

impl TextureOf {
    /// What `part` of a source imported with `settings`, as `id`, is as a texture, if it is one.
    fn of(id: AssetId, settings: &ImportSettings, part: &Part) -> Option<Self> {
        match part {
            Part::Own => TextureKind::of(settings).map(|class| Self { texture: id, class }),
            Part::Level { texture, .. } => {
                TextureKind::of(settings).map(|class| Self { texture: *texture, class })
            }
            Part::MergedMap { kind, .. } => Some(Self { texture: id, class: *kind }),
            Part::ProxyMap(map) => Some(Self { texture: id, class: map.kind() }),
            Part::Impostor { map, .. } => Some(Self { texture: id, class: map.kind() }),
            Part::ImpostorLevel { map, texture, .. } => Some(Self { texture: *texture, class: map.kind() }),
            Part::Rig
            | Part::Skeleton
            | Part::Ragdoll
            | Part::Physique
            | Part::Clip { .. }
            | Part::KeyPose { .. }
            | Part::Cell(_)
            | Part::Shape(_)
            | Part::Proxy(_)
            | Part::FontSubset { .. }
            | Part::Navigation
            | Part::Reflections
            | Part::Ambient
            | Part::Scatter(_)
            | Part::Trunks
            | Part::FarTrees
            | Part::Water(_)
            | Part::Terrain(_)
            | Part::ProxyMaterial
            | Part::Shelter(_)
            | Part::MergedMaterial { .. } => None,
        }
    }
}

/// What [`cook_dir`] did.
#[derive(Clone, Debug, Default)]
pub struct CookReport {
    /// Every asset, in source path order.
    pub assets: Vec<CookedAsset>,
    /// Sidecars this run created, to commit with their sources.
    pub created_sidecars: Vec<PathBuf>,
    /// Sidecars whose source doesn't exist.
    pub orphaned_sidecars: Vec<PathBuf>,
    /// Sources whose sidecars keep them out of the cook (`cook: false`, see [`meta`]).
    pub uncooked: Vec<PathBuf>,
    /// Stale files removed from the output directory.
    pub removed: Vec<PathBuf>,
    /// What's untranslated, and what's translated from nothing ([`loc::check()`]).
    pub localization: LocReport,
    /// Every rule a cooked source's sidecar waives on this cook, with its reason, in source path order
    /// ([`check`], M6 C1): a waiver that names the other cook isn't this one's. A cook never judges a source by
    /// the rules: `sapphire_pipeline check` does, and fails on a finding no sidecar waives.
    pub waivers: Vec<Waived>,
    /// How long each phase of the run and each asset took (M6 C12, [`crate::timing`]): for people only, so
    /// nothing a cook writes holds it.
    pub timings: CookTimings,
    /// Each river's reading, in the plan's order of zones and then each zone's cooked water's, by ID (M6 H3a):
    /// what `cook --report` gives a line each.
    pub rivers: Vec<zone::river::RiverLine>,
    /// How the cook came by its files' hashes (M6 C11): by their stat ([`crate::cache::StatCache`]) or by reading and hashing
    /// them, sources and what keys read apart from cooked outputs. For people, like [`Self::timings`].
    pub hashing: Hashing,
    /// How many hits [`cook_dir_verifying`] recooked from their sources and found as the cache holds them.
    pub verified: usize,
    /// The cook's reads, which hold what reads its sources after it, for its audit and its pack's index, to the
    /// versions it cooked ([`crate::sources`]).
    pub sources: Sources,
    /// Every source the cook resolved, with its sidecar as the cook read it, whether it cooks or not.
    pub resolved: Arc<Vec<SourceAsset>>,
}

impl CookReport {
    /// How many assets ended with `status`.
    pub fn count(&self, status: CookStatus) -> usize {
        self.assets.iter().filter(|asset| asset.status == status).count()
    }
}

/// Assets cooking at once, at most: as many as the packer's encoders ([`crate::pack`]), which leaves
/// the host usable during a cook.
const COOK_WORKERS: usize = 4;

/// A worker's stack: what a main thread has on every desktop this runs on (Windows' is set by
/// `.cargo/config.toml`), since importers that ran on one now run here.
const WORKER_STACK: usize = 8 << 20;

/// What the assets cooking at once may hold, as far as they can say beforehand: past four of the largest
/// committed textures (2048 × 2048, 411 MiB each), so only a source near
/// [`image::SOURCE_BUDGET`], whose cook holds several GiB, or a mesh source of some MiB
/// ([`MESH_MEMORY_PER_SOURCE_BYTE`]), makes the others wait.
const COOK_MEMORY: u64 = 4 << 30;

/// What a map document's cook is taken to hold at least, for a document whose inputs don't say, as one of
/// constants doesn't: its images, as large as the largest committed, and the texture they make.
const MAP_MEMORY: u64 = 1 << 30;

/// What a mesh's cook is taken to hold for each byte it reads, at the top of what was measured, so most
/// hold far less and a source of 16 MiB or more runs alone. Peaks per byte: 11 to 16 for a glTF with
/// normals, 59 to 88 for one the importer must make them for, 5 to 44 for FBX by how it's compressed, 5
/// for a VRM with its textures, 175 for the town's assembly, whose shapes are built from numbers, and
/// 234 for a glTF placing one mesh 16 times. Bytes can't see further: more instances of a mesh, or a
/// document of more shapes, hold more than this says.
const MESH_MEMORY_PER_SOURCE_BYTE: u64 = 256;

/// Memory the assets cooking at once share.
struct CookMemory {
    limit: u64,
    free: Mutex<u64>,
    freed: Condvar,
    #[cfg(test)]
    on_wait: Mutex<Option<std::sync::mpsc::Sender<()>>>,
}

impl CookMemory {
    fn new(limit: u64) -> Self {
        Self {
            limit,
            free: Mutex::new(limit),
            freed: Condvar::new(),
            #[cfg(test)]
            on_wait: Mutex::new(None),
        }
    }

    /// A one-shot witness that a worker reached the budget's blocking branch.
    #[cfg(test)]
    fn observe_wait(&self) -> std::sync::mpsc::Receiver<()> {
        let (sender, receiver) = std::sync::mpsc::channel();
        *self.on_wait.lock().unwrap() = Some(sender);
        receiver
    }

    /// Waits until `bytes` are free and holds them. A cook needing more than the limit waits for all of
    /// it, so it runs alone. Nothing holding some waits for more, so every wait ends.
    fn hold(&self, bytes: u64) -> HeldMemory<'_> {
        let bytes = bytes.min(self.limit);
        let mut free = self.free.lock().unwrap_or_else(PoisonError::into_inner);
        while *free < bytes {
            #[cfg(test)]
            if let Some(waiting) = self.on_wait.lock().unwrap().take() {
                let _ = waiting.send(());
            }
            free = self.freed.wait(free).unwrap_or_else(PoisonError::into_inner);
        }
        *free -= bytes;
        HeldMemory { memory: self, bytes }
    }
}

/// Memory held until this drops, a panicking cook's included.
struct HeldMemory<'a> {
    memory: &'a CookMemory,
    bytes: u64,
}

impl Drop for HeldMemory<'_> {
    fn drop(&mut self) {
        *self.memory.free.lock().unwrap_or_else(PoisonError::into_inner) += self.bytes;
        self.memory.freed.notify_all();
    }
}

/// Cooks every source asset under `source_root` into `out_root`, as the [module docs](self)
/// describe.
pub fn cook_dir(
    source_root: &Path,
    out_root: &Path,
    options: &CookOptions<'_>,
) -> Result<CookReport, CookError> {
    let workers = thread::available_parallelism().map_or(1, usize::from).min(COOK_WORKERS);
    cook_dir_on(source_root, out_root, options, workers)
}

/// [`cook_dir`], then recooking a sample of its hits from their sources as `verify` asks (`cook --verify-hits`,
/// M6 C11): a hit whose bytes differ from what its recipe makes now fails the cook with
/// [`CookError::StaleStage`], naming the asset and its stages, one of which should have bumped its version. The
/// sample is the same for the same seed and the same hits. [`CookReport::verified`] counts what was recooked.
pub fn cook_dir_verifying(
    source_root: &Path,
    out_root: &Path,
    options: &CookOptions<'_>,
    verify: VerifyHits,
) -> Result<CookReport, CookError> {
    let workers = thread::available_parallelism().map_or(1, usize::from).min(COOK_WORKERS);
    cook_dir_checked(source_root, out_root, options, workers, &|_| {}, Some(verify))
}

/// How many of a cook's hits [`cook_dir_verifying`] recooks, and the seed that picks them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VerifyHits {
    pub count: usize,
    pub seed: u64,
}

/// [`cook_dir`], on up to `workers` threads.
fn cook_dir_on(
    source_root: &Path,
    out_root: &Path,
    options: &CookOptions<'_>,
    workers: usize,
) -> Result<CookReport, CookError> {
    cook_dir_through(source_root, out_root, options, workers, &|_| {})
}

/// Where a cook has got to, as far as a file saved meanwhile can tell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CookStage {
    /// Which assets there are is decided, from the files as they stood, and none has its key yet.
    Planned,
    /// Clips have cooked, and the move sets that read their sources haven't.
    ClipsCooked,
    /// This asset has cooked, among those that cook one after another: every clip and what comes after them.
    Cooked(AssetId),
}

/// [`cook_dir_on`], calling `reached` at each [`CookStage`], which is where a test saves a file.
fn cook_dir_through(
    source_root: &Path,
    out_root: &Path,
    options: &CookOptions<'_>,
    workers: usize,
    reached: &dyn Fn(CookStage),
) -> Result<CookReport, CookError> {
    cook_dir_checked(source_root, out_root, options, workers, reached, None)
}

/// [`cook_dir_through`], recooking a sample of the cook's hits as `verify` asks ([`cook_dir_verifying`]).
fn cook_dir_checked(
    source_root: &Path,
    out_root: &Path,
    options: &CookOptions<'_>,
    workers: usize,
    reached: &dyn Fn(CookStage),
    verify: Option<VerifyHits>,
) -> Result<CookReport, CookError> {
    let cache = options.cache.map(Cache::new);
    let files = cache.as_ref().map_or_else(Sources::default, |cache| Sources::new(cache.stats()));
    let cooked = cook_held(source_root, out_root, options, workers, reached, verify, cache.as_ref(), &files);
    // Whatever its reader made of it: an importer's error, a check's, or nothing.
    unchanged(&files)?;
    cooked
}

/// Refuses to go on once a file was found changed, whichever asset read it and whatever that made of the error.
fn unchanged(files: &Sources) -> Result<(), CookError> {
    match files.changed() {
        Some(path) => Err(CookError::SourceChanged { path: path.to_owned() }),
        None => Ok(()),
    }
}

/// [`cook_dir_checked`], its sources read through `files` ([`crate::sources`]).
#[expect(clippy::too_many_arguments, reason = "a cook's arguments, and what it opened for them")]
fn cook_held(
    source_root: &Path,
    out_root: &Path,
    options: &CookOptions<'_>,
    workers: usize,
    reached: &dyn Fn(CookStage),
    verify: Option<VerifyHits>,
    cache: Option<&Cache>,
    files: &Sources,
) -> Result<CookReport, CookError> {
    let mut watch = Stopwatch::start();
    let mut timings = CookTimings::default();
    let resolved = resolve_sources(source_root, options.locked, files)?;
    let all = Arc::new(resolved.assets);
    let (cooked_assets, uncooked): (Vec<SourceAsset>, Vec<SourceAsset>) =
        all.iter().cloned().partition(|asset| asset.meta.cook);
    let waivers = check::waivers(&cooked_assets, options.cook);
    let prefabs = zone::prefab_sources(cooked_assets.iter().chain(&uncooked));
    let mut zones: HashMap<PathBuf, ZonePlan> = HashMap::new();

    let mut outputs: HashMap<PathBuf, PathBuf> = HashMap::new();
    // Each output's path folded to lowercase, with its source and output: one file where case
    // doesn't count.
    let mut folded: HashMap<String, (PathBuf, PathBuf)> = HashMap::new();
    let mut claim = |source: &Path, relative: &Path| -> Result<PathBuf, CookError> {
        let output = out_root.join(relative);
        if let Some(first) = outputs.insert(output.clone(), source.to_owned()) {
            return Err(CookError::OutputCollision { first, second: source.to_owned(), output });
        }
        let key = relative.to_string_lossy().to_lowercase();
        if let Some((first, first_output)) = folded.insert(key, (source.to_owned(), output.clone())) {
            return Err(CookError::CaseCollision {
                first,
                second: source.to_owned(),
                outputs: [first_output, output],
            });
        }
        Ok(output)
    };
    let relative_of = |asset: &SourceAsset| -> PathBuf {
        asset.path.strip_prefix(source_root).expect("scanned under the source root").to_owned()
    };
    let fluent = fluent_files(source_root, &cooked_assets)?;
    let flags = Registry::read(source_root, files).map_err(Box::new)?;
    // Every source's own output first, so a collision says so before any file is read. A source
    // wanted for its animations has none, nor has a Fluent source.
    let mut own_outputs = Vec::with_capacity(cooked_assets.len());
    for asset in &cooked_assets {
        let recipe = Recipe::for_settings(&asset.meta.importer);
        own_outputs.push(if asset.meta.importer.has_own_asset() {
            Some(claim(&asset.path, &recipe.output_path(&relative_of(asset)))?)
        } else {
            None
        });
    }
    // What a mesh's merge groups read as they're planned (M5 L15): their members' documents and maps.
    let merge_sources: HashMap<AssetId, SourceAsset> =
        cooked_assets.iter().map(|asset| (asset.meta.id, asset.clone())).collect();
    let mut plan = Vec::with_capacity(cooked_assets.len());
    for (asset, output) in cooked_assets.into_iter().zip(own_outputs) {
        // Which sub-assets there are may take reading the file, which could panic in a crate.
        let parts = guarded(&asset.path, || {
            sub_assets(
                &asset,
                &prefabs,
                &merge_sources,
                &mut zones,
                source_root,
                cache,
                files,
                options.cook,
                options.editor,
            )
        })?;
        let skeleton =
            asset.meta.importer.shared_rig().map(|owner| meta::sub_asset_id(owner, SKELETON)).or_else(|| {
                parts
                    .iter()
                    .any(|sub| sub.part == Part::Skeleton)
                    .then(|| meta::sub_asset_id(asset.meta.id, SKELETON))
            });
        let recipe = Recipe::for_settings(&asset.meta.importer);
        let source_relative = relative_of(&asset);
        if let Some(output) = output {
            plan.push(Planned {
                asset: asset.clone(),
                id: asset.meta.id,
                part: Part::Own,
                skeleton,
                recipe,
                output,
            });
        }
        for PlannedPart { id, part, recipe } in parts {
            let relative = match &part {
                Part::Clip { file, .. } => {
                    let file = format!("{}.{file}.{}", file_stem(&source_relative), recipe.extension);
                    source_relative.with_file_name(file)
                }
                Part::KeyPose { file, .. } => {
                    let file = format!("{}.{file}.{}", keypose::stem(&source_relative), recipe.extension);
                    source_relative.with_file_name(file)
                }
                Part::Cell(place) => zone::part_path(&source_relative, *place, recipe.extension),
                Part::Shape(shape) => zone::shape_path(&source_relative, shape, recipe.extension),
                Part::Proxy(cell) => zone::proxy_path(&source_relative, *cell, recipe.extension),
                // Beside the zone: `town.proxy.color.ktx2`, `town.proxy.smat` (M6 J7b).
                Part::ProxyMap(map) => {
                    let file =
                        format!("{}.proxy.{}.{}", zone::stem(&source_relative), map.name(), recipe.extension);
                    source_relative.with_file_name(file)
                }
                Part::ProxyMaterial => {
                    let file = format!("{}.proxy.{}", zone::stem(&source_relative), recipe.extension);
                    source_relative.with_file_name(file)
                }
                Part::Scatter(cell) => zone::scatter_path(&source_relative, *cell, recipe.extension),
                Part::Trunks => zone::trunks_path(&source_relative, recipe.extension),
                Part::FarTrees => zone::far_trees_path(&source_relative, recipe.extension),
                Part::Water(body) => zone::water_path(&source_relative, *body, recipe.extension),
                Part::Shelter(cell) => zone::shelter_path(&source_relative, *cell, recipe.extension),
                Part::Terrain(cell) => zone::terrain::tile_path(&source_relative, *cell, recipe.extension),
                Part::FontSubset { pack, .. } => {
                    let file = format!("{}.{pack}.{}", file_stem(&source_relative), recipe.extension);
                    source_relative.with_file_name(file)
                }
                Part::Navigation | Part::Reflections | Part::Ambient => {
                    zone::output_path(&source_relative, recipe.extension)
                }
                // Beside the tail, by its name: `albedo.mip0.smip`, `brick.color.mip0.smip`.
                Part::Level { level, .. } => {
                    let file = format!(
                        "{}.mip{level}.{}",
                        file_stem(&recipe.output_path(&source_relative)),
                        recipe.extension
                    );
                    source_relative.with_file_name(file)
                }
                // Beside the mesh, by its group: `hero.merge.body.smat`, `hero.merge.body.control.ktx2`.
                Part::MergedMap { group, map, .. } => {
                    let file = format!(
                        "{}.merge.{group}.{}.{}",
                        file_stem(&source_relative),
                        map.name(),
                        recipe.extension
                    );
                    source_relative.with_file_name(file)
                }
                Part::MergedMaterial { group } => {
                    let file = format!("{}.merge.{group}.{}", file_stem(&source_relative), recipe.extension);
                    source_relative.with_file_name(file)
                }
                // Beside the document, by its kind: `forest.impostor.oak.albedo.ktx2` (M6 W16).
                Part::Impostor { kind, map, .. } => {
                    let stem = foliage::output_path(&source_relative, "impostor");
                    let stem = stem.file_name().and_then(|name| name.to_str()).unwrap_or_default();
                    let file = format!("{stem}.{kind}.{}.{}", map.name(), recipe.extension);
                    source_relative.with_file_name(file)
                }
                // Beside its tail: `forest.impostor.oak.albedo.mip0.smip` (M6 W16b).
                Part::ImpostorLevel { kind, map, level, .. } => {
                    let stem = foliage::output_path(&source_relative, "impostor");
                    let stem = stem.file_name().and_then(|name| name.to_str()).unwrap_or_default();
                    let file = format!("{stem}.{kind}.{}.mip{level}.{}", map.name(), recipe.extension);
                    source_relative.with_file_name(file)
                }
                Part::Own | Part::Rig | Part::Skeleton | Part::Ragdoll | Part::Physique => {
                    recipe.output_path(&source_relative)
                }
            };
            let output = claim(&asset.path, &relative)?;
            plan.push(Planned { asset: asset.clone(), id, part, skeleton, recipe, output });
        }
    }
    // Before writing, so an output whose name only changed case (on a case-insensitive file
    // system) is replaced rather than removed as stale.
    // A recipe writes a kind's format, as a pack refuses anything else, so this leaves none out.
    let mut extensions = AssetKind::ALL.map(AssetKind::extension).to_vec();
    // A body profile's report goes with its profile. Any other JSON isn't the cook's.
    extensions.push("json");
    let keep = |path: &Path| match physique::reported(path) {
        Some(profile) => outputs.contains_key(&profile),
        None => outputs.contains_key(path) || path.extension().is_some_and(|extension| extension == "json"),
    };
    let mut removed = prune(out_root, &keep, &extensions)?;

    drop(merge_sources);
    let mut by_id = HashMap::with_capacity(plan.len());
    for (index, planned) in plan.iter().enumerate() {
        // Sidecar IDs are unique (checked by `meta::resolve`) and random; a derived ID equal to
        // another is beyond unlikely, but would silently alias two assets.
        if let Some(first) = by_id.insert(planned.id, index) {
            return Err(CookError::Meta(MetaError::DuplicateId {
                id: planned.id,
                first: plan[first].asset.path.clone(),
                second: planned.asset.path.clone(),
            }));
        }
    }
    // Fonts hold what screens show, which takes every UI document and table, so those go before them,
    // apart from everything else since they read no other cooked asset. Materials read the cooked
    // textures they reference, so everything else cooks first; clips,
    // key-pose documents and meshes sharing a skeleton read skeletons and rigs, so those go before
    // them; key-pose documents read those meshes' morph targets, so the meshes go before clips, and
    // move sets read clips' keys, so those go before move sets; probe grids, a zone's reflection
    // probes and its shelter tiles, a foliage document's impostor maps, and the document itself, whose
    // kinds' palettes (M6 G4b) are resolved against their models' material slots, read cooked meshes and
    // their materials; variants and terrain layer tables read what they name; a
    // zone's scatter sets and water surfaces read cooked colliders, its colliders
    // with trunks joined and its far trees (M6 W16c) read its sets, its navmesh reads those or its document's, and a zone's `.szone` reads its
    // meshes and holds its navmesh's key, so those cook last, in that order. `others` read none of what those cook.
    let (own_zones, rest): (Vec<usize>, Vec<usize>) =
        (0..plan.len()).partition(|&index| plan[index].is_own_zone());
    let (scatter, rest): (Vec<usize>, Vec<usize>) =
        rest.into_iter().partition(|&index| matches!(plan[index].part, Part::Scatter(_) | Part::Water(_)));
    let (trunks, rest): (Vec<usize>, Vec<usize>) =
        rest.into_iter().partition(|&index| matches!(plan[index].part, Part::Trunks | Part::FarTrees));
    let (navigation, rest): (Vec<usize>, Vec<usize>) =
        rest.into_iter().partition(|&index| plan[index].part == Part::Navigation);
    let (mesh_readers, rest): (Vec<usize>, Vec<usize>) = rest.into_iter().partition(|&index| {
        plan[index].is_probe_grid()
            || plan[index].is_foliage_document()
            || matches!(
                plan[index].part,
                Part::Reflections | Part::Shelter(_) | Part::Impostor { .. } | Part::ImpostorLevel { .. }
            )
    });
    // A body profile reads its skeleton's ragdoll and clips.
    let (physiques, rest): (Vec<usize>, Vec<usize>) =
        rest.into_iter().partition(|&index| plan[index].part == Part::Physique);
    let (materials, rest): (Vec<usize>, Vec<usize>) =
        rest.into_iter().partition(|&index| plan[index].is_material());
    let (variants, rest): (Vec<usize>, Vec<usize>) =
        rest.into_iter().partition(|&index| plan[index].is_variant() || plan[index].is_terrain_layers());
    let (move_sets, rest): (Vec<usize>, Vec<usize>) =
        rest.into_iter().partition(|&index| plan[index].is_move_set());
    let (rig_readers, others): (Vec<usize>, Vec<usize>) =
        rest.into_iter().partition(|&index| plan[index].reads_rigs());
    let (clips, shared_meshes): (Vec<usize>, Vec<usize>) =
        rig_readers.into_iter().partition(|&index| plan[index].is_clip());
    let (fonts, others): (Vec<usize>, Vec<usize>) =
        others.into_iter().partition(|&index| plan[index].is_font());
    let mut sources: HashMap<AssetId, &SourceAsset> = HashMap::new();
    for planned in &plan {
        sources.entry(planned.asset.meta.id).or_insert(&planned.asset);
    }
    let memory = CookMemory::new(COOK_MEMORY);
    let screen_characters = OnceLock::new();
    let clocks = AssetClocks::new(plan.len());
    let outputs = cache.map(|cache| cache.output_record(out_root, options.cook.name())).transpose()?;
    let key_reads = KeyReads {
        meshes: probes::MeshSlots::new(cache),
        outputs: outputs.unwrap_or_default(),
        ..KeyReads::default()
    };
    let tree = PlannedTree {
        plan: &plan,
        by_id: &by_id,
        sources: &sources,
        zones: &zones,
        cache,
        files,
        cook: options.cook,
        memory: &memory,
        fluent: &fluent,
        flags: &flags,
        screens: &screen_characters,
        clocks: &clocks,
        reads: &key_reads,
    };
    let mut cooked: Vec<Option<CookedAsset>> = vec![None; plan.len()];
    reached(CookStage::Planned);
    timings.ended(Phase::Plan, &mut watch);
    cook_independent(tree, &others, workers, &mut cooked)?;
    timings.ended(Phase::Independent, &mut watch);
    let screens = read_screens(&cooked)?;
    screens.check_strings()?;
    screen_characters.set(screens.characters_of()).expect("only set here");
    cook_independent(tree, &fonts, workers, &mut cooked)?;
    timings.ended(Phase::Fonts, &mut watch);
    let remembered = Remembered::default();
    let mut in_turn = |indices: Vec<Vec<usize>>| {
        for index in indices.into_iter().flatten() {
            let assets = tree.assets(&cooked, &remembered);
            // A shelter tile is planned for each cell a mesh might reach, and only those one does cook.
            if let Planned { asset, part: Part::Shelter(cell), output, .. } = &plan[index]
                && !guarded(&asset.path, || shelter_tiles(&asset.path, &assets))?.contains(cell)
            {
                match fs::remove_file(output) {
                    Ok(()) => removed.push(output.clone()),
                    Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                    Err(source) => return Err(CookError::Write { path: output.clone(), source }),
                }
                continue;
            }
            let keyed = tree.key(index, &assets)?;
            cooked[index] = Some(tree.finish(index, keyed, &assets)?);
            reached(CookStage::Cooked(plan[index].id));
        }
        Ok::<(), CookError>(())
    };
    in_turn(vec![shared_meshes, clips])?;
    reached(CookStage::ClipsCooked);
    timings.ended(Phase::Clips, &mut watch);
    in_turn(vec![physiques])?;
    in_turn(vec![move_sets, materials, variants, mesh_readers, scatter, trunks, navigation, own_zones])?;
    timings.ended(Phase::Dependent, &mut watch);
    let verified = verify.map_or(Ok(0), |verify| verify_hits(tree, &cooked, verify))?;
    if verify.is_some() {
        timings.ended(Phase::Verify, &mut watch);
    }
    // What cooked, in the plan's order: all of it but the shelter tiles no mesh reached.
    let made: Vec<usize> = (0..plan.len()).filter(|&index| cooked[index].is_some()).collect();
    let assets: Vec<CookedAsset> = (cooked.into_iter().zip(&plan))
        .filter_map(|(asset, planned)| {
            let left_out = matches!(planned.part, Part::Shelter(_));
            assert!(asset.is_some() || left_out, "every planned asset was cooked");
            asset
        })
        .collect();
    let localization = check_localization(&assets)?;
    let rivers = river_lines(made.iter().map(|&index| &plan[index]), &zones, &assets)?;
    check_dialogues(&assets)?;
    check_timelines(source_root, &assets, &screens, files)?;
    // Standalone unlocked previews may have their own manifests. A game loads just one.
    let game_fonts = options.locked || assets.iter().any(|asset| asset.id == UI_FONT_CHAINS);
    check_screens(&screens, &assets, game_fonts.then_some(UI_FONT_CHAINS))?;
    if let Some(cache) = cache {
        cache.save_stats()?;
        cache
            .record_outputs(&key_reads.outputs, assets.iter().map(|asset| (asset.key, asset.output_hash)))?;
    }
    timings.ended(Phase::Checks, &mut watch);
    timings.assets = made
        .iter()
        .map(|&index| {
            let (key, cook) = clocks.read(index);
            AssetTime {
                importer: plan[index].recipe.importer.name,
                cooker: plan[index].recipe.cooker.name,
                key,
                cook,
            }
        })
        .collect();
    Ok(CookReport {
        assets,
        created_sidecars: resolved.created,
        orphaned_sidecars: resolved.orphaned,
        uncooked: uncooked.into_iter().map(|asset| asset.path).collect(),
        removed,
        localization,
        waivers,
        timings,
        rivers,
        hashing: files.stats().hashing(),
        verified,
        sources: files.clone(),
        resolved: all,
    })
}

/// Recooks a sample of `cooked`'s hits, those from the cache or up to date, from their sources, bypassing the
/// cache, and holds each to its output's hash: see [`cook_dir_verifying`]. Returns how many it recooked.
fn verify_hits(
    tree: PlannedTree<'_>,
    cooked: &[Option<CookedAsset>],
    verify: VerifyHits,
) -> Result<usize, CookError> {
    let hits: Vec<usize> = (cooked.iter().enumerate())
        .filter(|(_, asset)| asset.as_ref().is_some_and(|asset| asset.status != CookStatus::Cooked))
        .map(|(index, _)| index)
        .collect();
    let sample = seeded_sample(hits, verify.count, verify.seed);
    let remembered = Remembered::default();
    // Nothing nested comes from the store either: a navmesh's tiles, a key pose's answer and a zone's parse
    // are made again, so a forgotten bump in them is caught too.
    let tree = PlannedTree { cache: None, ..tree };
    let assets = tree.assets(cooked, &remembered);
    for &index in &sample {
        let planned = &tree.plan[index];
        let asset = cooked[index].as_ref().expect("a hit has cooked");
        let Planned { asset: SourceAsset { path, meta }, part, skeleton, recipe, output, .. } = planned;
        let recooked = guarded(path, || {
            let source = assets.last_source.read(path, assets.files)?;
            let bytes = source.checked_bytes(assets.files)?;
            let mut beside = Beside::default();
            cook_source(
                path,
                meta.id,
                bytes,
                &meta.importer,
                part,
                *skeleton,
                tree.cook,
                &assets,
                &mut beside,
            )
        })?;
        // A save meanwhile is refused as one, rather than blamed on a stage.
        unchanged(assets.files)?;
        if blake3::hash(&recooked) != asset.output_hash {
            return Err(CookError::StaleStage {
                path: path.clone(),
                output: output.clone(),
                importer: recipe.importer,
                cooker: recipe.cooker,
            });
        }
    }
    Ok(sample.len())
}

/// `count` of `items`, or all of them if there are no more, picked by `seed` (SplitMix64, a partial
/// Fisher-Yates shuffle), in their order.
fn seeded_sample(mut items: Vec<usize>, count: usize, seed: u64) -> Vec<usize> {
    let mut state = seed;
    let mut next = || {
        state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    };
    let count = count.min(items.len());
    for picked in 0..count {
        let left = (items.len() - picked) as u64;
        let other = picked + (next() % left) as usize;
        items.swap(picked, other);
    }
    items.truncate(count);
    items.sort_unstable();
    items
}

/// Each river's line for `cook --report`, from the cooked `.szone` of each zone with a river.
fn river_lines<'a>(
    planned: impl Iterator<Item = &'a Planned>,
    zones: &HashMap<PathBuf, ZonePlan>,
    assets: &[CookedAsset],
) -> Result<Vec<zone::river::RiverLine>, CookError> {
    let mut lines = Vec::new();
    for (planned, asset) in planned.zip(assets) {
        if !planned.is_own_zone() || !zones[&planned.asset.path].has_rivers() {
            continue;
        }
        let bytes =
            read_cooked(asset).map_err(|source| CookError::Read { path: asset.output.clone(), source })?;
        let read = zone::river::RiverLine::of_zone(&asset.source, &bytes)
            .map_err(|source| zone_error(&planned.asset.path)(source.into()))?;
        lines.extend(read);
    }
    Ok(lines)
}

/// Each `.ftl` source by the locale its sidecar names, which a locale document must state, and only
/// one: said before any file is read.
fn fluent_files(source_root: &Path, assets: &[SourceAsset]) -> Result<FluentFiles, CookError> {
    let fail = |error: LocCheckError| CookError::Localization(Box::new(error));
    let mut documents: HashMap<&str, &Path> = HashMap::new();
    for asset in assets.iter().filter(|asset| matches!(asset.meta.importer, ImportSettings::Locale(_))) {
        let locale = loc::locale_of_document(&asset.path);
        if let Some(first) = documents.insert(locale, &asset.path) {
            return Err(fail(LocCheckError::DuplicateLocale {
                locale: locale.to_owned(),
                first: first.to_owned(),
                second: asset.path.clone(),
            }));
        }
    }
    let mut files = FluentFiles::new();
    for asset in assets {
        let ImportSettings::Fluent(settings) = &asset.meta.importer else { continue };
        if !documents.contains_key(settings.locale.as_str()) {
            return Err(fail(LocCheckError::NoLocaleDocument {
                locale: settings.locale.clone(),
                path: asset.path.clone(),
            }));
        }
        let relative = asset.path.strip_prefix(source_root).expect("scanned under the source root");
        let name = relative.to_string_lossy().replace('\\', "/");
        files.entry(settings.locale.clone()).or_default().push(FluentFile { path: asset.path.clone(), name });
    }
    Ok(files)
}

/// Checks the cooked tables against each other, from the files as they now are: a table from the cache
/// can disagree with one just cooked, and neither's key covers the other's sources.
fn check_localization(assets: &[CookedAsset]) -> Result<LocReport, CookError> {
    let mut tables = Vec::new();
    for asset in
        assets.iter().filter(|asset| asset.output.extension().is_some_and(|e| e == STRINGS_EXTENSION))
    {
        let bytes = fs::read(&asset.output)
            .map_err(|source| CookError::Read { path: asset.output.clone(), source })?;
        let table = StringTable::read(&bytes).map_err(|source| {
            Box::new(LocCheckError::Read { path: asset.output.clone(), source: Box::new(source) })
        })?;
        let expected = loc::locale_of_document(&asset.source);
        if table.locale != expected {
            return Err(CookError::Localization(Box::new(LocCheckError::WrongLocale {
                path: asset.output.clone(),
                expected: expected.to_owned(),
                found: table.locale,
            })));
        }
        tables.push(table);
    }
    loc::check(&tables).map_err(|error| CookError::Localization(Box::new(error)))
}

/// Checks every key the tree's dialogues show against every locale's table, from the files as they now
/// are, as [`check_localization`] does.
fn check_dialogues(assets: &[CookedAsset]) -> Result<(), CookError> {
    let of = |extension: &'static str| {
        assets.iter().filter(move |asset| asset.output.extension().is_some_and(|e| e == extension))
    };
    if of(DIALOGUE_EXTENSION).next().is_none() {
        return Ok(());
    }
    let mut dialogues = Vec::new();
    for asset in of(DIALOGUE_EXTENSION) {
        let bytes =
            read_cooked(asset).map_err(|source| CookError::Read { path: asset.output.clone(), source })?;
        let dialogue = Dialogue::read(&bytes).map_err(|error| CookError::Dialogue {
            path: asset.output.clone(),
            source: Box::new(error.into()),
        })?;
        dialogues.push((asset.source.clone(), dialogue));
    }
    let mut tables = Vec::new();
    for asset in of(STRINGS_EXTENSION) {
        let bytes = fs::read(&asset.output)
            .map_err(|source| CookError::Read { path: asset.output.clone(), source })?;
        tables.push(StringTable::read(&bytes).map_err(|error| {
            CookError::Localization(Box::new(LocCheckError::Read {
                path: asset.output.clone(),
                source: Box::new(error),
            }))
        })?);
    }
    Ok(dialogue::check_keys(&dialogues, &tables)?)
}

/// Checks every key the tree's timelines' subtitles show against every locale's table (M6 T16a), from the files as
/// they now are, as [`check_dialogues`] does.
fn check_timelines(
    source_root: &Path,
    assets: &[CookedAsset],
    screens: &Screens,
    files: &Sources,
) -> Result<(), CookError> {
    let of = |extension: &'static str| {
        assets.iter().filter(move |asset| asset.output.extension().is_some_and(|e| e == extension))
    };
    let mut timelines = Vec::new();
    for asset in of(TIMELINE_EXTENSION) {
        let bytes =
            read_cooked(asset).map_err(|source| CookError::Read { path: asset.output.clone(), source })?;
        let timeline = Timeline::read(&bytes).map_err(|error| CookError::Timeline {
            path: asset.output.clone(),
            source: Box::new(error.into()),
        })?;
        if !timeline.presentation.subtitles.is_empty() {
            timelines.push((asset.source.clone(), timeline));
        }
    }
    if timelines.is_empty() {
        return Ok(());
    }
    timeline::check_keys(&timelines, screens.tables())
        .map_err(|(path, missing)| CookError::TimelineKey { path, source: Box::new(missing) })?;
    if let Some(id) = ui::game_hud(source_root, files)? {
        let screen = assets.iter().find(|asset| asset.id == id).map(|asset| asset.source.as_path());
        screens.check_subtitles(screen, &timelines)?;
    }
    Ok(())
}

/// The tree's screens and tables, from the files as they now are.
fn read_screens(cooked: &[Option<CookedAsset>]) -> Result<Screens, CookError> {
    let outputs = cooked.iter().flatten().map(|asset| (asset.source.as_path(), asset.output.as_path()));
    Ok(Screens::read(outputs)?)
}

/// Checks the screens against the fonts that cooked for them. From the files as they now are, as
/// [`check_localization`] is.
fn check_screens(
    screens: &Screens,
    assets: &[CookedAsset],
    manifest: Option<AssetId>,
) -> Result<(), CookError> {
    if !screens.shows_text() {
        return Ok(());
    }
    let refused = |asset: &CookedAsset, source: Box<dyn std::error::Error + Send + Sync>| {
        CookError::Screen(Box::new(ScreenError::Read { path: asset.output.clone(), source }))
    };
    let (mut fonts, mut chains) = (Vec::new(), Vec::new());
    for asset in assets {
        match asset.output.extension().and_then(|extension| extension.to_str()) {
            Some(FONT_EXTENSION) => {
                let bytes = read_cooked(asset).map_err(|error| refused(asset, Box::new(error)))?;
                let font = Font::read(&bytes).map_err(|error| refused(asset, Box::new(error)))?;
                fonts.push((asset.id, font.to_owned_font()));
            }
            Some(FONT_CHAINS_EXTENSION) if manifest.is_none_or(|id| id == asset.id) => {
                let bytes = read_cooked(asset).map_err(|error| refused(asset, Box::new(error)))?;
                chains.push(
                    FontChains::read(&bytes)
                        .map_err(|error| refused(asset, Box::new(error)))?
                        .to_owned_chains(),
                );
            }
            _ => {}
        }
    }
    Ok(screens.check_fonts(&fonts, &chains)?)
}

/// Cooks `indices` of the plan, ascending, assets that read nothing another asset cooks, on up to
/// `workers` threads. Failing, it fails as one thread would, with the first failure in plan order.
///
/// Keys come first: one cook serves every asset of a key, and which of them that is, and so what
/// each reports, mustn't depend on which got there first. The first in plan order of each key finishes
/// on the workers, and the others after them, from the cache, where nothing is left to cook.
fn cook_independent(
    tree: PlannedTree<'_>,
    indices: &[usize],
    workers: usize,
    cooked: &mut [Option<CookedAsset>],
) -> Result<(), CookError> {
    // A zone's cells, shapes and proxies cook apart: each is a whole mesh's work, reading only what its own key
    // holds.
    let same_source = |&a: &usize, &b: &usize| {
        tree.plan[a].asset.path == tree.plan[b].asset.path
            && !matches!(tree.plan[b].part, Part::Cell(_) | Part::Shape(_) | Part::Proxy(_))
    };
    let mut failure = None;
    let mut keyed: Vec<Option<Keyed>> = tree.plan.iter().map(|_| None).collect();
    // A source's parts stay together, to share a read of it.
    let runs: Vec<&[usize]> = indices.chunk_by(same_source).collect();
    for (index, result) in on_workers(tree, &runs, workers, |index, assets| tree.key(index, assets)) {
        match result {
            Ok(key) => keyed[index] = Some(key),
            Err(error) => keep_first(&mut failure, index, error),
        }
    }
    let before_failure = |failure: &Option<(usize, CookError)>, index: usize| {
        keyed[index].is_some() && failure.as_ref().is_none_or(|(first, _)| index < *first)
    };
    let mut keys = HashSet::new();
    let (first_of_key, repeats): (Vec<usize>, Vec<usize>) =
        indices.iter().copied().filter(|&index| before_failure(&failure, index)).partition(|&index| {
            // With no cache to serve the others, every asset cooks.
            tree.cache.is_none() || keys.insert(keyed[index].as_ref().expect("filtered on its key").key)
        });
    let runs: Vec<&[usize]> = first_of_key.chunk_by(same_source).collect();
    let finish = |index, assets: &Assets<'_>| {
        tree.finish(index, keyed[index].as_ref().expect("only keyed assets finish").clone(), assets)
    };
    for (index, result) in on_workers(tree, &runs, workers, finish) {
        match result {
            Ok(asset) => cooked[index] = Some(asset),
            Err(error) => keep_first(&mut failure, index, error),
        }
    }
    let remembered = Remembered::default();
    let assets = tree.assets(&[], &remembered);
    for index in repeats {
        if !before_failure(&failure, index) {
            break;
        }
        match finish(index, &assets) {
            Ok(asset) => cooked[index] = Some(asset),
            Err(error) => keep_first(&mut failure, index, error),
        }
    }
    failure.map_or(Ok(()), |(_, error)| Err(error))
}

/// Keeps the failure of the asset earliest in the plan.
fn keep_first(failure: &mut Option<(usize, CookError)>, index: usize, error: CookError) {
    if failure.as_ref().is_none_or(|(first, _)| index < *first) {
        *failure = Some((index, error));
    }
}

/// `job` over the assets of `runs`, on up to `workers` threads, each run's on one, in order. As far as
/// the jobs can tell, nothing has cooked.
///
/// Runs start in plan order, so when an asset fails, every asset before it has started, and whatever
/// comes after is left: the earliest failure is among what this returns.
fn on_workers<T: Send>(
    tree: PlannedTree<'_>,
    runs: &[&[usize]],
    workers: usize,
    job: impl Fn(usize, &Assets<'_>) -> Result<T, CookError> + Sync,
) -> Vec<(usize, Result<T, CookError>)> {
    let next = AtomicUsize::new(0);
    let failed = AtomicUsize::new(usize::MAX);
    let work = || {
        let remembered = Remembered::default();
        let assets = tree.assets(&[], &remembered);
        let mut done = Vec::new();
        while let Some(run) = runs.get(next.fetch_add(1, Ordering::Relaxed)) {
            if run[0] > failed.load(Ordering::Relaxed) {
                break;
            }
            for &index in *run {
                let result = job(index, &assets);
                let ok = result.is_ok();
                done.push((index, result));
                if !ok {
                    failed.fetch_min(index, Ordering::Relaxed);
                    break;
                }
            }
        }
        done
    };
    thread::scope(|scope| {
        let handles: Vec<_> = (0..workers.min(runs.len()))
            .map(|_| {
                let worker = thread::Builder::new().stack_size(WORKER_STACK);
                worker.spawn_scoped(scope, work).expect("the system starts a cook worker")
            })
            .collect();
        handles.into_iter().flat_map(|handle| handle.join().expect("a cook worker panicked")).collect()
    })
}

/// Which of a source's assets an output is.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Part {
    /// The source's own asset.
    Own,
    /// A VRM's rig.
    Rig,
    /// A skinned source's skeleton.
    Skeleton,
    /// The ragdoll profile of a skinned source's own skeleton (M6 A13).
    Ragdoll,
    /// The body profile of a skinned mesh (M7 I2).
    Physique,
    /// A source's animation: its index in the file, its clip's unique name, the part of its output's
    /// file name that stands for that name, and the entry of the sidecar's `retarget` it's for,
    /// `None` for the source's own rig.
    Clip { index: usize, name: String, file: String, target: Option<usize> },
    /// A key-pose document, for a further rig its sidecar names, and what stands for it in the
    /// output's file name.
    KeyPose { rig: AssetId, file: String },
    /// A zone's merged mesh for one place.
    Cell(Place),
    /// A zone's mesh of one shape of its placements, by its name, which only an editor draws.
    Shape(String),
    /// A zone's proxy for one cell (M6 J7b): its merged mesh and instances in one coarse mesh.
    Proxy(CellCoord),
    /// A palette of a zone's proxies' material (M6 J7b, `zone::proxy`).
    ProxyMap(zone::proxy::PaletteMap),
    /// A zone's proxies' material (M6 J7b, `zone::proxy`).
    ProxyMaterial,
    /// A font's cut for a further pack: its entry in the sidecar's `subsets`, and that pack.
    FontSubset { index: usize, pack: String },
    /// A zone's navmesh.
    Navigation,
    /// A zone's reflection probes (M5 L2).
    Reflections,
    /// A zone's ambient characters (M5 C10).
    Ambient,
    /// A zone's scatter set for one cell (M6 G1a).
    Scatter(CellCoord),
    /// A zone's colliders with its trees' trunks joined (M6 G1b).
    Trunks,
    /// A zone's far trees, gathered from its scatter sets (M6 W16c).
    FarTrees,
    /// A zone's drawn surface of one lake or river, by its body's ID (M6 W3a).
    Water(u64),
    /// A zone's tile of terrain for one cell, at the cook's spacing (M6 W12a).
    Terrain(CellCoord),
    /// A zone's shelter tile for one cell, at the cook's texel (M6 W6).
    Shelter(CellCoord),
    /// A texture's level above its tail (M5 M3): the texture, the source's own asset, and which level,
    /// from its base.
    Level { texture: AssetId, level: u32 },
    /// A merge group's atlas of one map (M5 L15): the group, the map, and what it cooks as.
    MergedMap { group: String, map: merge::AtlasMap, kind: TextureKind },
    /// A merge group's material (M5 L15).
    MergedMaterial { group: String },
    /// One map of a tree kind's impostor atlas (M6 W16): the kind, its mesh, and the map. Its tail on the desktop
    /// cook, below the level it splits off (M6 W16b).
    Impostor { kind: String, mesh: AssetId, map: foliage::AtlasMap },
    /// A level of a tree kind's impostor atlas's map above its tail (M6 W16b, [`foliage::atlas_levels_above`]): the
    /// kind, its mesh, the map, the map's texture, and which level, from its base.
    ImpostorLevel { kind: String, mesh: AssetId, map: foliage::AtlasMap, texture: AssetId, level: u32 },
}

/// A part of a source, its ID and its recipe.
struct PlannedPart {
    id: AssetId,
    part: Part,
    recipe: Recipe,
}

/// The `above` levels of the texture `texture` above its tail, cooked with `own` (M5 M3).
fn texture_levels(texture: AssetId, above: u32, own: Recipe) -> Vec<PlannedPart> {
    (0..above)
        .map(|level| PlannedPart {
            id: TextureLevel::id(texture, level),
            part: Part::Level { texture, level },
            recipe: own.texture_level(),
        })
        .collect()
}

/// The sub-assets `asset` cooks to besides its own asset, reading the file where that depends on
/// what it holds. Its `clips` settings are checked here, before anything cooks, and a zone's plan is
/// made, from `prefabs`, and left in `zones`.
/// A mesh's merge groups (M5 L15) are planned against `sources`.
#[expect(clippy::too_many_arguments, reason = "an asset, the tree it plans against, and the cook")]
fn sub_assets(
    asset: &SourceAsset,
    prefabs: &HashMap<AssetId, SourceAsset>,
    sources: &HashMap<AssetId, SourceAsset>,
    zones: &mut HashMap<PathBuf, ZonePlan>,
    root: &Path,
    cache: Option<&Cache>,
    files: &Sources,
    cook: Cook,
    editor: bool,
) -> Result<Vec<PlannedPart>, CookError> {
    let SourceAsset { path, meta } = asset;
    let clip_error = |source: ClipCookError| CookError::Clip { path: path.clone(), source: Box::new(source) };
    let unsupported = |importer| clip_error(ClipCookError::ClipsUnsupported { importer });
    let import_error = |source: gltf::clips::ClipImportError| clip_error(source.into());
    let read = || read_source(path, files);
    let skeleton = |recipe: Recipe| PlannedPart {
        id: meta::sub_asset_id(meta.id, SKELETON),
        part: Part::Skeleton,
        recipe: recipe.skeleton(),
    };
    // Its own skeleton's ragdoll (M6 A13).
    let ragdoll = || PlannedPart {
        id: CookedRagdoll::id(meta::sub_asset_id(meta.id, SKELETON)),
        part: Part::Ragdoll,
        recipe: ragdoll::RECIPE,
    };
    // A glTF's or an FBX's: where it cooks its own skeleton and has a humanoid map or an override document
    // asks for one (which a source with no map refuses as it cooks). A document beside one that plans no
    // profile is refused here, saying why.
    let ragdoll_part = |skinned: bool, settings: &MeshSettings| -> Result<Option<PlannedPart>, CookError> {
        let document = ragdoll::document_path(path).is_file();
        let mapped = settings.clips.as_ref().is_some_and(|clips| !clips.humanoid.is_empty());
        let why = match (skinned, settings.skeleton) {
            (true, None) => return Ok((mapped || document).then(ragdoll)),
            (false, _) => "has no skin".to_owned(),
            (true, Some(shared)) => {
                let owner = sources
                    .values()
                    .find(|source| source.meta.id == shared)
                    .and_then(|source| source.path.file_name())
                    .map_or_else(|| shared.to_string(), |name| name.to_string_lossy().into_owned());
                format!("shares {owner}'s skeleton: its document is the owner's")
            }
        };
        if !document {
            return Ok(None);
        }
        Err(ragdoll_error(path, RagdollCookError::Unplanned { path: ragdoll::document_path(path), why }))
    };
    // Its mesh's body profile (M7 I2), whether the skeleton is its own or another source's.
    let physique =
        || PlannedPart { id: Physique::id(meta.id), part: Part::Physique, recipe: physique::RECIPE };
    let document = physique::document_path(path);
    let unplanned = |why: &str| {
        let source = PhysiqueCookError::Unplanned { path: document.clone(), why: why.to_owned() };
        physique_error(path, source)
    };
    // A glTF's or an FBX's.
    let physique_part = |skinned: bool, settings: &MeshSettings| -> Result<Option<PlannedPart>, CookError> {
        let named =
            |clips: &Option<ClipSettings>| clips.as_ref().is_some_and(|clips| !clips.humanoid.is_empty());
        let mapped = match settings.skeleton {
            None => named(&settings.clips),
            Some(shared) => sources.get(&shared).is_some_and(|owner| match &owner.meta.importer {
                ImportSettings::Vrm(_) => true,
                importer => importer.mesh().is_some_and(|owner| named(&owner.clips)),
            }),
        };
        match (skinned, mapped) {
            (true, true) => Ok(Some(physique())),
            _ if !document.is_file() => Ok(None),
            (false, _) => Err(unplanned("has no skin")),
            (true, false) => Err(unplanned("has no humanoid map to make a body from")),
        }
    };
    let own = Recipe::for_settings(&meta.importer);
    match &meta.importer {
        ImportSettings::Vrm(settings) => {
            if settings.mesh.clips.is_some() || settings.mesh.skeleton.is_some() {
                return Err(unsupported("VRM"));
            }
            let rig = PlannedPart {
                id: meta::sub_asset_id(meta.id, vrm::RIG.name),
                part: Part::Rig,
                recipe: vrm::RIG.recipe,
            };
            let mut parts = vec![rig, skeleton(own), ragdoll(), physique()];
            parts.extend(merge_parts(asset, &settings.mesh, cook, sources, files)?);
            Ok(parts)
        }
        ImportSettings::Gltf(settings) => {
            let bytes = read()?;
            let skinned = gltf::has_skeleton(&bytes, settings.clips.is_some())
                .map_err(|source| CookError::Import { path: path.clone(), source })?;
            let mut parts = Vec::new();
            if skinned && settings.skeleton.is_none() {
                parts.push(skeleton(own));
            }
            parts.extend(ragdoll_part(skinned, settings)?);
            parts.extend(physique_part(skinned, settings)?);
            if let Some(clips) = &settings.clips {
                let (names, joints) = gltf::clips::plan(&bytes, |_| Ok(Vec::new())).map_err(import_error)?;
                parts.extend(
                    clip_parts(meta.id, clips, true, &names, &joints, Recipe::gltf_clip())
                        .map_err(clip_error)?,
                );
            }
            parts.extend(merge_parts(asset, settings, cook, sources, files)?);
            Ok(parts)
        }
        ImportSettings::Fbx(settings) => {
            let bytes = read()?;
            let skinned = fbx::has_skeleton(&bytes, settings.clips.is_some())
                .map_err(|source| CookError::Fbx { path: path.clone(), source: Box::new(source) })?;
            let mut parts = Vec::new();
            if skinned && settings.skeleton.is_none() {
                parts.push(skeleton(own));
            }
            parts.extend(ragdoll_part(skinned, settings)?);
            parts.extend(physique_part(skinned, settings)?);
            if let Some(clips) = &settings.clips {
                let (names, joints) = fbx::clips::plan(&bytes).map_err(import_error)?;
                parts.extend(
                    clip_parts(meta.id, clips, true, &names, &joints, Recipe::fbx_clip())
                        .map_err(clip_error)?,
                );
            }
            parts.extend(merge_parts(asset, settings, cook, sources, files)?);
            Ok(parts)
        }
        ImportSettings::GltfClips(settings) | ImportSettings::Vrma(settings) => {
            let is_vrma = matches!(meta.importer, ImportSettings::Vrma(_));
            if is_vrma && !settings.humanoid.is_empty() {
                return Err(clip_error(ClipCookError::VrmaHumanoid));
            }
            let (names, joints) = gltf::clips::plan(&read()?, |document| {
                if is_vrma { vrma::humanoid_nodes(document) } else { Ok(Vec::new()) }
            })
            .map_err(import_error)?;
            animation_parts(meta.id, settings, &names, &joints, own, skeleton(own)).map_err(clip_error)
        }
        ImportSettings::FbxClips(settings) => {
            let (names, joints) = fbx::clips::plan(&read()?).map_err(import_error)?;
            animation_parts(meta.id, settings, &names, &joints, own, skeleton(own)).map_err(clip_error)
        }
        ImportSettings::Bvh(settings) => {
            let capture =
                Capture::import(path, &read()?, settings).map_err(|error| import_error(error.into()))?;
            let names = [capture.name];
            animation_parts(meta.id, &settings.clips, &names, &capture.joints, own, skeleton(own))
                .map_err(clip_error)
        }
        ImportSettings::Assembly(settings) => {
            if settings.clips.is_some() || settings.skeleton.is_some() {
                return Err(unsupported("assembly"));
            }
            if !settings.merge.is_empty() {
                return Err(CookError::Merge { path: path.clone(), source: Box::new(MergeError::Assembly) });
            }
            Ok(Vec::new())
        }
        ImportSettings::KeyPose(settings) => {
            if !settings.error.is_valid() {
                return Err(clip_error(ClipCookError::Settings));
            }
            Ok(settings
                .also
                .iter()
                .map(|&rig| PlannedPart {
                    id: meta::sub_asset_id(meta.id, &format!("rig/{rig}")),
                    part: Part::KeyPose { rig, file: rig.to_string() },
                    recipe: own,
                })
                .collect())
        }
        // The first subset is the source's own asset. Checked here, before anything cooks.
        ImportSettings::Font(settings) => {
            font::check_settings(settings).map_err(font_error(path))?;
            Ok(settings
                .subsets
                .iter()
                .enumerate()
                .skip(1)
                .map(|(index, subset)| PlannedPart {
                    id: meta::sub_asset_id(meta.id, &format!("pack/{}", subset.pack)),
                    part: Part::FontSubset { index, pack: subset.pack.clone() },
                    recipe: own,
                })
                .collect())
        }
        // A large texture's levels above its tail, by its header and the cook's format (M5 M3).
        ImportSettings::Texture(settings) => {
            Ok(texture_levels(meta.id, texture::planned_levels(path, &read()?, settings, cook), own))
        }
        // A procedural texture's, by its document's size, as a texture of its map's class.
        ImportSettings::ProceduralTexture(settings) => {
            Ok(texture_levels(meta.id, procedural::planned_levels(&read()?, settings, cook), own))
        }
        ImportSettings::CharacterMap(..)
        | ImportSettings::Material(_)
        | ImportSettings::ProbeGrid(_)
        | ImportSettings::Colliders(_)
        | ImportSettings::Encounter(_)
        | ImportSettings::Enemy(_)
        | ImportSettings::Playable(_)
        | ImportSettings::Motion(_)
        | ImportSettings::Sound(_)
        | ImportSettings::Cue(_)
        | ImportSettings::Score(_)
        | ImportSettings::VoiceLines(_)
        | ImportSettings::Mix(_)
        | ImportSettings::Effects(_)
        | ImportSettings::EffectSheet(_)
        | ImportSettings::Variant(_)
        | ImportSettings::Terrain(_)
        | ImportSettings::TerrainTile(_)
        | ImportSettings::Ambience(_)
        | ImportSettings::FoliageTile(_)
        | ImportSettings::TerrainLayers(_)
        | ImportSettings::FontChains(_)
        | ImportSettings::MoveSet(_)
        | ImportSettings::AnimGraph(_)
        | ImportSettings::Fluent(_)
        | ImportSettings::Locale(_)
        | ImportSettings::Timeline(_)
        | ImportSettings::Dialogue(_)
        | ImportSettings::Ui(_)
        | ImportSettings::Script(_) => Ok(Vec::new()),
        // Each tree kind's impostor atlas (M6 W16).
        ImportSettings::Foliage(_) => impostor_parts(meta.id, &read()?, cook)
            .map_err(|source| CookError::FoliageDocument { path: path.clone(), source: Box::new(source) }),
        ImportSettings::Zone(settings) => {
            // The zone whole, its layers' lists appended (M6 T8b): what everything after plans from.
            let (bytes, hash) =
                files.read(path).map_err(|source| CookError::Read { path: path.clone(), source })?;
            let whole =
                zone::read_whole_as(path, &bytes, hash, root, cache, files).map_err(zone_error(path))?;
            let mut plan = ZonePlan::new(meta.id, whole, prefabs, sources, files)
                .and_then(|plan| plan.with_proxies(settings, prefabs, files))
                .map_err(zone_error(path))?;
            // Its shelter, if its weather may let rain or snow fall (M6 W6): the plan reads the weather's states. Each
            // cell that may have a tile is a part, and `shelter_tiles` leaves out those no mesh reaches.
            plan.plan_shelter(path, files).map_err(zone_error(path))?;
            let cells = plan.places().map(|place| PlannedPart {
                id: plan.part_id(place),
                part: Part::Cell(place),
                recipe: Recipe::zone_cell(),
            });
            // Only an editor's cook has shapes: nothing a game loads names one.
            let shapes: Vec<PlannedPart> = if editor {
                let shape = |shape: &str| PlannedPart {
                    id: plan.shape_id(shape),
                    part: Part::Shape(shape.to_owned()),
                    recipe: Recipe::zone_cell(),
                };
                plan.shapes().map(shape).collect()
            } else {
                Vec::new()
            };
            // Each cell's proxy, if the sidecar asks (M6 J7b).
            let proxies: Vec<PlannedPart> = (plan.proxy_cells().into_iter())
                .map(|cell| PlannedPart {
                    id: plan.proxy_id(cell),
                    part: Part::Proxy(cell),
                    recipe: Recipe::zone_proxy(),
                })
                .collect();
            // Their material and its palettes (M6 J7b), when there is a proxy.
            let palette: Vec<PlannedPart> = if proxies.is_empty() {
                Vec::new()
            } else {
                let maps = zone::proxy::PaletteMap::ALL.map(|map| PlannedPart {
                    id: plan.proxy_map_id(map),
                    part: Part::ProxyMap(map),
                    recipe: Recipe::proxy_palette(),
                });
                let material = PlannedPart {
                    id: plan.proxy_material_id(),
                    part: Part::ProxyMaterial,
                    recipe: Recipe::proxy_material(),
                };
                maps.into_iter().chain([material]).collect()
            };
            let parts = cells.chain(shapes).chain(proxies).chain(palette);
            let navigation = plan.navigation_id().map(|id| PlannedPart {
                id,
                part: Part::Navigation,
                recipe: Recipe::zone_navigation(),
            });
            let reflections = plan.reflections_id().map(|id| PlannedPart {
                id,
                part: Part::Reflections,
                recipe: Recipe::zone_reflections(),
            });
            let ambient = plan.ambient_id().map(|id| PlannedPart {
                id,
                part: Part::Ambient,
                recipe: Recipe::zone_ambient(),
            });
            let scatter: Vec<PlannedPart> = (plan.scatter_cells().iter())
                .map(|&cell| PlannedPart {
                    id: plan.scatter_id(cell),
                    part: Part::Scatter(cell),
                    recipe: Recipe::zone_scatter(),
                })
                .collect();
            let colliders = plan.trunks_id().map(|id| PlannedPart {
                id,
                part: Part::Trunks,
                recipe: Recipe::zone_trunks(),
            });
            let far_trees = plan.far_trees_id().map(|id| PlannedPart {
                id,
                part: Part::FarTrees,
                recipe: Recipe::zone_scatter(),
            });
            let water: Vec<PlannedPart> = (plan.water_bodies())
                .map(|body| PlannedPart {
                    id: plan.water_id(body),
                    part: Part::Water(body),
                    recipe: Recipe::zone_water(),
                })
                .collect();
            let terrain: Vec<PlannedPart> = (plan.terrain_cells())
                .map(|cell| PlannedPart {
                    id: plan.terrain_id(cell),
                    part: Part::Terrain(cell),
                    recipe: Recipe::zone_terrain_tile(),
                })
                .collect();
            let shelter: Vec<PlannedPart> = (plan.shelter_cells().iter())
                .map(|&cell| PlannedPart {
                    id: plan.shelter_id(cell),
                    part: Part::Shelter(cell),
                    recipe: Recipe::zone_shelter(),
                })
                .collect();
            let parts = (parts.chain(navigation).chain(reflections).chain(ambient))
                .chain(scatter)
                .chain(water)
                .chain(terrain)
                .chain(shelter)
                .chain(colliders)
                .chain(far_trees)
                .collect();
            zones.insert(path.clone(), plan);
            Ok(parts)
        }
    }
}

/// A foliage document's impostor atlases (M6 W16): each opted-in tree kind's two maps, beside the document, within
/// `cook`'s budget, each a tail and the levels above it a tier may leave out (M6 W16b). A kind's parts lie one
/// after another, so its one bake feeds them all ([`LastImpostor`]).
fn impostor_parts(id: AssetId, bytes: &[u8], cook: Cook) -> Result<Vec<PlannedPart>, FoliageCookError> {
    let mut parts = Vec::new();
    for (kind, mesh) in foliage::impostor_kinds(bytes, cook)? {
        let atlas = sapphire_zone::foliage::ImpostorAtlas::of(id, &kind);
        for map in foliage::AtlasMap::ALL {
            let texture = match map {
                foliage::AtlasMap::Albedo => atlas.albedo,
                foliage::AtlasMap::Surface => atlas.surface,
            };
            parts.push(PlannedPart {
                id: texture,
                part: Part::Impostor { kind: kind.clone(), mesh, map },
                recipe: Recipe::impostor_map(),
            });
            parts.extend((0..foliage::atlas_levels_above(cook)).map(|level| PlannedPart {
                id: TextureLevel::id(texture, level),
                part: Part::ImpostorLevel { kind: kind.clone(), mesh, map, texture, level },
                recipe: Recipe::impostor_map().texture_level(),
            }));
        }
    }
    Ok(parts)
}

/// A mesh's merge groups' parts on `cook` (M5 L15): an atlas a map and a material for each, planned from
/// its sidecar and its members' documents, which are checked here, before anything cooks.
fn merge_parts(
    asset: &SourceAsset,
    settings: &MeshSettings,
    cook: Cook,
    sources: &HashMap<AssetId, SourceAsset>,
    files: &Sources,
) -> Result<Vec<PlannedPart>, CookError> {
    let lookup = |id| sources.get(&id).map(|asset| HeldSource { asset, files });
    let plans = merge::plan(settings, cook, &lookup)
        .map_err(|source| CookError::Merge { path: asset.path.clone(), source: Box::new(source) })?;
    let mut parts = Vec::new();
    for plan in plans {
        for &(map, kind) in &plan.maps {
            parts.push(PlannedPart {
                id: merge::atlas_id(asset.meta.id, &plan.name, map),
                part: Part::MergedMap { group: plan.name.clone(), map, kind },
                recipe: Recipe::merged_map(),
            });
        }
        parts.push(PlannedPart {
            id: merge::material_id(asset.meta.id, &plan.name),
            part: Part::MergedMaterial { group: plan.name },
            recipe: Recipe::merged_material(),
        });
    }
    Ok(parts)
}

/// An animation source's parts: its skeleton, unless it shares a rig, and its clips.
fn animation_parts(
    id: AssetId,
    settings: &ClipSettings,
    names: &[String],
    joints: &[Joint],
    recipe: Recipe,
    skeleton: PlannedPart,
) -> Result<Vec<PlannedPart>, ClipCookError> {
    if joints.is_empty() {
        return Err(ClipCookError::NoSkeleton);
    }
    let mut parts = Vec::new();
    if settings.rig.is_none() {
        parts.push(skeleton);
    }
    parts.extend(clip_parts(id, settings, false, names, joints, recipe)?);
    Ok(parts)
}

/// The clips a source's sidecar asks for. Checks its settings against the file, before anything
/// cooks: a name or joint it doesn't have is the sidecar's error, and names it.
fn clip_parts(
    id: AssetId,
    settings: &ClipSettings,
    on_mesh: bool,
    names: &[String],
    joints: &[Joint],
    recipe: Recipe,
) -> Result<Vec<PlannedPart>, ClipCookError> {
    if !settings.is_valid() {
        return Err(ClipCookError::Settings);
    }
    if on_mesh && settings.rig.is_some() {
        return Err(ClipCookError::RigOnMesh);
    }
    if !settings.humanoid.is_empty() {
        if settings.rig.is_some() {
            return Err(ClipCookError::RigAndHumanoid);
        }
        HumanMap::from_names(&settings.humanoid, &Skeleton::new(joints))?;
    }
    // The file's animations, then the mirrors it doesn't have under their names: what a clip may be
    // called, each with a file of its own.
    let mut all_names = names.to_vec();
    all_names.extend(settings.mirror.keys().filter(|name| !names.contains(name)).cloned());
    let files = clip_files(&all_names);
    let in_file = |name: &str| names.iter().position(|candidate| candidate == name);
    for (name, from) in &settings.mirror {
        if settings.mirror.contains_key(from) || in_file(from).is_none() {
            return Err(ClipCookError::MirrorSource { name: name.clone(), from: from.clone() });
        }
    }
    // What it cooks, for any rig: a mirror or events for anything else would be dropped unseen.
    let own: Vec<String> = settings.names.clone().unwrap_or_else(|| all_names.clone());
    let cooks = |name: &String| {
        own.contains(name) || settings.retarget.iter().any(|retarget| retarget.names.contains(name))
    };
    if let Some(name) = settings.mirror.keys().find(|name| !cooks(name)) {
        return Err(ClipCookError::UncookedMirror { name: name.clone() });
    }
    if let Some(name) = settings.events.keys().find(|name| !cooks(name)) {
        return Err(ClipCookError::UnknownEventClip { name: name.clone() });
    }
    // Where a clip's file is among `all_names`, and which of the file's animations it samples: a
    // mirror samples what it mirrors.
    let place_of = |name: &str| -> Result<(usize, usize), ClipCookError> {
        let file = all_names
            .iter()
            .position(|candidate| candidate == name)
            .ok_or_else(|| ClipCookError::UnknownClip { name: name.to_owned() })?;
        let sampled = settings.mirror.get(name).map_or(Some(file), |from| in_file(from));
        Ok((file, sampled.expect("a mirror's source was checked above")))
    };
    let mut seen = HashSet::new();
    let mut parts = Vec::new();
    for name in own {
        let (file, index) = place_of(&name)?;
        if !seen.insert((name.clone(), None)) {
            return Err(ClipCookError::DuplicateClip { name });
        }
        parts.push(PlannedPart {
            id: sapphire_assets::graph::imported_clip_id(id, &name, None),
            part: Part::Clip { index, name, file: files[file].clone(), target: None },
            recipe,
        });
    }
    for (entry, retarget) in settings.retarget.iter().enumerate() {
        for name in &retarget.names {
            let (file, index) = place_of(name)?;
            if !seen.insert((name.clone(), Some(retarget.target))) {
                return Err(ClipCookError::DuplicateClip { name: name.clone() });
            }
            parts.push(PlannedPart {
                id: sapphire_assets::graph::imported_clip_id(id, name, Some(retarget.target)),
                part: Part::Clip {
                    index,
                    name: name.clone(),
                    file: format!("{}.{}", files[file], retarget.target),
                    target: Some(entry),
                },
                recipe: recipe.retargeted(),
            });
        }
    }
    Ok(parts)
}

/// What stands for each clip name in its output's file name: the name, with anything a file system
/// might object to replaced, and its index added where that would make two names one file. Names
/// are the file's own and can't be asked to change.
fn clip_files(names: &[String]) -> Vec<String> {
    let safe = |name: &String| -> String {
        name.chars()
            .map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '_' })
            .collect()
    };
    let mut files: Vec<String> = names.iter().map(safe).collect();
    // A literal name can match a made-up one (`a_b-0`): suffix the clashing names until none clashes.
    // A suffix ends in its own name's index, so two names that have each taken one never meet again,
    // and this ends.
    loop {
        let folded: Vec<String> = files.iter().map(|file| file.to_lowercase()).collect();
        let clashing: Vec<usize> = (0..files.len())
            .filter(|&index| folded.iter().filter(|other| **other == folded[index]).count() > 1)
            .collect();
        if clashing.is_empty() {
            return files;
        }
        for index in clashing {
            files[index] = format!("{}-{index}", files[index]);
        }
    }
}

/// `path`'s file name without its extension.
fn file_stem(path: &Path) -> String {
    path.file_stem().map(|stem| stem.to_string_lossy().into_owned()).unwrap_or_default()
}

/// A source asset, its recipe and where it cooks to: the source's own asset, or one of its
/// sub-assets.
struct Planned {
    asset: SourceAsset,
    /// The sidecar's ID, or the sub-asset's derived one.
    id: AssetId,
    part: Part,
    /// The ID of the source's skeleton, if it cooks one: what its mesh and its clips name.
    skeleton: Option<AssetId>,
    recipe: Recipe,
    output: PathBuf,
}

impl Planned {
    /// Whether it cooks to a material: a material document's, or a merge group's (M5 L15).
    fn is_material(&self) -> bool {
        matches!(self.asset.meta.importer, ImportSettings::Material(_))
            || matches!(self.part, Part::MergedMaterial { .. } | Part::ProxyMaterial)
    }

    fn is_effect_sheet(&self) -> bool {
        matches!(self.asset.meta.importer, ImportSettings::EffectSheet(_))
    }

    fn is_probe_grid(&self) -> bool {
        matches!(self.asset.meta.importer, ImportSettings::ProbeGrid(_))
    }

    /// Whether it's a foliage document's own `.sfoliage` (not its impostors' maps).
    fn is_foliage_document(&self) -> bool {
        matches!(self.asset.meta.importer, ImportSettings::Foliage(_)) && self.part == Part::Own
    }

    fn is_move_set(&self) -> bool {
        matches!(self.asset.meta.importer, ImportSettings::MoveSet(_))
    }

    /// Whether it cooks to a mesh with no skeleton that isn't a zone's cell or shape: what a zone's instance or a
    /// foliage kind draws.
    fn is_static_mesh(&self) -> bool {
        self.recipe.extension == MESH_EXTENSION
            && self.skeleton.is_none()
            && !matches!(self.part, Part::Cell(_) | Part::Shape(_) | Part::Proxy(_))
    }

    /// Whether it cooks to a mesh: a mesh source's own asset.
    fn is_mesh(&self) -> bool {
        self.part == Part::Own && self.asset.meta.importer.mesh().is_some()
    }

    /// Whether it cooks to a rig: a VRM's.
    fn is_rig(&self) -> bool {
        self.part == Part::Rig
    }

    fn is_anim_graph(&self) -> bool {
        matches!(self.asset.meta.importer, ImportSettings::AnimGraph(_))
    }

    fn is_motion(&self) -> bool {
        matches!(self.asset.meta.importer, ImportSettings::Motion(_))
    }

    fn is_variant(&self) -> bool {
        matches!(self.asset.meta.importer, ImportSettings::Variant(_))
    }

    /// Whether it's a terrain's layer table, which reads its cooked textures (M6 W12a).
    fn is_terrain_layers(&self) -> bool {
        matches!(self.asset.meta.importer, ImportSettings::TerrainLayers(_))
    }

    /// Whether it cooks to a texture: an image's, a procedural texture's or a map's own asset.
    fn is_texture(&self) -> bool {
        self.part == Part::Own && self.recipe.extension == TEXTURE_EXTENSION
    }

    /// Whether it's a zone's `.szone`, which reads its meshes.
    fn is_own_zone(&self) -> bool {
        self.part == Part::Own && matches!(self.asset.meta.importer, ImportSettings::Zone(_))
    }

    /// Whether its cook reads skeletons or rigs that other assets cook.
    fn reads_rigs(&self) -> bool {
        let importer = &self.asset.meta.importer;
        matches!(self.part, Part::Clip { .. } | Part::KeyPose { .. } | Part::Ragdoll)
            || matches!(importer, ImportSettings::KeyPose(_))
            || (self.part == Part::Own && importer.shared_rig().is_some())
    }

    fn is_sound(&self) -> bool {
        matches!(self.asset.meta.importer, ImportSettings::Sound(_))
    }

    fn is_font(&self) -> bool {
        matches!(self.asset.meta.importer, ImportSettings::Font(_))
    }

    fn is_cue(&self) -> bool {
        matches!(self.asset.meta.importer, ImportSettings::Cue(_))
    }

    /// Whether it cooks to a clip: a sub-asset of an animation source, or a key-pose document.
    fn is_clip(&self) -> bool {
        matches!(self.part, Part::Clip { .. } | Part::KeyPose { .. })
            || (self.part == Part::Own && matches!(self.asset.meta.importer, ImportSettings::KeyPose(_)))
    }
}

/// What a cook of the planned tree shares between threads.
#[derive(Clone, Copy)]
struct PlannedTree<'a> {
    plan: &'a [Planned],
    by_id: &'a HashMap<AssetId, usize>,
    sources: &'a HashMap<AssetId, &'a SourceAsset>,
    /// Zones' plans by their sources' paths.
    zones: &'a HashMap<PathBuf, ZonePlan>,
    cache: Option<&'a Cache>,
    /// The cook's reads of its sources.
    files: &'a Sources,
    cook: Cook,
    memory: &'a CookMemory,
    fluent: &'a FluentFiles,
    /// The content root's flag registry, which dialogues read.
    flags: &'a Registry,
    /// What the screens show, once the tree's documents and tables have cooked: before fonts do.
    screens: &'a OnceLock<ScreenCharacters>,
    /// Each planned asset's times so far.
    clocks: &'a AssetClocks,
    /// What a cook reads that many of its assets share, read once a cook (M6 C11c).
    reads: &'a KeyReads<'a>,
}

impl<'a> PlannedTree<'a> {
    /// The tree's assets, as a thread that remembers `remembered` sees them with `cooked` cooked: an
    /// asset past the end of `cooked` hasn't.
    fn assets<'b>(&self, cooked: &'b [Option<CookedAsset>], remembered: &'b Remembered) -> Assets<'b>
    where
        'a: 'b,
    {
        Assets {
            plan: self.plan,
            by_id: self.by_id,
            cooked,
            sources: self.sources,
            zones: self.zones,
            cache: self.cache,
            files: self.files,
            clip_sources: &remembered.clip_sources,
            last_source: &remembered.last_source,
            textures: &remembered.last_texture,
            impostors: &remembered.last_impostor,
            shelter: &remembered.last_shelter,
            scatter: &remembered.last_scatter,
            memory: self.memory,
            fluent: self.fluent,
            flags: self.flags,
            screens: self.screens,
            reads: self.reads,
            cook: self.cook,
        }
    }

    /// The plan's asset `index`'s key.
    fn key(&self, index: usize, assets: &Assets<'_>) -> Result<Keyed, CookError> {
        let planned = &self.plan[index];
        self.clocks
            .time(index, Step::Key, || guarded(&planned.asset.path, || key_asset(planned, assets, self.cook)))
    }

    /// Brings the output of the plan's asset `index` up to date, by its key.
    fn finish(&self, index: usize, keyed: Keyed, assets: &Assets<'_>) -> Result<CookedAsset, CookError> {
        let planned = &self.plan[index];
        self.clocks.time(index, Step::Cook, || {
            guarded(&planned.asset.path, || finish_asset(planned, keyed, assets, self.cache, self.cook))
        })
    }
}

/// What a thread keeps from one asset to the next, each holding one source's data.
#[derive(Default)]
struct Remembered {
    clip_sources: ClipSources,
    last_source: LastSource,
    last_texture: LastTexture,
    last_impostor: LastImpostor,
    last_shelter: LastZone,
    last_scatter: LastZone,
}

/// The content tree's assets by ID, with what has cooked so far.
struct Assets<'a> {
    plan: &'a [Planned],
    by_id: &'a HashMap<AssetId, usize>,
    cooked: &'a [Option<CookedAsset>],
    /// Sources by their sidecars' IDs, whether they have an asset of that ID or not.
    sources: &'a HashMap<AssetId, &'a SourceAsset>,
    zones: &'a HashMap<PathBuf, ZonePlan>,
    /// What a navmesh keeps its tiles in.
    cache: Option<&'a Cache>,
    /// The cook's reads of its sources, each held to the first version of it ([`crate::sources`]).
    files: &'a Sources,
    clip_sources: &'a ClipSources,
    last_source: &'a LastSource,
    /// The texture chain this thread cooked last.
    textures: &'a LastTexture,
    /// The impostor atlas this thread baked last (M6 W16b).
    impostors: &'a LastImpostor,
    /// What the shelter tiles of the zone this thread keyed last read (M6 C11b). Placed meshes and their
    /// materials have cooked before the first tile is keyed, so this stands for the whole cook.
    shelter: &'a LastZone,
    /// What the scatter sets of the zone this thread keyed last all read (M6 C11b), their own cells' strokes aside.
    scatter: &'a LastZone,
    memory: &'a CookMemory,
    fluent: &'a FluentFiles,
    flags: &'a Registry,
    screens: &'a OnceLock<ScreenCharacters>,
    /// What a cook reads that many of its assets share, read once a cook (M6 C11c).
    reads: &'a KeyReads<'a>,
    /// The cook being made: what a merge (M5 L15) plans for.
    cook: Cook,
}

/// A source's rig as other assets read it: its cooked skeleton and where its humanoid map comes
/// from. A mesh that shares a skeleton stands for its owner's.
#[derive(Clone, Copy)]
struct RigSource<'a> {
    skeleton_id: AssetId,
    skeleton: &'a CookedAsset,
    /// A VRM's.
    rig: Option<&'a CookedAsset>,
    /// A sidecar's.
    names: Option<&'a BTreeMap<HumanBone, String>>,
    /// The source's own mesh, whose morph targets a key-pose document names.
    mesh: Option<&'a CookedAsset>,
    /// The ID of the source the skeleton is cooked from.
    owner: AssetId,
}

impl RigSource<'_> {
    fn has_map(&self) -> bool {
        self.rig.is_some() || self.names.is_some()
    }

    /// Its humanoid map, on its cooked `skeleton`.
    fn map(&self, skeleton: &Skeleton) -> Result<Option<HumanMap>, ClipCookError> {
        if let Some(rig) = self.rig {
            let bytes = read_cooked(rig).map_err(KeyPoseError::Read)?;
            let rig = CharacterRig::from_cooked(&bytes).map_err(KeyPoseError::Rig)?;
            return Ok(Some(HumanMap::from_rig(&rig)));
        }
        self.names.map(|names| HumanMap::from_names(names, skeleton)).transpose().map_err(Into::into)
    }

    /// Its cooked skeleton.
    fn read_skeleton(&self) -> Result<Skeleton, ClipCookError> {
        let bytes = read_cooked(self.skeleton).map_err(KeyPoseError::Read)?;
        Ok(Skeleton::from_cooked(&bytes).map_err(KeyPoseError::Skeleton)?)
    }

    /// What keys its map, for an asset cooked through it.
    fn dependencies(&self, name: &str) -> Vec<Dependency> {
        let asset = |asset: &CookedAsset| Dependency::Asset { id: asset.id, key: asset.key };
        let mut dependencies = vec![asset(self.skeleton)];
        dependencies.extend(self.rig.map(asset));
        if let Some(names) = self.names {
            let text: String =
                names.iter().map(|(bone, joint)| format!("{}={joint};", bone.name())).collect();
            dependencies.push(Dependency::File {
                path: format!("#humanoid {name}"),
                hash: blake3::hash(text.as_bytes()),
            });
        }
        dependencies
    }
}

/// An asset's cooked file, aligned as its readers need it.
pub(crate) fn read_cooked(
    asset: &CookedAsset,
) -> Result<sapphire_serialize::cooked::AlignedVec<16>, io::Error> {
    let mut file = fs::File::open(&asset.output)?;
    // Length only sizes the first allocation. Always read to EOF, including if the file grew.
    let size = match file.metadata() {
        Ok(meta) if meta.is_file() && meta.len() <= sapphire_assets::pack::MAX_ASSET_SIZE => {
            meta.len() as usize
        }
        _ => 0,
    };
    let mut aligned = sapphire_serialize::cooked::AlignedVec::<16>::with_capacity(size);
    aligned.extend_from_reader(&mut file)?;
    Ok(aligned)
}

impl<'a> Assets<'a> {
    /// The source of ID `id`, read through the cook's reads.
    fn source(&self, id: AssetId) -> Option<HeldSource<'a>> {
        self.sources.get(&id).map(|asset| HeldSource { asset, files: self.files })
    }

    fn get(&self, id: AssetId) -> Option<&'a Planned> {
        self.by_id.get(&id).map(|&index| &self.plan[index])
    }

    /// What a material's cook knows about asset `id`.
    fn referenced(&self, id: AssetId) -> Option<Referenced<'a>> {
        let index = *self.by_id.get(&id)?;
        let planned = &self.plan[index];
        let (class, map) = match &planned.part {
            Part::MergedMap { kind, .. } => (Some(*kind), None),
            Part::ProxyMap(map) => (Some(map.kind()), None),
            _ => (
                TextureKind::of(&planned.asset.meta.importer),
                Some(HeldSource { asset: &planned.asset, files: self.files }),
            ),
        };
        Some(Referenced {
            source: &planned.asset.path,
            class,
            cooked: self
                .cooked
                .get(index)
                .and_then(Option::as_ref)
                .map(|asset| (asset.output.as_path(), asset.key)),
            map,
        })
    }

    /// What a probe grid's or reflection probes' cook knows about asset `id`.
    fn probe_input(&self, id: AssetId) -> Option<ProbeInput<'a>> {
        let index = *self.by_id.get(&id)?;
        let planned = &self.plan[index];
        let cooked = self.cooked.get(index).and_then(Option::as_ref);
        Some(ProbeInput {
            source: &planned.asset.path,
            files: self.files,
            slots: &self.reads.meshes,
            settings: &planned.asset.meta.importer,
            mesh: planned.is_mesh() || matches!(planned.part, Part::Cell(_)),
            cooked: cooked.map(|asset| (asset.output.as_path(), asset.key)),
            output_hash: cooked.map(|asset| asset.output_hash),
        })
    }

    /// The cooked asset `id`, if it has cooked.
    fn cooked(&self, id: AssetId) -> Option<&'a CookedAsset> {
        self.cooked.get(*self.by_id.get(&id)?)?.as_ref()
    }

    /// The rig of source `id`: its own, or the one it shares.
    fn rig_source(&self, id: AssetId) -> Option<RigSource<'a>> {
        let source = self.sources.get(&id)?;
        let owner = source.meta.importer.shared_rig().unwrap_or(id);
        let owner_source = self.sources.get(&owner)?;
        if owner_source.meta.importer.shared_rig().is_some() {
            return None;
        }
        let skeleton_id = meta::sub_asset_id(owner, SKELETON);
        Some(RigSource {
            skeleton_id,
            skeleton: self.cooked(skeleton_id)?,
            rig: self.cooked(meta::sub_asset_id(owner, vrm::RIG.name)),
            names: owner_source
                .meta
                .importer
                .clips()
                .map(|clips| &clips.humanoid)
                .filter(|names| !names.is_empty()),
            mesh: source.meta.importer.mesh().and_then(|_| self.cooked(id)),
            owner,
        })
    }

    /// The rig a sidecar's `rig` or `skeleton` shares: `id` must cook it. What shares a skeleton names
    /// `id`'s as its own, and a source sharing another's cooks none, so a mesh going through one would
    /// name a skeleton nothing makes.
    fn shared_rig_source(&self, id: AssetId) -> Result<RigSource<'a>, ClipCookError> {
        self.rig_source(id).filter(|rig| rig.owner == id).ok_or(ClipCookError::UnknownRig { id })
    }

    /// Refuses a held mesh on `joint` of `mesh` when this cook's skeleton cut (M6 C8) drops that joint,
    /// which the runtime finds by name: it would cook clean and fail at load on that cook alone.
    fn held_joint_stays(&self, path: &Path, mesh: AssetId, joint: &str) -> Result<(), CookError> {
        held_joint_kept(path, joint, &self.dropped_joints(mesh)?, self.cook)
    }

    /// The joints this cook's skeleton cut (M6 C8) drops from source `id`, by name: none for a source
    /// whose sidecar caps no joints on this cook, or whose skeleton fits its cap.
    fn dropped_joints(&self, id: AssetId) -> Result<Vec<String>, CookError> {
        let Some(source) = self.sources.get(&id) else { return Ok(Vec::new()) };
        let Some(owner) = self.sources.get(&source.meta.importer.shared_rig().unwrap_or(id)) else {
            return Ok(Vec::new());
        };
        dropped_joints(owner, self.cook, self.files)
    }

    /// The rig a key-pose document cooks for: `id`, which the sidecar must name, must have a map. Its
    /// mesh has cooked if it has one: a rig with none skips a document's morph weights, and a mesh yet
    /// to cook must never read as that, or the order of file names would decide what a clip holds.
    fn key_pose_rig(&self, id: Option<AssetId>) -> Result<RigSource<'a>, KeyPoseError> {
        let id = id.ok_or(KeyPoseError::NoRig)?;
        let rig = self.rig_source(id).filter(RigSource::has_map).ok_or(KeyPoseError::UnknownRig { id })?;
        if rig.mesh.is_none() && self.get(id).is_some() {
            return Err(KeyPoseError::MeshNotCooked { id });
        }
        Ok(rig)
    }

    /// The clip a move names ([`moves`]), by what its document says.
    fn clip_of_move(&self, clip: &ClipMotionDocument) -> Result<&'a Planned, BakeError> {
        let id_of = |field, text: &str| {
            text.parse::<AssetId>().map_err(|_| BakeError::NotAnId { field, text: text.to_owned() })
        };
        let source_id = id_of("source", &clip.source)?;
        let rig = clip.rig.as_deref().map(|text| id_of("rig", text)).transpose()?;
        let source = self.sources.get(&source_id).ok_or(BakeError::UnknownSource { id: source_id })?;
        let id = match &source.meta.importer {
            ImportSettings::KeyPose(settings) => {
                if clip.name.is_some() {
                    return Err(BakeError::NameOnKeyPose);
                }
                match rig.filter(|rig| Some(*rig) != settings.rig) {
                    Some(rig) => meta::sub_asset_id(source_id, &format!("rig/{rig}")),
                    None => source_id,
                }
            }
            importer if importer.clips().is_some() => {
                let name = clip.name.as_deref().ok_or(BakeError::NoName)?;
                sapphire_assets::graph::imported_clip_id(source_id, name, rig)
            }
            _ => return Err(BakeError::NotAClipSource { id: source_id }),
        };
        self.get(id).ok_or(BakeError::NotCooked { source_id })
    }

    /// The clips that have cooked for the skeleton `skeleton`, in the plan's order.
    fn clips_on(&self, skeleton: AssetId) -> impl Iterator<Item = &'a CookedAsset> {
        self.plan
            .iter()
            .filter(move |planned| {
                planned.is_clip() && self.rig_of_clip(planned).is_some_and(|rig| rig.skeleton_id == skeleton)
            })
            .filter_map(|planned| self.cooked(planned.id))
    }

    /// The rig the clip of `planned` is for.
    fn rig_of_clip(&self, planned: &Planned) -> Option<RigSource<'a>> {
        let importer = &planned.asset.meta.importer;
        let id = match (&planned.part, importer) {
            (Part::KeyPose { rig, .. }, _) => *rig,
            (_, ImportSettings::KeyPose(settings)) => settings.rig?,
            (Part::Clip { target: Some(entry), .. }, _) => importer.clips()?.retarget[*entry].target,
            (Part::Clip { target: None, .. }, _) => planned.asset.meta.id,
            _ => return None,
        };
        self.rig_source(id)
    }
}

/// A move's tables, baked from the clip it names.
fn move_tables(clip: &ClipMotionDocument, assets: &Assets<'_>) -> Result<BakedTables, BakeError> {
    let planned = assets.clip_of_move(clip)?;
    let SourceAsset { path, meta } = &planned.asset;
    let rig = assets.rig_of_clip(planned).ok_or(BakeError::NotCooked { source_id: meta.id })?;
    let bytes = assets.files.bytes(path).map_err(BakeError::Read)?;
    let samples = clip_samples(planned, &bytes, assets).map_err(Box::new)?;
    let skeleton = samples.skeleton.as_ref().ok_or_else(|| Box::new(ClipCookError::NoSkeleton))?;
    let map = rig.map(skeleton).map_err(Box::new)?;
    let cooked = |error: KeyPoseError| Box::new(ClipCookError::KeyPose(error));
    let constraints = match rig.rig {
        Some(rig) => {
            let bytes = read_cooked(rig).map_err(|error| cooked(KeyPoseError::Read(error)))?;
            CharacterRig::from_cooked(&bytes).map_err(|error| cooked(KeyPoseError::Rig(error)))?.constraints
        }
        None => Vec::new(),
    };
    moves::bake(
        clip,
        &TableInput { sampled: &samples.sampled, skeleton, map: map.as_ref(), constraints: &constraints },
    )
}

/// What a clip's cook and a move's bake both start from: its samples, and the rig they index.
struct ClipSamples {
    sampled: SampledClip,
    skeleton: Option<Skeleton>,
    /// What the clip names as its skeleton.
    skeleton_id: Option<AssetId>,
    morph_defaults: Vec<f32>,
    /// The skeleton's humanoid map, where it has one: where the clip's feet are.
    map: Option<HumanMap>,
    /// What a retarget did to the hinges it didn't leave to the turns.
    hinges: Vec<HingeReport>,
}

impl ClipSamples {
    /// What the clip's cook reduces against.
    fn target(&self) -> ClipTarget<'_> {
        ClipTarget {
            skeleton: self.skeleton_id.zip(self.skeleton.as_ref()),
            morph_defaults: &self.morph_defaults,
            map: self.map.as_ref(),
        }
    }

    /// The clip, cooked with `contacts` and `events`, as bytes the runtime reads.
    fn cook(
        &self,
        error: ReductionError,
        contacts: ContactSettings,
        events: &[EventSettings],
    ) -> Result<Vec<u8>, ClipCookError> {
        if !error.is_valid() || !contacts.is_valid() || !events.iter().all(EventSettings::is_valid) {
            return Err(ClipCookError::Settings);
        }
        clip::check_events(&self.sampled, events)?;
        written_clip(&clip::cook(&self.sampled, &self.target(), &ClipOptions { error, contacts, events }))
    }
}

/// The samples of the clip `planned`, whose source's contents are `bytes`.
fn clip_samples(planned: &Planned, bytes: &[u8], assets: &Assets<'_>) -> Result<ClipSamples, ClipCookError> {
    let SourceAsset { path, meta } = &planned.asset;
    if let Part::Clip { index, name, target, .. } = &planned.part {
        let clips = meta.importer.clips().ok_or(ClipCookError::NoSkeleton)?;
        let input = ClipInput {
            path,
            bytes,
            importer: &meta.importer,
            clips,
            index: *index,
            name,
            skeleton: planned.skeleton,
        };
        return source_samples(&input, target.map(|entry| &clips.retarget[entry]), assets);
    }
    let ImportSettings::KeyPose(settings) = &meta.importer else {
        return Err(ClipCookError::NoSkeleton);
    };
    let rig = if let Part::KeyPose { rig, .. } = &planned.part { Some(*rig) } else { settings.rig };
    key_pose_samples(path, bytes, rig, assets)
}

/// A source's hash, and its contents once something asks for them: a key that reads nothing of its source
/// but its hash, known by its stat ([`crate::cache::StatCache`]), never reads the file (M6 C11).
struct SourceBytes {
    path: PathBuf,
    hash: blake3::Hash,
    bytes: OnceCell<Vec<u8>>,
    /// Set once its contents have been hashed.
    checked: OnceCell<()>,
}

impl SourceBytes {
    /// Its contents for a key, which names what they name: read the first time they're asked for, and what its hash was
    /// made from ([`Sources::look`]).
    fn bytes(&self, files: &Sources) -> Result<&[u8], CookError> {
        if let Some(bytes) = self.bytes.get() {
            return Ok(bytes);
        }
        let bytes = look_at(&self.path, files)?;
        Ok(self.bytes.get_or_init(|| bytes))
    }

    /// Its contents for something kept to be made from: what its hash was made from, or an error
    /// ([`Sources::check`]), since a key mustn't cover what another version of its source cooks to.
    fn checked_bytes(&self, files: &Sources) -> Result<&[u8], CookError> {
        let bytes = self.bytes(files)?;
        if self.checked.get().is_none() {
            files
                .check(&self.path, bytes)
                .map_err(|source| CookError::Read { path: self.path.clone(), source })?;
            let _ = self.checked.set(());
        }
        Ok(bytes)
    }
}

/// The source read last: a source's parts cook one after another, so a file of 100 clips is read and
/// hashed once rather than 100 times, on every cook, and all its parts read one version of it. Only
/// one source's bytes are ever held, as [`ClipSources`] holds one source's import.
#[derive(Default)]
struct LastSource(RefCell<Option<(PathBuf, Rc<SourceBytes>)>>);

impl LastSource {
    /// The source at `path`, by its hash through `files`.
    fn read(&self, path: &Path, files: &Sources) -> Result<Rc<SourceBytes>, CookError> {
        if let Some((last, source)) = &*self.0.borrow()
            && last == path
        {
            return Ok(Rc::clone(source));
        }
        // Before the read, so two sources are never held at once.
        *self.0.borrow_mut() = None;
        let read_error = |source| CookError::Read { path: path.to_owned(), source };
        let hash = files.hash(path).map_err(read_error)?;
        let hash = hash.ok_or_else(|| read_error(io::ErrorKind::NotFound.into()))?;
        let source = Rc::new(SourceBytes {
            path: path.to_owned(),
            hash,
            bytes: OnceCell::new(),
            checked: OnceCell::new(),
        });
        *self.0.borrow_mut() = Some((path.to_owned(), Rc::clone(&source)));
        Ok(source)
    }
}

/// The texture cooked last: a texture's tail and its levels above (M5 M3) cook one after another from
/// one chain, so it's cooked once rather than once a part. Only one texture's chain is ever held.
#[derive(Default)]
struct LastTexture(RefCell<Option<(PathBuf, blake3::Hash, Rc<CookedTexture>)>>);

impl LastTexture {
    /// The chain of the texture or procedural texture source `bytes` read from `path`, cooked for
    /// `cook`.
    fn cook(
        &self,
        path: &Path,
        bytes: &[u8],
        settings: &ImportSettings,
        cook: Cook,
        memory: &CookMemory,
    ) -> Result<Rc<CookedTexture>, CookError> {
        let hash = blake3::hash(bytes);
        if let Some((last, last_hash, chain)) = &*self.0.borrow()
            && last == path
            && *last_hash == hash
        {
            return Ok(Rc::clone(chain));
        }
        *self.0.borrow_mut() = None;
        let chain = match settings {
            ImportSettings::Texture(settings) => {
                let _held = memory.hold(texture::cook_memory(path, bytes));
                texture::cook_chain(path, bytes, settings, cook).map_err(|source| CookError::Texture {
                    path: path.to_owned(),
                    source: Box::new(source),
                })?
            }
            ImportSettings::ProceduralTexture(settings) => {
                let _held = memory.hold(procedural::cook_memory(bytes));
                procedural::cook_chain(bytes, settings, cook).map_err(|source| CookError::Procedural {
                    path: path.to_owned(),
                    source: Box::new(source),
                })?
            }
            _ => unreachable!("only textures and procedural textures cook a chain"),
        };
        let chain = Rc::new(chain);
        *self.0.borrow_mut() = Some((path.to_owned(), hash, Rc::clone(&chain)));
        Ok(chain)
    }
}

/// What one kind of part of the zone keyed last depends on (M6 C11b), the same for every part of that kind: each
/// shelter tile measures all the zone places, and each scatter set keeps off it. It's read for the first keyed, the
/// checks of what the zone names among it, rather than once a part; a refusal is the first part's, which ends the
/// cook. What differs between a zone's parts is added outside it, as a set's strokes are: read into it, the first
/// part's would be every part's.
#[derive(Default)]
struct LastZone(RefCell<Option<(PathBuf, Vec<Dependency>)>>);

#[cfg(test)]
thread_local! {
    static ENCOUNTER_READINGS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static CUE_READINGS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// How often this thread's [`LastZone`]s have read what they keep.
    static ZONE_READINGS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl LastZone {
    /// What each of the kind's parts of the zone at `zone` depends on, by `read` the first time.
    fn dependencies(
        &self,
        zone: &Path,
        read: impl FnOnce() -> Result<Vec<Dependency>, CookError>,
    ) -> Result<Vec<Dependency>, CookError> {
        if let Some((last, dependencies)) = &*self.0.borrow()
            && last == zone
        {
            return Ok(dependencies.clone());
        }
        #[cfg(test)]
        ZONE_READINGS.set(ZONE_READINGS.get() + 1);
        let dependencies = read()?;
        *self.0.borrow_mut() = Some((zone.to_owned(), dependencies.clone()));
        Ok(dependencies)
    }
}

/// Whether a source's own asset is a static mesh, as [`Planned::is_static_mesh`] judges it once the tree is
/// planned: a mesh that shares no rig and has no skeleton of its own. `check` holds a foliage kind's model to
/// it without planning the tree (M6 G1a).
pub(crate) fn is_static_mesh_source(asset: &SourceAsset, files: &Sources) -> Result<bool, CookError> {
    let importer = &asset.meta.importer;
    if Recipe::for_settings(importer).extension != MESH_EXTENSION || importer.shared_rig().is_some() {
        return Ok(false);
    }
    let path = &asset.path;
    let read = || look_at(path, files);
    match importer {
        ImportSettings::Vrm(_) => Ok(false),
        ImportSettings::Gltf(settings) => gltf::has_skeleton(&read()?, settings.clips.is_some())
            .map(|skinned| !skinned)
            .map_err(|source| CookError::Import { path: path.clone(), source }),
        ImportSettings::Fbx(settings) => fbx::has_skeleton(&read()?, settings.clips.is_some())
            .map(|skinned| !skinned)
            .map_err(|source| CookError::Fbx { path: path.clone(), source: Box::new(source) }),
        _ => Ok(true),
    }
}

/// Runs `cook` for the source at `path`, a panic becoming an error that names it. Importers and
/// cookers report what they find wrong themselves; this is the last line of defence, for what
/// slips past them or panics inside a crate they call, so that the file is named all the same.
pub(crate) fn guarded<T>(path: &Path, cook: impl FnOnce() -> Result<T, CookError>) -> Result<T, CookError> {
    panic::catch_unwind(AssertUnwindSafe(cook)).unwrap_or_else(|payload| {
        let text = payload.downcast_ref::<&str>().map(|text| (*text).to_owned());
        let message = text.or_else(|| payload.downcast_ref::<String>().cloned());
        Err(CookError::Panicked { path: path.to_owned(), message: message.unwrap_or_default() })
    })
}

/// An asset's key, and the hash of its output as it stands.
#[derive(Clone)]
struct Keyed {
    key: CacheKey,
    current: Option<blake3::Hash>,
}

/// Keys one asset.
fn key_asset(planned: &Planned, assets: &Assets<'_>, cook: Cook) -> Result<Keyed, CookError> {
    let path = &planned.asset.path;
    let source = assets.last_source.read(path, assets.files)?;
    let key = asset_key(planned, &source, assets, cook)?;
    let output = &planned.output;
    let current = assets
        .files
        .stats()
        .hash(output, Role::Output)
        .map_err(|source| CookError::Read { path: output.clone(), source })?;
    Ok(Keyed { key, current })
}

/// The key of one asset cooked from `source`, by everything else it reads, each file as the cook first met it.
fn asset_key(
    planned: &Planned,
    source: &SourceBytes,
    assets: &Assets<'_>,
    cook: Cook,
) -> Result<CacheKey, CookError> {
    let Planned { asset: SourceAsset { path, meta }, part, skeleton, recipe, .. } = planned;
    let mut dependencies = dependencies(path, meta.id, source, &meta.importer, part, assets)?;
    dependencies.extend(part_dependencies(path, part, *skeleton, &meta.importer));
    // A cell's, a navmesh's or reflection probes' key holds what's in it, rather than the whole document (see `zone`).
    let keyed_source = match part {
        Part::Cell(place) => assets.zones[path].recipe(*place),
        Part::Shape(shape) => assets.zones[path].shape_recipe(shape),
        Part::Proxy(cell) => assets.zones[path].proxy_recipe(*cell),
        Part::ProxyMap(_) | Part::ProxyMaterial => assets.zones[path].proxy_palette_recipe(),
        Part::Navigation => assets.zones[path].navigation_recipe(),
        Part::Reflections => assets.zones[path].reflections_recipe(),
        Part::Ambient => assets.zones[path].ambient_recipe(),
        Part::Scatter(cell) => assets.zones[path].scatter_recipe(*cell),
        Part::Trunks => assets.zones[path].foliage_recipe().expect("only a zone with foliage joins trunks"),
        Part::FarTrees => {
            assets.zones[path].foliage_recipe().expect("only a zone with foliage gathers far trees")
        }
        Part::Water(body) => assets.zones[path].water_recipe(*body, cook).map_err(zone_error(path))?,
        Part::Shelter(cell) => assets.zones[path].shelter_recipe(*cell, cook),
        // The document selects the mesh. Its cooked geometry, materials and maps are dependencies,
        // so edits to placement rules or trunks leave the atlas and its split levels alone.
        Part::Impostor { mesh, .. } | Part::ImpostorLevel { mesh, .. } => blake3::hash(&mesh.to_bytes()),
        Part::Terrain(cell) => {
            assets.zones[path].terrain().expect("only a zone with terrain plans tiles").recipe(*cell)
        }
        // It reads the skeleton and the map as cooked, and its document, which its dependencies hold.
        Part::Ragdoll => blake3::hash(b"ragdoll"),
        _ => source.hash,
    };
    // A navmesh and ambient characters read nothing of how a zone's meshes cook (its cells' levels and
    // outlines, M5 D6), so a save to those leaves them alone.
    let unread = ImportSettings::Zone(zone::ZoneSettings::default());
    let settings = match part {
        Part::Navigation
        | Part::Ambient
        | Part::Scatter(_)
        | Part::Trunks
        | Part::FarTrees
        | Part::Water(_)
        | Part::Terrain(_)
        | Part::Shelter(_)
        | Part::Ragdoll => &unread,
        _ => &meta.importer,
    };
    Ok(CacheKey::new(&KeyInputs {
        source: keyed_source,
        recipe,
        settings,
        cook,
        dependencies: &dependencies,
    }))
}

/// See [`CookedAsset::name`].
fn asset_name(path: &Path, part: &Part) -> String {
    if let Part::Clip { name, .. } = part {
        return name.clone();
    }
    let file = path.file_name().and_then(|file| file.to_str()).unwrap_or_default();
    file.split('.').next().unwrap_or_default().to_owned()
}

/// Brings one asset's output up to date, by its key.
fn finish_asset(
    planned: &Planned,
    Keyed { key, current }: Keyed,
    assets: &Assets<'_>,
    cache: Option<&Cache>,
    cook: Cook,
) -> Result<CookedAsset, CookError> {
    let Planned { asset: SourceAsset { path, meta }, id, part, skeleton, output, .. } = planned;
    let ships_with: Vec<AssetId> = match part {
        Part::Trunks => assets.zones[path].document().colliders.into_iter().collect(),
        _ => Vec::new(),
    };
    let done = |status, output_hash, warning, note| CookedAsset {
        id: *id,
        source: path.clone(),
        output: output.clone(),
        key,
        output_hash,
        status,
        name: asset_name(path, part),
        texture: TextureOf::of(*id, &meta.importer, part),
        ships_with: ships_with.clone(),
        warning,
        note,
    };

    let mut cached = None;
    if let Some(cache) = cache
        && let Some(hash) = cache.recorded_output_hash(&key, &assets.reads.outputs)?
    {
        if current == Some(hash) {
            let cooked =
                || fs::read(output).map_err(|source| CookError::Read { path: output.clone(), source });
            let warning = asset_warning(planned, cooked, assets)?;
            if *part == Part::Physique {
                keep_report(planned, &key, None, assets, Some(cache))?;
            }
            return Ok(done(CookStatus::UpToDate, hash, warning, None));
        }
        cached = cache.get(&key)?;
    }
    let mut report = None;
    let (status, cooked, note) = match cached {
        Some(cooked) => (CookStatus::Cached, cooked, None),
        None => {
            let source = assets.last_source.read(path, assets.files)?;
            // What it cooks is what its key hashed: a save since, one the stat cache can't see (keeping size and
            // time) among them, is refused as it's read, never stored under the other version's key.
            let bytes = source.checked_bytes(assets.files)?;
            let mut beside = Beside::default();
            let cooked = cook_source(
                path,
                meta.id,
                bytes,
                &meta.importer,
                part,
                *skeleton,
                cook,
                assets,
                &mut beside,
            )?;
            // Its other files are held too, long after its key as it may read them. A reader that made something
            // else of a refusal than an error keeps nothing either.
            unchanged(assets.files)?;
            if let Some(cache) = cache {
                cache.put(&key, &cooked)?;
            }
            report = beside.report;
            (CookStatus::Cooked, cooked, beside.note)
        }
    };
    if *part == Part::Physique {
        keep_report(planned, &key, report, assets, cache)?;
    }
    let hash = blake3::hash(&cooked);
    if current != Some(hash) {
        write_atomically(output, &cooked)?;
        assets
            .files
            .stats()
            .wrote(output, hash)
            .map_err(|source| CookError::Read { path: output.clone(), source })?;
    }
    let warning = asset_warning(planned, || Ok(cooked), assets)?;
    Ok(done(status, hash, warning, note))
}

/// Bakes the probe grid at `path`: its bytes, and a note of how far its box grew past its bounds, if it did.
fn cook_probe_grid(
    path: &Path,
    bytes: &[u8],
    cook: Cook,
    assets: &Assets<'_>,
) -> Result<(Vec<u8>, Option<String>), CookError> {
    let document = probes::read(bytes).map_err(probe_error(path))?;
    let (cooked, growth) = probes::cook(&document, path, cook, assets.files, |id| assets.probe_input(id))
        .map_err(probe_error(path))?;
    let spacing = cook.pick(document.spacing);
    let note = (!growth.is_none()).then(|| {
        format!("its box grows {growth}, {spacing} m a cell, so every lookup of what lies inside them is a cell inside it")
    });
    Ok((cooked, note))
}

/// What keys a part of a source apart from its other parts, and from the same bytes under another
/// sidecar, besides what every part's key holds. A key leaves a source's ID out, so that a copied
/// source is a hit, until a cooked format holds an ID: a mesh's skin and a clip name their skeleton.
fn part_dependencies(
    path: &Path,
    part: &Part,
    skeleton: Option<AssetId>,
    settings: &ImportSettings,
) -> Vec<Dependency> {
    let marker = |path: String| Dependency::File { path, hash: blake3::hash(b"") };
    let mut dependencies = Vec::new();
    if matches!(part, Part::Own | Part::Clip { .. } | Part::Physique)
        && let Some(id) = skeleton
    {
        dependencies.push(marker(format!("#skeleton {id}")));
    }
    if let Part::Clip { name, target, .. } = part {
        // Imported clip IDs changed with the unambiguous v2 tuple encoding. Recook those
        // outputs together with graphs, while source and key-pose identities remain stable.
        dependencies.push(marker("#clip identity 2".to_owned()));
        dependencies.push(marker(format!("#clip {name}")));
        if let (Some(entry), Some(clips)) = (target, settings.clips()) {
            dependencies.push(marker(format!("#target {}", clips.retarget[*entry].target)));
        }
    }
    // Subsets of a font share its sidecar and differ by their entry in it.
    if let Part::FontSubset { index, .. } = part {
        dependencies.push(marker(format!("#subset {index}")));
    }
    if let Some(decoder) = crate::cache::image_decoder(path, settings) {
        dependencies.push(marker(decoder.to_owned()));
    }
    // A texture's levels differ by their place, and each holds its texture's ID.
    if let Part::Level { texture, level } = part {
        dependencies.push(marker(format!("#level {level} of {texture}")));
    }
    // A merge group's parts share their mesh's sidecar and differ by their group and map (M5 L15).
    if let Part::MergedMap { group, map, .. } = part {
        dependencies.push(marker(format!("#merged {group} {}", map.name())));
    }
    if let Part::MergedMaterial { group } = part {
        dependencies.push(marker(format!("#merged {group}")));
    }
    // A foliage document's impostor maps share its sidecar and differ by their kind and map (M6 W16).
    if let Part::Impostor { kind, map, .. } = part {
        dependencies.push(marker(format!("#impostor {kind} {}", map.name())));
    }
    // A level holds its texture's ID, as a texture's does, so another document with the same bytes has its own.
    if let Part::ImpostorLevel { kind, map, texture, level, .. } = part {
        dependencies.push(marker(format!("#impostor {kind} {} level {level} of {texture}", map.name())));
    }
    // A zone's proxies' palettes share its sidecar and their materials, and differ by their map (M6 J7b).
    if let Part::ProxyMap(map) = part {
        dependencies.push(marker(format!("#proxy palette {}", map.name())));
    }
    if matches!(settings, ImportSettings::EffectSheet(_)) {
        dependencies.push(sheet_stages([image::IMPORTER, texture::COOKER]));
    }
    // A locale's exact tag is part of its table even when there are no Fluent files.
    if matches!(settings, ImportSettings::Locale(_)) {
        dependencies.push(marker(format!("#locale {}", loc::locale_of_document(path))));
    }
    // A key-pose clip takes its name from its file, which a key doesn't otherwise hold.
    if matches!(settings, ImportSettings::KeyPose(_)) {
        dependencies.push(marker(format!("#name {}", keypose::stem(path))));
    }
    dependencies
}

/// The ragdoll profile of the source `id` at `path` (M6 A13): from its skeleton and humanoid map as this cook
/// made them, changed by its override document.
fn cook_ragdoll(path: &Path, id: AssetId, assets: &Assets<'_>) -> Result<ragdoll::Cooked, CookError> {
    let clip_error =
        |source: ClipCookError| CookError::Clip { path: path.to_owned(), source: Box::new(source) };
    let rig = assets.shared_rig_source(id).map_err(clip_error)?;
    let skeleton = rig.read_skeleton().map_err(clip_error)?;
    let document_path = ragdoll::document_path(path);
    let document = ragdoll::read_document(path, assets.files).map_err(|source| {
        ragdoll_error(path, RagdollCookError::Read { path: document_path.clone(), source })
    })?;
    match rig.map(&skeleton).map_err(clip_error)? {
        Some(map) => {
            let bones: Vec<_> = map.iter().map(|(bone, joint)| (bone, usize::from(joint))).collect();
            let bytes = read_cooked(rig.skeleton)
                .map_err(|source| CookError::Read { path: rig.skeleton.output.clone(), source })?;
            let document = document.as_deref().map(|text| (document_path.as_path(), text));
            ragdoll::cook(&bytes, &bones, document)
        }
        // A VRM whose rig names no humanoid bone: nothing to make a ragdoll of, and a document can't add one.
        None if document.is_some() => Err(RagdollCookError::NoMap { path: document_path }),
        None => ragdoll::Cooked::none("its rig names no humanoid bone"),
    }
    .map_err(|source| ragdoll_error(path, source))
}

/// What the cook warns of `planned`, cooking to `cooked`
/// ([`CookedAsset::warning`]): made again from what its key covers on a cook, from the cache or up to date, since
/// no cooked byte holds it. A ragdoll profile's, and the look rule's of a zone's day or a material (M6 W23,
/// [`zone::look_rule`]).
///
/// The look rule's read their document again, seconds after the asset's key in a large tree, so a save, a delete
/// or a half-written file in between can stop them. They warn of nothing then rather than fail: the rule never
/// refuses, the asset has cooked by its key all the same, and the save gives it another key, so the next cook says
/// what the document that stands then breaks. (A zone's day saved whole in between is judged as it now stands.)
fn asset_warning(
    planned: &Planned,
    cooked: impl FnOnce() -> Result<Vec<u8>, CookError>,
    assets: &Assets<'_>,
) -> Result<Option<String>, CookError> {
    let SourceAsset { path, meta } = &planned.asset;
    match (&planned.part, &meta.importer) {
        (Part::Ragdoll, _) => ragdoll_warning(path, meta.id, &cooked()?, assets),
        (Part::Physique, _) => physique_warning(&planned.asset, &cooked()?, assets),
        (Part::Navigation, _) if assets.zones[path].document().patrols().next().is_some() => {
            zone::patrol_warning(&assets.zones[path], &cooked()?).map_err(zone_error(path))
        }
        (Part::Own, ImportSettings::Zone(_)) => {
            Ok(zone::look_rule::zone_warning(path, assets.zones[path].document(), assets.files))
        }
        (Part::Own, ImportSettings::Material(_)) => {
            let source = assets.last_source.read(path, assets.files).ok();
            let document = source.and_then(|source| material::read(source.bytes(assets.files).ok()?).ok());
            Ok(document.and_then(|document| zone::look_rule::material_warning(&document)))
        }
        (Part::Clip { target: Some(entry), name, .. }, importer) => {
            let Some(clips) = importer.clips() else { return Ok(None) };
            hinge_warning(meta.id, clips.retarget[*entry].target, name, assets)
                .map_err(|source| CookError::Clip { path: path.clone(), source: Box::new(source) })
        }
        _ => Ok(None),
    }
}

/// The cook's warning for clip `name` of source `id`, retargeted onto the rig of `target`, if a knee or an elbow
/// of either rig rests bent backward ([`hinge::left_alone`]). It's the rigs' own doing, so it's made again from
/// their cooked skeletons and maps, a few kilobytes, on every cook of the clip. A move that bakes from the clip
/// says nothing of its own: the clip is in the same cook. A VRMA's map is in its file alone, so of one only the
/// target is judged.
fn hinge_warning(
    id: AssetId,
    target: AssetId,
    name: &str,
    assets: &Assets<'_>,
) -> Result<Option<String>, ClipCookError> {
    let (Some(from), Some(to)) = (assets.rig_source(id), assets.rig_source(target)) else { return Ok(None) };
    let (from_joints, to_joints) = (from.read_skeleton()?, to.read_skeleton()?);
    let Some(to_map) = to.map(&to_joints)? else { return Ok(None) };
    let onto = Rig { skeleton: &to_joints, map: &to_map };
    let from_map = from.map(&from_joints)?;
    let from = from_map.as_ref().map_or(onto, |map| Rig { skeleton: &from_joints, map });
    let left = hinge::left_alone(from, onto);
    Ok((!left.is_empty()).then(|| {
        let left: Vec<String> = left.iter().map(ToString::to_string).collect();
        format!("{name} for {target}: {}", left.join("; "))
    }))
}

/// The cook's warning for the ragdoll profile of the source `id` at `path`, `cooked` (M6 A13), if it is the
/// cook's none: the source's own fault, with no document to blame, so its kinds play their authored defeats.
/// The cache keeps a profile's bytes alone, and a none's bytes say nothing of why, so the why is made again
/// from the skeleton and map its key covers, the same on a cook, from the cache or up to date; only a none pays.
fn ragdoll_warning(
    path: &Path,
    id: AssetId,
    cooked: &[u8],
    assets: &Assets<'_>,
) -> Result<Option<String>, CookError> {
    let mut aligned = sapphire_serialize::cooked::AlignedVec::<16>::with_capacity(cooked.len());
    aligned.extend_from_slice(cooked);
    let read = CookedRagdoll::read(&aligned)
        .map_err(|source| ragdoll_error(path, RagdollCookError::Cooked(source)))?;
    if !read.bodies.is_empty() {
        return Ok(None);
    }
    Ok(cook_ragdoll(path, id, assets)?
        .warning
        .map(|why| format!("cooks no ragdoll profile, so its kinds play their authored defeats: {why}")))
}

/// The body profile of the mesh source `asset` (M7 I2): from its mesh, and its skeleton, that skeleton's ragdoll
/// and its clips as this cook made them, changed by its body document.
fn cook_physique(asset: &SourceAsset, assets: &Assets<'_>) -> Result<physique::Cooked, CookError> {
    let SourceAsset { path, meta } = asset;
    let settings = &meta.importer;
    let clip_error = |source: ClipCookError| CookError::Clip { path: path.clone(), source: Box::new(source) };
    let owner = settings.shared_rig().unwrap_or(meta.id);
    let rig = assets.shared_rig_source(owner).map_err(clip_error)?;
    let skeleton = rig.read_skeleton().map_err(clip_error)?;
    let map = rig.map(&skeleton).map_err(clip_error)?;
    let bones: Vec<_> =
        map.iter().flat_map(|map| map.iter()).map(|(bone, joint)| (bone, usize::from(joint))).collect();
    let read = |asset: &CookedAsset| {
        read_cooked(asset).map_err(|source| CookError::Read { path: asset.output.clone(), source })
    };
    let skeleton_bytes = read(rig.skeleton)?;
    let ragdoll = assets
        .cooked(CookedRagdoll::id(rig.skeleton_id))
        .expect("a skeleton with a map cooks a ragdoll, before any body profile");
    let ragdoll = read(ragdoll)?;
    let owner_path = &assets.sources[&owner].path;
    let ragdoll_document = ragdoll::read_document(owner_path, assets.files).map_err(|source| {
        let path = ragdoll::document_path(owner_path);
        ragdoll_error(owner_path, RagdollCookError::Read { path, source })
    })?;
    let clips = assets
        .clips_on(rig.skeleton_id)
        .map(|clip| Ok((clip.name.as_str(), read(clip)?)))
        .collect::<Result<Vec<_>, CookError>>()?;
    let document_path = physique::document_path(path);
    let document = read_body_document(path, assets)?;

    let source = assets.last_source.read(path, assets.files)?;
    let bytes = source.checked_bytes(assets.files)?;
    let _held = assets.memory.hold(mesh_memory(path, bytes, settings, assets.files));
    let mut mesh = imported_mesh(path, bytes, settings, assets.cook, assets.files)?;
    if settings.shared_rig().is_some() {
        let shared = SharedSkin { skeleton, dropped: assets.dropped_joints(owner)? };
        let remap = shared.apply(path, &mut mesh)?;
        let skin = mesh.skin.as_mut().expect("a mesh with no skin shares no skeleton");
        for bind in &mut skin.binds {
            bind.joint = remap[usize::from(bind.joint)];
        }
        let Skeleton { parents, rest, names } = shared.skeleton;
        let parents = parents.into_iter().map(|parent| (parent != NO_PARENT).then_some(parent));
        skin.joints = names
            .into_iter()
            .zip(parents)
            .zip(rest)
            .map(|((name, parent), rest)| Joint { name, parent, rest })
            .collect();
    }
    physique::cook(&physique::Inputs {
        rig: rig.skeleton_id,
        skeleton: &skeleton_bytes,
        bones: &bones,
        ragdoll: &ragdoll,
        ragdoll_document: ragdoll_document.as_deref(),
        mesh: &mesh,
        clips: &clips.iter().map(|(name, clip)| (*name, clip.as_slice())).collect::<Vec<_>>(),
        document: document.as_deref().map(|text| (document_path.as_path(), text)),
    })
    .map_err(|source| physique_error(path, source))
}

/// The text of the body document beside the source at `path`, if there is one.
fn read_body_document(path: &Path, assets: &Assets<'_>) -> Result<Option<String>, CookError> {
    physique::read_document(path, assets.files).map_err(|source| {
        physique_error(path, PhysiqueCookError::Read { path: physique::document_path(path), source })
    })
}

/// Why the body profile `cooked` of `asset` is the cook's none, if it is: made again, as [`ragdoll_warning`] is.
fn physique_warning(
    asset: &SourceAsset,
    cooked: &[u8],
    assets: &Assets<'_>,
) -> Result<Option<String>, CookError> {
    let mut aligned = sapphire_serialize::cooked::AlignedVec::<16>::with_capacity(cooked.len());
    aligned.extend_from_slice(cooked);
    let profile = Physique::from_cooked(&aligned)
        .map_err(|source| physique_error(&asset.path, PhysiqueCookError::Cooked(source)))?;
    if !profile.is_none() {
        return Ok(None);
    }
    Ok(cook_physique(asset, assets)?.warning.map(|why| format!("cooks no body profile: {why}")))
}

/// Brings the report beside the body profile `planned` up to date: `made`, if the profile cooked here, else the one
/// kept under the profile's `key`, or made again where the cache has lost it. A cook's none has none.
fn keep_report(
    planned: &Planned,
    key: &CacheKey,
    made: Option<String>,
    assets: &Assets<'_>,
    cache: Option<&Cache>,
) -> Result<(), CookError> {
    let key = CacheKey::report(key);
    let kept = match (&made, cache) {
        (None, Some(cache)) => cache.get(&key)?.and_then(|bytes| String::from_utf8(bytes).ok()),
        _ => None,
    };
    let text = match kept {
        Some(text) => text,
        None => {
            let text = match made {
                Some(text) => text,
                None => {
                    let report = cook_physique(&planned.asset, assets)?.report;
                    report.map(|report| report.to_json()).unwrap_or_default()
                }
            };
            if let Some(cache) = cache {
                cache.put(&key, text.as_bytes())?;
            }
            text
        }
    };
    let path = physique::report_path(&planned.output);
    if text.is_empty() {
        return match fs::remove_file(&path) {
            Err(source) if source.kind() != io::ErrorKind::NotFound => Err(CookError::Write { path, source }),
            _ => Ok(()),
        };
    }
    let there = assets.files.stats().hash(&path, Role::Output);
    if there.map_err(|source| CookError::Read { path: path.clone(), source })?
        == Some(blake3::hash(text.as_bytes()))
    {
        return Ok(());
    }
    write_atomically(&path, text.as_bytes())
}

/// What a cook says beside the bytes it makes.
#[derive(Default)]
struct Beside {
    /// See [`CookedAsset::note`].
    note: Option<String>,
    /// The text of the report that goes beside a body profile.
    report: Option<String>,
}

/// Imports, bakes and cooks one source, or the sub-asset `part` of it: the bytes of its cooked file. What
/// the report should say of the cook beside them goes in `beside` (a probe grid's growth, a scatter set's trees
/// whose ground errs past what a sink byte holds, the knees and elbows a retarget bent otherwise than its turns
/// do, a body profile's own report).
#[expect(clippy::too_many_arguments, reason = "a source, its part, the tree it cooks in and its note")]
fn cook_source(
    path: &Path,
    id: AssetId,
    bytes: &[u8],
    settings: &ImportSettings,
    part: &Part,
    skeleton: Option<AssetId>,
    cook: Cook,
    assets: &Assets<'_>,
    beside: &mut Beside,
) -> Result<Vec<u8>, CookError> {
    let clip_error =
        |source: ClipCookError| CookError::Clip { path: path.to_owned(), source: Box::new(source) };
    match part {
        Part::Own | Part::Rig | Part::KeyPose { .. } | Part::FontSubset { .. } => {}
        Part::Cell(place) => {
            let ImportSettings::Zone(settings) = settings else {
                unreachable!("only zones plan cells");
            };
            return cook_cell(path, *place, settings, cook, assets);
        }
        Part::Shape(shape) => {
            let ImportSettings::Zone(settings) = settings else {
                unreachable!("only zones plan shapes");
            };
            return cook_shape(path, shape, settings, cook, assets);
        }
        Part::Proxy(cell) => {
            let ImportSettings::Zone(settings) = settings else {
                unreachable!("only zones plan proxies");
            };
            return cook_proxy(path, *cell, settings, cook, assets);
        }
        Part::ProxyMap(map) => return cook_proxy_palette(path, *map, cook, assets),
        Part::ProxyMaterial => return cook_proxy_material(path, assets),
        Part::Navigation => return cook_navigation(path, assets),
        Part::Scatter(cell) => {
            let (cooked, sink) = cook_scatter(path, *cell, assets)?;
            beside.note = sink;
            return Ok(cooked);
        }
        Part::Trunks => return cook_trunks(path, assets),
        Part::FarTrees => return cook_far_trees(path, assets),
        Part::Water(body) => return cook_water(path, *body, cook, assets),
        Part::Shelter(cell) => {
            let plan = &assets.zones[path];
            let occluders = plan
                .shelter_occluders(|| {
                    probes::scene(&reflections::placed_meshes(plan), &|id| assets.probe_input(id))
                })
                .map_err(|source| CookError::Shelter { path: path.to_owned(), source: Box::new(source) })?;
            return plan.cook_shelter(*cell, cook, &occluders).map_err(plan_error(path, plan));
        }
        Part::Terrain(cell) => {
            let terrain = assets.zones[path].terrain().expect("only a zone with terrain plans tiles");
            return terrain.cook_tile(*cell, cook).map_err(zone_error(path));
        }
        Part::Ambient => return cook_ambient(path, assets),
        Part::Reflections => {
            let plan = &assets.zones[path];
            return reflections::cook(plan, path, cook, assets.files, |id| assets.probe_input(id)).map_err(
                |source| CookError::Reflections { path: path.to_owned(), source: Box::new(source) },
            );
        }
        Part::Level { texture, level } => {
            let chain = assets.textures.cook(path, bytes, settings, cook, assets.memory)?;
            let level = chain.level(*texture, *level).map_err(|source| CookError::Texture {
                path: path.to_owned(),
                source: Box::new(TextureError::Cooked(source)),
            })?;
            return Ok(level.into_vec());
        }
        Part::Skeleton => {
            let joints = if settings.is_animation_only() {
                assets
                    .clip_sources
                    .get(path, bytes, settings, assets.files)
                    .map_err(clip_error)?
                    .joints
                    .clone()
            } else {
                let _held = assets.memory.hold(mesh_memory(path, bytes, settings, assets.files));
                let mesh = imported_mesh(path, bytes, settings, cook, assets.files)?;
                mesh.skin.ok_or_else(|| clip_error(ClipCookError::NoSkeleton))?.joints
            };
            let cooked = Skeleton::new(&joints).to_cooked().map_err(|error| clip_error(error.into()))?;
            // The runtime's checks, so a cook never writes a skeleton animation would refuse.
            Skeleton::read(&cooked).map_err(|error| clip_error(error.into()))?;
            return Ok(cooked.into_vec());
        }
        Part::Ragdoll => return cook_ragdoll(path, id, assets).map(|cooked| cooked.bytes),
        Part::Physique => {
            let cooked = cook_physique(assets.sources[&id], assets)?;
            beside.note = cooked.report.as_ref().and_then(physique::report::Report::note);
            beside.report = Some(cooked.report.map(|report| report.to_json()).unwrap_or_default());
            return Ok(cooked.bytes);
        }
        Part::Clip { index, name, target, .. } => {
            let clips = settings.clips().expect("clips are planned from these settings");
            let input = ClipInput { path, bytes, importer: settings, clips, index: *index, name, skeleton };
            let target = target.map(|entry| &clips.retarget[entry]);
            return cook_clip(&input, target, assets, &mut beside.note).map_err(clip_error);
        }
        Part::MergedMap { group, map, .. } => {
            let mesh = settings.mesh().expect("only meshes merge");
            return cook_merged_map(path, mesh, group, *map, cook, assets);
        }
        Part::MergedMaterial { group } => {
            let mesh = settings.mesh().expect("only meshes merge");
            return cook_merged_material(path, id, mesh, group, cook, assets);
        }
        Part::Impostor { mesh, map, .. } => {
            let chain = assets.impostors.bake(path, *mesh, cook, assets)?;
            return Ok(chain[map.index()].tail(foliage::atlas_levels_above(cook)));
        }
        Part::ImpostorLevel { mesh, map, texture, level, .. } => {
            let chain = assets.impostors.bake(path, *mesh, cook, assets)?;
            let level = chain[map.index()].level(*texture, *level).map_err(|source| CookError::Texture {
                path: path.to_owned(),
                source: Box::new(TextureError::Cooked(source)),
            })?;
            return Ok(level.into_vec());
        }
    }
    match settings {
        ImportSettings::Gltf(_)
        | ImportSettings::Fbx(_)
        | ImportSettings::Vrm(_)
        | ImportSettings::Assembly(_)
            if *part == Part::Own =>
        {
            let shared = match settings.shared_rig() {
                Some(owner) => Some(SharedSkin {
                    skeleton: assets
                        .shared_rig_source(owner)
                        .and_then(|rig| rig.read_skeleton())
                        .map_err(clip_error)?,
                    dropped: assets.dropped_joints(owner)?,
                }),
                None => None,
            };
            let mesh_settings = settings.mesh().expect("mesh importers have mesh settings");
            let lookup = |id| assets.source(id);
            let merge = mesh_merge(path, id, mesh_settings, cook, &lookup)?;
            let _held = assets.memory.hold(mesh_memory(path, bytes, settings, assets.files));
            let mesh = import_mesh(
                path,
                bytes,
                settings,
                cook,
                shared.as_ref(),
                skeleton,
                merge.as_ref(),
                assets.files,
            )?;
            Ok(cooked_bytes(path, &mesh)?.into_vec())
        }
        ImportSettings::Vrm(vrm_settings) => {
            debug_assert_eq!(*part, Part::Rig, "a VRM's other sub-asset is its rig");
            // Reading a rig imports the file's whole scene.
            let _held = assets.memory.hold(mesh_memory(path, bytes, settings, assets.files));
            let vrm::RigImport { mut rig, slots, mut joints } =
                vrm::import_rig_with_slots(bytes, vrm_settings.version).map_err(vrm_error(path))?;
            // The sidecar's expressions (M6 A21), by the file's own slots, before a merge renumbers them.
            vrm::add_expressions(&mut rig, &slots, &vrm_settings.expressions).map_err(vrm_error(path))?;
            // The mobile cook's skeleton cut (M6 C8), as the mesh's and the skeleton's import makes it.
            skeleton::cut(&mut joints, None, &mut rig, vrm_settings.joints, cook)
                .map_err(skeleton_error(path))?;
            // A merge renumbers the slots its expressions bind, by name (M5 L15).
            if merge::merges(&vrm_settings.mesh, cook) {
                let lookup = |id| assets.source(id);
                let plans = merge::plan(&vrm_settings.mesh, cook, &lookup).map_err(merge_error(path))?;
                merge::remap_rig(&mut rig, &slots, &plans).map_err(merge_error(path))?;
            }
            let invalid = |source| CookError::InvalidRig { path: path.to_owned(), source };
            let cooked = rig.to_cooked().map_err(|error| invalid(RigError::Cooked(error)))?;
            // The runtime's checks, so a cook never writes a rig animation would refuse.
            CharacterRig::read(&cooked).map_err(invalid)?;
            Ok(cooked.into_vec())
        }
        ImportSettings::Gltf(_) | ImportSettings::Fbx(_) | ImportSettings::Assembly(_) => {
            unreachable!("rigs are VRM sources' alone")
        }
        ImportSettings::GltfClips(_)
        | ImportSettings::FbxClips(_)
        | ImportSettings::Vrma(_)
        | ImportSettings::Bvh(_) => {
            unreachable!("animation sources have their clips and skeleton, and nothing of their own")
        }
        // The texture's own asset is its tail, below the levels it plans as assets of their own (M5 M3).
        ImportSettings::Texture(texture) => {
            let chain = assets.textures.cook(path, bytes, settings, cook, assets.memory)?;
            Ok(chain.tail(chain.levels_above(texture)))
        }
        ImportSettings::CharacterMap(settings, max_size) => {
            let _held = assets.memory.hold(map_memory(path, bytes, settings, assets.files));
            character_maps::cook_source(path, bytes, settings, *max_size, cook, assets.files)
                .map_err(map_error(path))
        }
        // A procedural texture splits as a texture of its map's class does (M5 M3).
        ImportSettings::ProceduralTexture(procedural) => {
            let chain = assets.textures.cook(path, bytes, settings, cook, assets.memory)?;
            Ok(chain.tail(chain.levels_above(&procedural.texture())))
        }
        ImportSettings::Material(_) => material::read(bytes)
            .and_then(|document| material::cook(&document, |id| assets.referenced(id)))
            .map_err(|source| CookError::Material { path: path.to_owned(), source: Box::new(source) }),
        ImportSettings::ProbeGrid(_) => {
            let (cooked, growth) = cook_probe_grid(path, bytes, cook, assets)?;
            beside.note = growth;
            Ok(cooked)
        }
        ImportSettings::KeyPose(settings) => {
            let rig = if let Part::KeyPose { rig, .. } = part { Some(*rig) } else { settings.rig };
            cook_key_pose(path, bytes, settings, rig, assets).map_err(clip_error)
        }
        ImportSettings::Encounter(_) => encounter::cook(bytes)
            .map_err(|source| CookError::Encounter { path: path.to_owned(), source: Box::new(source) }),
        ImportSettings::Enemy(_) => {
            let (moves_path, moves) = enemy_moves(path, bytes, assets)?;
            // Looked at, for the checks a key makes every cook: hashed now that the enemy is made from them.
            assets
                .files
                .check(&moves_path, &moves)
                .map_err(|source| CookError::Read { path: moves_path.clone(), source })?;
            enemy::cook(bytes, &moves_path, &moves)
                .map_err(|source| CookError::Enemy { path: path.to_owned(), source: Box::new(source) })
        }
        ImportSettings::Playable(_) => {
            playable_references(path, bytes, assets)?;
            playable::cook(bytes)
                .map_err(|source| CookError::Playable { path: path.to_owned(), source: Box::new(source) })
        }
        ImportSettings::Motion(_) => motion::cook(bytes)
            .map_err(|source| CookError::Motion { path: path.to_owned(), source: Box::new(source) }),
        ImportSettings::Variant(_) => cook_variant(path, bytes, assets),
        ImportSettings::Ambience(_) => ambience::cook(bytes)
            .map_err(|source| CookError::Ambience { path: path.to_owned(), source: Box::new(source) }),
        ImportSettings::TerrainLayers(_) => cook_terrain_layers(path, bytes, assets),
        ImportSettings::Effects(_) => effects::cook(bytes)
            .map_err(|source| CookError::Effects { path: path.to_owned(), source: Box::new(source) }),
        ImportSettings::EffectSheet(_) => {
            let sheet_error =
                |source| CookError::EffectSheet { path: path.to_owned(), source: Box::new(source) };
            let document = EffectSheetDocument::read(bytes).map_err(sheet_error)?;
            let image_path = document.image_path(path);
            let image = read_source(&image_path, assets.files)?;
            let _held = assets.memory.hold(effect_sheet::cook_memory(&document));
            effect_sheet::cook(&document, &image, cook).map_err(sheet_error)
        }
        ImportSettings::Foliage(_) => {
            let error =
                |source| CookError::FoliageDocument { path: path.to_owned(), source: Box::new(source) };
            // A kind naming a palette (M6 G4b) resolves it against its model's foliage materials.
            let mut palettes = HashMap::new();
            for kind in
                foliage::read(bytes).map_err(error)?.kinds.iter().filter(|kind| kind.palette.is_some())
            {
                let mesh = kind.model.mesh();
                let names =
                    probes::foliage_palettes(mesh, |id| assets.probe_input(id)).map_err(probe_error(path))?;
                palettes.insert(mesh, names);
            }
            foliage::cook(bytes, id, |model| palettes.get(&model.mesh()).cloned().unwrap_or_default())
                .map_err(error)
        }
        ImportSettings::Colliders(_) => colliders::cook(bytes)
            .map_err(|source| CookError::Colliders { path: path.to_owned(), source: Box::new(source) }),
        ImportSettings::Timeline(_) => timeline::cook(bytes)
            .map_err(|source| CookError::Timeline { path: path.to_owned(), source: Box::new(source) }),
        ImportSettings::Dialogue(_) => dialogue::cook(bytes, &assets.flags.flags)
            .map_err(|source| CookError::Dialogue { path: path.to_owned(), source: Box::new(source) }),
        ImportSettings::Sound(settings) => {
            let phonemes = phonemes_beside(path, assets.files)?;
            audio::cook_sound(bytes, *settings, phonemes.as_ref()).map_err(audio_error(path))
        }
        ImportSettings::Cue(_) => audio::cook_cue(bytes).map_err(audio_error(path)),
        ImportSettings::Score(_) => audio::cook_score(bytes).map_err(audio_error(path)),
        ImportSettings::VoiceLines(_) => audio::cook_voice_lines(bytes).map_err(audio_error(path)),
        ImportSettings::Mix(_) => audio::cook_mix(bytes).map_err(audio_error(path)),
        ImportSettings::Font(settings) => {
            font::cook(path, bytes, settings, font_subset_of(part), screens_of(assets), assets.files)
                .map_err(font_error(path))
        }
        ImportSettings::FontChains(_) => font::cook_chains(bytes).map_err(font_error(path)),
        ImportSettings::Ui(_) => ui::cook(path, bytes, assets.files).map_err(ui_error(path)),
        ImportSettings::MoveSet(_) => moves::cook(bytes, |clip| move_tables(clip, assets))
            .map_err(|source| CookError::MoveSet { path: path.to_owned(), source: Box::new(source) }),
        ImportSettings::Script(_) => script::cook(bytes)
            .map_err(|source| CookError::Script { path: path.to_owned(), source: Box::new(source) }),
        ImportSettings::AnimGraph(_) => anim_graph::cook(bytes)
            .map_err(|source| CookError::AnimGraph { path: path.to_owned(), source: Box::new(source) }),
        ImportSettings::Zone(_) => cook_zone(path, assets),
        ImportSettings::Locale(_) => {
            let files = fluent_of(path, assets);
            loc::cook(path, bytes, files, assets.files)
                .map_err(|source| CookError::Locale { path: path.to_owned(), source: Box::new(source) })
        }
        // Never planned: it cooks into its locale's table, and a terrain's document and tiles into their zone's.
        ImportSettings::Fluent(_)
        | ImportSettings::Terrain(_)
        | ImportSettings::TerrainTile(_)
        | ImportSettings::FoliageTile(_) => Err(CookError::UnsupportedSource { path: path.to_owned() }),
    }
}

/// A zone's merged mesh for `place`, as cooked bytes.
fn cook_cell(
    path: &Path,
    place: Place,
    settings: &zone::ZoneSettings,
    cook: Cook,
    assets: &Assets<'_>,
) -> Result<Vec<u8>, CookError> {
    let plan = &assets.zones[path];
    let _held = assets.memory.hold(plan.source_bytes_in(place) * MESH_MEMORY_PER_SOURCE_BYTE);
    let (mesh, bindings) = plan.merge(place, assembly_detail(cook)).map_err(plan_error(path, plan))?;
    let grid = matches!(place, Place::Cell(_)).then_some(plan.document().grid);
    zone_mesh(path, mesh, &bindings, settings, grid, cook)
}

/// A zone's proxy for `cell`, as cooked bytes (M6 J7b, [`zone`]'s far cells' proxies): its pieces and its
/// instances' assemblies merged, baked, simplified down the sidecar's chain (its levels kept, not the full
/// detail), and packed.
fn cook_proxy(
    path: &Path,
    cell: CellCoord,
    settings: &zone::ZoneSettings,
    cook: Cook,
    assets: &Assets<'_>,
) -> Result<Vec<u8>, CookError> {
    let plan = &assets.zones[path];
    let chain = settings.proxies.as_ref().expect("only a zone whose sidecar asks plans proxies");
    let _held = assets.memory.hold(plan.proxy_source_bytes(cell) * MESH_MEMORY_PER_SOURCE_BYTE);
    let mut mesh = plan.merge_proxy(cell, assembly_detail(cook)).map_err(plan_error(path, plan))?;
    validate_mesh_inputs(path, &mesh)?;
    bake::outline_normals(&mut mesh, &settings.outline);
    zone::optimize_proxy(&mut mesh, chain, settings, plan.document().grid, cook);
    let bindings = BTreeMap::from([(zone::proxy::SLOT.to_owned(), plan.proxy_material_id())]);
    let packed = mesh
        .pack(settings.position_format, &bindings)
        .map_err(|source| CookError::MaterialSlot { path: path.to_owned(), source })?;
    Ok(cooked_bytes(path, &packed)?.into_vec())
}

/// The documents of a zone's proxies' palette's materials (M6 J7b, `zone::proxy`), in its order, with the
/// palette's IDs; refused, naming the material, where a proxy can't draw one.
fn proxy_documents(
    path: &Path,
    assets: &Assets<'_>,
) -> Result<(Vec<AssetId>, Vec<EnvironmentMaterial>), CookError> {
    let plan = &assets.zones[path];
    let palette = plan.proxy_palette().to_vec();
    let lookup = |id| assets.source(id);
    let documents = (palette.iter())
        .map(|&id| zone::proxy::document(id, &lookup))
        .collect::<Result<Vec<_>, String>>()
        .map_err(|problem| proxy_error(path, plan, problem))?;
    Ok((palette, documents))
}

/// A refusal of a zone's proxies (M6 J7b), by its sidecar's `proxies`.
fn proxy_error(path: &Path, plan: &ZonePlan, problem: String) -> CookError {
    plan_error(path, plan)(ZoneCookError::invalid("proxies", problem))
}

/// A palette of a zone's proxies' material (M6 J7b, `zone::proxy`), as cooked bytes: a tile a material.
fn cook_proxy_palette(
    path: &Path,
    map: zone::proxy::PaletteMap,
    cook: Cook,
    assets: &Assets<'_>,
) -> Result<Vec<u8>, CookError> {
    let plan = &assets.zones[path];
    let (_, documents) = proxy_documents(path, assets)?;
    let lookup = |id| assets.source(id);
    let entries = (documents.iter())
        .map(|document| zone::proxy::entry(document, &lookup))
        .collect::<Result<Vec<_>, String>>()
        .map_err(|problem| proxy_error(path, plan, problem))?;
    let image = zone::proxy::image(&entries, map);
    let cooked = texture::cook(&image, &map.settings(), cook)
        .map_err(|source| CookError::Texture { path: path.to_owned(), source: Box::new(source) })?;
    Ok(cooked.to_ktx2())
}

/// A tree kind's impostor atlas baked last (M6 W16b): a kind's maps and their levels cook one after another
/// ([`impostor_parts`]) from one ray cast of its mesh, rather than a cast a map. Only one kind's maps are ever
/// held, cooked, and the cast's texels go as each map is cooked from them.
#[derive(Default)]
struct LastImpostor(RefCell<Option<BakedImpostor>>);

/// The foliage document and the mesh whose impostor atlas [`LastImpostor`] holds, and its maps, cooked.
type BakedImpostor = (PathBuf, AssetId, Rc<[CookedTexture; 2]>);

impl LastImpostor {
    /// The maps of the impostor atlas of the kind whose mesh is `mesh`, in a foliage document at `path`, in
    /// [`foliage::AtlasMap::ALL`]'s order: its LOD0 ray-cast from each view ([`crate::bake::foliage::impostor`]) at
    /// the cook's size, each cooked as the cook's other textures of its class.
    fn bake(
        &self,
        path: &Path,
        mesh: AssetId,
        cook: Cook,
        assets: &Assets<'_>,
    ) -> Result<Rc<[CookedTexture; 2]>, CookError> {
        if let Some((last, last_mesh, maps)) = &*self.0.borrow()
            && last == path
            && *last_mesh == mesh
        {
            return Ok(Rc::clone(maps));
        }
        // Before the cast, so two kinds' maps are never held at once.
        *self.0.borrow_mut() = None;
        let (scene, frame) =
            probes::impostor_scene(mesh, cook, &|id| assets.probe_input(id)).map_err(probe_error(path))?;
        let mut atlas = bake::foliage::impostor::bake(&scene, frame, foliage::atlas_size(cook))
            .map_err(ProbeCookError::from)
            .map_err(probe_error(path))?;
        drop(scene);
        let mut cook_map = |map: foliage::AtlasMap| {
            map.cook(&mut atlas, cook)
                .map_err(|source| CookError::Texture { path: path.to_owned(), source: Box::new(source) })
        };
        let maps = Rc::new([cook_map(foliage::AtlasMap::Albedo)?, cook_map(foliage::AtlasMap::Surface)?]);
        *self.0.borrow_mut() = Some((path.to_owned(), mesh, Rc::clone(&maps)));
        Ok(maps)
    }
}

/// A zone's proxies' material (M6 J7b, `zone::proxy`), as cooked bytes: its palette's materials' shared document
/// over the palettes.
fn cook_proxy_material(path: &Path, assets: &Assets<'_>) -> Result<Vec<u8>, CookError> {
    let document = proxy_material_document(path, assets)?;
    material::cook(&document, |id| assets.referenced(id))
        .map_err(|source| CookError::Material { path: path.to_owned(), source: Box::new(source) })
}

/// The document of a zone's proxies' material (M6 J7b).
fn proxy_material_document(path: &Path, assets: &Assets<'_>) -> Result<AnyMaterialDocument, CookError> {
    let plan = &assets.zones[path];
    let (palette, documents) = proxy_documents(path, assets)?;
    let [color, mask] = zone::proxy::PaletteMap::ALL.map(|map| plan.proxy_map_id(map));
    let shared = zone::proxy::shared(&documents, color, mask).map_err(|(index, field)| {
        let problem = format!(
            "{} and {} differ in `{field}`, and a zone's proxies draw one material: their colour and maps alone may \
             differ",
            palette[0], palette[index]
        );
        proxy_error(path, plan, problem)
    })?;
    Ok(AnyMaterialDocument::Environment(shared))
}

/// A zone's mesh of `shape`, as cooked bytes: cooked as a cell's is, so it looks as the cells do.
fn cook_shape(
    path: &Path,
    shape: &str,
    settings: &zone::ZoneSettings,
    cook: Cook,
    assets: &Assets<'_>,
) -> Result<Vec<u8>, CookError> {
    let plan = &assets.zones[path];
    let _held = assets.memory.hold(plan.shape_source_bytes(shape) * MESH_MEMORY_PER_SOURCE_BYTE);
    let (mesh, bindings) = plan.merge_shape(shape, assembly_detail(cook)).map_err(plan_error(path, plan))?;
    zone_mesh(path, mesh, &bindings, settings, None, cook)
}

/// A zone's merged `mesh`, baked, optimized and packed by its `settings`, a cell's with its zone's
/// `grid` ([`zone::optimize_place`]).
fn zone_mesh(
    path: &Path,
    mut mesh: ImportedMesh,
    bindings: &BTreeMap<String, AssetId>,
    settings: &zone::ZoneSettings,
    grid: Option<sapphire_zone::grid::Grid>,
    cook: Cook,
) -> Result<Vec<u8>, CookError> {
    validate_mesh_inputs(path, &mesh)?;
    bake::outline_normals(&mut mesh, &settings.outline);
    zone::optimize_place(&mut mesh, settings, grid, cook);
    let packed = mesh
        .pack(settings.position_format, bindings)
        .map_err(|source| CookError::MaterialSlot { path: path.to_owned(), source })?;
    Ok(cooked_bytes(path, &packed)?.into_vec())
}

/// A zone's ambient characters, from its document's section alone (M5 C10).
fn cook_ambient(path: &Path, assets: &Assets<'_>) -> Result<Vec<u8>, CookError> {
    let document = assets.zones[path].document();
    let error = |source: ZoneError| zone_error(path)(source.into());
    let ambient = document.cook_ambient().map_err(error)?.expect("only a zone with `ambient` plans its part");
    Ok(ambient.to_cooked().map_err(error)?.into_vec())
}

/// The solid geometry the simulation loads, including generated trunks when present.
fn simulation_colliders(
    path: &Path,
    assets: &Assets<'_>,
) -> Result<Option<sapphire_serialize::cooked::AlignedVec<16>>, CookError> {
    let plan = &assets.zones[path];
    match plan.trunks_id() {
        Some(id) => {
            cooked_part(path, id, "colliders", "the zone's colliders with its trunks", assets).map(Some)
        }
        None => plan.document().colliders.map(|_| zone_colliders(path, assets)).transpose(),
    }
}

/// A zone's navmesh, from the cooked colliders its simulation reads, its trunks' with them if it has any, and
/// its terrain, if it has one (M6 W12c).
fn cook_navigation(path: &Path, assets: &Assets<'_>) -> Result<Vec<u8>, CookError> {
    let plan = &assets.zones[path];
    let bytes = simulation_colliders(path, assets)?;
    zone::cook_navigation(plan, bytes.as_deref(), assets.cache).map_err(plan_error(path, plan))
}

/// A zone's colliders with its trees' trunks joined, from its document's and its cooked scatter sets (M6 G1b).
fn cook_trunks(path: &Path, assets: &Assets<'_>) -> Result<Vec<u8>, CookError> {
    let plan = &assets.zones[path];
    let colliders = zone_colliders(path, assets)?;
    let sets = (plan.scatter_cells().iter())
        .map(|&cell| cooked_part(path, plan.scatter_id(cell), "foliage", "a scatter set", assets))
        .collect::<Result<Vec<_>, CookError>>()?;
    let sets: Vec<&[u8]> = sets.iter().map(|set| set.as_slice()).collect();
    plan.cook_trunks(&colliders, &sets).map_err(plan_error(path, plan))
}

/// A zone's far trees (M6 W16c), from its cooked scatter sets.
fn cook_far_trees(path: &Path, assets: &Assets<'_>) -> Result<Vec<u8>, CookError> {
    let plan = &assets.zones[path];
    let sets = (plan.scatter_cells().iter())
        .map(|&cell| cooked_part(path, plan.scatter_id(cell), "foliage", "a scatter set", assets))
        .collect::<Result<Vec<_>, CookError>>()?;
    let sets: Vec<&[u8]> = sets.iter().map(|set| set.as_slice()).collect();
    plan.cook_far_trees(&sets).map_err(plan_error(path, plan))
}

/// The cooked bytes of the zone at `path`'s own part `id`, which cooked before what asks.
fn cooked_part(
    path: &Path,
    id: AssetId,
    field: &str,
    what: &'static str,
    assets: &Assets<'_>,
) -> Result<sapphire_serialize::cooked::AlignedVec<16>, CookError> {
    let cooked = assets.cooked(id).ok_or_else(|| CookError::ZoneReference {
        path: path.to_owned(),
        field: field.to_owned(),
        what,
        id,
    })?;
    read_cooked(cooked).map_err(|source| CookError::Read { path: cooked.output.clone(), source })
}

/// A zone's scatter set for `cell`, on its cooked colliders (M6 G1a), kept off its mesh instances by their
/// cooked meshes' bounds (M6 G2c).
fn cook_scatter(
    path: &Path,
    cell: CellCoord,
    assets: &Assets<'_>,
) -> Result<(Vec<u8>, Option<String>), CookError> {
    let plan = &assets.zones[path];
    let bytes = zone_colliders(path, assets)?;
    let meshes = |id: AssetId| {
        cooked_mesh_bounds(path, "instances", id, assets).map_err(|error| {
            let mut text = error.to_string();
            let mut source = std::error::Error::source(&error);
            while let Some(next) = source {
                text = format!("{text}: {next}");
                source = next.source();
            }
            text
        })
    };
    plan.cook_scatter(cell, &bytes, &meshes).map_err(plan_error(path, plan))
}

/// The bounds of the cooked mesh `id`, which the zone at `path` names in `field`.
fn cooked_mesh_bounds(
    path: &Path,
    field: &str,
    id: AssetId,
    assets: &Assets<'_>,
) -> Result<sapphire_zone::Bounds, CookError> {
    let cooked = assets.cooked(id).ok_or_else(|| CookError::ZoneReference {
        path: path.to_owned(),
        field: field.to_owned(),
        what: "a mesh",
        id,
    })?;
    let read_error = |source| CookError::Read { path: cooked.output.clone(), source };
    let bytes = read_cooked(cooked).map_err(read_error)?;
    let mesh =
        Mesh::read(&bytes).map_err(|source| CookError::Invalid { path: cooked.output.clone(), source })?;
    let sapphire_assets::mesh::Bounds { min, max } = mesh.streams.bounds.to_native();
    Ok(sapphire_zone::Bounds { min, max })
}

/// A zone's drawn surface of the lake or river `body` on `cook`, or the sea's coast (M6 H2), its bed on the zone's
/// cooked colliders if it names any (M6 W3a).
fn cook_water(path: &Path, body: u64, cook: Cook, assets: &Assets<'_>) -> Result<Vec<u8>, CookError> {
    let plan = &assets.zones[path];
    let colliders = plan.document().colliders.map(|_| zone_colliders(path, assets)).transpose()?;
    plan.cook_water(body, cook, colliders.as_deref()).map_err(plan_error(path, plan))
}

/// The cooked collider set the zone at `path` names, which it must.
fn zone_colliders(
    path: &Path,
    assets: &Assets<'_>,
) -> Result<sapphire_serialize::cooked::AlignedVec<16>, CookError> {
    let id = assets.zones[path].document().colliders.expect("only a zone that names `colliders` reads them");
    let cooked = assets.cooked(id).ok_or_else(|| CookError::ZoneReference {
        path: path.to_owned(),
        field: "colliders".to_owned(),
        what: "a collider document",
        id,
    })?;
    read_cooked(cooked).map_err(|source| CookError::Read { path: cooked.output.clone(), source })
}

/// A zone's `.szone`, from its plan, its cooked meshes and its rivers' readings on its colliders (M6 H3a), once
/// what names a collider is held to it.
fn cook_zone(path: &Path, assets: &Assets<'_>) -> Result<Vec<u8>, CookError> {
    let plan = &assets.zones[path];
    let reads_colliders = plan.has_claims() || plan.has_rivers() || plan.has_surface_rows();
    let colliders = (reads_colliders && plan.document().colliders.is_some())
        .then(|| zone_colliders(path, assets))
        .transpose()?;
    if plan.has_claims() {
        let colliders = colliders.as_deref().expect("a document that names a collider names `colliders`");
        zone::claims::check(plan, colliders).map_err(plan_error(path, plan))?;
    }
    if plan.has_surface_rows() {
        let colliders =
            colliders.as_deref().expect("a document whose surfaces name a collider names `colliders`");
        zone::claims::surfaces(plan, colliders).map_err(plan_error(path, plan))?;
    }
    // Grapple rays and props meet the simulation's solids. Claims and river beds still use authored colliders.
    if plan.has_anchors() || plan.has_props() {
        let joined = if plan.trunks_id().is_some() || colliders.is_none() {
            simulation_colliders(path, assets)?
        } else {
            None
        };
        let solids = joined.as_deref().or(colliders.as_deref());
        if let Some(set) = solids {
            zone::claims::anchors(plan, set).map_err(plan_error(path, plan))?;
        }
        if plan.has_props() {
            let kinds =
                zone::props::kinds(path, plan.document(), assets.files).map_err(plan_error(path, plan))?;
            let mesh = |id| assets.get(id).map(|planned| &planned.asset);
            zone::props::check(plan, &kinds, solids, mesh, assets.files).map_err(plan_error(path, plan))?;
        }
    }
    let rivers = plan.cook_rivers(colliders.as_deref()).map_err(plan_error(path, plan))?;
    proxies_fit(path, assets)?;
    let bounds_of = |id: AssetId| cooked_mesh_bounds(path, "instances", id, assets);
    let places = plan
        .places()
        .map(|place| {
            let id = plan.part_id(place);
            Ok(CookedPlace { place, id, bounds: bounds_of(id)? })
        })
        .collect::<Result<Vec<_>, CookError>>()?;
    let instances = plan
        .document()
        .instances
        .iter()
        .map(|instance| bounds_of(instance.mesh))
        .collect::<Result<Vec<_>, CookError>>()?;
    let exit_packs = plan
        .document()
        .exits
        .iter()
        .map(|exit| {
            let (other, _) = exit_target(path, exit, assets)?;
            Ok(sapphire_zone::pack_name(zone::stem(other)))
        })
        .collect::<Result<Vec<_>, CookError>>()?;
    zone::cook(plan, path, places, instances, exit_packs, rivers, assets.cook, assets.files)
        .map_err(plan_error(path, plan))
}

/// Refuses a zone whose proxies together hold more than [`zone::PROXY_SHARE`] of the cook's meshes pool (M6
/// J7b): a far cell's proxy is resident with the cell, beside the near cells' meshes, the instances' and the
/// characters'.
fn proxies_fit(path: &Path, assets: &Assets<'_>) -> Result<(), CookError> {
    let plan = &assets.zones[path];
    let mut bytes = 0u64;
    for cell in plan.proxy_cells() {
        let cooked = assets.cooked(plan.proxy_id(cell)).expect("a zone's proxies cook before it");
        bytes += fs::metadata(&cooked.output)
            .map_err(|source| CookError::Read { path: cooked.output.clone(), source })?
            .len();
    }
    match zone::proxies_over_budget(plan.proxy_cells().len(), bytes, assets.cook) {
        Some(problem) => Err(proxy_error(path, plan, problem)),
        None => Ok(()),
    }
}

/// The cells of the zone at `path` that have a shelter tile (M6 W6), by ascending `[x, z]`, from its cooked meshes'
/// bounds ([`ZonePlan::settle_shelter`]).
fn shelter_tiles<'a>(path: &Path, assets: &Assets<'a>) -> Result<&'a [CellCoord], CookError> {
    assets.zones[path]
        .settle_shelter(assets.cook, |mesh| probes::mesh_bounds(mesh, |id| assets.probe_input(id)))
        .map_err(|source| CookError::Shelter { path: path.to_owned(), source: Box::new(source) })
}

/// Maps a zone's cook error to one that names the source.
fn zone_error(path: &Path) -> impl Fn(ZoneCookError) -> CookError + '_ {
    |source| match source {
        // What a zone's layer holds is refused by the layer's file (M6 T8b), the zone named too.
        ZoneCookError::Layer { named, path: layer, source } => {
            CookError::ZoneLayer { zone: path.to_owned(), named, layer, source }
        }
        source => CookError::Zone { path: path.to_owned(), source: Box::new(source) },
    }
}

/// [`zone_error`] for what's planned in `plan`: an entry one of its layers holds is refused by the layer's file and
/// its own index there (M6 T8b).
fn plan_error<'a>(path: &'a Path, plan: &'a ZonePlan) -> impl Fn(ZoneCookError) -> CookError + 'a {
    move |source| zone_error(path)(plan.origin(source))
}

/// About what cooking the map document in `bytes` holds at its peak: a texture of its first input's size,
/// since a map is its inputs' size and they must share it, and [`MAP_MEMORY`] at least. An input that
/// doesn't read counts for nothing here: its cook is about to say so.
fn map_memory(path: &Path, bytes: &[u8], settings: &character_maps::MapSettings, files: &Sources) -> u64 {
    let first =
        character_maps::inputs(settings.kind(), bytes).ok().and_then(|inputs| inputs.into_iter().next());
    let input = first.and_then(|input| character_maps::resolve_input(path, &input).ok());
    let holds = input.and_then(|input| Some(texture::cook_memory(&input, &files.look(&input).ok()?.0)));
    holds.unwrap_or(0).max(MAP_MEMORY)
}

/// About what importing and cooking the mesh source in `bytes` holds at its peak, from all the source
/// bytes it reads ([`MESH_MEMORY_PER_SOURCE_BYTE`]). Whatever else it names that doesn't read counts for
/// nothing here: its cook is about to say so.
fn mesh_memory(path: &Path, bytes: &[u8], settings: &ImportSettings, files: &Sources) -> u64 {
    let others = match settings {
        // VRM files are GLB, and the FBX importer never opens the files an FBX names.
        ImportSettings::Vrm(_) | ImportSettings::Fbx(_) => 0,
        ImportSettings::Assembly(_) => assembly_piece_bytes(path, bytes, files),
        _ => external_buffer_bytes(path, bytes),
    };
    (bytes.len() as u64).saturating_add(others).saturating_mul(MESH_MEMORY_PER_SOURCE_BYTE)
}

/// The sizes of the pieces the assembly at `path` places, with their external buffers.
fn assembly_piece_bytes(path: &Path, bytes: &[u8], files: &Sources) -> u64 {
    let pieces = assembly::read(bytes).and_then(|assembly| assembly.files()).unwrap_or_default();
    let piece_bytes = |file: String| {
        let full = character_maps::resolve_input(path, &file).ok()?;
        let (piece, _) = files.look(&full).ok()?;
        Some((piece.len() as u64).saturating_add(external_buffer_bytes(&full, &piece)))
    };
    pieces.into_iter().filter_map(piece_bytes).fold(0, u64::saturating_add)
}

/// The sizes of the external buffers of the glTF at `path`.
fn external_buffer_bytes(path: &Path, bytes: &[u8]) -> u64 {
    let dir = path.parent().unwrap_or(Path::new(""));
    let files = gltf::external_files(bytes).unwrap_or_default();
    files
        .iter()
        .filter_map(|file| fs::metadata(dir.join(file)).ok())
        .map(|file| file.len())
        .fold(0, u64::saturating_add)
}

/// Cooks the document in `bytes` for the rig of source `rig`.
fn cook_key_pose(
    path: &Path,
    bytes: &[u8],
    settings: &keypose::KeyPoseSettings,
    rig: Option<AssetId>,
    assets: &Assets<'_>,
) -> Result<Vec<u8>, ClipCookError> {
    let samples = key_pose_samples(path, bytes, rig, assets)?;
    samples.cook(settings.error, settings.contacts, &settings.events)
}

/// The samples of the document in `bytes`, for the rig of source `rig`.
fn key_pose_samples(
    path: &Path,
    bytes: &[u8],
    rig: Option<AssetId>,
    assets: &Assets<'_>,
) -> Result<ClipSamples, ClipCookError> {
    let document = keypose::read(bytes)?;
    let source = assets.key_pose_rig(rig)?;
    let joints = source.read_skeleton()?;
    let map = source.map(&joints)?.ok_or(KeyPoseError::NotHumanoid)?;
    let targets = morph_targets_of(&document, source.mesh)?;
    let sampled = keypose::sample(&document, &keypose::stem(path), &joints, &map, &targets)?;
    Ok(ClipSamples {
        sampled,
        skeleton: Some(joints),
        skeleton_id: Some(source.skeleton_id),
        morph_defaults: targets.iter().map(|target| target.default_weight).collect(),
        map: Some(map),
        hinges: Vec::new(),
    })
}

/// The morph targets a document's weights name on `mesh`: none if it names no weights or there is
/// no mesh, which leaves them out of a rig without targets, as a bone it lacks is. Reading a cooked
/// mesh takes it whole, so only a document that needs it does.
fn morph_targets_of(
    document: &keypose::KeyPoseClip,
    mesh: Option<&CookedAsset>,
) -> Result<Vec<keypose::MorphTarget>, ClipCookError> {
    let Some(mesh) = mesh.filter(|_| document.names_morphs()) else { return Ok(Vec::new()) };
    let bytes = read_cooked(mesh).map_err(KeyPoseError::Read)?;
    let mesh = Mesh::read(&bytes).map_err(KeyPoseError::Mesh)?;
    Ok(mesh
        .morph_targets
        .iter()
        .map(|target| keypose::MorphTarget {
            name: target.name.as_str().to_owned(),
            default_weight: target.default_weight.to_native(),
        })
        .collect())
}

/// A mesh sharing a rig follows the owner's cut, even if its own skin uses fewer joints.
pub(crate) struct SharedSkin {
    skeleton: Skeleton,
    dropped: Vec<String>,
}

fn dropped_joints(source: &SourceAsset, cook: Cook, files: &Sources) -> Result<Vec<String>, CookError> {
    let ImportSettings::Vrm(settings) = &source.meta.importer else { return Ok(Vec::new()) };
    let Some(cap) = settings.joints.of(cook) else { return Ok(Vec::new()) };
    let path = &source.path;
    let bytes = read_source(path, files)?;
    let vrm::RigImport { rig, joints, .. } =
        vrm::import_rig_with_slots(&bytes, settings.version).map_err(vrm_error(path))?;
    let cut = skeleton::plan(&joints, &rig, cap.get(), cook).map_err(skeleton_error(path))?;
    Ok(cut.map(|cut| cut.dropped(&joints).into_iter().map(str::to_owned).collect()).unwrap_or_default())
}

/// A check or audit has the tree of sources but no cook plan. Rebuild the owner's skeleton as
/// `Part::Skeleton` does, independent of the skin of the mesh that names it.
pub(crate) fn source_skin(
    asset: &SourceAsset,
    lookup: &merge::Lookup<'_>,
    cook: Cook,
) -> Result<Option<SharedSkin>, CookError> {
    let Some(id) = asset.meta.importer.shared_rig() else { return Ok(None) };
    let error = |source| CookError::Clip { path: asset.path.clone(), source: Box::new(source) };
    let owner = lookup(id)
        .filter(|owner| owner.meta.importer.shared_rig().is_none())
        .ok_or_else(|| error(ClipCookError::UnknownRig { id }))?;
    let path = &owner.path;
    let settings = &owner.meta.importer;
    let bytes = read_source(path, owner.files)?;
    let joints = if settings.is_animation_only() {
        ClipSource::import(path, &bytes, settings, owner.files).map_err(error)?.joints
    } else {
        let mesh = imported_mesh(path, &bytes, settings, cook, owner.files)?;
        mesh.skin.ok_or_else(|| error(ClipCookError::NoSkeleton))?.joints
    };
    let skeleton = Skeleton::new(&joints);
    let dropped = dropped_joints(owner.asset, cook, owner.files)?;
    Ok(Some(SharedSkin { skeleton, dropped }))
}

impl SharedSkin {
    /// Fold the cut before simplification, which measures the positions of the posed vertices.
    pub(crate) fn apply(&self, path: &Path, mesh: &mut ImportedMesh) -> Result<Vec<u16>, CookError> {
        let error = |source| CookError::Clip { path: path.to_owned(), source: Box::new(source) };
        let skin = mesh.skin.as_mut().ok_or_else(|| error(ClipCookError::NoSkeleton))?;
        clip::source::check_cut_names(&skin.joints, &self.skeleton, &self.dropped)
            .map_err(|source| error(source.into()))?;
        skeleton::cut_shared(skin, &self.dropped);
        joint_remap(&skin.joints, &self.skeleton).map_err(|source| error(source.into()))
    }
}

/// `clip` as cooked bytes, read back through the runtime's checks ([`Clip::read`]), so a cook never
/// writes a clip the runtime would refuse.
fn written_clip(clip: &Clip) -> Result<Vec<u8>, ClipCookError> {
    let cooked = clip.to_cooked()?;
    Clip::read(&cooked)?;
    Ok(cooked.into_vec())
}

/// One clip of a source, as its cook reads it.
struct ClipInput<'a> {
    path: &'a Path,
    bytes: &'a [u8],
    importer: &'a ImportSettings,
    clips: &'a ClipSettings,
    /// The animation in the file it samples: for a mirror, the one it mirrors.
    index: usize,
    /// What the clip is called.
    name: &'a str,
    /// What the plan says the source's clips name: its skeleton's ID, or the one it shares.
    skeleton: Option<AssetId>,
}

/// Cooks animation `input.index` for the source's own rig, or for `retarget`'s, whose hinges it kept from
/// bending past straight go in `note`. The ones it had to leave alone are a warning's ([`hinge_warning`]).
fn cook_clip(
    input: &ClipInput<'_>,
    retarget: Option<&retarget::RetargetSettings>,
    assets: &Assets<'_>,
    note: &mut Option<String>,
) -> Result<Vec<u8>, ClipCookError> {
    let samples = source_samples(input, retarget, assets)?;
    *note = retarget.and_then(|retarget| {
        let mended =
            samples.hinges.iter().filter(|hinge| matches!(hinge.outcome, HingeOutcome::Mended { .. }));
        let mended: Vec<String> = mended.map(ToString::to_string).collect();
        (!mended.is_empty()).then(|| format!("{} for {}: {}", input.name, retarget.target, mended.join("; ")))
    });
    let clips = input.clips;
    samples.cook(clips.error, clips.contacts, clips.events_of(input.name))
}

/// The samples of animation `input.index`, for the source's own rig or for `retarget`'s. The file
/// imports once for all its clips ([`ClipSources`]).
fn source_samples(
    input: &ClipInput<'_>,
    retarget: Option<&retarget::RetargetSettings>,
    assets: &Assets<'_>,
) -> Result<ClipSamples, ClipCookError> {
    let source = assets.clip_sources.get(input.path, input.bytes, input.importer, assets.files)?;
    let mut sampled = source.sample(input.index, input.clips)?;
    let joints = (!source.joints.is_empty()).then(|| Skeleton::new(&source.joints));
    let map = joints.as_ref().map(|joints| source_map(input, &source, joints, assets)).transpose()?.flatten();
    if input.clips.mirror.contains_key(input.name) {
        let name = input.name.to_owned();
        let (Some(joints), Some(map)) = (&joints, &map) else {
            return Err(ClipCookError::NoMirrorHumanoid { name });
        };
        sampled = mirror::mirror(&sampled, Rig { skeleton: joints, map })
            .map_err(|source| ClipCookError::Mirror { name: name.clone(), source })?;
        sampled.name = name;
    }
    let Some(retarget) = retarget else {
        return match input.importer.shared_rig() {
            Some(id) => {
                let shared = assets.shared_rig_source(id)?;
                let skeleton = shared.read_skeleton()?;
                // On a cook that cuts the owner's skeleton (M6 C8), keys on the joints it dropped are ignored.
                // An owner whose cut fails names nothing here: its own cook refuses it.
                let cut = assets.dropped_joints(shared.owner).unwrap_or_default();
                let sampled = if !cut.is_empty() {
                    let remap = joint_remap_cut(&source.joints, &skeleton, &cut)?;
                    remap_cut_tracks(sampled, &remap, &source.joints)?
                } else {
                    remap_tracks(sampled, &joint_remap(&source.joints, &skeleton)?)
                };
                let map = shared.map(&skeleton)?;
                Ok(ClipSamples {
                    sampled,
                    skeleton: Some(skeleton),
                    skeleton_id: Some(shared.skeleton_id),
                    morph_defaults: source.morph_defaults.clone(),
                    map,
                    hinges: Vec::new(),
                })
            }
            None => Ok(ClipSamples {
                sampled,
                skeleton: joints,
                skeleton_id: input.skeleton,
                morph_defaults: source.morph_defaults.clone(),
                map,
                hinges: Vec::new(),
            }),
        };
    };
    let joints = joints.ok_or(ClipCookError::NoSkeleton)?;
    let map = map.ok_or(ClipCookError::NoHumanoid)?;
    let id = retarget.target;
    let target_rig =
        assets.rig_source(id).filter(RigSource::has_map).ok_or(ClipCookError::UnknownTarget { id })?;
    let target_joints = target_rig.read_skeleton()?;
    let target_map = target_rig.map(&target_joints)?.ok_or(ClipCookError::UnknownTarget { id })?;
    let target = Rig { skeleton: &target_joints, map: &target_map };
    let (mut retargeted, hinges) = retarget::retarget_reporting(
        &sampled,
        Rig { skeleton: &joints, map: &map },
        target,
        &RetargetOptions {
            scale: retarget.scale,
            ground: retarget.ground,
            adjust: retarget.adjust.clone(),
            gain: retarget.gain.clone(),
            follow: retarget.follow.clone(),
        },
    )?;
    foot_lock::lock_feet(&mut retargeted, target, &input.clips.contacts);
    Ok(ClipSamples {
        sampled: retargeted,
        skeleton: Some(target_joints),
        skeleton_id: Some(target_rig.skeleton_id),
        morph_defaults: Vec::new(),
        map: Some(target_map),
        hinges,
    })
}

/// The humanoid map a source retargets and mirrors by, on its own joints: a VRMA's, its sidecar's, or
/// the sidecar's of the source whose rig it shares; `None` if it has none.
fn source_map(
    input: &ClipInput<'_>,
    source: &ClipSource,
    joints: &Skeleton,
    assets: &Assets<'_>,
) -> Result<Option<HumanMap>, ClipCookError> {
    if let Some(map) = &source.map {
        return Ok(Some(map.clone()));
    }
    let names = match input.importer.shared_rig() {
        Some(id) => assets.shared_rig_source(id)?.names,
        None => Some(&input.clips.humanoid).filter(|names| !names.is_empty()),
    };
    Ok(names.map(|names| HumanMap::from_names(names, joints)).transpose()?)
}

/// Wraps a sound or cue error as the cook error for the source at `path`.
fn audio_error(path: &Path) -> impl Fn(AudioCookError) -> CookError + '_ {
    move |source| CookError::Audio { path: path.to_owned(), source: Box::new(source) }
}

/// The phoneme sidecar beside the sound at `sound` (M6 U14) and its language's viseme table (M6 A24), each by its
/// file's name and its bytes: none, if it has no sidecar.
fn phonemes_beside(sound: &Path, files: &Sources) -> Result<Option<audio::Phonemes>, CookError> {
    let name =
        |path: &Path| path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
    let path = audio::phonemes_path(sound);
    let text = match files.bytes(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(source) => return Err(CookError::Read { path, source }),
    };
    let file = name(&path);
    let table_path = audio::viseme_table_path(sound, &file, &text).map_err(audio_error(sound))?;
    let table_file = name(&table_path);
    let table = match files.bytes(&table_path) {
        Ok(table) => table,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Err(audio_error(sound)(AudioCookError::NoVisemeTable { file, table: table_file }));
        }
        Err(source) => return Err(CookError::Read { path: table_path, source }),
    };
    Ok(Some(audio::Phonemes { file, text, table_file, table }))
}

/// The source at `path` for a key, a check or a list of the names in it ([`Sources::look`]).
fn look_at(path: &Path, files: &Sources) -> Result<Vec<u8>, CookError> {
    let looked = files.look(path).map_err(|error| CookError::Read { path: path.to_owned(), source: error });
    looked.map(|(bytes, _)| bytes)
}

/// The source at `path`, read through `files`.
fn read_source(path: &Path, files: &Sources) -> Result<Vec<u8>, CookError> {
    files.bytes(path).map_err(|error| CookError::Read { path: path.to_owned(), source: error })
}

/// Wraps a font error as the cook error for the file at `path`.
fn font_error(path: &Path) -> impl Fn(FontCookError) -> CookError + '_ {
    move |source| CookError::Font { path: path.to_owned(), source: Box::new(source) }
}

/// What the tree's screens show. Fonts cook after what that's read from.
fn screens_of<'a>(assets: &Assets<'a>) -> &'a ScreenCharacters {
    static NONE: OnceLock<ScreenCharacters> = OnceLock::new();
    assets.screens.get().unwrap_or_else(|| NONE.get_or_init(ScreenCharacters::default))
}

/// Wraps a UI document error as the cook error for the document at `path`.
fn ui_error(path: &Path) -> impl Fn(UiCookError) -> CookError + '_ {
    move |source| CookError::Ui { path: path.to_owned(), source: Box::new(source) }
}

/// Which entry of a font's `subsets` a part of it is: the first is its own asset.
fn font_subset_of(part: &Part) -> usize {
    if let Part::FontSubset { index, .. } = part { *index } else { 0 }
}

/// Wraps a probe grid error as the cook error for the document at `path`.
fn probe_error(path: &Path) -> impl Fn(ProbeCookError) -> CookError + '_ {
    move |source| CookError::ProbeGrid { path: path.to_owned(), source: Box::new(source) }
}

/// Wraps a VRM import error as the cook error for the source at `path`.
fn vrm_error(path: &Path) -> impl Fn(VrmImportError) -> CookError + '_ {
    move |source| CookError::Vrm { path: path.to_owned(), source: Box::new(source) }
}

/// Wraps a skeleton cut's refusal as the cook error for the source at `path` (M6 C8).
fn skeleton_error(path: &Path) -> impl Fn(skeleton::CutError) -> CookError + '_ {
    move |source| CookError::Skeleton { path: path.to_owned(), source }
}

/// Wraps a map error as the cook error for the document at `path`.
fn map_error(path: &Path) -> impl Fn(MapError) -> CookError + '_ {
    move |source| CookError::Map { path: path.to_owned(), source: Box::new(source) }
}

/// The images that the map documents in `tree` read: inputs of those assets rather than
/// assets of their own. Names that aren't images are left for the map's cook to reject.
///
/// An input inside the content tree must name a scanned file exactly, case included, so a
/// cook claims the same files on every file system. It must not have a sidecar either: that
/// would make it an asset of its own, which claiming it would silently drop.
///
/// A map whose sidecar says `cook: false` is looked at before its document (review BR-001): no
/// cook reads it, so nothing in it can fail the cook, but the images it names without sidecars
/// of their own are still claimed, as far as its document reads, so they stay out of the cook
/// rather than become textures of their own.
fn map_inputs(source_root: &Path, tree: &SourceTree, files: &Sources) -> Result<HashSet<PathBuf>, CookError> {
    let sources: HashSet<&Path> = tree.sources.iter().map(PathBuf::as_path).collect();
    let sidecars: HashSet<&Path> = tree.sidecars.iter().map(PathBuf::as_path).collect();
    let mut inputs = HashSet::new();
    for document in &tree.sources {
        let Some(kind) = MapKind::for_path(document) else { continue };
        let sidecar = meta::sidecar_path(document);
        // A sidecar that doesn't parse is left for `meta::resolve` to report.
        if sidecars.contains(sidecar.as_path()) && meta::read(&sidecar).is_ok_and(|meta| !meta.cook) {
            inputs.extend(uncooked_map_inputs(document, kind, &sidecars, files));
            continue;
        }
        let fail = map_error(document);
        let bytes = look_at(document, files)?;
        let mut with_sidecars = Vec::new();
        for input in character_maps::inputs(kind, &bytes).map_err(&fail)? {
            let path = character_maps::resolve_input(document, &input).map_err(&fail)?;
            if image::SourceFormat::from_path(&path).is_none() {
                continue;
            }
            let in_tree = path.strip_prefix(source_root).is_ok_and(|relative| !is_hidden(relative));
            if in_tree && !sources.contains(path.as_path()) {
                return Err(fail(MapError::MissingInput(path)));
            }
            if sidecars.contains(meta::sidecar_path(&path).as_path()) {
                with_sidecars.push(path.clone());
            }
            inputs.insert(path);
        }
        if !with_sidecars.is_empty() {
            return Err(fail(MapError::InputsWithSidecars(with_sidecars)));
        }
    }
    Ok(inputs)
}

/// The images a map that doesn't cook names, besides those with sidecars of their own (assets
/// of their own): none if its document can't be read, and unchecked otherwise.
fn uncooked_map_inputs(
    document: &Path,
    kind: MapKind,
    sidecars: &HashSet<&Path>,
    files: &Sources,
) -> Vec<PathBuf> {
    let names = files.look(document).ok().and_then(|(bytes, _)| character_maps::inputs(kind, &bytes).ok());
    names
        .unwrap_or_default()
        .iter()
        .filter_map(|input| character_maps::resolve_input(document, input).ok())
        .filter(|path| image::SourceFormat::from_path(path).is_some())
        .filter(|path| !sidecars.contains(meta::sidecar_path(path).as_path()))
        .collect()
}

/// Whether a scan skips `relative`: some component of it is hidden, as [`SourceTree::scan`]
/// treats names starting with a dot.
fn is_hidden(relative: &Path) -> bool {
    relative.components().any(|component| {
        matches!(component, std::path::Component::Normal(name) if name.to_str().is_some_and(|name| name.starts_with('.')))
    })
}

/// Everything besides its own bytes that cooking `path` reads: part of its cache key. Also
/// checks the asset references the source makes, on every cook, cached or not, since a
/// referenced asset can change or disappear while the source stays the same.
fn dependencies(
    path: &Path,
    id: AssetId,
    source: &SourceBytes,
    settings: &ImportSettings,
    part: &Part,
    assets: &Assets<'_>,
) -> Result<Vec<Dependency>, CookError> {
    if *part == Part::Ragdoll {
        return ragdoll_dependencies(path, id, assets);
    }
    if *part == Part::Physique {
        return physique_dependencies(path, id, source, settings, assets);
    }
    let mut rigs = rig_dependencies(settings, part, assets)
        .map_err(|source| CookError::Clip { path: path.to_owned(), source: Box::new(source) })?;
    rigs.extend(source_dependencies(path, id, source, settings, part, assets)?);
    Ok(rigs)
}

/// What a source's ragdoll reads (M6 A13): its skeleton and its map as this cook made them, and its override
/// document, if it has one.
fn ragdoll_dependencies(path: &Path, id: AssetId, assets: &Assets<'_>) -> Result<Vec<Dependency>, CookError> {
    let rig = assets
        .shared_rig_source(id)
        .map_err(|source| CookError::Clip { path: path.to_owned(), source: Box::new(source) })?;
    let mut dependencies = rig.dependencies("own");
    let document = ragdoll::read_document(path, assets.files).map_err(|source| {
        ragdoll_error(path, RagdollCookError::Read { path: ragdoll::document_path(path), source })
    })?;
    // Only a document that is there is keyed, so an empty one (which doesn't read) never shares a key with none.
    if let Some(text) = document {
        dependencies.push(Dependency::File {
            path: "#ragdoll document".to_owned(),
            hash: blake3::hash(text.as_bytes()),
        });
    }
    Ok(dependencies)
}

/// What a mesh's body profile reads besides its source (M7 I2): the files the mesh does, its skeleton and that
/// skeleton's map, ragdoll and clips as this cook made them, and its body document, if it has one. The ragdoll's
/// key holds its own document.
fn physique_dependencies(
    path: &Path,
    id: AssetId,
    source: &SourceBytes,
    settings: &ImportSettings,
    assets: &Assets<'_>,
) -> Result<Vec<Dependency>, CookError> {
    let rig = assets
        .shared_rig_source(settings.shared_rig().unwrap_or(id))
        .map_err(|source| CookError::Clip { path: path.to_owned(), source: Box::new(source) })?;
    let mut dependencies = source_dependencies(path, id, source, settings, &Part::Physique, assets)?;
    dependencies.extend(rig.dependencies("own"));
    let read =
        assets.cooked(CookedRagdoll::id(rig.skeleton_id)).into_iter().chain(assets.clips_on(rig.skeleton_id));
    dependencies.extend(read.map(|asset| Dependency::Asset { id: asset.id, key: asset.key }));
    if let Some(text) = read_body_document(path, assets)? {
        dependencies.push(Dependency::File {
            path: "#body document".to_owned(),
            hash: blake3::hash(text.as_bytes()),
        });
    }
    Ok(dependencies)
}

/// A body profile's refusal, named by its document where that is to blame.
fn physique_error(path: &Path, source: PhysiqueCookError) -> CookError {
    let path = source.document().unwrap_or(path).to_owned();
    CookError::Physique { path, source: Box::new(source) }
}

/// A ragdoll's refusal, named by its document where that is to blame.
fn ragdoll_error(path: &Path, source: RagdollCookError) -> CookError {
    let path = if source.field().is_some()
        || matches!(
            source,
            RagdollCookError::Document { .. }
                | RagdollCookError::NoMap { .. }
                | RagdollCookError::Unplanned { .. }
        ) {
        ragdoll::document_path(path)
    } else {
        path.to_owned()
    };
    CookError::Ragdoll { path, source: Box::new(source) }
}

/// The cooked skeletons and rigs a part of a source reads: the skeleton it shares, the map it reads
/// through another source's sidecar, and what a retarget targets.
fn rig_dependencies(
    settings: &ImportSettings,
    part: &Part,
    assets: &Assets<'_>,
) -> Result<Vec<Dependency>, ClipCookError> {
    let mut dependencies = Vec::new();
    let reads_shared =
        matches!(part, Part::Own | Part::Clip { .. }) && !matches!(settings, ImportSettings::KeyPose(_));
    if let Some(id) = settings.shared_rig().filter(|_| reads_shared) {
        let rig = assets.shared_rig_source(id)?;
        dependencies.extend(rig.dependencies("shared"));
    }
    if let (Part::Clip { target: Some(entry), .. }, Some(clips)) = (part, settings.clips()) {
        let id = clips.retarget[*entry].target;
        let rig = assets.rig_source(id).filter(RigSource::has_map);
        dependencies.extend(rig.ok_or(ClipCookError::UnknownTarget { id })?.dependencies("target"));
    }
    Ok(dependencies)
}

/// What cooking a source reads besides its own bytes and the rigs of [`rig_dependencies`].
fn source_dependencies(
    path: &Path,
    id: AssetId,
    source: &SourceBytes,
    settings: &ImportSettings,
    part: &Part,
    assets: &Assets<'_>,
) -> Result<Vec<Dependency>, CookError> {
    let bytes = || source.bytes(assets.files);
    match settings {
        ImportSettings::Gltf(_)
        | ImportSettings::Fbx(_)
        | ImportSettings::Vrm(_)
        | ImportSettings::Assembly(_) => {
            let mesh = settings.mesh().expect("mesh importers have mesh settings");
            // The mesh holds only the bound materials' IDs, so their contents aren't inputs.
            for (slot, &id) in &mesh.materials {
                if !assets.get(id).is_some_and(Planned::is_material) {
                    return Err(CookError::NotAMaterial { path: path.to_owned(), slot: slot.clone(), id });
                }
            }
            // But a merge's parts read its members' documents and maps (M5 L15).
            let merged = merge_dependencies(path, id, mesh, part, assets)?;
            if matches!(settings, ImportSettings::Vrm(_) | ImportSettings::Fbx(_)) {
                // VRM files are GLB, and the FBX importer never opens the files an FBX names:
                // they read nothing besides themselves.
                return Ok(merged);
            }
            if matches!(settings, ImportSettings::Assembly(_)) {
                // An assembly never merges: planning refuses its `merge:` (`MergeError::Assembly`), so
                // `merged` is empty and its key holds no merge's inputs.
                debug_assert!(merged.is_empty(), "an assembly's merge is refused before its key");
                return assembly_dependencies(path, bytes()?, assets);
            }
            let files = gltf::external_files(bytes()?)
                .map_err(|source| CookError::Import { path: path.to_owned(), source })?;
            let dir = path.parent().unwrap_or(Path::new(""));
            let mut dependencies = files
                .into_iter()
                .map(|file| {
                    Ok(Dependency::File { hash: file_hash(&dir.join(&file), assets.files)?, path: file })
                })
                .collect::<Result<Vec<_>, CookError>>()?;
            dependencies.extend(merged);
            Ok(dependencies)
        }
        // Images, procedural textures, collider and encounter documents, timelines and scripts are
        // self-contained.
        ImportSettings::Texture(_)
        | ImportSettings::ProceduralTexture(_)
        | ImportSettings::Colliders(_)
        | ImportSettings::Encounter(_)
        | ImportSettings::Fluent(_)
        | ImportSettings::Terrain(_)
        | ImportSettings::TerrainTile(_)
        | ImportSettings::FoliageTile(_)
        | ImportSettings::Ambience(_)
        | ImportSettings::Timeline(_)
        | ImportSettings::Script(_) => Ok(Vec::new()),
        // A dialogue reads the registry, so a flag added to it recooks every dialogue.
        ImportSettings::Dialogue(_) => Ok(assets
            .flags
            .bytes
            .as_ref()
            .map(|bytes| Dependency::File { path: dialogue::REGISTRY.to_owned(), hash: blake3::hash(bytes) })
            .into_iter()
            .collect()),
        ImportSettings::Zone(_) => zone_dependencies(path, part, assets),
        // A locale's table is its sources': another locale's aren't in its key (`loc`'s docs).
        ImportSettings::Locale(_) => fluent_of(path, assets)
            .iter()
            .map(|file| {
                Ok(Dependency::File { path: file.name.clone(), hash: file_hash(&file.path, assets.files)? })
            })
            .collect(),
        ImportSettings::MoveSet(_) => Ok(move_set_dependencies(bytes()?, assets)),
        ImportSettings::Enemy(_) => {
            // Its brains compile against the document, so its bytes are in the key, by the ID it's named by.
            let (_, moves) = enemy_moves(path, bytes()?, assets)?;
            let id = enemy::read(bytes()?).expect("`enemy_moves` read it").moves;
            Ok(vec![Dependency::File { path: format!("#moves {id}"), hash: blake3::hash(&moves) }])
        }
        // It reads nothing else, but what it names is held to its kinds on every cook.
        ImportSettings::Playable(_) => playable_references(path, bytes()?, assets).map(|()| Vec::new()),
        // It reads nothing besides itself.
        ImportSettings::Motion(_) => Ok(Vec::new()),
        // It reads its base as this cook made it, the materials it gives slots and what its attachments are.
        ImportSettings::Variant(_) => {
            variant_inputs(path, bytes()?, assets).map(|inputs| inputs.dependencies)
        }
        // Its textures as this cook made them, each slot's held to one shape (M6 W12a).
        ImportSettings::TerrainLayers(_) => terrain_layer_keys(path, bytes()?, assets),
        // It names effects by name and assets not at all (M6 N1).
        // It names its sheets by their IDs, which must be sheets' (M6 N4a); it reads none of their output.
        ImportSettings::Effects(_) => {
            let library = effects::read(bytes()?)
                .map_err(|source| CookError::Effects { path: path.to_owned(), source: Box::new(source) })?;
            for effects::NamedSheet { emitter, sheet: id, .. } in effects::named_sheets(&library) {
                if !assets.get(id).is_some_and(Planned::is_effect_sheet) {
                    return Err(CookError::NotASheet { path: path.to_owned(), emitter, id });
                }
            }
            Ok(Vec::new())
        }
        // A sheet reads its painting, beside it.
        ImportSettings::EffectSheet(_) => {
            let document = EffectSheetDocument::read(bytes()?).map_err(|source| CookError::EffectSheet {
                path: path.to_owned(),
                source: Box::new(source),
            })?;
            let hash = file_hash(&document.image_path(path), assets.files)?;
            Ok(vec![Dependency::File { path: document.image, hash }])
        }
        // A single incompatible model would reject the renderer's whole list of kinds.
        ImportSettings::Foliage(_) => {
            let document = assets.reads.foliage_document(source.hash, || {
                foliage::read(bytes()?).map_err(|source| CookError::FoliageDocument {
                    path: path.to_owned(),
                    source: Box::new(source),
                })
            })?;
            let mut dependencies = Vec::new();
            let mut seen = HashSet::new();
            for (index, kind) in document.kinds.iter().enumerate() {
                let model = kind.model.mesh();
                // Each atlas reads just its own kind. The document checks every model, even on a cache hit.
                if matches!(part, Part::Impostor { mesh, .. } | Part::ImpostorLevel { mesh, .. } if *mesh != model)
                    || !seen.insert(model)
                {
                    continue;
                }
                let invalid = || CookError::FoliageReference {
                    path: path.to_owned(),
                    field: format!("kinds[{index}].model"),
                    id: model,
                };
                if !assets.get(model).is_some_and(Planned::is_static_mesh) {
                    return Err(invalid());
                }
                let read = probes::field_dependencies(model, |id| assets.probe_input(id))
                    .map_err(probe_error(path))?
                    .ok_or_else(invalid)?;
                dependencies.extend(read);
            }
            if *part == Part::Own && document.impostor_kinds().next().is_some() {
                let path = format!("#impostors of {id}");
                dependencies.push(Dependency::File { path, hash: blake3::hash(b"") });
            }
            Ok(dependencies)
        }
        ImportSettings::CharacterMap(settings, _) => {
            let inputs = character_maps::inputs(settings.kind(), bytes()?).map_err(map_error(path))?;
            inputs
                .into_iter()
                .map(|input| {
                    let full = character_maps::resolve_input(path, &input).map_err(map_error(path))?;
                    Ok(Dependency::File { path: input, hash: file_hash(&full, assets.files)? })
                })
                .collect()
        }
        ImportSettings::Material(_) => material::read(bytes()?)
            .and_then(|document| material::dependencies(&document, |id| assets.referenced(id)))
            .map_err(|source| CookError::Material { path: path.to_owned(), source: Box::new(source) }),
        ImportSettings::ProbeGrid(_) => probes::read(bytes()?)
            .and_then(|document| {
                probes::dependencies(&document, path, assets.files, |id| assets.probe_input(id))
            })
            .map_err(probe_error(path)),
        ImportSettings::KeyPose(settings) => {
            let clip_error =
                |source: ClipCookError| CookError::Clip { path: path.to_owned(), source: Box::new(source) };
            let id = if let Part::KeyPose { rig, .. } = part { Some(*rig) } else { settings.rig };
            let rig = assets.key_pose_rig(id).map_err(|source| clip_error(source.into()))?;
            let mut dependencies = rig.dependencies("key pose");
            // Only a document that names morph weights reads the mesh.
            if key_pose_names_morphs(path, source, assets)?
                && let Some(mesh) = rig.mesh
            {
                dependencies.push(Dependency::Asset { id: mesh.id, key: mesh.key });
            }
            Ok(dependencies)
        }
        // A sound reads its phoneme sidecar if it has one (M6 U14), and its language's table (M6 A24), as files.
        ImportSettings::Sound(_) => match phonemes_beside(path, assets.files)? {
            Some(phonemes) => audio::phonemes_dependencies(&phonemes).map_err(audio_error(path)),
            None => Ok(Vec::new()),
        },
        // A mix names only its own buses and sends (M6 U2).
        ImportSettings::Mix(_) => Ok(Vec::new()),
        // A cue holds only its sounds' IDs, so their contents aren't inputs.
        ImportSettings::Cue(_) => {
            for id in audio::read_cue(bytes()?).map_err(audio_error(path))?.sounds() {
                if !assets.get(id).is_some_and(Planned::is_sound) {
                    return Err(CookError::NotASound { path: path.to_owned(), id });
                }
            }
            Ok(Vec::new())
        }
        // A score holds only its stems' and stingers' IDs, but each stem is held to its segment's loop, from its
        // source, and each stinger must be a cue that plays without an emitter (M6 U9).
        ImportSettings::Score(_) => {
            let score = audio::read_score(bytes()?).map_err(audio_error(path))?;
            for segment in &score.segments {
                for stem in &segment.stems {
                    let Some(planned) = assets.get(stem.sound).filter(|planned| planned.is_sound()) else {
                        return Err(CookError::NotAStem {
                            path: path.to_owned(),
                            segment: segment.name.clone(),
                            stem: stem.name.clone(),
                            id: stem.sound,
                        });
                    };
                    let vorbis = look_at(&planned.asset.path, assets.files)?;
                    audio::check_stem(&score, segment, &stem.name, &vorbis).map_err(audio_error(path))?;
                }
            }
            for transition in &score.transitions {
                let Some(id) = transition.stinger else { continue };
                let Some(planned) = assets.get(id).filter(|planned| planned.is_cue()) else {
                    return Err(CookError::NotAStinger { path: path.to_owned(), id });
                };
                let bytes = look_at(&planned.asset.path, assets.files)?;
                if audio::read_cue(&bytes).map_err(audio_error(path))?.looped {
                    return Err(audio_error(path)(AudioCookError::LoopedCue {
                        placement: format!(
                            "stinger from `{}` to `{}` ({id})",
                            transition.from, transition.to
                        ),
                    }));
                }
            }
            Ok(Vec::new())
        }
        // Voice lines hold only their cues' IDs, but each cue is held to the voice bus, from its source, and
        // each of its sounds to having a mouth curve (M5 C6), from its sidecar.
        ImportSettings::VoiceLines(_) => {
            let lines = audio::read_voice_lines(bytes()?).map_err(audio_error(path))?;
            for line in &lines.lines {
                let Some(planned) = assets.get(line.cue).filter(|planned| planned.is_cue()) else {
                    return Err(CookError::NotALine {
                        path: path.to_owned(),
                        key: line.key.clone(),
                        id: line.cue,
                    });
                };
                let bytes = look_at(&planned.asset.path, assets.files)?;
                let cue = audio::read_cue(&bytes).map_err(audio_error(path))?;
                audio::check_line_cue(&line.key, &cue, Some(line.cue)).map_err(audio_error(path))?;
                for sound in cue.sounds() {
                    let voiced = assets.get(sound).is_some_and(|planned| {
                        matches!(
                            planned.asset.meta.importer,
                            ImportSettings::Sound(SoundSettings { mouth: true })
                        )
                    });
                    if !voiced {
                        return Err(CookError::LineWithoutMouth {
                            path: path.to_owned(),
                            key: line.key.clone(),
                            id: sound,
                        });
                    }
                }
            }
            Ok(Vec::new())
        }
        ImportSettings::Font(settings) => font::dependencies(
            path,
            bytes()?,
            settings,
            font_subset_of(part),
            screens_of(assets),
            assets.files,
        )
        .map_err(font_error(path)),
        ImportSettings::Ui(_) => ui::dependencies(path, bytes()?, assets.files).map_err(ui_error(path)),
        // Chains hold only their fonts' IDs, so their contents aren't inputs.
        ImportSettings::FontChains(_) => {
            let chains = font::read_chains(bytes()?).map_err(font_error(path))?;
            for id in chains.chains.iter().flat_map(|chain| &chain.fonts) {
                if !assets.get(*id).is_some_and(Planned::is_font) {
                    return Err(CookError::NotAFont { path: path.to_owned(), id: *id });
                }
            }
            Ok(Vec::new())
        }
        // A graph holds only its clips' IDs, so their contents aren't inputs.
        ImportSettings::AnimGraph(_) => {
            let graph = anim_graph::read(bytes()?)
                .map_err(|source| CookError::AnimGraph { path: path.to_owned(), source: Box::new(source) })?;
            for clip in graph.clips {
                if !assets.get(clip.id).is_some_and(Planned::is_clip) {
                    return Err(CookError::NotAClip { path: path.to_owned(), name: clip.name, id: clip.id });
                }
            }
            Ok(Vec::new())
        }
        ImportSettings::GltfClips(_) | ImportSettings::Vrma(_) => gltf::external_files(bytes()?)
            .map_err(|source| CookError::Import { path: path.to_owned(), source })?
            .into_iter()
            .map(|file| {
                let full = path.parent().unwrap_or(Path::new("")).join(&file);
                Ok(Dependency::File { hash: file_hash(&full, assets.files)?, path: file })
            })
            .collect(),
        // The importer never opens the files an FBX names, and a BVH names none.
        ImportSettings::FbxClips(_) | ImportSettings::Bvh(_) => Ok(Vec::new()),
    }
}

/// What a mesh's part reads for its merge groups on the cook (M5 L15): its own mesh, its rig, and its
/// groups' atlases and materials read every member's document and maps; a merged material reads its
/// atlases, ramp and matcap as cooked, as a material document does.
fn merge_dependencies(
    path: &Path,
    id: AssetId,
    settings: &MeshSettings,
    part: &Part,
    assets: &Assets<'_>,
) -> Result<Vec<Dependency>, CookError> {
    let reads = matches!(part, Part::Own | Part::Rig | Part::MergedMap { .. } | Part::MergedMaterial { .. });
    if !reads || !merge::merges(settings, assets.cook) {
        return Ok(Vec::new());
    }
    let lookup = |id| assets.source(id);
    let plans = merge::plan(settings, assets.cook, &lookup).map_err(merge_error(path))?;
    let mut dependencies = Vec::new();
    for plan in &plans {
        dependencies.extend(plan.dependencies(&lookup).map_err(merge_error(path))?);
        if *part == Part::Own {
            // Only the mesh embeds this ID. Copies still share identical atlas pixels.
            let material = merge::material_id(id, &plan.name);
            dependencies.push(Dependency::File {
                path: format!("#merged material {material}"),
                hash: blake3::hash(b""),
            });
        }
    }
    if let Part::MergedMaterial { group } = part {
        let (plan, layout) = merge_group(path, plans, group, assets.cook, &lookup)?;
        let document = AnyMaterialDocument::AnimeCharacter(plan.document(id, &layout));
        let merged = material::dependencies(&document, |id| assets.referenced(id)).map_err(|source| {
            merge_error(path)(MergeError::Material { group: plan.name, source: Box::new(source) })
        })?;
        dependencies.extend(merged);
    }
    Ok(dependencies)
}

fn merge_error(path: &Path) -> impl Fn(MergeError) -> CookError + '_ {
    |source| CookError::Merge { path: path.to_owned(), source: Box::new(source) }
}

/// A mesh's merge groups on `cook`, planned and laid out: what its mesh cook merges.
struct MeshMerge {
    plans: Vec<GroupPlan>,
    layouts: Vec<Layout>,
    /// The mesh's ID, whose sub-assets the merged materials are.
    mesh: AssetId,
}

/// The merge `settings` make of the mesh `id` on `cook`, if any.
fn mesh_merge(
    path: &Path,
    id: AssetId,
    settings: &MeshSettings,
    cook: Cook,
    lookup: &merge::Lookup<'_>,
) -> Result<Option<MeshMerge>, CookError> {
    if !merge::merges(settings, cook) {
        return Ok(None);
    }
    let plans = merge::plan(settings, cook, lookup).map_err(merge_error(path))?;
    let layouts = plans
        .iter()
        .map(|plan| plan.layout(cook, lookup))
        .collect::<Result<Vec<_>, _>>()
        .map_err(merge_error(path))?;
    Ok(Some(MeshMerge { plans, layouts, mesh: id }))
}

/// The group `group` of `plans`, laid out for `cook`.
fn merge_group(
    path: &Path,
    plans: Vec<GroupPlan>,
    group: &str,
    cook: Cook,
    lookup: &merge::Lookup<'_>,
) -> Result<(GroupPlan, Layout), CookError> {
    let plan =
        plans.into_iter().find(|plan| plan.name == group).expect("its parts are planned from these groups");
    let layout = plan.layout(cook, lookup).map_err(merge_error(path))?;
    Ok((plan, layout))
}

/// A merge group's atlas of `map` (M5 L15), as cooked bytes: one texture, whole.
fn cook_merged_map(
    path: &Path,
    settings: &MeshSettings,
    group: &str,
    map: merge::AtlasMap,
    cook: Cook,
    assets: &Assets<'_>,
) -> Result<Vec<u8>, CookError> {
    let lookup = |id| assets.source(id);
    let plans = merge::plan(settings, cook, &lookup).map_err(merge_error(path))?;
    let (plan, layout) = merge_group(path, plans, group, cook, &lookup)?;
    let texels = u64::from(layout.size()) * u64::from(layout.size());
    let _held = assets.memory.hold(texels.saturating_mul(texture::COOK_BYTES_PER_TEXEL));
    Ok(plan.cook_atlas(map, &layout, cook, &lookup).map_err(merge_error(path))?.to_ktx2())
}

/// A merge group's material (M5 L15), as cooked bytes: its standing member's document over the atlases,
/// once every member's ramp and matcap are found to be its, with its control map folded in where every
/// member's folds alike (M6 K4).
fn cook_merged_material(
    path: &Path,
    id: AssetId,
    settings: &MeshSettings,
    group: &str,
    cook: Cook,
    assets: &Assets<'_>,
) -> Result<Vec<u8>, CookError> {
    let lookup = |id| assets.source(id);
    let plans = merge::plan(settings, cook, &lookup).map_err(merge_error(path))?;
    let (plan, layout) = merge_group(path, plans, group, cook, &lookup)?;
    plan.check_shared_maps(&lookup).map_err(merge_error(path))?;
    let material_error = |source: MaterialCookError| {
        merge_error(path)(MergeError::Material { group: group.to_owned(), source: Box::new(source) })
    };
    let document =
        AnyMaterialDocument::AnimeCharacter(plan.material(id, &layout, &lookup).map_err(material_error)?);
    document.validate().map_err(|error| material_error(error.into()))?;
    material::cook(&document, |id| assets.referenced(id)).map_err(material_error)
}

/// The clips a move set's document names and their rigs, by their own keys. A document that doesn't
/// read, or a clip that doesn't resolve, keys nothing here: its cook fails by move and track, with
/// everything else wrong with the document.
fn move_set_dependencies(bytes: &[u8], assets: &Assets<'_>) -> Vec<Dependency> {
    let mut dependencies = Vec::new();
    for planned in clips_of_set(bytes, assets) {
        if let Some(cooked) = assets.cooked(planned.id) {
            dependencies.push(Dependency::Asset { id: cooked.id, key: cooked.key });
        }
        if let Some(rig) = assets.rig_of_clip(planned) {
            dependencies.extend(rig.dependencies("move"));
        }
    }
    dependencies
}

/// The clips a move set's document names, as far as it reads and they resolve.
fn clips_of_set<'a>(bytes: &[u8], assets: &Assets<'a>) -> Vec<&'a Planned> {
    let Ok(document) = moves::read(bytes) else { return Vec::new() };
    let clips = document.moves.iter().filter_map(|mv| mv.motion.clip.as_ref());
    clips.filter_map(|clip| assets.clip_of_move(clip).ok()).collect()
}

/// An enemy's moves document, where it is and its bytes ([`Sources::look`]'s, so checked before anything is made from
/// them), once what the enemy names has been held to the
/// kinds of asset it must be: on every cook, as a zone's references are.
fn enemy_moves(path: &Path, bytes: &[u8], assets: &Assets<'_>) -> Result<(PathBuf, Vec<u8>), CookError> {
    let document = enemy::read(bytes)
        .map_err(|source| CookError::Enemy { path: path.to_owned(), source: Box::new(source) })?;
    let reference = |field: &'static str, what, id, good: fn(&Planned) -> bool| {
        if assets.get(id).is_some_and(good) {
            Ok(())
        } else {
            Err(CookError::EnemyReference { path: path.to_owned(), field, what, id })
        }
    };
    reference("moves", "a move set document", document.moves, Planned::is_move_set)?;
    reference("look.mesh", "a mesh", document.look.mesh, Planned::is_mesh)?;
    reference("look.graph", "an animation graph", document.look.graph, Planned::is_anim_graph)?;
    if let Some(held) = &document.look.held {
        reference("look.held.mesh", "a mesh", held.mesh, Planned::is_mesh)?;
        assets.held_joint_stays(path, document.look.mesh, &held.joint)?;
    }
    let source = assets.get(document.moves).expect("just checked").asset.path.clone();
    let moves = look_at(&source, assets.files)?;
    Ok((source, moves))
}

/// Refuses `look.held.joint` when it is one of `dropped`, the joints `cook`'s skeleton cut (M6 C8) drops
/// from the document's `look.mesh` ([`Assets::held_joint_stays`]).
pub(crate) fn held_joint_kept(
    path: &Path,
    joint: &str,
    dropped: &[String],
    cook: Cook,
) -> Result<(), CookError> {
    if dropped.iter().any(|name| name == joint) {
        return Err(CookError::HeldJointCut { path: path.to_owned(), joint: joint.to_owned(), cook });
    }
    Ok(())
}

/// Holds what a playable kind names to the kinds of asset it must be, on every cook, as an enemy's are.
fn playable_references(path: &Path, bytes: &[u8], assets: &Assets<'_>) -> Result<(), CookError> {
    let document = playable::read(bytes)
        .map_err(|source| CookError::Playable { path: path.to_owned(), source: Box::new(source) })?;
    let reference = |field: &str, what, id, good: fn(&Planned) -> bool| {
        if assets.get(id).is_some_and(good) {
            Ok(())
        } else {
            Err(CookError::PlayableReference { path: path.to_owned(), field: field.to_owned(), what, id })
        }
    };
    let look = &document.look;
    reference("moves", "a move set document", document.moves, Planned::is_move_set)?;
    reference("look.mesh", "a mesh", look.mesh, Planned::is_mesh)?;
    reference("look.rig", "a rig generated from a VRM mesh", look.rig, Planned::is_rig)?;
    reference("look.graph", "an animation graph", look.graph, Planned::is_anim_graph)?;
    if let Some(held) = &look.held {
        reference("look.held.mesh", "a mesh", held.mesh, Planned::is_mesh)?;
        assets.held_joint_stays(path, look.mesh, &held.joint)?;
    }
    if let Some(motion) = look.motion {
        reference("look.motion", "a character motion document", motion, Planned::is_motion)?;
    }
    // Each look a variant of its own mesh (M6 C9), by the variant's document: a document that doesn't read is
    // its own cook's to refuse.
    for (index, &id) in document.looks.iter().enumerate() {
        let field = format!("looks[{index}]");
        reference(&field, "a variant document", id, Planned::is_variant)?;
        let source = &assets.get(id).expect("just checked").asset.path;
        let bytes = look_at(source, assets.files)?;
        if let Ok(variant) = variant::read(&bytes)
            && variant.base != look.mesh
        {
            let (base, mesh) = (variant.base, look.mesh);
            return Err(CookError::PlayableLookBase { path: path.to_owned(), field, id, base, mesh });
        }
    }
    Ok(())
}

/// A variant's document and its base as this cook made it (M6 C9), which [`variant::resolve`] takes: the base's
/// slots with what each draws with, its skeleton's joints and the ones the cut dropped, what the materials it gives
/// draw as, what its attachments are, and the cooked assets all that was read from, which key it.
struct VariantInputs {
    document: sapphire_assets::variant::CharacterVariant,
    name: String,
    slots: Vec<(String, Takes)>,
    joints: Vec<String>,
    dropped: Vec<String>,
    merge: Vec<MergeGroup>,
    materials: HashMap<AssetId, Takes>,
    attachments: HashMap<AssetId, Attachment>,
    dependencies: Vec<Dependency>,
}

/// Reads what a variant's cook resolves it against (see [`VariantInputs`]). Its base must be a skinned mesh of
/// the tree; a material that's none of the tree's, or a mesh that isn't one, is left out, for [`variant::resolve`]
/// to refuse by its field.
fn variant_inputs(path: &Path, bytes: &[u8], assets: &Assets<'_>) -> Result<VariantInputs, CookError> {
    let cook = assets.cook;
    let error = |source| CookError::Variant { path: path.to_owned(), cook, source: Box::new(source) };
    let document = variant::read(bytes).map_err(error)?;
    let base = document.base;
    let not_a_base = |why: String| {
        error(variant::invalid("base", format!("{base} {why}: a variant's base is a skinned character mesh")))
    };
    let Some(planned) = assets.get(base).filter(|planned| planned.is_mesh()) else {
        return Err(not_a_base("is no mesh of this content tree".to_owned()));
    };
    let name =
        planned.asset.path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
    let read = |asset: &CookedAsset| {
        read_cooked(asset).map_err(|source| CookError::Read { path: asset.output.clone(), source })
    };
    let unread = |what, asset: &CookedAsset, why: String| {
        error(VariantCookError::Input { what, path: asset.output.clone(), why })
    };
    let key = |asset: &CookedAsset| Dependency::Asset { id: asset.id, key: asset.key };
    let cooked_base = assets.cooked(base).expect("a mesh cooks before the variants");
    let mut dependencies = vec![key(cooked_base)];
    let mesh_bytes = read(cooked_base)?;
    let mesh = Mesh::read(&mesh_bytes).map_err(|why| unread("mesh", cooked_base, why.to_string()))?;
    let Some(skeleton_id) = mesh.skin.as_ref().and_then(|skin| skin.skeleton.as_ref().copied()) else {
        return Err(not_a_base(format!("(`{name}`) has no skin")));
    };
    let skeleton = assets.cooked(skeleton_id).expect("a mesh's skeleton cooks before the variants");
    dependencies.push(key(skeleton));
    let skeleton_bytes = read(skeleton)?;
    let joints = Skeleton::read(&skeleton_bytes)
        .map_err(|why| unread("skeleton", skeleton, why.to_string()))?
        .names
        .iter()
        .map(|name| name.as_str().to_owned())
        .collect();
    // What a material asset of the tree draws as, from its cooked file, which keys the variant.
    let material_takes = |id: AssetId,
                          dependencies: &mut Vec<Dependency>|
     -> Result<Option<Takes>, CookError> {
        let Some(cooked) =
            assets.get(id).filter(|planned| planned.is_material()).and_then(|_| assets.cooked(id))
        else {
            return Ok(None);
        };
        dependencies.push(key(cooked));
        let bytes = read(cooked)?;
        let material = Material::read(&bytes).map_err(|why| unread("material", cooked, why.to_string()))?;
        Ok(Some(Takes::of(material.family, material.flags.to_native())))
    };
    let mut slots = Vec::with_capacity(mesh.materials.len());
    for slot in mesh.materials.iter() {
        let takes = match &slot.material {
            sapphire_assets::mesh::ArchivedSlotMaterial::Embedded(material) => {
                Takes::of(material.family, material.flags.to_native())
            }
            // A merge group's material is the base's sub-asset, not a source of the tree: it's never compared,
            // since a group's slot takes no material (`variant::slots`), and its inputs key the base already.
            sapphire_assets::mesh::ArchivedSlotMaterial::Asset(id) => {
                match material_takes(*id, &mut dependencies)? {
                    Some(takes) => takes,
                    None => Takes::of(sapphire_assets::material::MaterialFamily::AnimeCharacter, 0),
                }
            }
        };
        slots.push((slot.name.as_str().to_owned(), takes));
    }
    let mut materials = HashMap::new();
    for entry in &document.materials {
        if let Some(takes) = material_takes(entry.material, &mut dependencies)? {
            materials.insert(entry.material, takes);
        }
    }
    let mut attachments = HashMap::new();
    for part in &document.attached {
        let Some(planned) = assets.get(part.mesh).filter(|planned| planned.is_mesh()) else { continue };
        let attachment = match planned.skeleton {
            None => Attachment::Static,
            Some(skeleton) => Attachment::Skinned { on_base: skeleton == skeleton_id },
        };
        dependencies.extend(assets.cooked(part.mesh).map(key));
        attachments.insert(part.mesh, attachment);
    }
    let dropped = assets.dropped_joints(base)?;
    let merge = planned.asset.meta.importer.mesh().map(|mesh| mesh.merge.clone()).unwrap_or_default();
    Ok(VariantInputs { document, name, slots, joints, dropped, merge, materials, attachments, dependencies })
}

/// Cooks a variant against its base on this cook ([`variant::resolve`]), and reads what it wrote back through the
/// runtime's check.
fn cook_variant(path: &Path, bytes: &[u8], assets: &Assets<'_>) -> Result<Vec<u8>, CookError> {
    let cook = assets.cook;
    let error = |source| CookError::Variant { path: path.to_owned(), cook, source: Box::new(source) };
    let inputs = variant_inputs(path, bytes, assets)?;
    let base = variant::Base {
        name: &inputs.name,
        slots: &inputs.slots,
        joints: &inputs.joints,
        dropped: &inputs.dropped,
        merge: &inputs.merge,
        cook,
    };
    let resolved = variant::resolve(
        &inputs.document,
        &base,
        |id| inputs.materials.get(&id).copied(),
        |id| inputs.attachments.get(&id).copied(),
    )
    .map_err(error)?;
    let cooked = resolved.to_cooked().map_err(|source| error(source.into()))?;
    Variant::read(&cooked).map_err(|source| error(source.into()))?;
    Ok(cooked.into_vec())
}

/// The table reads the whole texture. The plan already names its contiguous
/// levels above the tail, so a hit needs no texture reads or array assembly.
fn terrain_layer_keys(path: &Path, bytes: &[u8], assets: &Assets<'_>) -> Result<Vec<Dependency>, CookError> {
    let error = |source| CookError::TerrainLayers {
        path: path.to_owned(),
        cook: assets.cook,
        source: Box::new(source),
    };
    let document = terrain::read_layers(bytes).map_err(error)?;
    let mut keys = Vec::new();
    let mut seen = HashSet::new();
    for id in document.layers.iter().flat_map(|layer| [layer.albedo, layer.normal]) {
        if !seen.insert(id) {
            continue;
        }
        let Some(texture) =
            assets.get(id).filter(|planned| planned.is_texture()).and_then(|_| assets.cooked(id))
        else {
            continue; // A missing slot is diagnosed by field when assembling the table.
        };
        keys.push(Dependency::Asset { id, key: texture.key });
        for level in 0..sapphire_assets::texture_level::MAX_LEVELS {
            let level_id = TextureLevel::id(id, level);
            let Some(mip) = assets
                .get(level_id)
                .filter(|planned| planned.part == Part::Level { texture: id, level })
                .and_then(|_| assets.cooked(level_id))
            else {
                break;
            };
            keys.push(Dependency::Asset { id: level_id, key: mip.key });
        }
    }
    if let Some(id) = document.material
        && let Some(material) =
            assets.get(id).filter(|planned| planned.is_material()).and_then(|_| assets.cooked(id))
    {
        keys.push(Dependency::Asset { id, key: material.key });
    }
    Ok(keys)
}

#[cfg(test)]
thread_local! {
    static LAYER_ASSEMBLIES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Cooks a terrain's layer table against its textures as this cook made them, each slot's held to one size, format
/// and level count (M6 W12a), and held whole in the table, its tail's levels and every level above (M6 W13b).
/// Take each distinct albedo's mean from its source before compression (M6 G4d). The texture key already
/// covers that source, so a cache hit needs no decoding or rasterization.
fn cook_terrain_layers(path: &Path, bytes: &[u8], assets: &Assets<'_>) -> Result<Vec<u8>, CookError> {
    #[cfg(test)]
    LAYER_ASSEMBLIES.set(LAYER_ASSEMBLIES.get() + 1);
    let cook = assets.cook;
    let error = |source| CookError::TerrainLayers { path: path.to_owned(), cook, source: Box::new(source) };
    let document = terrain::read_layers(bytes).map_err(error)?;
    let mut shapes = HashMap::new();
    for id in document.layers.iter().flat_map(|layer| [layer.albedo, layer.normal]) {
        if shapes.contains_key(&id) {
            continue;
        }
        let Some(cooked) =
            assets.get(id).filter(|planned| planned.is_texture()).and_then(|_| assets.cooked(id))
        else {
            continue;
        };
        let texture =
            read_cooked(cooked).map_err(|source| CookError::Read { path: cooked.output.clone(), source })?;
        let tail = sapphire_assets::texture::TextureTail::from_ktx2(&texture)
            .map_err(|source| error(LayersCookError::Cooked { id, source }))?;
        // Its levels above the tail, from the largest, then the tail's own.
        let mut whole = Vec::new();
        for level in 0..tail.above {
            let level_id = TextureLevel::id(id, level);
            let unread = |problem: String| error(LayersCookError::Level { id, level, problem });
            let cooked = assets.cooked(level_id).ok_or_else(|| unread("it wasn't cooked".to_owned()))?;
            let bytes = read_cooked(cooked)
                .map_err(|source| CookError::Read { path: cooked.output.clone(), source })?;
            whole.extend_from_slice(&TextureLevel::read(&bytes).map_err(|why| unread(why.to_string()))?.data);
        }
        for level in &tail.texture.levels {
            whole.extend_from_slice(level);
        }
        shapes.insert(id, (tail.whole(), whole));
    }
    // Its material (M6 W13b), held to the terrain family, which cooked in the materials' phase before this one.
    let mut family = None;
    if let Some(id) = document.material
        && let Some(cooked) =
            assets.get(id).filter(|planned| planned.is_material()).and_then(|_| assets.cooked(id))
    {
        let bytes =
            read_cooked(cooked).map_err(|source| CookError::Read { path: cooked.output.clone(), source })?;
        family = Material::read(&bytes).ok().map(|material| material.family);
    }
    let texture = |id| shapes.get(&id).map(|(desc, whole): &(_, Vec<u8>)| (*desc, whole.as_slice()));
    let mut taken = HashMap::new();
    for id in document.layers.iter().map(|layer| layer.albedo) {
        if let std::collections::hash_map::Entry::Vacant(slot) = taken.entry(id) {
            slot.insert(albedo_mean(id, assets, true)?);
        }
    }
    let mean = |id| taken.get(&id).copied().flatten();
    terrain::cook_layers(bytes, texture, mean, |_| family).map_err(error)
}

/// The mean colour of texture `id`'s source, linear RGB (M6 G4d): its image imported or its procedural document
/// rasterized as its texture cooks it, before compression, and averaged; mid-grey unread unless `read`, for a key,
/// which only needs to know there is one. `None` if `id` is neither a texture nor a procedural texture of this tree.
fn albedo_mean(id: AssetId, assets: &Assets<'_>, read: bool) -> Result<Option<[f32; 3]>, CookError> {
    let Some(source) = assets.get(id).filter(|planned| planned.is_texture()).map(|planned| &planned.asset)
    else {
        return Ok(None);
    };
    let path = &source.path;
    match &source.meta.importer {
        ImportSettings::Texture(_) | ImportSettings::ProceduralTexture(_) if !read => Ok(Some([0.5; 3])),
        ImportSettings::Texture(settings) => {
            let bytes = look_at(path, assets.files)?;
            let _held = assets.memory.hold(texture::cook_memory(path, &bytes));
            let image = texture::import(path, &bytes, settings)
                .map_err(|source| CookError::Texture { path: path.clone(), source: Box::new(source) })?;
            Ok(Some(terrain::albedo_mean(&image)))
        }
        ImportSettings::ProceduralTexture(settings) => {
            let bytes = look_at(path, assets.files)?;
            let _held = assets.memory.hold(procedural::cook_memory(&bytes));
            let document = procedural::ProceduralTexture::read(&bytes)
                .map_err(|source| CookError::Procedural { path: path.clone(), source: Box::new(source) })?;
            Ok(Some(terrain::albedo_mean(&document.rasterize(settings.map))))
        }
        _ => Ok(None),
    }
}

/// What a zone's part reads besides its own document, and the check of what it names, on every cook. A reference
/// an entry of one of its layers makes that names nothing it may is refused by the layer (M6 T8b).
fn zone_dependencies(path: &Path, part: &Part, assets: &Assets<'_>) -> Result<Vec<Dependency>, CookError> {
    let plan = &assets.zones[path];
    let in_layer = |field: &str, problem: String| {
        let (named, layer, local) = plan.locate(field)?;
        let source = Box::new(ZoneCookError::invalid(local, problem));
        Some(CookError::ZoneLayer { zone: path.to_owned(), named, layer, source })
    };
    let read = || {
        zone_references(path, part, assets).map_err(|error| match &error {
            CookError::ZoneReference { field, what, id, .. } => {
                in_layer(field, format!("names {id}, which is not {what} of this content tree that cooks"))
                    .unwrap_or(error)
            }
            CookError::NotAMaterial { slot, id, .. } => in_layer(
                slot,
                format!(
                    "binds a material slot to {id}, which is not a material document of this content tree"
                ),
            )
            .unwrap_or(error),
            _ => error,
        })
    };
    match part {
        Part::Shelter(_) => assets.shelter.dependencies(path, read),
        Part::Scatter(cell) => {
            let mut dependencies = assets.scatter.dependencies(path, read)?;
            // Its cell's strokes, as the plan read them (M6 G7): a stroke recooks only the cells it reached.
            if let Some((id, tile, hash)) = plan.stroke_file(*cell) {
                file_hash(tile, assets.files)?;
                dependencies.push(Dependency::File { path: format!("#foliage tile {id}"), hash });
            }
            Ok(dependencies)
        }
        _ => read(),
    }
}

/// [`zone_dependencies`], every refusal by the zone's merged fields.
fn zone_references(path: &Path, part: &Part, assets: &Assets<'_>) -> Result<Vec<Dependency>, CookError> {
    let plan = &assets.zones[path];
    let meshes = match part {
        Part::Cell(place) => Some((plan.materials_in(*place).collect(), plan.prefab_files_in(*place))),
        Part::Shape(shape) => {
            Some((plan.shape_materials(shape).collect(), vec![plan.shape_prefab_file(shape)]))
        }
        Part::Proxy(cell) => Some((plan.proxy_materials(*cell), plan.proxy_prefab_files(*cell))),
        _ => None,
    };
    // A palette reads its materials' documents and their maps' sources; the material, those documents and the
    // palettes as cooked (M6 J7b).
    if let Part::ProxyMap(_) | Part::ProxyMaterial = part {
        let (palette, documents) = proxy_documents(path, assets)?;
        let mut dependencies = Vec::new();
        for (id, document) in palette.iter().zip(&documents) {
            let maps = [document.base_color_map, document.mask_map];
            for id in std::iter::once(*id).chain(maps.into_iter().flatten()) {
                let source = assets.sources.get(&id).ok_or_else(|| {
                    proxy_error(path, plan, format!("{id} isn't a source of this content tree"))
                })?;
                let hash = file_hash(&source.path, assets.files)?;
                dependencies.push(Dependency::File { path: format!("#palette {id}"), hash });
                // How it is read (a map's transfer, say). Budget waivers affect only checks.
                let meta = crate::cache::source_settings_key(source);
                let hash = blake3::hash(meta.as_bytes());
                dependencies.push(Dependency::File { path: format!("#palette meta {id}"), hash });
            }
        }
        dependencies.push(palette_stages([procedural::IMPORTER, image::IMPORTER, texture::COOKER]));
        if *part == Part::ProxyMaterial {
            let document = proxy_material_document(path, assets)?;
            let cooked = material::dependencies(&document, |id| assets.referenced(id))
                .map_err(|source| CookError::Material { path: path.to_owned(), source: Box::new(source) })?;
            dependencies.extend(cooked);
        }
        return Ok(dependencies);
    }
    if let Some((materials, prefabs)) = meshes {
        let materials: Vec<(String, AssetId)> = materials;
        for (field, id) in materials {
            if !assets.get(id).is_some_and(Planned::is_material) {
                return Err(CookError::NotAMaterial { path: path.to_owned(), slot: field, id });
            }
        }
        return prefab_dependencies(prefabs, assets);
    }

    let document = plan.document();
    let reference = |field: String, what, id, good: fn(&Planned) -> bool| {
        if assets.get(id).is_some_and(good) {
            Ok(())
        } else {
            Err(CookError::ZoneReference { path: path.to_owned(), field, what, id })
        }
    };
    // A tile's recipe holds its source's bytes, the zone's range and its layer table's bytes: it reads nothing else.
    if let Part::Terrain(_) = part {
        return Ok(Vec::new());
    }
    // Its cast and graph, to their kinds where this tree has them: the benchmark's district names the shipped
    // content's (`zone`'s "Ambient characters"). It reads nothing else.
    if *part == Part::Ambient {
        let ambient = document.ambient.as_ref().expect("only a zone with `ambient` plans its part");
        for (field, id) in ambient.named() {
            let (what, good): (&'static str, fn(&Planned) -> bool) = match field.as_str() {
                "graph" => ("an animation graph", Planned::is_anim_graph),
                _ => ("a mesh", Planned::is_mesh),
            };
            if assets.get(id).is_some_and(|planned| !good(planned)) {
                let field = format!("ambient.{field}");
                return Err(CookError::ZoneReference { path: path.to_owned(), field, what, id });
            }
        }
        return Ok(Vec::new());
    }
    if let Some(id) = document.colliders {
        reference("colliders".to_owned(), "a collider document", id, |planned| {
            matches!(planned.asset.meta.importer, ImportSettings::Colliders(_))
        })?;
    }
    let cooked_key = |id: AssetId, field: String, what| {
        let cooked = assets.cooked(id);
        let cooked = cooked.ok_or(CookError::ZoneReference { path: path.to_owned(), field, what, id })?;
        Ok::<Dependency, CookError>(Dependency::Asset { id, key: cooked.key })
    };
    // What reads only a part's bytes holds those, not its key, so a part cooked again to the same bytes leaves it
    // alone (M6 G1b): a moved placement recooks every set that keeps off placements, and moves no tree.
    let cooked_bytes = |id: AssetId, field: String, what| {
        let cooked = assets.cooked(id);
        let cooked = cooked.ok_or(CookError::ZoneReference { path: path.to_owned(), field, what, id })?;
        Ok::<Dependency, CookError>(Dependency::File {
            path: format!("#cooked {id}"),
            hash: cooked.output_hash,
        })
    };
    // Its colliders are all it reads, its trunks' if it has any, besides its terrain, which its recipe holds: the
    // rest of the document isn't its business.
    if *part == Part::Navigation {
        if let Some(id) = plan.trunks_id() {
            return Ok(vec![cooked_bytes(
                id,
                "colliders".to_owned(),
                "the zone's colliders with its trunks",
            )?]);
        }
        let colliders =
            document.colliders.map(|id| cooked_key(id, "colliders".to_owned(), "a collider document"));
        return colliders.into_iter().collect();
    }
    // Its colliders and the foliage document, which the plan read (M6 G1a).
    let foliage = plan.foliage_file().map(|(id, file, _)| {
        reference("foliage".to_owned(), "a foliage document", id, |planned| {
            matches!(planned.asset.meta.importer, ImportSettings::Foliage(_))
        })?;
        // What's placed is the document the plan read: a save since then cooks again from the top.
        file_hash(file, assets.files)?;
        // Keyed on the document less its strokes: each set holds its own cell's tile (M6 G7), and naming a new
        // cell's tile recooks that cell alone.
        let unstroked = plan.foliage_unstroked().expect("the plan read a foliage document");
        Ok::<_, CookError>(Dependency::File { path: format!("#foliage {id}"), hash: unstroked })
    });
    let foliage = foliage.transpose()?;
    // What every set reads; its own cell's strokes are [`zone_dependencies`]'.
    if let Part::Scatter(_) = part {
        let id = document.colliders.expect("a document with `foliage` names `colliders`");
        let colliders = cooked_key(id, "colliders".to_owned(), "a collider document")?;
        let mut dependencies: Vec<Dependency> = [colliders].into_iter().chain(foliage).collect();
        // The footprints it keeps off are its prefabs' (M6 G1b).
        if plan.scatter_reads_prefabs() {
            dependencies.extend(prefab_dependencies(plan.prefab_files(), assets)?);
            // And its mesh instances' cooked bounds (M6 G2c), by their meshes' bytes.
            for id in plan.kept_meshes() {
                dependencies.push(cooked_bytes(id, "instances".to_owned(), "a static mesh")?);
            }
        }
        return Ok(dependencies);
    }
    // Its sets' bytes and the foliage document, which says which kinds have an atlas (M6 W16c).
    if *part == Part::FarTrees {
        let mut dependencies = Vec::new();
        for &cell in plan.scatter_cells() {
            dependencies.push(cooked_bytes(plan.scatter_id(cell), "foliage".to_owned(), "a scatter set")?);
        }
        return Ok(dependencies.into_iter().chain(foliage).collect());
    }
    // Its document's colliders, its sets' bytes and the foliage document (M6 G1b).
    if *part == Part::Trunks {
        let id = document.colliders.expect("a document with `foliage` names `colliders`");
        let mut dependencies = vec![cooked_key(id, "colliders".to_owned(), "a collider document")?];
        for &cell in plan.scatter_cells() {
            dependencies.push(cooked_bytes(plan.scatter_id(cell), "foliage".to_owned(), "a scatter set")?);
        }
        return Ok(dependencies.into_iter().chain(foliage).collect());
    }
    // A shelter tile measures what the zone draws (M6 W6), each mesh and material by its key.
    if let Part::Shelter(_) = part {
        let meshes = reflections::placed_meshes(plan).into_iter().map(|placed| placed.mesh);
        return probes::surface_dependencies(meshes, |id| assets.probe_input(id))
            .map_err(|source| CookError::Shelter { path: path.to_owned(), source: Box::new(source) });
    }
    // Its bed is the colliders', if the zone names any (M6 W3a); its recipe holds the rest.
    if let Part::Water(_) = part {
        let colliders =
            document.colliders.map(|id| cooked_key(id, "colliders".to_owned(), "a collider document"));
        return colliders.into_iter().collect();
    }
    // What the probes see and the day they're baked under: their recipe holds the rest.
    if *part == Part::Reflections {
        return reflections::dependencies(plan, path, assets.files, |id| assets.probe_input(id)).map_err(
            |source| CookError::Reflections { path: path.to_owned(), source: Box::new(source.into()) },
        );
    }
    // Only the .szone holds these references. Check them once per cook, including on
    // cache hits, after the parts with their own dependencies have returned.
    debug_assert_eq!(part, &Part::Own);
    if let Some(id) = document.probes {
        reference("probes".to_owned(), "a probe grid", id, Planned::is_probe_grid)?;
    }
    if let Some(id) = document.sky {
        reference("sky".to_owned(), "a sky material", id, Planned::is_material)?;
        let source = &assets.get(id).expect("just checked").asset.path;
        let bytes = look_at(source, assets.files)?;
        zone::check_sky_material(&bytes).map_err(zone_error(path))?;
    }
    for (index, body) in document.water.iter().enumerate() {
        if let Some(id) = body.material {
            reference(format!("water[{index}].material"), "a material", id, Planned::is_material)?;
        }
    }
    for (index, &id) in document.encounters.iter().enumerate() {
        let field = format!("encounters[{index}]");
        reference(field.clone(), "an encounter document", id, |planned| {
            matches!(planned.asset.meta.importer, ImportSettings::Encounter(_))
        })?;
        #[cfg(test)]
        ENCOUNTER_READINGS.set(ENCOUNTER_READINGS.get() + 1);
        check_encounter_in(path, document, &field, id, assets)?;
    }
    // Its sounds' cues (M6 U7): a bed's and an emitter's loop, a scatterer's doesn't. Whether each loops is held,
    // and nothing else of it, so a cue that stops or starts looping cooks the zone again and one tuned otherwise
    // doesn't; one that won't read is its own cook's to refuse.
    let mut dependencies = Vec::new();
    let mut cue_loops = HashMap::new();
    for (field, id, looped) in document.sounds.iter().flat_map(sapphire_zone::ZoneSounds::named_cues) {
        let what = if looped { "a looped cue" } else { "a cue that doesn't loop" };
        // Each distinct cue is parsed once, but every use is checked against its own field.
        let loops = if let Some(&loops) = cue_loops.get(&id) {
            loops
        } else {
            reference(field.clone(), what, id, Planned::is_cue)?;
            let source = &assets.get(id).expect("just checked").asset.path;
            let bytes = look_at(source, assets.files)?;
            #[cfg(test)]
            CUE_READINGS.set(CUE_READINGS.get() + 1);
            let loops = audio::read_cue(&bytes).ok().map(|cue| cue.looped);
            cue_loops.insert(id, loops);
            loops
        };
        if loops.is_some_and(|loops| loops != looped) {
            return Err(CookError::ZoneReference { path: path.to_owned(), field, what, id });
        }
        let held = [match loops {
            Some(true) => 1,
            Some(false) => 0,
            None => 2,
        }];
        dependencies.push(Dependency::File { path: format!("#cue-loops {id}"), hash: blake3::hash(&held) });
    }
    if let Some(id) = plan.navigation_id() {
        dependencies.push(cooked_key(id, "navigation".to_owned(), "a navmesh")?);
    }
    // Which cells have a set, and whether it names its own colliders, is the foliage document's to say: that and
    // its ID are what its key holds of it, not the document's bytes (M6 G1b).
    if let Some(hash) = plan.foliage_recipe() {
        dependencies.push(Dependency::File { path: "#foliage plan".to_owned(), hash });
    }
    // Grapple and prop checks depend on the joined set even in a zone with no navigation.
    let meets_solids = plan.has_anchors() || plan.has_props();
    if meets_solids && let Some(id) = plan.trunks_id() {
        dependencies.push(cooked_bytes(id, "colliders".to_owned(), "the zone's colliders with its trunks")?);
    }
    let reads_colliders =
        (plan.has_rivers() || (meets_solids && plan.trunks_id().is_none())) && document.colliders.is_some();
    if plan.has_claims() || plan.has_surface_rows() || reads_colliders {
        let id = document.colliders.expect("a document that names a collider names `colliders`");
        dependencies.push(cooked_key(id, "colliders".to_owned(), "a collider document")?);
    }
    // A river's reading, on the colliders' triangles, its depths by the water cooker's bed: a change to any of the
    // three rules recooks the `.szone`.
    if plan.has_rivers() {
        let reading = format!(
            "#river reading {} on triangulation {} by water cooker {}",
            zone::river::RIVER_READING.version,
            nav::TRIANGULATION,
            zone::water::WATER_COOKER.version
        );
        dependencies.push(Dependency::File { path: reading, hash: blake3::hash(b"") });
    }
    for (index, instance) in document.instances.iter().enumerate() {
        let field = format!("instances[{index}].mesh");
        reference(field.clone(), "a static mesh", instance.mesh, Planned::is_static_mesh)?;
        dependencies.push(cooked_key(instance.mesh, field, "a static mesh")?);
    }
    for place in plan.places() {
        dependencies.push(cooked_key(plan.part_id(place), zone::part_name(place), "a mesh")?);
    }
    // Its proxies, whose bytes it holds to the cook's meshes pool (M6 J7b).
    for cell in plan.proxy_cells() {
        dependencies.push(cooked_key(plan.proxy_id(cell), zone::proxy_name(cell), "a mesh")?);
    }
    let weather = document.weather_plan.as_ref().map(|plan| plan.states.clone());
    for (field, file) in [("day", &document.day), ("rigs", &document.rigs), ("weather_plan.states", &weather)]
    {
        if let Some(file) = file {
            let full = zone::document_path(path, field, file).map_err(zone_error(path))?;
            let hash = assets.files.hash(&full).and_then(|hash| hash.ok_or(io::ErrorKind::NotFound.into()));
            let hash =
                hash.map_err(|source| zone_error(path)(ZoneCookError::Read { path: full.clone(), source }))?;
            dependencies.push(Dependency::File { path: file.clone(), hash });
        }
    }
    // Its story beats' flags (M6 Y6), each one the content root's registry lists, as a dialogue's are; the
    // registry is in the key of a zone with beats, so a flag added there cooks it again.
    if let Some(weather) = document.weather_plan.as_ref().filter(|plan| !plan.overrides.is_empty()) {
        for (index, beat) in weather.overrides.iter().enumerate() {
            if !assets.flags.flags.has(&beat.flag) {
                let field = format!("weather_plan.overrides[{index}].flag");
                let problem = format!(
                    "names `{}`, which the content root's {} doesn't list",
                    beat.flag,
                    dialogue::REGISTRY
                );
                return Err(zone_error(path)(ZoneCookError::invalid(field, problem)));
            }
        }
        if let Some(bytes) = &assets.flags.bytes {
            dependencies
                .push(Dependency::File { path: dialogue::REGISTRY.to_owned(), hash: blake3::hash(bytes) });
        }
    }
    // Each layer it names (M6 T8b), whose lists it cooks as its own.
    for (named, hash) in plan.layers() {
        dependencies.push(Dependency::File { path: named.to_owned(), hash });
    }
    // Each ambience it and its volumes name (M6 V9), whose terms the `.szone` holds, as the plan read it.
    for (id, file, hash) in plan.ambience_files() {
        file_hash(file, assets.files)?;
        dependencies.push(Dependency::File { path: format!("#ambience {id}"), hash });
    }
    // Each look its atmosphere volumes name (M6 V1), whose text the `.szone` holds.
    for (field, look) in zone::look_fields(document) {
        let full = zone::document_path(path, &field, look).map_err(zone_error(path))?;
        let (_, hash) = assets.files.look(&full).map_err(|source| {
            zone_error(path)(ZoneCookError::invalid(field, format!("{look:?} can't be read: {source}")))
        })?;
        dependencies.push(Dependency::File { path: look.to_owned(), hash });
    }
    // Each kind its props name (M7 D3b), which the `.szone` holds whole, and the mesh the kind draws, which its shape is
    // held to.
    let kinds = zone::props::kinds(path, document, assets.files).map_err(zone_error(path))?;
    for ((field, file), kind) in zone::props::kind_fields(document).into_iter().zip(kinds) {
        let full = zone::document_path(path, &field, file).map_err(zone_error(path))?;
        dependencies.push(Dependency::File { path: file.to_owned(), hash: file_hash(&full, assets.files)? });
        reference(field.clone(), "a static mesh", kind.mesh, Planned::is_static_mesh)?;
        dependencies.push(cooked_key(kind.mesh, field, "a static mesh")?);
    }
    // Its terrain's document, layer table and every tile, which its halves hold (M6 W12a); the table is held to a
    // layer table of the tree's on every cook, since its presentation names it.
    if let Some(terrain) = plan.terrain() {
        reference(
            "terrain.layers".to_owned(),
            "a terrain layer table",
            terrain.layers.id,
            Planned::is_terrain_layers,
        )?;
        for file in [&terrain.document, &terrain.layers].into_iter().chain(terrain.tile_files()) {
            dependencies.push(Dependency::File { path: format!("#terrain {}", file.id), hash: file.hash });
        }
        dependencies.push(tiles_written("terrain", zone::terrain::TERRAIN_COOKER, terrain.cells()));
    }
    if !plan.shelter_cells().is_empty() {
        let cells = shelter_tiles(path, assets)?.iter().copied();
        dependencies.push(tiles_written("shelter", zone::shelter::SHELTER_COOKER, cells));
    }
    // It names its parts by IDs made from its own, so a copy of its document has a `.szone` of its own.
    dependencies.push(zone_marker(plan.id()));
    for exit in &document.exits {
        let (other, _) = exit_target(path, exit, assets)?;
        let hash = blake3::hash(zone::stem(other).as_bytes());
        dependencies.push(Dependency::File { path: format!("#exit {}", exit.name), hash });
    }
    Ok(dependencies)
}

/// What a `.szone`'s key holds of the zone's own ID, `zone`.
fn zone_marker(zone: AssetId) -> Dependency {
    Dependency::File { path: format!("#zone {zone}"), hash: blake3::hash(b"") }
}

/// What a `.szone`'s key holds of the tiles it names and describes: which `cells` have one, and the version of
/// `cooker`, which makes what the `.szone` itself holds of them: the terrain's halves, and the shelter's texel.
fn tiles_written(kind: &str, cooker: Stage, cells: impl Iterator<Item = CellCoord>) -> Dependency {
    let cells: Vec<[i32; 2]> = cells.map(|cell| [cell.x, cell.z]).collect();
    let tiles = format!("{cooker:?} {cells:?}");
    Dependency::File { path: format!("#{kind} tiles"), hash: blake3::hash(tiles.as_bytes()) }
}

/// The image decoder and texture encoder a sheet uses in addition to its own stages.
fn sheet_stages(stages: [Stage; 2]) -> Dependency {
    Dependency::File {
        path: "#sheet stages".to_owned(),
        hash: blake3::hash(format!("{stages:?}").as_bytes()),
    }
}

/// What reads a palette's maps for the means it's made of: the procedural generator, the image decoder, and the
/// texture cooker, whose sampling a mean is taken through. A version bumped in one recooks every palette.
fn palette_stages(stages: [Stage; 3]) -> Dependency {
    let [generator, decoder, cooker] = stages;
    let stages = format!("{generator:?} {decoder:?} {cooker:?}");
    Dependency::File { path: "#palette stages".to_owned(), hash: blake3::hash(stages.as_bytes()) }
}

/// Holds an encounter a zone lists to the zone's own triggers and spawners. The zone's bytes don't hold the
/// encounter's, so a save to one recooks no zone, and this runs every cook, as the zone's other checks do.
fn check_encounter_in(
    path: &Path,
    document: &ZoneDocument,
    field: &str,
    id: AssetId,
    assets: &Assets<'_>,
) -> Result<(), CookError> {
    let source = &assets.get(id).expect("just checked").asset.path;
    let bytes = look_at(source, assets.files)?;
    let encounter = encounter::read(&bytes)
        .map_err(|error| CookError::Encounter { path: source.clone(), source: Box::new(error) })?;
    encounter.check_in_document(document).map_err(|error| {
        let problem = format!("{}: {error}", source.display());
        zone_error(path)(ZoneCookError::invalid(field, problem))
    })
}

/// The zone `exit` of the zone at `path` leads to, its source's path and its plan, once it's held to having the
/// spawner the exit arrives at: from its document, since two zones can lead to each other. Every cook checks
/// it, so a spawner taken out of the other zone fails this one's cook.
///
/// Either zone may have a probe grid since M5 M6: a trip carries the grid of the zone it arrives in, and warms
/// what a grid draws through as the zone comes (M4 Z3e refused such an exit until then).
fn exit_target<'a>(
    path: &Path,
    exit: &sapphire_zone::Exit,
    assets: &Assets<'a>,
) -> Result<(&'a Path, &'a ZonePlan), CookError> {
    let refused = |field: &str, problem: String| {
        zone_error(path)(ZoneCookError::invalid(format!("exits `{}`{field}", exit.name), problem))
    };
    let found = assets.zones.iter().find(|(_, plan)| plan.id() == exit.to);
    let (other, plan) = found.ok_or_else(|| CookError::ZoneReference {
        path: path.to_owned(),
        field: format!("exits `{}`.to", exit.name),
        what: "a zone",
        id: exit.to,
    })?;
    if !plan.document().spawners.iter().any(|spawner| spawner.name == exit.arrive) {
        return Err(refused(".arrive", format!("{} has no spawner `{}`", other.display(), exit.arrive)));
    }
    Ok((other, plan))
}

/// What `prefabs`, a zone's by their IDs, paths and the hashes the plan read, are made of: their documents and the
/// pieces those place. What's drawn is what the plan read: a save since then cooks again from the top.
fn prefab_dependencies(
    prefabs: Vec<(AssetId, &Path, blake3::Hash)>,
    assets: &Assets<'_>,
) -> Result<Vec<Dependency>, CookError> {
    let mut dependencies = Vec::new();
    for (id, prefab, hash) in prefabs {
        dependencies.push(Dependency::File { path: format!("#prefab {id}"), hash });
        let (read, kept) = assets.reads.prefabs.read(prefab, hash, || {
            let bytes = look_at(prefab, assets.files)?;
            let mut looked = vec![prefab.to_owned()];
            let dependencies = assembly_reads(prefab, &bytes, assets, &mut looked)?;
            Ok(PrefabFiles { dependencies, looked })
        })?;
        // Kept from another part's key: each file is looked at again by its stat, as reading it would, so a save
        // since the first reading is still refused here (M6 C11's fix).
        if kept {
            for file in &read.looked {
                file_hash(file, assets.files)?;
            }
        }
        dependencies.extend(read.dependencies.iter().cloned());
    }
    Ok(dependencies)
}

/// What a cook reads that many of its assets share, read for the first that asks and kept for the cook (M6 C11c).
#[derive(Default)]
struct KeyReads<'a> {
    /// What each prefab a zone places reads.
    prefabs: PrefabReads,
    /// What each cooked mesh's slots name.
    meshes: probes::MeshSlots<'a>,
    /// Each foliage document, by its bytes' hash: a forest's impostors and its other parts each key from it, and a
    /// `budget` no-op cook parsed its 220 KiB a part (a fifth of the time keying what reads something cooked).
    foliage: Mutex<HashMap<blake3::Hash, Arc<sapphire_zone::FoliageDocument>>>,
    /// What each output was cached as at the last cook into this folder, which a cook of nothing new asks rather
    /// than each entry's header ([`crate::cache::OutputRecord`]).
    outputs: crate::cache::OutputRecord,
}

impl KeyReads<'_> {
    /// The foliage document whose bytes hash to `hash`, by `read` the first time it's asked for.
    fn foliage_document(
        &self,
        hash: blake3::Hash,
        read: impl FnOnce() -> Result<sapphire_zone::FoliageDocument, CookError>,
    ) -> Result<Arc<sapphire_zone::FoliageDocument>, CookError> {
        if let Some(document) = self.foliage.lock().unwrap_or_else(PoisonError::into_inner).get(&hash) {
            return Ok(Arc::clone(document));
        }
        // Two threads asking at once may both read it: either reading is the same.
        let document = Arc::new(read()?);
        let mut kept = self.foliage.lock().unwrap_or_else(PoisonError::into_inner);
        Ok(Arc::clone(kept.entry(hash).or_insert(document)))
    }
}

/// What each prefab a zone places reads besides its document (its pieces and their buffers, [`assembly_dependencies`]),
/// by its path and the hash the plan read it at, read for the first part that keys it and kept for the cook (M6
/// C11c). A district's cells, its proxies and its scatter sets place the same few prefabs, and each read the
/// document and every piece again: 64 proxies' keys spent 0.18 s of thread time so in a `budget` no-op. Every file
/// is the version the cook first met ([`Sources`]) whoever asks, so one reading stands for every part, and each
/// part looks at the files again by their stats, which parses nothing, so a save since the first reading is refused
/// as before. A refusal isn't kept: it ends the cook.
#[derive(Default)]
struct PrefabReads(Mutex<HashMap<(PathBuf, blake3::Hash), Arc<PrefabRead>>>);

/// One prefab's entry in [`PrefabReads`]: a thread reading it holds it, and another asking waits for its answer.
type PrefabRead = Mutex<Option<Arc<PrefabFiles>>>;

/// What a prefab reads besides its document, and every file read to learn it: the document, its pieces and their
/// buffers.
struct PrefabFiles {
    dependencies: Vec<Dependency>,
    looked: Vec<PathBuf>,
}

/// How often [`PrefabReads`] has read each prefab, by its path: a test's tree is its own, and its keys run on the
/// cook's workers.
#[cfg(test)]
static PREFAB_READINGS: Mutex<Option<HashMap<PathBuf, usize>>> = Mutex::new(None);

impl PrefabReads {
    /// What the prefab at `path`, as the plan read it to `hash`, reads, by `read` the first time, and whether it
    /// was kept from an earlier time.
    fn read(
        &self,
        path: &Path,
        hash: blake3::Hash,
        read: impl FnOnce() -> Result<PrefabFiles, CookError>,
    ) -> Result<(Arc<PrefabFiles>, bool), CookError> {
        let entry = {
            let mut entries = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            Arc::clone(entries.entry((path.to_owned(), hash)).or_default())
        };
        let mut kept = entry.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(kept) = &*kept {
            return Ok((Arc::clone(kept), true));
        }
        #[cfg(test)]
        {
            let mut readings = PREFAB_READINGS.lock().unwrap_or_else(PoisonError::into_inner);
            *readings.get_or_insert_with(HashMap::new).entry(path.to_owned()).or_default() += 1;
        }
        let read = Arc::new(read()?);
        *kept = Some(Arc::clone(&read));
        Ok((read, false))
    }
}

/// The pieces an assembly at `path` places: files it reads, by the path it names them with.
fn assembly_dependencies(
    path: &Path,
    bytes: &[u8],
    assets: &Assets<'_>,
) -> Result<Vec<Dependency>, CookError> {
    assembly_reads(path, bytes, assets, &mut Vec::new())
}

/// [`assembly_dependencies`], each file it reads added to `looked`.
fn assembly_reads(
    path: &Path,
    bytes: &[u8],
    assets: &Assets<'_>,
    looked: &mut Vec<PathBuf>,
) -> Result<Vec<Dependency>, CookError> {
    let files = assets.files;
    let fail = |source| CookError::Assembly { path: path.to_owned(), source: Box::new(source) };
    let assembly = assembly::read(bytes).map_err(fail)?;
    let mut dependencies = Vec::new();
    for file in assembly.files().map_err(fail)? {
        let full = character_maps::resolve_input(path, &file)
            .map_err(|_| fail(AssemblyError::PiecePath(file.clone())))?;
        let (piece, hash) =
            files.look(&full).map_err(|source| CookError::Read { path: full.clone(), source })?;
        // A piece's external buffers are read with it.
        let dir = Path::new(&file).parent().unwrap_or(Path::new(""));
        for buffer in
            gltf::external_files(&piece).map_err(|source| CookError::Import { path: full.clone(), source })?
        {
            let buffer_path = full.parent().unwrap_or(Path::new("")).join(&buffer);
            let name = dir.join(&buffer).to_string_lossy().replace('\\', "/");
            let hash = file_hash(&buffer_path, files)?;
            dependencies.push(Dependency::File { path: name, hash });
            looked.push(buffer_path);
        }
        dependencies.push(Dependency::File { path: file, hash });
        looked.push(full);
    }
    Ok(dependencies)
}

/// The `.ftl` sources of the locale document at `path`.
fn fluent_of<'a>(path: &Path, assets: &Assets<'a>) -> &'a [FluentFile] {
    assets.fluent.get(loc::locale_of_document(path)).map_or(&[], Vec::as_slice)
}

/// The detail an assembly's shapes are built in for `cook`: the mobile cook's lighter.
fn assembly_detail(cook: Cook) -> assembly::Detail {
    match cook {
        Cook::Desktop => assembly::Detail::Full,
        Cook::Mobile => assembly::Detail::Light,
    }
}

/// Imports, bakes, optimizes and packs one mesh source read from `path` with `importer` (glTF,
/// FBX, VRM or an assembly), for `cook`.
///
/// With a `shared` skeleton the mesh is built on its own joints, and its palette then follows the
/// same joints in `shared`'s order, after its skin folds the joints the owner's cut dropped (M6 C8),
/// the names beside it.
#[expect(clippy::too_many_arguments, reason = "a source, what it's held to, and the cook's reads")]
fn import_mesh(
    path: &Path,
    bytes: &[u8],
    importer: &ImportSettings,
    cook: Cook,
    shared: Option<&SharedSkin>,
    skeleton_id: Option<AssetId>,
    merge: Option<&MeshMerge>,
    files: &Sources,
) -> Result<Mesh, CookError> {
    let mut mesh = imported_mesh(path, bytes, importer, cook, files)?;
    let remap = shared.map(|shared| shared.apply(path, &mut mesh)).transpose()?;
    let shared = shared.map(|shared| &shared.skeleton);
    let settings = importer.mesh().expect("only mesh importers import a mesh");
    // Packing would quantize a NaN to a corner of the bounds. glTF's importer says which primitive;
    // this holds for the others.
    validate_mesh_inputs(path, &mesh)?;
    // An authored chain's identity is LOD0's, its first vertices and triangles (M6 C14).
    let authored_geometry = (!matches!(importer, ImportSettings::Assembly(_))).then(|| {
        let lod0 = (mesh.lods.len() > 1).then(|| authored_levels::lod0(&mesh));
        let lod0 = lod0.as_ref().unwrap_or(&mesh);
        lod0.authored_geometry(settings.position_format, skeleton_id, shared, remap.as_deref())
    });
    bake::outline_normals(&mut mesh, &settings.outline);
    if let Some(foliage) = &settings.foliage {
        let foliage_error = |source| CookError::Foliage { path: path.to_owned(), source };
        if !foliage.levels.is_empty() && !settings.lods.levels().is_empty() {
            return Err(foliage_error(FoliageError::TwoChains));
        }
        bake::foliage::bake(&mut mesh, foliage, settings.outline.weld_tolerance()).map_err(foliage_error)?;
    }
    optimize::optimize(&mut mesh, &settings.lods, settings.outline.weld_tolerance(), cook);
    // After the LOD chain, so geometry, levels and vertex order are what they'd be unmerged (M5 L15).
    let merged;
    let bindings = match merge {
        Some(merge) => {
            merged =
                merge::merge_mesh(&mut mesh, &merge.plans, &merge.layouts, &settings.materials, merge.mesh)
                    .map_err(merge_error(path))?;
            &merged
        }
        None => &settings.materials,
    };
    let mut packed = mesh
        .pack(settings.position_format, bindings)
        .map_err(|source| CookError::MaterialSlot { path: path.to_owned(), source })?;
    packed.authored_geometry = authored_geometry;
    if let Some(skin) = &mut packed.skin {
        skin.skeleton = skeleton_id;
    }
    if let (Some(remap), Some(shared), Some(skin)) = (remap, shared, &mut packed.skin) {
        skin.joint_count = shared.parents.len() as u32;
        for bind in &mut skin.binds {
            bind.joint = remap[usize::from(bind.joint)];
        }
    }
    Ok(packed)
}

/// Rejects values quantization would otherwise hide, for imported meshes and merged zone cells.
pub(crate) fn validate_mesh_inputs(path: &Path, mesh: &ImportedMesh) -> Result<(), CookError> {
    if let Some(vertex) = mesh.vertices.iter().position(|v| !v.position.iter().all(|c| c.is_finite())) {
        return Err(CookError::Invalid {
            path: path.to_owned(),
            source: MeshError::NonFinitePosition { vertex },
        });
    }
    if let Some(vertex) = mesh.vertices.iter().position(|v| !v.uv.iter().all(|c| c.is_finite())) {
        return Err(CookError::NonFiniteUv { path: path.to_owned(), vertex });
    }
    let bounds = sapphire_assets::mesh::UvBounds::enclosing(mesh.vertices.iter().map(|v| v.uv));
    if !bounds.is_valid() {
        return Err(CookError::Invalid { path: path.to_owned(), source: MeshError::InvalidUvBounds });
    }
    Ok(())
}

/// The mesh a mesh importer reads from `bytes`, before anything derived from it. A glTF that cooks
/// clips counts every node its animations move as a joint.
pub(crate) fn imported_mesh(
    path: &Path,
    bytes: &[u8],
    importer: &ImportSettings,
    cook: Cook,
    files: &Sources,
) -> Result<ImportedMesh, CookError> {
    if importer.mesh().is_some_and(|settings| settings.lods.is_authored()) {
        return authored_mesh(path, bytes, importer, files);
    }
    match importer {
        ImportSettings::Gltf(settings) if settings.clips.is_some() => {
            let (_, _, scene) =
                gltf::clips::import_scene(bytes, gltf::Beside::of(path, files)).map_err(|source| {
                    CookError::Clip { path: path.to_owned(), source: Box::new(source.into()) }
                })?;
            Ok(scene.mesh)
        }
        ImportSettings::Gltf(_) => gltf::import_slice(bytes, gltf::Beside::of(path, files))
            .map_err(|source| CookError::Import { path: path.to_owned(), source }),
        ImportSettings::Fbx(settings) if settings.clips.is_some() => fbx::clips::import_mesh(bytes)
            .map_err(|source| CookError::Fbx { path: path.to_owned(), source: Box::new(source) }),
        ImportSettings::Fbx(_) => fbx::import_slice(bytes)
            .map_err(|source| CookError::Fbx { path: path.to_owned(), source: Box::new(source) }),
        ImportSettings::Vrm(settings) => {
            let vrm::VrmImport { mut mesh, mut rig, .. } =
                vrm::import(bytes, settings.version).map_err(vrm_error(path))?;
            // A sidecar's cap cuts the skeleton (M6 C8): the mesh's and the skeleton's parts both read it
            // here, and the rig's part cuts its own import alike.
            if let Some(skin) = &mut mesh.skin {
                let mut joints = std::mem::take(&mut skin.joints);
                skeleton::cut(&mut joints, Some(skin), &mut rig, settings.joints, cook)
                    .map_err(skeleton_error(path))?;
                skin.joints = joints;
            }
            Ok(mesh)
        }
        ImportSettings::Assembly(_) => assembly::import(path, bytes, assembly_detail(cook), files)
            .map_err(|source| CookError::Assembly { path: path.to_owned(), source: Box::new(source) }),
        ImportSettings::Texture(_)
        | ImportSettings::CharacterMap(..)
        | ImportSettings::Material(_)
        | ImportSettings::ProbeGrid(_)
        | ImportSettings::KeyPose(_)
        | ImportSettings::Colliders(_)
        | ImportSettings::Encounter(_)
        | ImportSettings::Enemy(_)
        | ImportSettings::Playable(_)
        | ImportSettings::Motion(_)
        | ImportSettings::Sound(_)
        | ImportSettings::Cue(_)
        | ImportSettings::Score(_)
        | ImportSettings::VoiceLines(_)
        | ImportSettings::Mix(_)
        | ImportSettings::Effects(_)
        | ImportSettings::EffectSheet(_)
        | ImportSettings::Foliage(_)
        | ImportSettings::Variant(_)
        | ImportSettings::Terrain(_)
        | ImportSettings::TerrainTile(_)
        | ImportSettings::Ambience(_)
        | ImportSettings::FoliageTile(_)
        | ImportSettings::TerrainLayers(_)
        | ImportSettings::Font(_)
        | ImportSettings::FontChains(_)
        | ImportSettings::MoveSet(_)
        | ImportSettings::AnimGraph(_)
        | ImportSettings::Fluent(_)
        | ImportSettings::Script(_)
        | ImportSettings::Locale(_)
        | ImportSettings::Ui(_)
        | ImportSettings::GltfClips(_)
        | ImportSettings::FbxClips(_)
        | ImportSettings::Vrma(_)
        | ImportSettings::Zone(_)
        | ImportSettings::Timeline(_)
        | ImportSettings::Dialogue(_)
        | ImportSettings::ProceduralTexture(_)
        | ImportSettings::Bvh(_) => Err(CookError::UnsupportedSource { path: path.to_owned() }),
    }
}

/// [`imported_mesh`] for a source whose sidecar asks for authored levels (M6 C14, [`authored_levels`]): LOD0 and
/// each level imported alone, held to LOD0 and joined, the levels after LOD0 in [`ImportedMesh::lods`].
fn authored_mesh(
    path: &Path,
    bytes: &[u8],
    importer: &ImportSettings,
    files: &Sources,
) -> Result<ImportedMesh, CookError> {
    let unsupported = |why| CookError::AuthoredLevelsUnsupported { path: path.to_owned(), why };
    let gltf_error = |source| CookError::Import { path: path.to_owned(), source };
    let fbx_error = |source| CookError::Fbx { path: path.to_owned(), source: Box::new(source) };
    let import = |level| match importer {
        ImportSettings::Gltf(_) => {
            gltf::import_level(bytes, gltf::Beside::of(path, files), level).map_err(gltf_error)
        }
        _ => fbx::import_level(bytes, level).map_err(fbx_error),
    };
    let found = match importer {
        ImportSettings::Gltf(settings) | ImportSettings::Fbx(settings) if settings.foliage.is_some() => {
            return Err(unsupported(
                "a tree's levels are its foliage bake's, so take `authored` out of `lods`",
            ));
        }
        ImportSettings::Gltf(settings) | ImportSettings::Fbx(settings) if settings.clips.is_some() => {
            return Err(unsupported(
                "its clips would address LOD0's morph targets alone, so put the animations in their own file, on \
                 this mesh's skeleton",
            ));
        }
        ImportSettings::Gltf(_) => gltf::mesh_levels(bytes).map_err(gltf_error)?,
        ImportSettings::Fbx(_) => fbx::mesh_levels(bytes).map_err(fbx_error)?,
        _ => {
            return Err(unsupported(
                "this source's importer reads no levels, so take `authored` out of `lods`",
            ));
        }
    };
    let levels_error = |source| CookError::AuthoredLevels { path: path.to_owned(), source: Box::new(source) };
    let count = authored_levels::level_count(&found).map_err(levels_error)?;
    // Each level validated before the join measures it: a NaN would walk the deviation's whole grid.
    let import = |level| import(level).and_then(|mesh| validate_mesh_inputs(path, &mesh).map(|()| mesh));
    let lod0 = import(0)?;
    let levels = (1..=count).map(import).collect::<Result<Vec<_>, _>>()?;
    authored_levels::join(lod0, levels).map_err(levels_error)
}

/// `mesh` as cooked bytes, read back through the runtime's checks ([`Mesh::read`]) so a cook
/// never writes a mesh the runtime would refuse.
fn cooked_bytes(path: &Path, mesh: &Mesh) -> Result<sapphire_serialize::cooked::AlignedVec, CookError> {
    let invalid = |source| CookError::Invalid { path: path.to_owned(), source };
    let bytes = mesh.to_cooked().map_err(|error| invalid(MeshError::Cooked(error)))?;
    Mesh::read(&bytes).map_err(invalid)?;
    Ok(bytes)
}

/// Imports, bakes, optimizes, packs and validates one mesh source.
pub fn cook_mesh(source: &Path, settings: &MeshSettings, cook: Cook) -> Result<Mesh, CookError> {
    cook_mesh_with_bytes(source, settings, cook).map(|(mesh, _)| mesh)
}

/// Cooks one mesh source to `output` (a `.smesh` file), creating parent directories. It
/// reads and writes no sidecar and uses no cache.
pub fn cook_mesh_file(
    source: &Path,
    output: &Path,
    settings: &MeshSettings,
    cook: Cook,
) -> Result<(), CookError> {
    let (_, bytes) = cook_mesh_with_bytes(source, settings, cook)?;
    write_atomically(output, &bytes)
}

/// [`cook_mesh`], with the checked cooked bytes.
fn cook_mesh_with_bytes(
    source: &Path,
    settings: &MeshSettings,
    cook: Cook,
) -> Result<(Mesh, sapphire_serialize::cooked::AlignedVec), CookError> {
    // The importer by extension, with `settings` for the mesh; a VRM's version isn't checked.
    let importer = match ImportSettings::for_source(source) {
        Some(ImportSettings::Gltf(_)) => ImportSettings::Gltf(settings.clone()),
        Some(ImportSettings::Fbx(_)) => ImportSettings::Fbx(settings.clone()),
        Some(ImportSettings::Vrm(_)) => ImportSettings::Vrm(VrmSettings {
            mesh: settings.clone(),
            version: None,
            joints: JointCap::NONE,
            expressions: Vec::new(),
        }),
        Some(ImportSettings::Assembly(_)) => ImportSettings::Assembly(settings.clone()),
        _ => return Err(CookError::UnsupportedSource { path: source.to_owned() }),
    };
    cook_mesh_as(source, &importer, cook)
}

/// [`cook_mesh`] by a whole importer's settings, a VRM's joint cap (M6 C8) included.
pub(crate) fn cook_mesh_as(
    source: &Path,
    importer: &ImportSettings,
    cook: Cook,
) -> Result<(Mesh, sapphire_serialize::cooked::AlignedVec), CookError> {
    let settings = importer.mesh().ok_or_else(|| CookError::UnsupportedSource { path: source.to_owned() })?;
    if merge::merges(settings, cook) {
        return Err(merge_error(source)(MergeError::NeedsTree));
    }
    let files = Sources::default();
    let bytes = read_source(source, &files)?;
    let mesh = guarded(source, || import_mesh(source, &bytes, importer, cook, None, None, None, &files))?;
    let cooked = cooked_bytes(source, &mesh)?;
    Ok((mesh, cooked))
}

/// Cooks the mesh source at `source` as a cook of the content tree at `source_root` would, its merge
/// groups (M5 L15) included, without cooking anything else: for measuring a character's slots and draws.
/// It resolves shared skeletons from the tree, writes no sidecar and uses no cache.
pub fn cook_mesh_in(source_root: &Path, source: &Path, cook: Cook) -> Result<Mesh, CookError> {
    let files = Sources::default();
    let resolved = resolve_tree(source_root, &files)?;
    let sources: HashMap<AssetId, &SourceAsset> =
        resolved.assets.iter().map(|asset| (asset.meta.id, asset)).collect();
    let unsupported = || CookError::UnsupportedSource { path: source.to_owned() };
    let asset = resolved.assets.iter().find(|asset| asset.path == source).ok_or_else(unsupported)?;
    cook_mesh_of(asset, &HeldSource::of(&sources, &files), cook, &files)
}

/// [`cook_mesh_in`] of a source already resolved, its tree's other sources found by `lookup`: what
/// `sapphire_pipeline check` measures each character by ([`crate::check`]).
pub(crate) fn cook_mesh_of(
    asset: &SourceAsset,
    lookup: &merge::Lookup<'_>,
    cook: Cook,
    files: &Sources,
) -> Result<Mesh, CookError> {
    let source = &asset.path;
    let settings =
        asset.meta.importer.mesh().ok_or_else(|| CookError::UnsupportedSource { path: source.clone() })?;
    let merge = mesh_merge(source, asset.meta.id, settings, cook, lookup)?;
    let bytes = read_source(source, files)?;
    guarded(source, || {
        let shared = source_skin(asset, lookup, cook)?;
        let skeleton = asset.meta.importer.shared_rig().map(|id| meta::sub_asset_id(id, SKELETON));
        import_mesh(
            source,
            &bytes,
            &asset.meta.importer,
            cook,
            shared.as_ref(),
            skeleton,
            merge.as_ref(),
            files,
        )
    })
}

/// The sources under `source_root` as a locked cook resolves them: every sidecar read, and the images a
/// map document reads left out.
pub(crate) fn resolve_tree(source_root: &Path, files: &Sources) -> Result<meta::Resolved, CookError> {
    resolve_sources(source_root, true, files)
}

/// [`resolve_tree`], writing a sidecar for a source without one unless `locked`.
fn resolve_sources(source_root: &Path, locked: bool, files: &Sources) -> Result<meta::Resolved, CookError> {
    let mut tree = SourceTree::scan(source_root)?;
    let inputs = map_inputs(source_root, &tree, files)?;
    tree.sources.retain(|path| !inputs.contains(path));
    Ok(meta::resolve(&tree, locked)?)
}

/// The blake3 hash of the file a key reads at `path`, by its stat through `files` where that stands.
fn file_hash(path: &Path, files: &Sources) -> Result<blake3::Hash, CookError> {
    let read_error = |source| CookError::Read { path: path.to_owned(), source };
    files.hash(path).map_err(read_error)?.ok_or_else(|| read_error(io::ErrorKind::NotFound.into()))
}

/// Whether the key-pose document `source` names morph weights, which only its key needs: its last answer
/// kept in the cache by its bytes' hash, so a cook of nothing new parses no document (M6 C11; parsing the
/// 105 key-pose clips was most of a warm cook, M6 C12).
fn key_pose_names_morphs(path: &Path, source: &SourceBytes, assets: &Assets<'_>) -> Result<bool, CookError> {
    let key = CacheKey::parsed(&source.hash, KEY_POSE_MORPHS);
    if let Some(cache) = assets.cache
        && let Some(answer) = cache.get(&key)?
        && let [answer @ (0 | 1)] = answer[..]
    {
        return Ok(answer == 1);
    }
    let document = keypose::read(source.checked_bytes(assets.files)?)
        .map_err(|error| CookError::Clip { path: path.to_owned(), source: Box::new(error.into()) })?;
    let names = document.names_morphs();
    if let Some(cache) = assets.cache {
        cache.put(&key, &[u8::from(names)])?;
    }
    Ok(names)
}

/// How [`key_pose_names_morphs`] reads a document: [`keypose::IMPORTER`]'s parse, kept by its answer. A change
/// to what `KeyPoseClip::names_morphs` answers bumps [`keypose::IMPORTER`], which this borrows its version from.
const KEY_POSE_MORPHS: Stage = Stage { name: "keypose names morphs", version: keypose::IMPORTER.version };

/// Removes files under `out_root` with one of `extensions`, or temporary ones, that `keep`
/// doesn't keep, then any directories that leaves empty. Returns the removed files. The cook
/// prunes its cooked files and the packer its packs.
pub(crate) fn prune(
    out_root: &Path,
    keep: &dyn Fn(&Path) -> bool,
    extensions: &[&str],
) -> Result<Vec<PathBuf>, CookError> {
    let mut removed = Vec::new();
    if out_root.is_dir() {
        prune_dir(out_root, keep, extensions, &mut removed)?;
    }
    Ok(removed)
}

/// [`prune`] for one directory; returns whether it is now empty.
fn prune_dir(
    dir: &Path,
    keep: &dyn Fn(&Path) -> bool,
    extensions: &[&str],
    removed: &mut Vec<PathBuf>,
) -> Result<bool, CookError> {
    let read_error = |source| CookError::Read { path: dir.to_owned(), source };
    let mut entries =
        fs::read_dir(dir).map_err(read_error)?.collect::<Result<Vec<_>, _>>().map_err(read_error)?;
    entries.sort_by_key(fs::DirEntry::path);
    let mut empty = true;
    for entry in entries {
        let path = entry.path();
        let is_dir =
            entry.file_type().map_err(|source| CookError::Read { path: path.clone(), source })?.is_dir();
        let remove_error = |source| CookError::Write { path: path.clone(), source };
        if is_dir {
            if prune_dir(&path, keep, extensions, removed)? {
                fs::remove_dir(&path).map_err(remove_error)?;
            } else {
                empty = false;
            }
        } else if has_extension(&path, extensions) && !keep(&path) {
            fs::remove_file(&path).map_err(remove_error)?;
            removed.push(path);
        } else {
            empty = false;
        }
    }
    Ok(empty)
}

/// Whether `path` is a temporary file or has one of `extensions`.
fn has_extension(path: &Path, extensions: &[&str]) -> bool {
    let extension = path.extension().and_then(|extension| extension.to_str());
    extension.is_some_and(|extension| extension == TEMP_EXTENSION || extensions.contains(&extension))
}

/// Writes via a temporary sibling and a rename, so a watcher (hot reload, M1) never sees
/// a half-written file.
pub(crate) fn write_atomically(path: &Path, bytes: &[u8]) -> Result<(), CookError> {
    let write_error = |source| CookError::Write { path: path.to_owned(), source };
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(write_error)?;
    }
    meta::replace_file(path, bytes).map_err(write_error)
}

#[cfg(test)]
mod tests {
    use glam::Vec3;
    use sapphire_assets::material::{
        AnimeCharacterMaterial, CharacterSurface, DiffuseMode, DistanceStylization, EnvironmentMaterial,
        HairShading, RampDiffuse, TextureBinding,
    };
    use sapphire_assets::mesh::{PositionFormat, SlotMaterial};
    use sapphire_assets::texture::{Component, Swizzle};
    use sapphire_bytecode::compile::{SHIPPING_LEVEL, compile_unchecked};
    use serde_json::json;

    use super::*;
    use crate::audit;
    use crate::bake::OutlineSettings;
    use crate::cache::STAT_FILE;
    use crate::gltf_writer::{Geometry, GltfWriter, InfluenceSet, MorphGeometry};
    use crate::material::MaterialSettings;
    use crate::meta::{AssetMeta, sidecar_path};
    use crate::optimize::LodSettings;
    use crate::samples;
    use crate::script::ScriptSettings;
    use crate::test_util::{TempDir, read_aligned};
    use crate::texture::{
        ColorSettings, MaskChannels, MaskSettings, MaxSize, RampSettings, TextureClass, TextureSettings,
    };

    #[test]
    fn mesh_cooks_reject_non_finite_uvs_before_quantization() {
        for invalid in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let mut writer = GltfWriter::default();
            let triangle = Geometry {
                positions: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
                normals: vec![[0.0, 0.0, 1.0]; 3],
                uvs: vec![[0.0, 0.0], [invalid, 0.5], [1.0, 1.0]],
                indices: vec![0, 1, 2],
                ..Geometry::default()
            };
            let mesh = writer.add_mesh("invalid UV", &[(&triangle, None)]);
            let node = writer.add_node(json!({ "mesh": mesh }));
            writer.add_root(node);
            let error = import_mesh(
                Path::new("bad.glb"),
                &writer.to_glb(),
                &ImportSettings::Gltf(MeshSettings::default()),
                Cook::Desktop,
                None,
                None,
                None,
                &Sources::default(),
            )
            .unwrap_err();
            assert!(matches!(error, CookError::NonFiniteUv { vertex: 1, .. }), "{error}");
        }
    }

    #[test]
    fn mesh_cooks_reject_finite_uvs_with_an_overflowing_extent() {
        let mut mesh = imported_mesh(
            Path::new("sample.glb"),
            &samples::mannequin_glb(),
            &ImportSettings::Gltf(MeshSettings::default()),
            Cook::Desktop,
            &Sources::default(),
        )
        .unwrap();
        mesh.vertices[0].uv = [-f32::MAX, 0.0];
        mesh.vertices[1].uv = [f32::MAX, 1.0];
        assert!(matches!(
            validate_mesh_inputs(Path::new("sample.glb"), &mesh),
            Err(CookError::Invalid { source: MeshError::InvalidUvBounds, .. })
        ));
    }

    #[test]
    fn imported_clip_planning_uses_unambiguous_ids_and_full_target_names() {
        let source = AssetId::from_bytes([1; 16]);
        let first = AssetId::from_bytes([2; 16]);
        let mut second = [2; 16];
        second[15] = 3;
        let second = AssetId::from_bytes(second);
        let name = format!("walk@{first}");
        let names = ["walk".to_owned(), name.clone()];
        let settings = ClipSettings {
            retarget: vec![
                retarget::RetargetSettings {
                    target: first,
                    names: vec!["walk".to_owned()],
                    scale: None,
                    ground: true,
                    adjust: Default::default(),
                    gain: Default::default(),
                    follow: Vec::new(),
                },
                retarget::RetargetSettings {
                    target: second,
                    names: vec!["walk".to_owned()],
                    scale: None,
                    ground: true,
                    adjust: Default::default(),
                    gain: Default::default(),
                    follow: Vec::new(),
                },
            ],
            ..ClipSettings::default()
        };
        let parts = clip_parts(source, &settings, true, &names, &[], Recipe::gltf_clip()).unwrap();
        let ids: HashSet<_> = parts.iter().map(|part| part.id).collect();
        assert_eq!(ids.len(), 4);
        assert!(ids.contains(&sapphire_assets::graph::imported_clip_id(source, &name, None)));
        assert!(ids.contains(&sapphire_assets::graph::imported_clip_id(source, "walk", Some(first))));
        let files: HashSet<_> = parts
            .iter()
            .map(|part| match &part.part {
                Part::Clip { file, .. } => file.as_str(),
                _ => unreachable!(),
            })
            .collect();
        assert_eq!(files.len(), 4, "equal eight-digit prefixes must not collide");
    }

    /// A source tree, an output directory and a cache, all in one scratch directory.
    struct Scratch {
        dir: TempDir,
    }

    impl Scratch {
        fn new(name: &str) -> Self {
            Self { dir: TempDir::new(name) }
        }

        fn source(&self) -> PathBuf {
            self.dir.path().join("content")
        }

        /// The desktop cook's output.
        fn out(&self) -> PathBuf {
            self.out_for(Cook::Desktop)
        }

        fn out_for(&self, cook: Cook) -> PathBuf {
            self.dir.path().join("out").join(cook.name())
        }

        /// Writes the mannequin to `relative` under the source root.
        fn add_mannequin(&self, relative: &str) -> PathBuf {
            let path = self.source().join(relative);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, samples::mannequin_glb()).unwrap();
            path
        }

        fn cook_with(&self, cook: Cook, cache: bool) -> CookReport {
            let cache_dir = self.dir.path().join("cache");
            let options = CookOptions {
                cook,
                cache: cache.then_some(cache_dir.as_path()),
                locked: false,
                editor: false,
            };
            cook_dir(&self.source(), &self.out_for(cook), &options).unwrap()
        }

        fn cook(&self) -> CookReport {
            self.cook_with(Cook::Desktop, true)
        }
    }

    fn statuses(report: &CookReport) -> Vec<CookStatus> {
        report.assets.iter().map(|asset| asset.status).collect()
    }

    fn set_weld_tolerance(source: &Path, meters: f32) {
        let sidecar = sidecar_path(source);
        let mut meta = meta::read(&sidecar).unwrap();
        meta.importer = ImportSettings::Gltf(MeshSettings {
            outline: OutlineSettings::with_weld_tolerance(meters).unwrap(),
            ..MeshSettings::default()
        });
        fs::write(&sidecar, sapphire_serialize::to_ron::<AssetMeta>(&meta).unwrap()).unwrap();
    }

    /// The cooked mesh at `path`.
    fn read_mesh(path: &Path) -> Mesh {
        Mesh::from_cooked(&read_aligned(path)).unwrap()
    }

    #[test]
    fn a_files_hash_is_of_its_bytes_as_they_stand() {
        let dir = TempDir::new("cook_file_hash");
        let path = dir.path().join("source");
        // Each look is another cook's, since one cook holds the file to its first.
        let file_hash = |path: &Path| file_hash(path, &Sources::default());
        let error = file_hash(&path).unwrap_err();
        assert!(matches!(&error, CookError::Read { path: at, .. } if *at == path), "no file: {error:?}");
        // Past a read's buffer, so more than one read goes into the hash.
        let bytes: Vec<u8> = (0..300_000u32).map(|i| (i % 251) as u8).collect();
        fs::write(&path, &bytes).unwrap();
        assert_eq!(file_hash(&path).unwrap(), blake3::hash(&bytes));
        fs::write(&path, &bytes[..1000]).unwrap();
        assert_eq!(file_hash(&path).unwrap(), blake3::hash(&bytes[..1000]), "cut short");
        fs::write(&path, b"").unwrap();
        assert_eq!(file_hash(&path).unwrap(), blake3::hash(b""), "empty");
        let error = file_hash(dir.path()).unwrap_err();
        assert!(matches!(&error, CookError::Read { path: at, .. } if at == dir.path()), "{error:?}");
    }

    #[test]
    fn a_sources_parts_read_it_once() {
        let dir = TempDir::new("cook_last_source");
        let (a, b) = (dir.path().join("a"), dir.path().join("b"));
        fs::write(&a, b"first").unwrap();
        fs::write(&b, b"other").unwrap();
        let (last, files) = (LastSource::default(), Sources::default());
        let read = last.read(&a, &files).unwrap();
        assert_eq!(read.hash, blake3::hash(b"first"));
        assert_eq!(files.stats().hashing().sources.files, 1);
        // One version of it serves all its parts: its bytes are read once, and only when asked for.
        assert_eq!(read.bytes(&files).unwrap(), b"first");
        assert!(Rc::ptr_eq(&read, &last.read(&a, &files).unwrap()));
        assert_eq!(read.bytes(&files).unwrap(), b"first");
        // A save before its bytes are read is a save between its key and its cook.
        let unread = last.read(&b, &files).unwrap();
        fs::write(&b, b"saved since").unwrap();
        assert!(unread.bytes(&files).is_err());
        let error = unchanged(&files).expect_err("it changed");
        assert!(matches!(&error, CookError::SourceChanged { path } if *path == b), "{error:?}");
        // The next cook reads it as it stands.
        let (last, files) = (LastSource::default(), Sources::default());
        assert_eq!(last.read(&b, &files).unwrap().bytes(&files).unwrap(), b"saved since");
        fs::remove_file(&a).unwrap();
        let error = last.read(&a, &files).err().expect("the file is gone");
        assert!(matches!(&error, CookError::Read { path, .. } if *path == a), "{error:?}");
    }

    /// The assets of `scratch`'s tree cooked on `workers` threads: what each reports, and its file.
    fn cooked_on(scratch: &Scratch, workers: usize, cache: bool) -> Vec<(AssetId, CookStatus, Vec<u8>)> {
        let cache_dir = scratch.dir.path().join(format!("cache{workers}"));
        let options = CookOptions {
            cook: Cook::Desktop,
            cache: cache.then_some(cache_dir.as_path()),
            locked: false,
            editor: false,
        };
        let out = scratch.dir.path().join(format!("out{workers}"));
        let report = cook_dir_on(&scratch.source(), &out, &options, workers).unwrap();
        let read = |asset: &CookedAsset| fs::read(&asset.output).unwrap();
        report.assets.iter().map(|asset| (asset.id, asset.status, read(asset))).collect()
    }

    #[test]
    fn a_cook_is_the_same_on_any_number_of_threads() {
        let scratch = Scratch::new("cook_threads");
        for mesh in ["a.glb", "b/b.glb", "c.glb", "d.glb"] {
            scratch.add_mannequin(mesh);
        }
        for (index, name) in ["e.png", "f.png", "g.png", "h.png", "i.png", "j.png"].iter().enumerate() {
            let shade = (index as u8) / 2;
            let image = ::image::RgbaImage::from_pixel(32, 32, ::image::Rgba([shade, 20, 30, 255]));
            image.save(scratch.source().join(name)).unwrap();
        }
        let one = cooked_on(&scratch, 1, true);
        let statuses: Vec<_> = one.iter().map(|asset| asset.1).collect();
        assert!(statuses.contains(&CookStatus::Cached), "a repeated source is served by one cook");
        let files = |cook: &[(AssetId, CookStatus, Vec<u8>)]| -> Vec<(AssetId, Vec<u8>)> {
            cook.iter().map(|(id, _, bytes)| (*id, bytes.clone())).collect()
        };
        for _ in 0..4 {
            assert_eq!(cooked_on(&scratch, 4, true), one, "what each asset reports too");
            fs::remove_dir_all(scratch.dir.path().join("out4")).unwrap();
            fs::remove_dir_all(scratch.dir.path().join("cache4")).unwrap();
            assert_eq!(files(&cooked_on(&scratch, 4, false)), files(&one), "with no cache");
            fs::remove_dir_all(scratch.dir.path().join("out4")).unwrap();
        }
    }

    #[test]
    fn a_cook_fails_on_the_first_failure_in_plan_order_on_any_number_of_threads() {
        let scratch = Scratch::new("cook_first_failure");
        fs::create_dir_all(scratch.source()).unwrap();
        let good = ::image::RgbaImage::from_pixel(64, 64, ::image::Rgba([1, 2, 3, 255]));
        for name in ["a.png", "b.png", "d.png", "f.png", "g.png"] {
            good.save(scratch.source().join(name)).unwrap();
        }
        // A broken file fails at once, so a later one is often found first.
        for name in ["c.png", "e.png", "h.png"] {
            fs::write(scratch.source().join(name), b"not an image").unwrap();
        }
        for workers in [1, 2, 4, 8] {
            for _ in 0..8 {
                let options = CookOptions { cook: Cook::Desktop, cache: None, locked: false, editor: false };
                let error = cook_dir_on(&scratch.source(), &scratch.out(), &options, workers).unwrap_err();
                let CookError::Texture { path, .. } = &error else { panic!("{error:?}") };
                assert_eq!(path.file_name().unwrap(), "c.png", "{workers} workers");
            }
        }
    }

    #[test]
    fn cooks_share_their_memory_and_a_large_one_runs_alone() {
        let memory = CookMemory::new(100);
        let free = || *memory.free.lock().unwrap();
        let some = memory.hold(60);
        assert_eq!(free(), 40);
        let more = memory.hold(40);
        assert_eq!(free(), 0);
        drop(more);

        let started = std::sync::atomic::AtomicBool::new(false);
        let waiting = memory.observe_wait();
        thread::scope(|scope| {
            scope.spawn(|| {
                // Past the limit: it waits for all of it.
                let large = memory.hold(1000);
                started.store(true, Ordering::SeqCst);
                drop(large);
            });
            let observed = waiting.recv_timeout(std::time::Duration::from_secs(1));
            let premature = started.load(Ordering::SeqCst);
            drop(some);
            observed.expect("worker reached the budget wait");
            assert!(!premature, "it waits for what's held");
        });
        assert!(started.load(Ordering::SeqCst));
        assert_eq!(free(), 100, "all of it comes back");

        let panicking = panic::catch_unwind(AssertUnwindSafe(|| {
            let _held = memory.hold(100);
            panic!("a cook's panic");
        }));
        assert!(panicking.is_err());
        assert_eq!(free(), 100, "a panicking cook's too");
    }

    #[test]
    fn a_source_saved_between_its_key_and_its_cook_fails_rather_than_poisons_the_cache() {
        let dir = TempDir::new("cook_source_changed");
        let path = dir.path().join("source");
        fs::write(&path, b"keyed").unwrap();
        let files = Sources::default();
        let source = LastSource::default().read(&path, &files).unwrap();
        assert_eq!(source.hash, blake3::hash(b"keyed"));
        let read = LastSource::default().read(&path, &files).unwrap();
        assert_eq!(read.bytes(&files).unwrap(), b"keyed");
        fs::write(&path, b"saved since").unwrap();
        assert!(source.bytes(&files).is_err(), "read since the save");
        assert!(LastSource::default().read(&path, &files).is_err(), "and keyed since");
        let error = unchanged(&files).expect_err("it changed");
        assert!(matches!(&error, CookError::SourceChanged { path: at } if *at == path), "{error:?}");
    }

    /// A map at the size limit holds what a texture of that size does, not what a small one holds.
    #[test]
    fn a_maps_cook_says_what_it_holds_from_its_inputs() {
        let scratch = Scratch::new("cook_map_memory");
        fs::create_dir_all(scratch.source()).unwrap();
        let map = scratch.source().join("body.ilm.ron");
        let bytes = ilm_document("bias.png");
        let settings = MapKind::Ilm.default_settings();
        let memory = || map_memory(&map, bytes.as_bytes(), &settings, &Sources::default());
        assert_eq!(memory(), MAP_MEMORY, "an input that doesn't read is the cook's to report");
        let input = scratch.source().join("bias.png");
        ::image::GrayImage::new(8, 8).save(&input).unwrap();
        assert_eq!(memory(), MAP_MEMORY, "a small map is taken to hold that much anyway");
        ::image::GrayImage::new(8192, 8192).save(&input).unwrap();
        let large = texture::cook_memory(&input, &fs::read(&input).unwrap());
        assert!(large > MAP_MEMORY);
        assert_eq!(memory(), large);
        let constants = br#"(type: "sapphire::pipeline::IlmMap", version: 1, data: (size: Some((4, 4))))"#;
        assert_eq!(map_memory(&map, constants, &settings, &Sources::default()), MAP_MEMORY);
    }

    /// A mesh's cook counts all it reads, and what doesn't read counts for nothing rather than failing.
    #[test]
    fn a_meshs_cook_says_what_it_holds_from_all_it_reads() {
        let scratch = Scratch::new("cook_mesh_memory");
        let (source, pieces) = (scratch.source(), scratch.source().join("pieces"));
        fs::create_dir_all(&pieces).unwrap();
        let gltf_settings = ImportSettings::Gltf(MeshSettings::default());
        // Each of these is another cook's look.
        let mesh_memory = |path: &Path, bytes: &[u8], settings: &ImportSettings| {
            mesh_memory(path, bytes, settings, &Sources::default())
        };
        let holds = |bytes: usize| bytes as u64 * MESH_MEMORY_PER_SOURCE_BYTE;

        let glb = samples::mannequin_glb();
        let memory = mesh_memory(&source.join("a.glb"), &glb, &gltf_settings);
        assert_eq!(memory, holds(glb.len()), "a GLB holds all it reads in itself");
        let fbx = ImportSettings::Fbx(MeshSettings::default());
        assert_eq!(mesh_memory(&source.join("a.fbx"), b"Kaydara", &fbx), holds(7));
        let path = source.join("broken.glb");
        assert_eq!(mesh_memory(&path, b"not glTF", &gltf_settings), holds(8), "the cook reports the rest");

        // A glTF's external buffer, counted once it's there.
        let mut writer = GltfWriter::default();
        let triangle = Geometry {
            positions: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            indices: vec![0, 1, 2],
            ..Geometry::default()
        };
        let mesh = writer.add_mesh("Triangle", &[(&triangle, None)]);
        let node = writer.add_node(json!({ "mesh": mesh }));
        writer.add_root(node);
        let gltf = serde_json::to_vec(&writer.document(Some("wall.bin"))).unwrap();
        let path = pieces.join("wall.glb");
        assert_eq!(mesh_memory(&path, &gltf, &gltf_settings), holds(gltf.len()), "no buffer yet");
        fs::write(pieces.join("wall.bin"), writer.bin()).unwrap();
        let with_buffer = gltf.len() + writer.bin().len();
        assert_eq!(mesh_memory(&path, &gltf, &gltf_settings), holds(with_buffer));

        // An assembly's pieces, with their buffers, once each however often they're placed.
        let assembly = br#"(
            type: "sapphire::pipeline::Assembly",
            version: 1,
            data: (
                kits: { "kit": "pieces" },
                palette: (columns: 2, rows: 1, gradient_columns: [1]),
                slots: [(name: "Plaster")],
                surfaces: [],
                place: [(piece: "kit/wall"), (piece: "kit/wall", turn: 90.0)],
            ),
        )"#;
        let (path, settings) =
            (source.join("town.assembly.ron"), ImportSettings::Assembly(MeshSettings::default()));
        assert_eq!(mesh_memory(&path, assembly, &settings), holds(assembly.len()), "no piece yet");
        fs::write(pieces.join("wall.glb"), &gltf).unwrap();
        assert_eq!(mesh_memory(&path, assembly, &settings), holds(assembly.len() + with_buffer));
        assert_eq!(mesh_memory(&path, b"not a document", &settings), holds(14));
    }

    /// Every part of a mesh's source that imports it waits for what it holds, so that all of them
    /// count against what the assets cooking at once may hold.
    #[test]
    fn a_meshs_cook_waits_for_the_memory_it_holds() {
        let scratch = Scratch::new("cook_mesh_waits");
        let mannequin = scratch.add_mannequin("mannequin.glb");
        let character = scratch.source().join("character.vrm");
        fs::write(&character, vrm::samples::vrm1().to_glb()).unwrap();
        let cases = [
            (&mannequin, ImportSettings::Gltf(MeshSettings::default()), Part::Own),
            (&character, ImportSettings::for_new_sidecar(&character).unwrap(), Part::Own),
            (&character, ImportSettings::for_new_sidecar(&character).unwrap(), Part::Skeleton),
            (&character, ImportSettings::for_new_sidecar(&character).unwrap(), Part::Rig),
        ];
        for (path, importer, part) in cases {
            let meta = AssetMeta::new(AssetId::from_bytes([7; 16]), importer);
            let recipe = Recipe::for_settings(&meta.importer);
            let plan = [Planned {
                id: meta.id,
                asset: SourceAsset { path: path.clone(), meta },
                part: part.clone(),
                skeleton: None,
                recipe,
                output: scratch.out().join("asset"),
            }];
            let (by_id, sources, memory) = (HashMap::new(), HashMap::new(), CookMemory::new(COOK_MEMORY));
            let zones = HashMap::new();
            let tree = PlannedTree {
                plan: &plan,
                by_id: &by_id,
                sources: &sources,
                zones: &zones,
                cache: None,
                files: &Sources::default(),
                cook: Cook::Desktop,
                memory: &memory,
                fluent: &FluentFiles::new(),
                flags: &Registry::default(),
                screens: &OnceLock::new(),
                clocks: &AssetClocks::new(plan.len()),
                reads: &KeyReads::default(),
            };
            let remembered = Remembered::default();
            let keyed = tree.key(0, &tree.assets(&[], &remembered)).unwrap();
            let held = memory.hold(COOK_MEMORY);
            let finished = std::sync::atomic::AtomicBool::new(false);
            let waiting = memory.observe_wait();
            thread::scope(|scope| {
                let cook = scope.spawn(|| {
                    let remembered = Remembered::default();
                    let result = tree.finish(0, keyed, &tree.assets(&[], &remembered));
                    finished.store(true, Ordering::SeqCst);
                    result
                });
                let observed = waiting.recv_timeout(std::time::Duration::from_secs(1));
                let premature = finished.load(Ordering::SeqCst);
                drop(held);
                observed.expect("cook reached the budget wait");
                assert!(!premature, "{part:?} of {path:?} waits for what's held");
                assert_eq!(cook.join().unwrap().unwrap().status, CookStatus::Cooked);
            });
            assert_eq!(*memory.free.lock().unwrap(), COOK_MEMORY, "and gives it back");
        }
    }

    /// Keys the source at `path`, runs `save`, and finishes it, as a worker reaches an asset long after
    /// its key: the result, and what the cache then holds under that key. A zone is planned first, as a cook
    /// plans it.
    fn finish_after(
        scratch: &Scratch,
        path: &Path,
        importer: ImportSettings,
        save: impl FnOnce(),
    ) -> (Result<CookedAsset, CookError>, Option<Vec<u8>>) {
        let cache = Cache::new(scratch.dir.path().join("cache"));
        let meta = AssetMeta::new(AssetId::from_bytes([7; 16]), importer);
        let recipe = Recipe::for_settings(&meta.importer);
        let output = scratch.out().join("asset").with_extension(recipe.extension);
        let plan = [Planned {
            id: meta.id,
            asset: SourceAsset { path: path.to_owned(), meta },
            part: Part::Own,
            skeleton: None,
            recipe,
            output,
        }];
        let (by_id, sources, memory) = (HashMap::new(), HashMap::new(), CookMemory::new(COOK_MEMORY));
        let (mut zones, files) = (HashMap::new(), Sources::new(cache.stats()));
        if let ImportSettings::Zone(_) = &plan[0].asset.meta.importer {
            let (bytes, hash) = files.read(path).unwrap();
            let whole = zone::read_whole_as(path, &bytes, hash, &scratch.source(), None, &files).unwrap();
            let zone = ZonePlan::new(plan[0].id, whole, &HashMap::new(), &HashMap::new(), &files).unwrap();
            zones.insert(path.to_owned(), zone);
        }
        let tree = PlannedTree {
            plan: &plan,
            by_id: &by_id,
            sources: &sources,
            zones: &zones,
            cache: Some(&cache),
            files: &files,
            cook: Cook::Desktop,
            memory: &memory,
            fluent: &FluentFiles::new(),
            flags: &Registry::default(),
            screens: &OnceLock::new(),
            clocks: &AssetClocks::new(plan.len()),
            reads: &KeyReads::default(),
        };
        let remembered = Remembered::default();
        let keyed = tree.key(0, &tree.assets(&[], &remembered)).unwrap();
        let key = keyed.key;
        save();
        let remembered = Remembered::default();
        let result = tree.finish(0, keyed, &tree.assets(&[], &remembered));
        // As the cook ends: a change is named whatever the asset made of it.
        let result = unchanged(&files).and(result);
        (result, cache.get(&key).unwrap())
    }

    #[test]
    fn a_file_saved_between_a_key_and_its_cook_fails_rather_than_poisons_the_cache() {
        let scratch = Scratch::new("cook_input_changed");
        fs::create_dir_all(scratch.source()).unwrap();
        let shade = |value| ::image::RgbaImage::from_pixel(8, 8, ::image::Rgba([value, value, value, 255]));
        // A map's input.
        let input = scratch.source().join("bias.png");
        shade(10).save(&input).unwrap();
        let map = scratch.source().join("body.ilm.ron");
        fs::write(&map, ilm_document("bias.png")).unwrap();
        let settings = ImportSettings::CharacterMap(MapKind::Ilm.default_settings(), MaxSize::NONE);
        let (result, cached) =
            finish_after(&scratch, &map, settings.clone(), || shade(200).save(&input).unwrap());
        let error = result.unwrap_err();
        assert!(matches!(&error, CookError::SourceChanged { path } if *path == input), "{error:?}");
        assert!(error.to_string().contains("changed during the cook; cook again"), "{error}");
        assert_eq!(cached, None, "nothing is stored under the key the other version made");
        assert!(!scratch.out().join("asset.ktx2").exists(), "and nothing is written");
        // With nothing saved it cooks, and its input as it stands now.
        let (result, cached) = finish_after(&scratch, &map, settings, || {});
        assert_eq!(result.unwrap().status, CookStatus::Cooked);
        assert!(cached.is_some());

        // A glTF's external buffer.
        let mut writer = GltfWriter::default();
        let triangle = Geometry {
            positions: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            indices: vec![0, 1, 2],
            ..Geometry::default()
        };
        let mesh = writer.add_mesh("Triangle", &[(&triangle, None)]);
        let node = writer.add_node(json!({ "mesh": mesh }));
        writer.add_root(node);
        let gltf = scratch.source().join("triangle.gltf");
        fs::write(&gltf, serde_json::to_vec(&writer.document(Some("triangle.bin"))).unwrap()).unwrap();
        let buffer = scratch.source().join("triangle.bin");
        fs::write(&buffer, writer.bin()).unwrap();
        let mut moved = writer.bin().to_vec();
        moved[..4].copy_from_slice(&0.5f32.to_le_bytes());
        let settings = ImportSettings::Gltf(MeshSettings::default());
        let (result, cached) =
            finish_after(&scratch, &gltf, settings, || fs::write(&buffer, &moved).unwrap());
        let error = result.unwrap_err();
        assert!(matches!(&error, CookError::SourceChanged { path } if *path == buffer), "{error:?}");
        assert_eq!(cached, None);

        // A file gone by then is the error that says so.
        let settings = ImportSettings::CharacterMap(MapKind::Ilm.default_settings(), MaxSize::NONE);
        let other = scratch.source().join("other.ilm.ron");
        let gone = scratch.source().join("gone.png");
        shade(30).save(&gone).unwrap();
        fs::write(&other, ilm_document("gone.png")).unwrap();
        let (result, cached) = finish_after(&scratch, &other, settings, || fs::remove_file(&gone).unwrap());
        assert!(result.is_err());
        assert_eq!(cached, None);
    }

    /// The look rule judges a document it reads again after its key (M6 W23) through the cook's record of its
    /// sources (M6 Z3): a material saved or gone in between, and a zone's day half-written or gone, fail the cook
    /// naming the file, as any source read again does, where each warns with nothing saved; the next cook holds
    /// the file as it then stands.
    #[test]
    fn a_document_saved_before_the_look_rule_reads_it_fails_the_cook_naming_it() {
        let scratch = Scratch::new("look_rule_saved");
        fs::create_dir_all(scratch.source()).unwrap();
        let drab = |desaturation| {
            let distance = DistanceStylization { start: 30.0, end: 400.0, desaturation };
            sapphire_serialize::to_ron(&EnvironmentMaterial { distance, ..Default::default() }).unwrap()
        };
        let ground = scratch.source().join("ground.material.ron");
        let day = scratch.source().join("day.ron");
        let grey = include_str!("../../../content/lookdev/lookdev_day.ron")
            .replace("shadow_tint: (0.3, 0.42, 0.78)", "shadow_tint: (0.5, 0.5, 0.5)");
        let zone = scratch.source().join("town.zone.ron");
        let text = r#"(type: "sapphire::zone::ZoneDocument", version: 1, data: (grid: (cell_size: 16.0), day: Some("day.ron")))"#;
        fs::write(&zone, text).unwrap();
        let finish = |source: &Path, importer: &ImportSettings, save: &dyn Fn()| {
            fs::write(&ground, drab(0.4)).unwrap();
            fs::write(&day, &grey).unwrap();
            finish_after(&scratch, source, importer.clone(), save).0
        };
        let hold = |source: &Path, importer: ImportSettings, read: &Path, saves: [&dyn Fn(); 2]| {
            let name = source.display();
            let warned = |result: Result<CookedAsset, CookError>| {
                let asset = result.unwrap_or_else(|error| panic!("{name}: {error:?}"));
                (asset.status, asset.warning.is_some())
            };
            assert_eq!(warned(finish(source, &importer, &|| {})), (CookStatus::Cooked, true), "{name}");
            assert_eq!(warned(finish(source, &importer, &|| {})), (CookStatus::UpToDate, true), "{name}");
            for save in saves {
                let error = finish(source, &importer, save).map(|_| ()).unwrap_err();
                assert!(
                    matches!(&error, CookError::SourceChanged { path } if path == read),
                    "{name}: {error:?}"
                );
                assert_eq!(warned(finish(source, &importer, &|| {})), (CookStatus::UpToDate, true), "{name}");
            }
        };
        let material = ImportSettings::Material(MaterialSettings::default());
        let saved = || fs::write(&ground, drab(0.5)).unwrap();
        hold(&ground, material, &ground, [&saved, &|| fs::remove_file(&ground).unwrap()]);
        let zoned = ImportSettings::Zone(zone::ZoneSettings::default());
        let half = || fs::write(&day, &grey[..grey.len() / 2]).unwrap();
        hold(&zone, zoned, &day, [&half, &|| fs::remove_file(&day).unwrap()]);
    }

    #[test]
    fn a_panic_cooking_a_source_is_an_error_naming_it() {
        let path = Path::new("content/bad.glb");
        let error = guarded::<()>(path, || panic!("a crate's assert")).unwrap_err();
        assert!(
            matches!(&error, CookError::Panicked { path: at, message } if at == path && message == "a crate's assert"),
            "{error:?}"
        );
        assert_eq!(error.to_string(), "cooking content/bad.glb panicked: a crate's assert");
        assert_eq!(guarded(path, || Ok(5)).unwrap(), 5);
        let refused = guarded::<()>(path, || Err(CookError::UnsupportedSource { path: path.to_owned() }));
        assert!(matches!(refused, Err(CookError::UnsupportedSource { .. })));
    }

    #[test]
    fn parses_cook_names() {
        for cook in Cook::ALL {
            assert_eq!(cook.name().parse(), Ok(cook));
            assert_eq!(cook.to_string(), cook.name());
        }
        assert_eq!("console".parse::<Cook>(), Err(UnknownCook("console".into())));
    }

    #[test]
    fn cooks_a_tree_into_mirrored_paths() {
        let scratch = Scratch::new("cook_tree");
        let source = scratch.add_mannequin("characters/mannequin/mannequin.glb");
        scratch.add_mannequin(".hidden/mannequin.glb");
        fs::write(scratch.source().join("notes.txt"), "not an asset").unwrap();

        for cook in Cook::ALL {
            let report = scratch.cook_with(cook, false);
            let expected = scratch.out_for(cook).join("characters/mannequin/mannequin.smesh");
            let [asset] = &report.assets[..] else { panic!("one asset") };
            assert_eq!(
                (&asset.source, &asset.output, asset.status),
                (&source, &expected, CookStatus::Cooked)
            );
            assert_eq!(asset.id, meta::read(&sidecar_path(&source)).unwrap().id);

            let mesh = read_mesh(&expected);
            // Outline normals are baked: at a pedestal corner they differ from the split
            // shading normals.
            let corner = (0..mesh.streams.len())
                .filter_map(|index| mesh.streams.vertex(index))
                .find(|v| Vec3::from(v.position).abs_diff_eq(Vec3::new(0.55, 0.0, 0.55), 1e-4))
                .expect("pedestal bottom corner");
            assert_ne!(corner.outline_normal, corner.normal);
            assert!(
                Vec3::from(corner.outline_normal).abs_diff_eq(Vec3::new(1.0, -1.0, 1.0).normalize(), 1e-4)
            );
        }
        assert!(!scratch.out().join(".hidden").exists());
        assert!(!scratch.source().join(".hidden/mannequin.glb.meta").exists());
    }

    #[test]
    fn the_first_cook_creates_sidecars_and_later_ones_keep_them() {
        let scratch = Scratch::new("cook_sidecars");
        let source = scratch.add_mannequin("mannequin.glb");
        let first = scratch.cook();
        assert_eq!(first.created_sidecars, [sidecar_path(&source)]);
        let sidecar = fs::read_to_string(sidecar_path(&source)).unwrap();

        let second = scratch.cook();
        assert!(second.created_sidecars.is_empty());
        assert_eq!(fs::read_to_string(sidecar_path(&source)).unwrap(), sidecar);
        assert_eq!(second.assets[0].id, first.assets[0].id);

        let locked = CookOptions { cook: Cook::Desktop, cache: None, locked: true, editor: false };
        let unsidecarred = scratch.add_mannequin("new.glb");
        let error = cook_dir(&scratch.source(), &scratch.out(), &locked).unwrap_err();
        assert!(matches!(error, CookError::Meta(MetaError::Missing { .. })), "{error:?}");
        assert!(!sidecar_path(&unsidecarred).exists());
    }

    #[test]
    fn unchanged_assets_come_from_the_cache_without_rewriting_outputs() {
        let scratch = Scratch::new("cook_cache_hits");
        scratch.add_mannequin("mannequin.glb");
        let output = scratch.out().join("mannequin.smesh");
        assert_eq!(statuses(&scratch.cook()), [CookStatus::Cooked]);
        let written = fs::metadata(&output).unwrap().modified().unwrap();
        let cooked = fs::read(&output).unwrap();

        // Touching or rewriting a source with the same bytes changes nothing.
        let source = scratch.source().join("mannequin.glb");
        fs::write(&source, samples::mannequin_glb()).unwrap();
        let report = scratch.cook();
        assert_eq!(statuses(&report), [CookStatus::UpToDate]);
        assert_eq!(fs::metadata(&output).unwrap().modified().unwrap(), written, "not rewritten");

        // Deleted or edited outputs come back from the cache.
        fs::remove_file(&output).unwrap();
        assert_eq!(statuses(&scratch.cook()), [CookStatus::Cached]);
        assert_eq!(fs::read(&output).unwrap(), cooked);
        fs::write(&output, b"edited by hand").unwrap();
        assert_eq!(statuses(&scratch.cook()), [CookStatus::Cached]);
        assert_eq!(fs::read(&output).unwrap(), cooked);

        // The other cook has keys of its own.
        assert_eq!(statuses(&scratch.cook_with(Cook::Mobile, true)), [CookStatus::Cooked]);
        assert_eq!(statuses(&scratch.cook_with(Cook::Mobile, true)), [CookStatus::UpToDate]);

        // Without a cache every asset cooks, but unchanged outputs still aren't rewritten.
        let written = fs::metadata(&output).unwrap().modified().unwrap();
        assert_eq!(statuses(&scratch.cook_with(Cook::Desktop, false)), [CookStatus::Cooked]);
        assert_eq!(fs::metadata(&output).unwrap().modified().unwrap(), written, "not rewritten");
    }

    #[test]
    fn only_assets_whose_inputs_changed_are_cooked() {
        let scratch = Scratch::new("cook_changes");
        let a = scratch.add_mannequin("a.glb");
        scratch.add_mannequin("b/b.glb");
        // Same bytes and settings: one cook serves both.
        assert_eq!(statuses(&scratch.cook()), [CookStatus::Cooked, CookStatus::Cached]);

        set_weld_tolerance(&a, 0.05);
        let report = scratch.cook();
        assert_eq!(statuses(&report), [CookStatus::Cooked, CookStatus::UpToDate]);
        let [a_report, b_report] = &report.assets[..] else { panic!("two assets") };
        assert_ne!(a_report.key, b_report.key);
        assert_ne!(fs::read(&a_report.output).unwrap(), fs::read(&b_report.output).unwrap());

        // Files no asset reads don't matter.
        fs::write(scratch.source().join("notes.txt"), "edited").unwrap();
        assert_eq!(statuses(&scratch.cook()), [CookStatus::UpToDate, CookStatus::UpToDate]);
    }

    #[test]
    fn moved_sources_keep_their_id_and_cached_output() {
        let scratch = Scratch::new("cook_moves");
        let source = scratch.add_mannequin("old/mannequin.glb");
        let first = scratch.cook();
        let moved = scratch.source().join("new/renamed.glb");
        fs::create_dir_all(moved.parent().unwrap()).unwrap();
        fs::rename(&source, &moved).unwrap();
        fs::rename(sidecar_path(&source), sidecar_path(&moved)).unwrap();
        fs::write(scratch.out().join("old/leftover.smesh.tmp"), b"interrupted").unwrap();
        fs::write(scratch.out().join("readme.txt"), b"not ours").unwrap();

        let report = scratch.cook();
        let [asset] = &report.assets[..] else { panic!("one asset") };
        assert_eq!(
            (asset.id, asset.key, asset.status),
            (first.assets[0].id, first.assets[0].key, CookStatus::Cached)
        );
        assert_eq!(asset.output, scratch.out().join("new/renamed.smesh"));
        assert_eq!(
            report.removed,
            [scratch.out().join("old/leftover.smesh.tmp"), scratch.out().join("old/mannequin.smesh")]
        );
        assert!(!scratch.out().join("old").exists(), "emptied directories are removed");
        assert!(scratch.out().join("readme.txt").exists(), "only cooked and temporary files are pruned");
    }

    #[test]
    fn damaged_cache_entries_are_cooked_again() {
        let scratch = Scratch::new("cook_damaged");
        scratch.add_mannequin("mannequin.glb");
        let report = scratch.cook();
        let entry = Cache::new(scratch.dir.path().join("cache")).entry_path(&report.assets[0].key);
        let mut bytes = fs::read(&entry).unwrap();
        let middle = bytes.len() / 2;
        bytes[middle] ^= 0xff;
        fs::write(&entry, bytes).unwrap();
        fs::remove_file(&report.assets[0].output).unwrap();
        assert_eq!(statuses(&scratch.cook()), [CookStatus::Cooked]);
        assert_eq!(statuses(&scratch.cook()), [CookStatus::UpToDate]);
    }

    #[test]
    fn external_buffers_are_part_of_the_key() {
        let scratch = Scratch::new("cook_external");
        let mut writer = GltfWriter::default();
        let triangle = Geometry {
            positions: vec![[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
            indices: vec![0, 1, 2],
            ..Geometry::default()
        };
        let mesh = writer.add_mesh("Triangle", &[(&triangle, None)]);
        let node = writer.add_node(json!({ "mesh": mesh }));
        writer.add_root(node);
        fs::create_dir_all(scratch.source()).unwrap();
        let document = serde_json::to_vec(&writer.document(Some("triangle%20data.bin"))).unwrap();
        fs::write(scratch.source().join("triangle.gltf"), document).unwrap();
        let buffer = scratch.source().join("triangle data.bin");
        fs::write(&buffer, writer.bin()).unwrap();
        assert_eq!(statuses(&scratch.cook()), [CookStatus::Cooked]);
        assert_eq!(statuses(&scratch.cook()), [CookStatus::UpToDate]);

        // Move the triangle's first vertex.
        let mut bin = writer.bin().to_vec();
        bin[..4].copy_from_slice(&0.5f32.to_le_bytes());
        fs::write(&buffer, &bin).unwrap();
        assert_eq!(statuses(&scratch.cook()), [CookStatus::Cooked]);

        fs::remove_file(&buffer).unwrap();
        let error = scratch_error(&scratch);
        assert!(matches!(&error, CookError::Read { path, .. } if *path == buffer), "{error:?}");
    }

    fn scratch_error(scratch: &Scratch) -> CookError {
        let options = CookOptions { cook: Cook::Desktop, cache: None, locked: false, editor: false };
        cook_dir(&scratch.source(), &scratch.out(), &options).unwrap_err()
    }

    #[test]
    fn settings_reach_the_bake() {
        let source = TempDir::new("cook_settings");
        let path = samples::write_all(source.path(), samples::Existing::Keep).unwrap().created.remove(0);
        // Without LODs, so the vertex order can't change with the seams the weld finds.
        let no_lods = MeshSettings { lods: LodSettings::none(), ..MeshSettings::default() };
        let default = cook_mesh(&path, &no_lods, Cook::Desktop).unwrap();
        let coarse =
            MeshSettings { outline: OutlineSettings::with_weld_tolerance(0.05).unwrap(), ..no_lods.clone() };
        let welded = cook_mesh(&path, &coarse, Cook::Desktop).unwrap();
        assert_eq!(default.streams.len(), welded.streams.len());
        assert_eq!(default.streams.positions, welded.streams.positions);
        assert_ne!(
            default.streams.shading, welded.streams.shading,
            "a 5 cm weld must change some outline normals"
        );
    }

    #[test]
    fn lod_and_position_settings_reach_the_cook() {
        let source = TempDir::new("cook_lod_settings");
        let path = samples::write_all(source.path(), samples::Existing::Keep).unwrap().created.remove(0);
        let cook = |settings: &MeshSettings, cook| cook_mesh(&path, settings, cook).unwrap();
        let default = cook(&MeshSettings::default(), Cook::Desktop);
        assert!(default.lods.len() > 1, "the mannequin simplifies");
        assert_eq!(default.streams.position_format(), PositionFormat::Unorm16);
        let single = MeshSettings { lods: LodSettings::none(), ..MeshSettings::default() };
        for target in Cook::ALL {
            assert_eq!(cook(&single, target).lods.len(), 1);
        }
        let float = MeshSettings { position_format: PositionFormat::Float32, ..MeshSettings::default() };
        let float = cook(&float, Cook::Desktop);
        assert_eq!(float.streams.position_format(), PositionFormat::Float32);
        assert_eq!((float.indices, float.streams.shading), (default.indices, default.streams.shading));
    }

    #[test]
    fn the_mobile_cook_has_a_lower_detail_lod0_and_fewer_lods() {
        let source = TempDir::new("cook_mobile");
        let path = samples::write_all(source.path(), samples::Existing::Keep).unwrap().created.remove(0);
        let desktop = cook_mesh(&path, &MeshSettings::default(), Cook::Desktop).unwrap();
        let mobile = cook_mesh(&path, &MeshSettings::default(), Cook::Mobile).unwrap();
        assert!(desktop.authored_geometry.is_some());
        assert_eq!(desktop.authored_geometry, mobile.authored_geometry);
        let triangles = |mesh: &Mesh, lod: usize| -> u32 {
            mesh.lods[lod].submeshes.iter().map(|submesh| submesh.index_count / 3).sum()
        };
        assert_eq!(mobile.lods.len(), desktop.lods.len() - 1);
        for lod in 0..mobile.lods.len() {
            assert_eq!(triangles(&mobile, lod), triangles(&desktop, lod + 1), "mobile LOD{lod}");
            assert_eq!(mobile.lods[lod].error, desktop.lods[lod + 1].error);
        }
        assert!(mobile.lods[0].error > 0.0, "mobile LOD0 is simplified");
        assert!(mobile.streams.len() < desktop.streams.len(), "vertices only desktop LOD0 used are dropped");
        assert_eq!(mobile.streams.len() as u32, desktop.lods[1].vertex_count);
        eprintln!(
            "mannequin: desktop LOD triangles {:?}, errors {:?} m; {} vertices desktop, {} mobile",
            (0..desktop.lods.len()).map(|lod| triangles(&desktop, lod)).collect::<Vec<_>>(),
            desktop.lods.iter().map(|lod| lod.error).collect::<Vec<_>>(),
            desktop.streams.len(),
            mobile.streams.len()
        );
    }

    #[test]
    fn cooks_are_deterministic() {
        let scratch = Scratch::new("cook_determinism");
        scratch.add_mannequin("mannequin.glb");
        let output = scratch.out().join("mannequin.smesh");
        scratch.cook_with(Cook::Desktop, false);
        let first = fs::read(&output).unwrap();
        fs::remove_file(&output).unwrap();
        scratch.cook_with(Cook::Desktop, false);
        assert!(fs::read(&output).unwrap() == first, "two cooks of one source write the same bytes");
        scratch.cook_with(Cook::Mobile, false);
        assert!(fs::read(scratch.out_for(Cook::Mobile).join("mannequin.smesh")).unwrap() != first);
    }

    /// A hard-edged roof: two quads meeting at 90° along the x axis, with split normals.
    fn roof(outline_normals: bool) -> Geometry {
        let (left, right) = (Vec3::new(0.0, 1.0, -1.0).normalize(), Vec3::new(0.0, 1.0, 1.0).normalize());
        Geometry {
            positions: vec![
                [0.0, 0.0, -1.0],
                [1.0, 0.0, -1.0],
                [1.0, 1.0, 0.0],
                [0.0, 1.0, 0.0],
                [0.0, 1.0, 0.0],
                [1.0, 1.0, 0.0],
                [1.0, 0.0, 1.0],
                [0.0, 0.0, 1.0],
            ],
            normals: [left; 4].into_iter().chain([right; 4]).map(|n| n.to_array()).collect(),
            outline_normals: if outline_normals { vec![[0.0, 1.0, 0.0]; 8] } else { Vec::new() },
            indices: vec![0, 2, 1, 0, 3, 2, 4, 6, 5, 4, 7, 6],
            ..Geometry::default()
        }
    }

    #[test]
    fn authored_outline_normals_win_over_the_welded_bake() {
        let source = TempDir::new("cook_authored_outline");
        let cook = |outline_normals: bool| {
            let mut writer = GltfWriter::default();
            let mesh = writer.add_mesh("Roof", &[(&roof(outline_normals), None)]);
            let node = writer.add_node(json!({ "mesh": mesh }));
            writer.add_root(node);
            let path = source.path().join("roof.glb");
            fs::write(&path, writer.to_glb()).unwrap();
            let mesh = cook_mesh(&path, &MeshSettings::default(), Cook::Desktop).unwrap();
            (0..mesh.streams.len()).map(|index| mesh.streams.vertex(index).unwrap()).collect::<Vec<_>>()
        };
        // Baked: the ridge vertices (y = 1) average both faces, the eaves keep their face's.
        for vertex in cook(false) {
            let expected = if vertex.position[1] == 1.0 { Vec3::Y } else { Vec3::from(vertex.normal) };
            assert!(Vec3::from(vertex.outline_normal).abs_diff_eq(expected, 1e-4), "{vertex:?}");
        }
        // Authored: every vertex keeps the authored direction, eaves included.
        for vertex in cook(true) {
            assert!(Vec3::from(vertex.outline_normal).abs_diff_eq(Vec3::Y, 1e-4), "{vertex:?}");
            assert!(!Vec3::from(vertex.normal).abs_diff_eq(Vec3::Y, 0.1), "shading normals stay split");
        }
    }

    /// Vertices above this height are raised by [`skinned_strip`]'s morph target. It lies
    /// between rows, so quantization can't move a vertex across it, and high enough that the
    /// strip still simplifies on both cooks: the simplifier never moves a vertex a morph target
    /// moves, nor its neighbors (the review's AP-005).
    const RAISED_ABOVE: f32 = 0.76;

    /// A vertical strip of `rows` (40) quads from y = 0 to 1, skinned to two joints (the upper
    /// joint's weight is y) with one morph target, `raise`, that lifts the top half by 0.1.
    fn skinned_strip(rows: u32) -> Vec<u8> {
        let mut geometry = Geometry::default();
        let mut influences = InfluenceSet::default();
        let mut raise = MorphGeometry::default();
        for row in 0..=rows {
            let y = row as f32 / rows as f32;
            for x in [0.0, 0.2] {
                geometry.positions.push([x, y, 0.0]);
                geometry.normals.push([0.0, 0.0, 1.0]);
                influences.joints.push([0, 1, 0, 0]);
                influences.weights.push([1.0 - y, y, 0.0, 0.0]);
                raise.positions.push(if y > RAISED_ABOVE { [0.0, 0.1, 0.0] } else { [0.0; 3] });
            }
        }
        for row in 0..rows {
            let a = 2 * row;
            geometry.indices.extend([a, a + 1, a + 3, a, a + 3, a + 2]);
        }
        geometry.influences = vec![influences];
        geometry.targets = vec![raise];
        let mut writer = GltfWriter::default();
        let lower = writer.add_node(json!({ "name": "Lower" }));
        let upper = writer.add_node(json!({ "name": "Upper", "translation": [0.0, 1.0, 0.0] }));
        let mut doc_nodes = vec![lower, upper];
        let skin = writer.add_skin(&doc_nodes, None);
        let mesh = writer.add_mesh("Strip", &[(&geometry, None)]);
        writer.set_mesh_field(mesh, "extras", json!({ "targetNames": ["raise"] }));
        let body = writer.add_node(json!({ "name": "Body", "mesh": mesh, "skin": skin }));
        doc_nodes.push(body);
        for node in doc_nodes {
            writer.add_root(node);
        }
        writer.to_glb()
    }

    #[test]
    fn skins_and_morph_targets_follow_the_vertex_reorder() {
        let source = TempDir::new("cook_skinned");
        let path = source.path().join("strip.glb");
        fs::write(&path, skinned_strip(40)).unwrap();
        for target in Cook::ALL {
            let mesh = cook_mesh(&path, &MeshSettings::default(), target).unwrap();
            assert!(mesh.lods.len() > 1, "{target}: a flat strip simplifies");
            let skin = mesh.skin.as_ref().expect("skinned");
            assert_eq!(skin.joint_count, 2);
            for index in 0..mesh.streams.len() {
                let y = mesh.streams.vertex(index).unwrap().position[1];
                let influence = skin.influences.get(index).unwrap();
                let upper = influence.binds.iter().zip(influence.weights).find(|(bind, _)| **bind == 1);
                let upper = upper.map_or(0.0, |(_, weight)| f32::from(weight) / 255.0);
                assert!((upper - y).abs() <= 1.0 / 255.0, "{target}: vertex {index} at y {y} weighs {upper}");
            }
            let [raise] = &mesh.morph_targets[..] else { panic!("one target") };
            assert_eq!(raise.name, "raise");
            let deltas = &mesh.morph_deltas[raise.first_delta as usize..][..raise.delta_count as usize];
            let height = |index: usize| mesh.streams.vertex(index).unwrap().position[1];
            let raised = (0..mesh.streams.len()).filter(|&index| height(index) > RAISED_ABOVE).count();
            assert_eq!(deltas.len(), raised, "{target}: one delta per raised vertex");
            for delta in deltas {
                let y = height(delta.vertex() as usize);
                assert!(
                    y > RAISED_ABOVE && (delta.position()[1] - 0.1).abs() < 1e-4,
                    "{target}: {delta:?} at y {y}"
                );
            }
        }
    }

    const ALBEDO: &str = "a1b2c3d4-0000-4000-8000-000000000001";
    const RAMP: &str = "a1b2c3d4-0000-4000-8000-000000000002";
    const HAIR_MASK: &str = "a1b2c3d4-0000-4000-8000-000000000003";
    const HAIR: &str = "a1b2c3d4-0000-4000-8000-000000000004";

    fn id(text: &str) -> AssetId {
        text.parse().unwrap()
    }

    /// Writes a sidecar with a known ID, so documents can reference the asset.
    fn write_sidecar(source: &Path, id: &str, importer: ImportSettings) {
        let meta = AssetMeta::new(id.parse().unwrap(), importer);
        fs::write(sidecar_path(source), sapphire_serialize::to_ron(&meta).unwrap()).unwrap();
    }

    impl Scratch {
        /// A `width × height` RGBA PNG at `relative`, cooked as `class`, with ID `id`.
        fn add_texture(&self, relative: &str, id: &str, class: TextureClass, seed: u8) -> PathBuf {
            let path = self.source().join(relative);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            // 16 rows tall, as ramps must be (A7's layout).
            let image = ::image::RgbaImage::from_fn(16, 16, |x, y| {
                ::image::Rgba([(x * 16) as u8 ^ seed, (y * 16) as u8, seed, 255 - (x * 8) as u8])
            });
            image.save_with_format(&path, ::image::ImageFormat::Png).unwrap();
            write_sidecar(&path, id, ImportSettings::Texture(TextureSettings::from(class)));
            path
        }

        /// A material document at `relative` with ID `id`.
        fn add_material(&self, relative: &str, id: &str, material: &AnimeCharacterMaterial) -> PathBuf {
            let path = self.source().join(relative);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, sapphire_serialize::to_ron(material).unwrap()).unwrap();
            write_sidecar(&path, id, ImportSettings::Material(MaterialSettings::default()));
            path
        }

        /// Hair textures and a hair material using them: albedo, a ramp, and a two-channel
        /// highlight mask (which ASTC stores with a swizzle).
        fn add_hair(&self) -> PathBuf {
            self.add_texture("hair/albedo.png", ALBEDO, TextureClass::Color(ColorSettings::default()), 1);
            self.add_texture("hair/ramp.png", RAMP, TextureClass::Ramp(RampSettings::default()), 2);
            let two = MaskSettings { channels: MaskChannels::Two, ..MaskSettings::default() };
            self.add_texture("hair/mask.png", HAIR_MASK, TextureClass::Mask(two), 3);
            self.add_material("hair/hair.material.ron", HAIR, &hair_material(id(RAMP)))
        }
    }

    fn hair_material(ramp: AssetId) -> AnimeCharacterMaterial {
        AnimeCharacterMaterial {
            surface: CharacterSurface::Hair(HairShading {
                mask_map: Some(id(HAIR_MASK)),
                ..HairShading::default()
            }),
            base_color_map: Some(id(ALBEDO)),
            diffuse: DiffuseMode::Ramp(RampDiffuse { map: ramp, mix: 0.5 }),
            ..AnimeCharacterMaterial::default()
        }
    }

    fn asset<'a>(report: &'a CookReport, source: &Path) -> &'a CookedAsset {
        report.assets.iter().find(|asset| asset.source == source).expect("the asset was cooked")
    }

    #[test]
    fn materials_cook_against_the_textures_they_reference() {
        let scratch = Scratch::new("cook_materials");
        let hair = scratch.add_hair();
        let ra01 = Swizzle([Component::R, Component::A, Component::Zero, Component::One]);
        for (cook, mask_swizzle) in [(Cook::Desktop, Swizzle::IDENTITY), (Cook::Mobile, ra01)] {
            let report = scratch.cook_with(cook, true);
            let material = asset(&report, &hair);
            assert_eq!(material.output, scratch.out_for(cook).join("hair/hair.smat"));
            assert_eq!(material.id, id(HAIR));
            let cooked = Material::from_cooked(&read_aligned(&material.output)).unwrap();
            let binding = |slot: usize| cooked.textures[slot];
            assert_eq!(binding(AnimeCharacterMaterial::BASE_COLOR).texture, Some(id(ALBEDO)));
            assert_eq!(binding(AnimeCharacterMaterial::RAMP).texture, Some(id(RAMP)));
            let mask = binding(AnimeCharacterMaterial::SURFACE_MASK);
            assert_eq!((mask.texture, mask.swizzle), (Some(id(HAIR_MASK)), mask_swizzle.to_ktx()), "{cook}");
            assert_eq!(binding(AnimeCharacterMaterial::CONTROL), TextureBinding::UNBOUND);
        }
        // Deterministic: without a cache, a second cook writes the same bytes.
        let output = scratch.out().join("hair/hair.smat");
        let first = fs::read(&output).unwrap();
        fs::remove_file(&output).unwrap();
        scratch.cook_with(Cook::Desktop, false);
        assert!(fs::read(&output).unwrap() == first);
    }

    /// A body whose control map holds one value a region cooks without it (M6 K4): each region's values, the
    /// map's bytes over 255, in its block and the slot unbound, the same bytes a second time. One that opts out
    /// (`control_fold: false`), or whose map's shadow bias varies within a region, keeps its map.
    #[test]
    fn a_control_map_of_one_value_a_region_folds_into_its_material() {
        use sapphire_assets::character_maps::{MaterialId, ilm};
        use sapphire_assets::material::{AnimeCharacterParams, CharacterRegion};

        use crate::texture::IlmSettings;

        const CONTROL: &str = "a1b2c3d4-0000-4000-8000-000000000005";
        const BODY: &str = "a1b2c3d4-0000-4000-8000-000000000006";
        // R, G and B of each region: region 0 on the map's left half, region 1 on its right.
        const VALUES: [[u8; 3]; 2] = [[200, 150, 100], [50, 100, 220]];
        let scratch = Scratch::new("cook_control_fold");
        let write_control = |varies: bool| {
            let path = scratch.source().join("body/control.png");
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            let image = ::image::RgbaImage::from_fn(16, 16, |x, y| {
                let region = (x / 8) as u8;
                let [r, mut g, b] = VALUES[usize::from(region)];
                if varies && region == 1 {
                    g += (y % 2) as u8 * 40;
                }
                let id = ilm::encode_material_id(MaterialId::new(region).unwrap());
                ::image::Rgba([r, g, b, (id * 255.0).round() as u8])
            });
            image.save_with_format(&path, ::image::ImageFormat::Png).unwrap();
            let settings = TextureSettings::from(TextureClass::Ilm(IlmSettings::default()));
            write_sidecar(&path, CONTROL, ImportSettings::Texture(settings));
        };
        write_control(false);
        scratch.add_texture("body/albedo.png", ALBEDO, TextureClass::Color(ColorSettings::default()), 1);
        let body = AnimeCharacterMaterial {
            base_color_map: Some(id(ALBEDO)),
            control_map: Some(id(CONTROL)),
            regions: vec![CharacterRegion::default(); 2],
            ..AnimeCharacterMaterial::default()
        };
        let path = scratch.add_material("body/body.material.ron", BODY, &body);
        let cooked = || {
            let report = scratch.cook();
            let material = Material::from_cooked(&read_aligned(&asset(&report, &path).output)).unwrap();
            let params: AnimeCharacterParams = bytemuck::pod_read_unaligned(&material.params);
            (material.textures[AnimeCharacterMaterial::CONTROL], params.control_regions)
        };
        let unorm = |byte: u8| f32::from(byte) / 255.0;
        let folded = VALUES.map(|[r, g, b]| [unorm(r), unorm(g), unorm(b), 0.0]);
        let (control, regions) = cooked();
        assert_eq!(control, TextureBinding::UNBOUND, "folded, the map is left unbound");
        assert_eq!(regions[..3], [folded[0], folded[1], [0.0; 4]]);
        // Deterministic: without a cache, a second cook writes the same bytes.
        let output = scratch.out().join("body/body.smat");
        let first = fs::read(&output).unwrap();
        fs::remove_file(&output).unwrap();
        scratch.cook_with(Cook::Desktop, false);
        assert!(fs::read(&output).unwrap() == first);

        // Opted out, the map stays, and the regions keep their documents' values.
        let kept = [[1.0, 0.5, 0.5, 0.0]; 2];
        scratch.add_material(
            "body/body.material.ron",
            BODY,
            &AnimeCharacterMaterial { control_fold: false, ..body.clone() },
        );
        let (control, regions) = cooked();
        assert_eq!(control.texture, Some(id(CONTROL)));
        assert_eq!(regions[..2], kept);
        // A bias that varies within region 1 keeps the map too.
        scratch.add_material("body/body.material.ron", BODY, &body);
        write_control(true);
        let (control, regions) = cooked();
        assert_eq!(control.texture, Some(id(CONTROL)));
        assert_eq!(regions[..2], kept);
    }

    /// A mesh whose vertices carry no region IDs, bound to a material whose control map folds, is refused by
    /// the cook's audit and by the content check, naming the slot and the way out (M6 K4); the document's own
    /// `control_fold: false` lets both pass.
    #[test]
    fn a_folding_material_on_a_mesh_without_region_ids_is_refused_until_it_opts_out() {
        use sapphire_assets::character_maps::{MaterialId, ilm};
        use sapphire_assets::material::CharacterRegion;

        use crate::content_check::{self, Options};
        use crate::texture::IlmSettings;

        const CONTROL: &str = "a1b2c3d4-0000-4000-8000-000000000007";
        const BODY: &str = "a1b2c3d4-0000-4000-8000-000000000008";
        const MANNEQUIN: &str = "a1b2c3d4-0000-4000-8000-000000000009";
        let scratch = Scratch::new("cook_fold_refused");
        // Region 1 everywhere, one value: the map folds, and the mannequin's vertices, all region 0, disagree.
        let path = scratch.source().join("body/control.png");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let region = ilm::encode_material_id(MaterialId::new(1).unwrap());
        ::image::RgbaImage::from_pixel(
            16,
            16,
            ::image::Rgba([200, 150, 100, (region * 255.0).round() as u8]),
        )
        .save_with_format(&path, ::image::ImageFormat::Png)
        .unwrap();
        let settings = TextureSettings::from(TextureClass::Ilm(IlmSettings::default()));
        write_sidecar(&path, CONTROL, ImportSettings::Texture(settings));
        let body = AnimeCharacterMaterial {
            control_map: Some(id(CONTROL)),
            regions: vec![CharacterRegion::default(); 2],
            ..AnimeCharacterMaterial::default()
        };
        scratch.add_material("body/body.material.ron", BODY, &body);
        let mannequin = scratch.add_mannequin("body/mannequin.glb");
        let mut mesh = MeshSettings::default();
        mesh.materials.insert("Hair".into(), id(BODY));
        write_sidecar(&mannequin, MANNEQUIN, ImportSettings::Gltf(mesh));

        let checked_out = scratch.dir.path().join("checked");
        let check = || {
            let source = scratch.source();
            let options = Options {
                source: &source,
                out: &checked_out,
                cook: Cook::Desktop,
                cache: None,
                locked: true,
            };
            content_check::content_check(&options, &[]).unwrap().problems
        };
        let audited = || {
            let report = scratch.cook_with(Cook::Desktop, false);
            audit::audit(&scratch.source(), &scratch.out(), Cook::Desktop, None, &report)
        };
        let Err(audit::AuditError::Invalid { path, why }) = audited() else {
            panic!("the audit refuses the slot")
        };
        assert_eq!(path.file_name(), mannequin.file_name());
        assert!(why.contains("slot `Hair`") && why.contains("control_fold: false"), "{why}");
        let problems = check();
        let refused: Vec<_> =
            problems.iter().filter(|problem| problem.message.contains("slot `Hair`")).collect();
        assert_eq!(refused.len(), 1, "the content check refuses it too: {problems:?}");
        assert_eq!(refused[0].document.file_name(), mannequin.file_name());

        // The document's own opt-out keeps its map bound, and both pass.
        scratch.add_material(
            "body/body.material.ron",
            BODY,
            &AnimeCharacterMaterial { control_fold: false, ..body },
        );
        assert!(audited().is_ok());
        let problems = check();
        assert!(problems.iter().all(|problem| !problem.message.contains("slot `Hair`")), "{problems:?}");
    }

    #[test]
    fn switching_between_locked_borders_and_authored_levels_matches_an_uncached_cook() {
        let scratch = Scratch::new("cook_lod_settings");
        let source = scratch.source();
        fs::create_dir_all(&source).unwrap();
        let limb = source.join("limb.glb");
        fs::write(&limb, authored_levels::fixture::gltf_with_region_ids([None; 3])).unwrap();
        let cache = scratch.dir.path().join("cache");
        for cook in Cook::ALL {
            let run = |root: &str, cache: Option<&Path>| {
                let dest = scratch.dir.path().join(root).join(cook.name());
                let out = dest.join("loose");
                let options = CookOptions { cook, cache, locked: true, editor: false };
                let report = cook_dir(&source, &out, &options).unwrap();
                let audited = audit::write(&source, &out, cook, cache, &report).unwrap();
                crate::index::write(&source, &out, cook, cache, &report, &audited.audit).unwrap();
                crate::pack::pack_cooked(&report, &dest.join("packs"), cache).unwrap();
                files_under(&dest)
            };
            let locked = LodSettings::none().lock_border(true);
            for lods in [locked.clone(), LodSettings::authored(0), locked] {
                let mesh = MeshSettings { lods, ..MeshSettings::default() };
                write_sidecar(&limb, HAIR, ImportSettings::Gltf(mesh));
                assert_eq!(run("cached", Some(&cache)), run("bare", None), "{cook}");
            }
        }
    }

    /// Authored levels (M6 C14) are held to a folded material's map level by level: the authored-level fixture
    /// whose LOD0 carries the map's region IDs but whose level 1 lost them is refused by the cook's audit, naming
    /// the slot; with every level's IDs right it passes.
    #[test]
    fn a_folding_material_holds_every_authored_level_to_its_map() {
        use sapphire_assets::character_maps::{MaterialId, ilm};
        use sapphire_assets::material::CharacterRegion;

        use crate::authored_levels::fixture;
        use crate::optimize::LodSettings;
        use crate::texture::IlmSettings;

        const CONTROL: &str = "a1b2c3d4-0000-4000-8000-00000000000a";
        const SKIN: &str = "a1b2c3d4-0000-4000-8000-00000000000b";
        const LIMB: &str = "a1b2c3d4-0000-4000-8000-00000000000c";
        let scratch = Scratch::new("cook_fold_levels");
        // Region 1 everywhere, one value: the map folds.
        let control = scratch.source().join("limb/control.png");
        fs::create_dir_all(control.parent().unwrap()).unwrap();
        let region = ilm::encode_material_id(MaterialId::new(1).unwrap());
        ::image::RgbaImage::from_pixel(
            16,
            16,
            ::image::Rgba([200, 150, 100, (region * 255.0).round() as u8]),
        )
        .save_with_format(&control, ::image::ImageFormat::Png)
        .unwrap();
        let settings = TextureSettings::from(TextureClass::Ilm(IlmSettings::default()));
        write_sidecar(&control, CONTROL, ImportSettings::Texture(settings));
        let skin = AnimeCharacterMaterial {
            control_map: Some(id(CONTROL)),
            regions: vec![CharacterRegion::default(); 2],
            ..AnimeCharacterMaterial::default()
        };
        scratch.add_material("limb/skin.material.ron", SKIN, &skin);
        let limb = scratch.source().join("limb/limb.glb");
        let mut mesh = MeshSettings { lods: LodSettings::authored(1), ..MeshSettings::default() };
        mesh.materials.insert("Skin".into(), id(SKIN));
        write_sidecar(&limb, LIMB, ImportSettings::Gltf(mesh));
        let audited = |ids| {
            fs::write(&limb, fixture::gltf_with_region_ids(ids)).unwrap();
            let report = scratch.cook_with(Cook::Desktop, false);
            audit::audit(&scratch.source(), &scratch.out(), Cook::Desktop, None, &report)
        };
        let (path, why) = match audited([Some(1.0), Some(0.0), Some(1.0)]) {
            Err(audit::AuditError::Invalid { path, why }) => (path, why),
            other => panic!("the audit refuses level 1's region IDs: {other:?}"),
        };
        assert_eq!(path.file_name(), limb.file_name());
        assert!(why.contains("slot `Skin`") && why.contains("every level"), "{why}");
        audited([Some(1.0); 3]).expect("every level's IDs agree with the map");

        // The same material substituted by a costume must pass the same test on each cook.
        let mesh = MeshSettings { lods: LodSettings::authored(1), ..MeshSettings::default() };
        write_sidecar(&limb, LIMB, ImportSettings::Gltf(mesh));
        let variant = scratch.source().join("limb/green.variant.ron");
        let document = sapphire_assets::variant::CharacterVariant {
            base: id(LIMB),
            materials: vec![sapphire_assets::variant::SlotMaterialDocument {
                slot: "Skin".into(),
                material: id(SKIN),
            }],
            hidden: vec![],
            attached: vec![],
        };
        fs::write(&variant, sapphire_serialize::to_ron(&document).unwrap()).unwrap();
        write_sidecar(
            &variant,
            "a1b2c3d4-0000-4000-8000-00000000000d",
            ImportSettings::Variant(Default::default()),
        );
        let cache = scratch.dir.path().join("cache");
        let audit_variant = |cook| {
            let report = scratch.cook_with(cook, true);
            audit::write(&scratch.source(), &scratch.out_for(cook), cook, Some(&cache), &report)
        };
        for cook in [Cook::Desktop, Cook::Mobile] {
            fs::write(&limb, fixture::gltf_with_region_ids([Some(1.0); 3])).unwrap();
            audit_variant(cook).expect("matching replacement");
            fs::write(&limb, fixture::gltf_with_region_ids([Some(1.0), Some(0.0), Some(1.0)])).unwrap();
            let Err(audit::AuditError::Invalid { path, why }) = audit_variant(cook) else {
                panic!("the variant's override disagrees on level 1");
            };
            assert_eq!(path, variant);
            assert!(why.contains("materials[0].material") && why.contains("control_fold: false"), "{why}");
        }
        fs::write(&limb, fixture::gltf_with_region_ids([Some(1.0); 3])).unwrap();
        audit_variant(Cook::Mobile).expect("the matching variant is cached");
        ::image::RgbaImage::from_pixel(16, 16, ::image::Rgba([200_u8, 150, 100, 0]))
            .save_with_format(&control, ::image::ImageFormat::Png)
            .unwrap();
        assert!(
            matches!(audit_variant(Cook::Mobile), Err(audit::AuditError::Invalid { path, .. }) if path == variant)
        );
        let material = scratch.add_material(
            "limb/skin.material.ron",
            SKIN,
            &AnimeCharacterMaterial { control_fold: false, ..skin },
        );
        audit_variant(Cook::Mobile).expect("keeping the map permits different vertex IDs");
        let report = scratch.cook_with(Cook::Mobile, true);
        let cooked = Material::from_cooked(&read_aligned(&asset(&report, &material).output)).unwrap();
        assert_eq!(cooked.textures[AnimeCharacterMaterial::CONTROL].texture, Some(id(CONTROL)));
    }

    #[test]
    fn shared_mesh_budget_and_audit_follow_the_owners_mobile_cut() {
        let scratch = Scratch::new("shared_mesh_cut");
        let root = scratch.source();
        fs::create_dir_all(&root).unwrap();
        let hero = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../content/combat/hero/hero.vrm");
        let mut owner = meta::read(&sidecar_path(&hero)).unwrap();
        let ImportSettings::Vrm(settings) = &mut owner.importer else { unreachable!() };
        settings.mesh.merge.clear();
        settings.mesh.materials.clear();
        let mut shared = settings.mesh.clone();
        shared.skeleton = Some(owner.id);
        let mut mesh = AssetMeta::new(AssetId::from_bytes([7; 16]), ImportSettings::Gltf(shared));
        mesh.budget = owner.budget.take();
        let path = root.join("shared.glb");
        fs::copy(&hero, &path).unwrap();
        fs::write(sidecar_path(&path), sapphire_serialize::to_ron(&mesh).unwrap()).unwrap();
        check::check(&root).expect_err("the owner is outside this tree");

        let rig = root.join("owner.vrm");
        fs::copy(&hero, &rig).unwrap();
        fs::write(sidecar_path(&rig), sapphire_serialize::to_ron(&owner).unwrap()).unwrap();
        let report = check::check(&root).unwrap();
        assert_eq!(report.meshes[0].cooks.len(), 2);
        for measured in &report.meshes[0].cooks {
            let cook = measured.cook;
            let built = scratch.cook_with(cook, true);
            let output = read_mesh(&asset(&built, &path).output);
            assert_eq!(measured.joints, output.skin.unwrap().joint_count);
            assert_eq!(measured.joints, if cook == Cook::Mobile { 140 } else { 200 });
            let triangles: u32 = output.lods[0].submeshes.iter().map(|sub| sub.index_count / 3).sum();
            assert_eq!(measured.triangles, triangles);
            audit::audit(&root, &scratch.out_for(cook), cook, None, &built).unwrap();
        }
    }

    /// Every cook's audit (M6 K1) lands beside its cooked files, and a second cook, served from the cache or
    /// made again without one, writes the same bytes.
    #[test]
    fn every_cook_writes_its_audit_byte_for_byte() {
        let scratch = Scratch::new("cook_audit");
        let mannequin = scratch.add_mannequin("samples/mannequin.glb");
        scratch.add_hair();
        let cache = scratch.dir.path().join("cache");
        for cook in [Cook::Desktop, Cook::Mobile] {
            let report = scratch.cook_with(cook, true);
            let out = scratch.out_for(cook);
            let audited = audit::write(&scratch.source(), &out, cook, Some(&cache), &report).unwrap();
            assert_eq!(
                (&audited.path, audited.written),
                (&out.join(audit::FILE_NAME), audit::Written::Written)
            );
            let first = fs::read_to_string(&audited.path).unwrap();
            let again = scratch.cook_with(cook, true);
            let cached = audit::write(&scratch.source(), &out, cook, Some(&cache), &again).unwrap();
            assert_eq!(
                cached.written,
                audit::Written::UpToDate,
                "{cook}: the cache's report is the one written"
            );
            assert_eq!(cached.audit, audited.audit, "{cook}: the cache keeps the whole report");
            let made = audit::audit(&scratch.source(), &out, cook, None, &again).unwrap();
            assert!(made.to_ron().unwrap() == first, "{cook}: made again, the report has the same bytes");

            assert_eq!(made.cook, cook.name());
            let mesh = made.meshes.iter().find(|mesh| mesh.source == "samples/mannequin.glb").unwrap();
            let cooked = read_mesh(&asset(&report, &mannequin).output);
            let triangles: Vec<u32> = cooked
                .lods
                .iter()
                .map(|lod| lod.submeshes.iter().map(|submesh| submesh.index_count / 3).sum())
                .collect();
            assert_eq!(mesh.levels.iter().map(|level| level.triangles).collect::<Vec<_>>(), triangles);
            assert_eq!(mesh.levels[0].vertices, cooked.lods[0].vertex_count, "LOD0 uses every cooked vertex");
            let chain = mesh.chain.as_ref().expect("a mesh cooked from its source");
            assert!(chain.vertices > 0 && chain.locked <= chain.vertices);
            assert!(mesh.slots.iter().all(|slot| slot.material.is_none() && slot.disagreeing.is_none()));

            let hair =
                made.materials.iter().find(|material| material.source == "hair/hair.material.ron").unwrap();
            assert_eq!((hair.family.as_str(), hair.alpha.as_str()), ("anime character", "opaque"));
            let character = hair.character.as_ref().unwrap();
            assert_eq!((character.surface.as_str(), character.control.is_none()), ("hair", true));
            assert_eq!(made.textures["color"].maps, 1, "the hair's albedo");
            assert!(made.maps.iter().all(|map| map.bytes > 0 && !map.output.is_empty()));
            let family = &made.alpha.families["anime character"];
            assert!(family.opaque >= 1 && made.alpha.alpha_tested.is_empty());
        }
    }

    #[test]
    fn an_audit_refuses_a_mesh_whose_cooked_levels_arent_the_chain_it_builds() {
        let scratch = Scratch::new("cook_audit_chain");
        let mannequin = scratch.add_mannequin("mannequin.glb");
        let sidecar = sidecar_path(&mannequin);
        let meta = AssetMeta::new(meta::new_id().unwrap(), ImportSettings::Gltf(MeshSettings::default()));
        fs::write(&sidecar, sapphire_serialize::to_ron(&meta).unwrap()).unwrap();
        for cook in [Cook::Desktop, Cook::Mobile] {
            let report = scratch.cook_with(cook, false);
            let out = scratch.out_for(cook);
            let made = audit::audit(&scratch.source(), &out, cook, None, &report).unwrap();
            assert!(made.meshes[0].levels.len() > 1, "{cook}: a chain to differ from");
        }
        // The levels the cook made, and a path to LOD0 that now builds none: as a bake step added to the
        // cook's path and not the audit's would leave them.
        let single = AssetMeta {
            importer: ImportSettings::Gltf(MeshSettings {
                lods: LodSettings::none(),
                ..MeshSettings::default()
            }),
            ..meta.clone()
        };
        for cook in [Cook::Desktop, Cook::Mobile] {
            let mut report = scratch.cook_with(cook, false);
            Arc::make_mut(&mut report.resolved)[0].meta = single.clone();
            let out = scratch.out_for(cook);
            let error = audit::audit(&scratch.source(), &out, cook, None, &report).unwrap_err();
            let text = error.to_string();
            assert!(matches!(error, audit::AuditError::Invalid { .. }), "{cook}: {text}");
            assert!(
                text.contains("mannequin.smesh") && text.contains("no longer the cook's"),
                "{cook}: {text}"
            );
        }
    }

    /// Copies the tree at `from` to `to`, file by file.
    fn copy_tree(from: &Path, to: &Path) {
        fs::create_dir_all(to).unwrap();
        for entry in fs::read_dir(from).unwrap() {
            let path = entry.unwrap().path();
            let target = to.join(path.file_name().unwrap());
            if path.is_dir() {
                copy_tree(&path, &target);
            } else {
                fs::copy(&path, &target).unwrap();
            }
        }
    }

    #[test]
    fn copies_share_an_atlas_but_bind_their_own_merged_material() {
        let scratch = Scratch::new("cook_merged_owners");
        let texture = scratch.add_texture("skin.png", ALBEDO, TextureClass::Color(Default::default()), 1);
        ::image::RgbImage::new(64, 64).save(&texture).unwrap();
        let skin = AnimeCharacterMaterial { base_color_map: Some(id(ALBEDO)), ..Default::default() };
        scratch.add_material("skin.material.ron", HAIR, &skin);
        let settings = MeshSettings {
            materials: ["Skin", "Hair"].map(|slot| (slot.to_owned(), id(HAIR))).into(),
            merge: vec![MergeGroup {
                name: "body".to_owned(),
                slots: vec!["Skin".to_owned(), "Hair".to_owned()],
                cooks: merge::Cooks::Mobile,
            }],
            ..Default::default()
        };
        let mut writer = GltfWriter::default();
        let [skin, hair] = ["Skin", "Hair"].map(|name| writer.add_material(json!({ "name": name })));
        let triangle = |x| Geometry {
            positions: vec![[x, 0.0, 0.0], [x + 1.0, 0.0, 0.0], [x, 1.0, 0.0]],
            uvs: vec![[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]],
            indices: vec![0, 1, 2],
            ..Default::default()
        };
        let mesh = writer.add_mesh("model", &[(&triangle(0.0), Some(skin)), (&triangle(2.0), Some(hair))]);
        let node = writer.add_node(json!({ "mesh": mesh }));
        writer.add_root(node);
        let bytes = writer.to_glb();
        let sources = [("a.glb", RAMP), ("b.glb", HAIR_MASK)].map(|(name, owner)| {
            let source = scratch.source().join(name);
            fs::write(&source, &bytes).unwrap();
            write_sidecar(&source, owner, ImportSettings::Gltf(settings.clone()));
            source
        });
        let [a, b] = [RAMP, HAIR_MASK].map(id);
        let desktop = scratch.cook();
        assert_eq!(asset(&desktop, &sources[0]).key, asset(&desktop, &sources[1]).key);
        let run = |cache| {
            let report = scratch.cook_with(Cook::Mobile, cache);
            crate::pack::pack_cooked(&report, &scratch.dir.path().join("packs"), None).unwrap();
            if sources[0].exists() {
                let [first, second] = [a, b].map(|owner| {
                    let atlas = merge::atlas_id(owner, "body", merge::AtlasMap::BaseColor);
                    report.assets.iter().find(|asset| asset.id == atlas).unwrap().key
                });
                assert_eq!(first, second);
            }
            for mesh in report.assets.iter().filter(|asset| [a, b].contains(&asset.id)) {
                let expected = merge::material_id(mesh.id, "body");
                assert!(read_mesh(&mesh.output).materials.iter().any(|slot| {
                    matches!(&slot.material, SlotMaterial::Asset(bound) if *bound == expected)
                }));
            }
            files_under(&scratch.out_for(Cook::Mobile))
        };
        let cold = run(true);
        assert_eq!(cold, run(true));
        assert_eq!(cold, run(false));
        fs::remove_file(&sources[0]).unwrap();
        fs::remove_file(sidecar_path(&sources[0])).unwrap();
        assert_eq!(run(true), run(false));
    }

    /// spec §3.4's one-hero row cooked a copy of `content/` (M6 C12), and a merge group's key held its
    /// members' paths, so the copy recooked every merged character (fixed after its review, M6 backfill):
    /// Aster, her merged body with her, copied to another root, cooks from the cache her first root warmed,
    /// on each cook.
    #[test]
    fn a_merged_character_copied_to_another_root_cooks_from_the_cache() {
        let dir = TempDir::new("cook_merged_copy");
        let hero = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../content/combat/hero");
        let (first, elsewhere) =
            (dir.path().join("first/content"), dir.path().join("elsewhere/checkout/content"));
        fs::create_dir_all(first.join("hero")).unwrap();
        for entry in fs::read_dir(&hero).unwrap() {
            let path = entry.unwrap().path();
            let name = path.file_name().unwrap().to_str().unwrap().to_owned();
            // Her model and what draws it: her moves and graphs name clips outside the folder.
            if name.starts_with("hero.vrm") || name.starts_with("hero_") {
                fs::copy(&path, first.join("hero").join(&name)).unwrap();
            }
        }
        copy_tree(&first, &elsewhere);
        let cache = dir.path().join("cache");
        let aster: AssetId = "2533d8d7-9400-4972-88f3-f99ff9473913".parse().unwrap();
        let body = merge::material_id(aster, "body");
        for cook in Cook::ALL {
            let options = CookOptions { cook, cache: Some(&cache), locked: true, editor: false };
            let loose = |root: &str| dir.path().join(root).join(cook.name());
            let report = cook_dir(&first, &loose("first/loose"), &options).unwrap();
            assert!(report.assets.iter().any(|asset| asset.id == body), "{cook}: her merged body cooks");

            let again = cook_dir(&elsewhere, &loose("elsewhere/loose"), &options).unwrap();
            let cooked: Vec<&Path> = again
                .assets
                .iter()
                .filter(|asset| asset.status != CookStatus::Cached)
                .map(|asset| asset.output.as_path())
                .collect();
            assert!(
                cooked.is_empty(),
                "{cook}: another root's cook takes every asset from the cache: {cooked:?}"
            );
            assert_eq!(again.assets.len(), report.assets.len(), "{cook}");
        }
    }

    /// Every cook's asset index (M6 C2) lands beside its audit, byte for byte on a second cook and from a copy
    /// of the tree at another root, and says what uses a texture all the way up to the mesh that draws it.
    #[test]
    fn every_cook_writes_its_index_byte_for_byte_from_any_root() {
        use crate::check::{Budget, Role};
        use crate::index::{self, AssetIndex};
        use sapphire_assets::texture::TextureTail;

        let scratch = Scratch::new("cook_index");
        scratch.add_hair();
        let mannequin = scratch.add_mannequin("samples/mannequin.glb");
        let mut settings = MeshSettings::default();
        settings.materials.insert("Hair".into(), id(HAIR));
        let mut meta = AssetMeta::new(meta::new_id().unwrap(), ImportSettings::Gltf(settings));
        meta.budget = Some(Budget { role: Some(Role::Ambient), waive: Vec::new() });
        fs::write(sidecar_path(&mannequin), sapphire_serialize::to_ron(&meta).unwrap()).unwrap();
        let cache = scratch.dir.path().join("cache");

        let cook = Cook::Desktop;
        let index_of = |source: &Path, out: &Path, cache: Option<&Path>, report: &CookReport| {
            let audited = audit::write(source, out, cook, cache, report).unwrap();
            index::write(source, out, cook, cache, report, &audited.audit).unwrap()
        };
        let report = scratch.cook_with(cook, true);
        let out = scratch.out_for(cook);
        let index::Indexed { path, written, .. } = index_of(&scratch.source(), &out, Some(&cache), &report);
        assert_eq!((&path, written), (&out.join(index::FILE_NAME), audit::Written::Written));
        let first = fs::read_to_string(&path).unwrap();
        let again = scratch.cook_with(cook, true);
        let written = index_of(&scratch.source(), &out, Some(&cache), &again).written;
        assert_eq!(written, audit::Written::UpToDate, "the cache's index is the one written");

        // The same tree at another root, cooked with no cache, indexes to the same bytes.
        let elsewhere = TempDir::new("cook_index_elsewhere");
        let (source, loose) = (elsewhere.path().join("checkout/content"), elsewhere.path().join("loose"));
        copy_tree(&scratch.source(), &source);
        let options = CookOptions { cook, cache: None, locked: true, editor: false };
        let report = cook_dir(&source, &loose, &options).unwrap();
        let moved = index_of(&source, &loose, None, &report).path;
        assert!(fs::read_to_string(&moved).unwrap() == first, "another root's index has the same bytes");

        let index = AssetIndex::read(&path).unwrap();
        assert_eq!((index.version, index.cook.as_str()), (index::VERSION, "desktop"));
        assert_eq!(index.tiers, ["desktop-high", "desktop-low"]);
        let albedo = &index.assets[&id(ALBEDO)];
        assert_eq!(
            (albedo.kind.as_str(), albedo.source.as_str(), albedo.part),
            ("texture", "hair/albedo.png", false)
        );
        assert_eq!(albedo.used_by, [id(HAIR)]);
        assert_eq!(index.assets[&id(HAIR)].used_by, [meta.id], "the mannequin draws its hair slot with it");
        let walked: Vec<AssetId> = index.graph(id(ALBEDO), true).iter().map(|step| step.id).collect();
        assert_eq!(walked, [id(ALBEDO), id(HAIR), meta.id], "what uses the albedo, all the way up");
        assert_eq!(index.find("hair/albedo.png"), Some(id(ALBEDO)));

        // Its thumbnail is a level its cooked file already holds.
        let texture = albedo.texture.as_ref().expect("a texture's entry");
        assert_eq!((texture.width, texture.height, texture.split), (16, 16, 0));
        let thumbnail = texture.thumbnail;
        assert_eq!((thumbnail.level, thumbnail.width, thumbnail.height), (0, 16, 16));
        let bytes = fs::read(out.join(&albedo.output)).unwrap();
        let tail = TextureTail::from_ktx2(&bytes).unwrap();
        let range = thumbnail.offset as usize..(thumbnail.offset + thumbnail.bytes) as usize;
        assert!(bytes[range] == *tail.texture.levels[0]);
        assert_eq!(texture.vk_format, tail.texture.desc.format.vk_format());

        // The mesh: its levels as the audit has them, its cooked slots, and the check at its role.
        let mesh = &index.assets[&meta.id];
        let entry = mesh.mesh.as_ref().expect("a mesh's entry");
        let cooked = read_mesh(&out.join(&mesh.output));
        assert_eq!(entry.levels.len(), cooked.lods.len());
        assert_eq!(entry.slots.len(), cooked.materials.len());
        assert!(entry.slots.iter().any(|slot| slot == "Hair"));
        assert!(mesh.uses.contains(&id(HAIR)));
        let check = mesh.check.as_ref().expect("a role mesh's check");
        assert_eq!((check.role.as_deref(), check.cooks.len()), (Some("ambient"), 2));
        assert!(check.findings.iter().any(|finding| finding.rule == "unbound-slot"), "{check:?}");
        assert!(index.assets[&id(HAIR)].material.is_some(), "the audit's record of the material");

        // Every ID either way is an asset of the index, and each edge is held at both ends.
        for (&from, asset) in &index.assets {
            for to in &asset.uses {
                assert!(index.assets[to].used_by.contains(&from), "{from} uses {to}");
            }
            for by in &asset.used_by {
                assert!(index.assets[by].uses.contains(&from), "{by} uses {from}");
            }
        }
        let shared = index.packs["shared"];
        assert_eq!(shared.assets as usize, index.assets.len());
        assert_eq!(shared.bytes, index.assets.values().map(|asset| asset.bytes).sum::<u64>());
    }

    #[test]
    fn a_warm_index_measures_again_only_the_role_mesh_whose_sidecar_changed() {
        use crate::check::{Budget, Role};
        use crate::index;

        let scratch = Scratch::new("cook_warm_check");
        let mannequins: Vec<PathBuf> = ["a/mannequin.glb", "b/mannequin.glb"]
            .into_iter()
            .map(|relative| {
                let path = scratch.add_mannequin(relative);
                let mut meta =
                    AssetMeta::new(meta::new_id().unwrap(), ImportSettings::Gltf(MeshSettings::default()));
                meta.budget = Some(Budget { role: Some(Role::Ambient), waive: Vec::new() });
                fs::write(sidecar_path(&path), sapphire_serialize::to_ron(&meta).unwrap()).unwrap();
                path
            })
            .collect();
        // One source's bytes and settings are one cook key, so a copy's measures would be the first's.
        set_weld_tolerance(&mannequins[1], 0.002);
        let cache = scratch.dir.path().join("cache");
        let cook = Cook::Desktop;
        let index_of = |cache: Option<&Path>| {
            let (report, out) = (scratch.cook_with(cook, cache.is_some()), scratch.out_for(cook));
            let audited = audit::write(&scratch.source(), &out, cook, cache, &report).unwrap();
            let indexed =
                index::write(&scratch.source(), &out, cook, cache, &report, &audited.audit).unwrap();
            (indexed.checked, fs::read_to_string(&indexed.path).unwrap())
        };
        let counted = |anew, kept| check::Counted { anew, kept };

        // Cold, each role mesh is cooked to memory once for each cook it's judged on.
        let (cold, _) = index_of(Some(&cache));
        assert_eq!(cold.map(|work| work.meshes), Some(counted(4, 0)));
        assert_eq!(index_of(Some(&cache)).0, None, "nothing changed, so the whole index is the cache's");

        // One sidecar changed: that mesh is measured again, and the other's measures are the cache's.
        set_weld_tolerance(&mannequins[0], 0.004);
        let (warm, kept_text) = index_of(Some(&cache));
        assert_eq!(warm.map(|work| work.meshes), Some(counted(2, 2)));
        // A budget alone is in no cook key, so it's the index's key that misses, and every measure is kept.
        let mut meta = meta::read(&sidecar_path(&mannequins[1])).unwrap();
        meta.budget = Some(Budget { role: Some(Role::Hero), waive: Vec::new() });
        fs::write(sidecar_path(&mannequins[1]), sapphire_serialize::to_ron(&meta).unwrap()).unwrap();
        let (rejudged, text) = index_of(Some(&cache));
        assert_eq!(rejudged.map(|work| work.meshes), Some(counted(0, 4)));
        // And the index judged it by its new role.
        let rejudged: index::AssetIndex = serde_json::from_str(&text).unwrap();
        let roles = ["a/mannequin.glb", "b/mannequin.glb"].map(|source| {
            let id = rejudged.find(source).unwrap_or_else(|| panic!("{source} is indexed"));
            rejudged.assets[&id].check.as_ref().and_then(|check| check.role.as_deref())
        });
        assert_eq!(roles, [Some(Role::Ambient.name()), Some(Role::Hero.name())]);
        let mut meta = meta::read(&sidecar_path(&mannequins[1])).unwrap();
        meta.budget = Some(Budget { role: Some(Role::Ambient), waive: Vec::new() });
        fs::write(sidecar_path(&mannequins[1]), sapphire_serialize::to_ron(&meta).unwrap()).unwrap();

        // What the cache kept is what measuring it anew finds: the index is the same bytes without one.
        let (uncached, text) = index_of(None);
        assert_eq!(uncached.map(|work| work.meshes), Some(counted(4, 0)));
        assert!(text == kept_text, "an index from kept measures is the one measured anew");
    }

    /// A costume (M6 C9) on the warm path: its worn result is judged from the measures the cache keeps of its
    /// base and its attachment, so an edit of its document measures no mesh again, an edit of its attachment's
    /// sidecar measures that attachment alone, and the kept index is the bytes of one measured anew.
    #[test]
    fn a_warm_index_judges_a_costume_from_kept_measures() {
        use sapphire_assets::variant::{AttachedDocument, CharacterVariant};

        use crate::check::{Budget, Role};
        use crate::index;

        let scratch = Scratch::new("cook_warm_variant");
        let heroine = scratch.source().join("character/heroine.vrm");
        fs::create_dir_all(heroine.parent().unwrap()).unwrap();
        fs::write(&heroine, vrm::samples::vrm1().to_glb()).unwrap();
        let mut meta =
            AssetMeta::new(meta::new_id().unwrap(), ImportSettings::for_new_sidecar(&heroine).unwrap());
        meta.budget = Some(Budget { role: Some(Role::Hero), waive: Vec::new() });
        fs::write(sidecar_path(&heroine), sapphire_serialize::to_ron(&meta).unwrap()).unwrap();
        let base = meta.id;
        let hat = scratch.add_mannequin("character/hat.glb");
        let hat_id = meta::new_id().unwrap();
        let hat_meta = AssetMeta::new(hat_id, ImportSettings::Gltf(MeshSettings::default()));
        fs::write(sidecar_path(&hat), sapphire_serialize::to_ron(&hat_meta).unwrap()).unwrap();

        // The base's slot and joint names, as the cook makes them.
        let cook = Cook::Desktop;
        let report = scratch.cook_with(cook, true);
        let cooked = |id: AssetId| &report.assets.iter().find(|asset| asset.id == id).unwrap().output;
        let slot = read_mesh(cooked(base)).materials[0].name.clone();
        let skeleton =
            Skeleton::from_cooked(&read_aligned(cooked(meta::sub_asset_id(base, SKELETON)))).unwrap();
        let joint = skeleton.names.last().unwrap().clone();

        let costume = scratch.source().join("character/costume.variant.ron");
        let write = |offset: f32| {
            let document = CharacterVariant {
                base,
                materials: Vec::new(),
                hidden: vec![slot.clone()],
                attached: vec![AttachedDocument {
                    mesh: hat_id,
                    joint: joint.clone(),
                    offset: [0.0, offset, 0.0],
                    rotation: [0.0, 0.0, 0.0, 1.0],
                }],
            };
            fs::write(&costume, sapphire_serialize::to_ron(&document).unwrap()).unwrap();
        };
        write(0.1);
        let costume_meta =
            AssetMeta::new(meta::new_id().unwrap(), ImportSettings::for_source(&costume).unwrap());
        fs::write(sidecar_path(&costume), sapphire_serialize::to_ron(&costume_meta).unwrap()).unwrap();

        let cache = scratch.dir.path().join("cache");
        let index_of = |cache: Option<&Path>| {
            let (report, out) = (scratch.cook_with(cook, cache.is_some()), scratch.out_for(cook));
            let audited = audit::write(&scratch.source(), &out, cook, cache, &report).unwrap();
            let indexed =
                index::write(&scratch.source(), &out, cook, cache, &report, &audited.audit).unwrap();
            (indexed.checked, fs::read_to_string(&indexed.path).unwrap())
        };
        let anew = |work: Option<check::Work>| work.map(|work| work.meshes.anew);

        // Cold: the base and the hat, each on both cooks.
        let (cold, text) = index_of(Some(&cache));
        assert_eq!(anew(cold), Some(4));
        let judged: index::AssetIndex = serde_json::from_str(&text).unwrap();
        let worn = judged.find("character/costume.variant.ron").expect("indexed");
        let worn = judged.assets[&worn].check.as_ref().expect("judged");
        assert_eq!((worn.role.as_deref(), worn.cooks.len()), (Some(Role::Hero.name()), 2), "{worn:?}");

        // The costume's document edited: no mesh is measured again.
        write(0.2);
        let (edited, _) = index_of(Some(&cache));
        assert_eq!(anew(edited), Some(0));
        // The hat's sidecar edited: the hat alone, on both cooks.
        set_weld_tolerance(&hat, 0.003);
        let (rehatted, kept_text) = index_of(Some(&cache));
        assert_eq!(rehatted.map(|work| work.meshes), Some(check::Counted { anew: 2, kept: 2 }));

        let (uncached, text) = index_of(None);
        assert_eq!(anew(uncached), Some(4));
        assert!(text == kept_text, "an index from kept measures is the one measured anew");
    }

    /// Every file under `root`, by its path under it, with its bytes.
    fn files_under(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
        let mut files = BTreeMap::new();
        let mut folders = vec![root.to_owned()];
        while let Some(folder) = folders.pop() {
            for entry in fs::read_dir(&folder).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    folders.push(path);
                } else {
                    files.insert(path.strip_prefix(root).unwrap().to_owned(), fs::read(&path).unwrap());
                }
            }
        }
        files
    }

    /// A cook's times (M6 C12) reach nothing it writes: two cold cooks of one tree, the second's report given
    /// other times before its audit, index and packs are written, write the same files byte for byte, and
    /// each asset and phase of the run has its time.
    #[test]
    fn a_cooks_times_reach_nothing_it_writes() {
        use std::time::Duration;

        use crate::index;
        use crate::timing::Phase;

        let scratch = Scratch::new("cook_times");
        scratch.add_hair();
        scratch.add_mannequin("samples/mannequin.glb");
        let cook = Cook::Desktop;
        let cook_into = |name: &str, times: Option<Duration>| -> (CookReport, PathBuf) {
            let (loose, packs) =
                (scratch.dir.path().join(name).join("loose"), scratch.dir.path().join(name).join("packs"));
            let cache = scratch.dir.path().join(name).join("cache");
            let options = CookOptions { cook, cache: Some(&cache), locked: false, editor: false };
            let mut report = cook_dir(&scratch.source(), &loose, &options).unwrap();
            if let Some(time) = times {
                for (_, phase) in &mut report.timings.phases {
                    *phase = time;
                }
                for asset in &mut report.timings.assets {
                    (asset.key, asset.cook) = (time, time * 2);
                }
            }
            let audited = audit::write(&scratch.source(), &loose, cook, Some(&cache), &report).unwrap();
            index::write(&scratch.source(), &loose, cook, Some(&cache), &report, &audited.audit).unwrap();
            crate::pack::pack_cooked(&report, &packs, Some(&cache)).unwrap();
            (report, scratch.dir.path().join(name))
        };
        let (first, first_dir) = cook_into("first", None);
        let (second, second_dir) = cook_into("second", Some(Duration::from_secs(3600)));

        assert_ne!(first.timings, second.timings);
        for folder in ["loose", "packs"] {
            let (a, b) = (files_under(&first_dir.join(folder)), files_under(&second_dir.join(folder)));
            if folder == "loose" {
                assert!(
                    a.contains_key(Path::new(index::FILE_NAME))
                        && a.contains_key(Path::new(audit::FILE_NAME))
                );
            }
            assert!(!a.is_empty() && a == b, "{folder}: {:?} against {:?}", a.keys(), b.keys());
        }

        let timings = &first.timings;
        assert_eq!(timings.assets.len(), first.assets.len(), "one for each asset");
        let phases: Vec<Phase> = timings.phases.iter().map(|(phase, _)| *phase).collect();
        assert_eq!(
            phases,
            [Phase::Plan, Phase::Independent, Phase::Fonts, Phase::Clips, Phase::Dependent, Phase::Checks]
        );
        assert!(first.assets.iter().all(|asset| asset.status == CookStatus::Cooked), "a cold cook");
        let mesh =
            first.assets.iter().position(|asset| asset.output.extension().unwrap() == "smesh").unwrap();
        let mesh = timings.assets[mesh];
        assert_eq!((mesh.importer, mesh.cooker), (gltf::IMPORTER.name, MESH_COOKER.name));
        assert!(mesh.key > Duration::ZERO && mesh.cook > Duration::ZERO, "{mesh:?}");
        let spent: Duration = timings.assets.iter().map(AssetTime::total).sum();
        assert!(spent <= timings.total() * 4, "on four workers at most: {spent:?} in {:?}", timings.total());
    }

    /// A playable kind whose moves, mesh, rig or graph no source under the root is fails its cook, naming the
    /// field (M5 C8), as a kind of enemy's does.
    #[test]
    fn a_playable_kind_naming_what_isnt_there_is_refused() {
        let scratch = Scratch::new("cook_playable_reference");
        let path = scratch.source().join("combat/slice.playable.ron");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, include_str!("../../../crates/sapphire_moves/test_content/slice.playable.ron"))
            .unwrap();
        let sidecar = "(type: \"sapphire::assets::AssetMeta\", version: 1, data: (id: \
                       \"0b5c1a7e-3f2d-4c8a-9e61-7d2f4a8b9c10\", importer: Playable(())))";
        fs::write(sidecar_path(&path), sidecar).unwrap();
        let options = CookOptions { cook: Cook::Desktop, cache: None, locked: false, editor: false };
        let error = cook_dir(&scratch.source(), &scratch.out(), &options).expect_err("refused");
        assert!(
            matches!(&error, CookError::PlayableReference { field, .. } if field == "moves"),
            "the first it names: {error}"
        );
    }

    /// A playable kind's looks (M6 C9) are variants of its own mesh: one of another base is refused by its field,
    /// and so is a look that isn't a variant, before anything it names cooks. The kind's mesh is a sample VRM
    /// under the slice kind's mesh ID, whose rig the kind names; its weapon is the mannequin; its moves and graph
    /// are sources that are never cooked, since the kind is refused while its keys are made.
    #[test]
    fn a_playable_kind_naming_a_variant_of_another_base_is_refused() {
        let scratch = Scratch::new("cook_playable_looks");
        let sidecar = |path: &Path, id: &str, importer: ImportSettings| {
            let meta = AssetMeta::new(id.parse::<AssetId>().unwrap(), importer);
            fs::write(sidecar_path(path), sapphire_serialize::to_ron(&meta).unwrap()).unwrap();
        };
        let heroine = scratch.source().join("character/heroine.vrm");
        let other = scratch.source().join("character/other.vrm");
        fs::create_dir_all(heroine.parent().unwrap()).unwrap();
        for (path, id) in [
            (&heroine, "6f8a81b6-29c4-485f-b161-847b001d561f"),
            (&other, "7e1d2c3b-4a59-4687-9a8b-1c2d3e4f5a6b"),
        ] {
            fs::write(path, vrm::samples::vrm1().to_glb()).unwrap();
            sidecar(path, id, ImportSettings::for_new_sidecar(path).unwrap());
        }
        let weapon = scratch.add_mannequin("character/weapon.glb");
        sidecar(
            &weapon,
            "1f2e3d4c-5b6a-4978-8a9b-0c1d2e3f4a5b",
            ImportSettings::Gltf(MeshSettings::default()),
        );
        for (file, id) in [
            ("z/kind.moves.ron", "5d2c9a61-0f3e-4b7a-9c1d-2e8f6a4b3c10"),
            ("z/kind.animgraph.ron", "6a5f4e3d-2c1b-4a09-8f7e-6d5c4b3a2910"),
        ] {
            let path = scratch.source().join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, "()").unwrap();
            sidecar(&path, id, ImportSettings::for_source(&path).unwrap());
        }
        let variant = scratch.source().join("character/summer.variant.ron");
        let document = sapphire_assets::variant::CharacterVariant {
            base: "7e1d2c3b-4a59-4687-9a8b-1c2d3e4f5a6b".parse().unwrap(),
            materials: Vec::new(),
            hidden: Vec::new(),
            attached: Vec::new(),
        };
        fs::write(&variant, sapphire_serialize::to_ron(&document).unwrap()).unwrap();
        let variant_id = "0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d";
        sidecar(&variant, variant_id, ImportSettings::for_source(&variant).unwrap());

        let kind = scratch.source().join("combat/kind.playable.ron");
        fs::create_dir_all(kind.parent().unwrap()).unwrap();
        sidecar(&kind, "0b5c1a7e-3f2d-4c8a-9e61-7d2f4a8b9c10", ImportSettings::for_source(&kind).unwrap());
        let slice = include_str!("../../../crates/sapphire_moves/test_content/slice.playable.ron");
        let options = CookOptions { cook: Cook::Desktop, cache: None, locked: false, editor: false };
        let refused = |look: &str| {
            let text = slice.replacen("version: 1", "version: 4", 1).replacen(
                "look: (",
                &format!("looks: [\"{look}\"], look: ("),
                1,
            );
            fs::write(&kind, text).unwrap();
            cook_dir(&scratch.source(), &scratch.out(), &options).expect_err("refused")
        };
        let error = refused(variant_id);
        assert!(
            matches!(&error, CookError::PlayableLookBase { field, .. } if field == "looks[0]"),
            "a variant of another base: {error}"
        );
        assert!(error.to_string().contains("isn't the kind's `look.mesh`"), "{error}");
        assert_eq!(crate::refusal::Refusal::of_cook(&error).field.as_deref(), Some("looks[0]"));
        let error = refused("1f2e3d4c-5b6a-4978-8a9b-0c1d2e3f4a5b");
        assert!(
            matches!(&error, CookError::PlayableReference { field, what: "a variant document", .. } if field == "looks[0]"),
            "a mesh isn't a look: {error}"
        );

        // The VRM passed the rig reference above. Neither authored character format below produces
        // that sub-asset, even with the same mesh ID and a skeleton.
        fs::remove_file(&heroine).unwrap();
        fs::remove_file(sidecar_path(&heroine)).unwrap();
        for fixture in ["character/test_character.glb", "fbx/test_character.fbx"] {
            let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures").join(fixture);
            let model = scratch.source().join("character").join(source.file_name().unwrap());
            fs::copy(source, &model).unwrap();
            sidecar(
                &model,
                "6f8a81b6-29c4-485f-b161-847b001d561f",
                ImportSettings::for_new_sidecar(&model).unwrap(),
            );
            let error = refused(variant_id);
            assert!(matches!(&error, CookError::PlayableReference { field, .. } if field == "look.rig"));
            assert!(error.to_string().contains("VRM"), "{error}");
            fs::remove_file(&model).unwrap();
            fs::remove_file(sidecar_path(&model)).unwrap();
        }
    }

    #[test]
    fn a_material_recooks_when_a_texture_it_references_changes() {
        let scratch = Scratch::new("cook_material_dependencies");
        let hair = scratch.add_hair();
        let first = scratch.cook();
        assert!(statuses(&scratch.cook()).iter().all(|&status| status == CookStatus::UpToDate));

        // New ramp pixels: the ramp and the material (whose key holds the ramp's) recook; the
        // other textures don't.
        let ramp = scratch.add_texture("hair/ramp.png", RAMP, TextureClass::Ramp(RampSettings::default()), 9);
        let report = scratch.cook();
        assert_eq!(asset(&report, &ramp).status, CookStatus::Cooked);
        assert_eq!(asset(&report, &hair).status, CookStatus::Cooked);
        assert_ne!(asset(&report, &hair).key, asset(&first, &hair).key);
        let albedo = scratch.source().join("hair/albedo.png");
        assert_eq!(asset(&report, &albedo).status, CookStatus::UpToDate);

        // A texture that disappears fails the material, cached or not.
        fs::remove_file(&ramp).unwrap();
        fs::remove_file(sidecar_path(&ramp)).unwrap();
        let error = scratch_error(&scratch);
        let CookError::Material { path, source } = &error else { panic!("{error:?}") };
        assert_eq!(path, &hair);
        assert!(matches!(**source, MaterialCookError::MissingTexture { slot: "ramp", .. }), "{source}");
    }

    #[test]
    fn material_references_must_be_textures_of_the_right_class() {
        let scratch = Scratch::new("cook_material_references");
        scratch.add_hair();
        let mannequin = scratch.add_mannequin("mannequin.glb");
        let mesh = "a1b2c3d4-0000-4000-8000-000000000005";
        write_sidecar(&mannequin, mesh, ImportSettings::Gltf(MeshSettings::default()));
        let error_for = |ramp: AssetId| {
            scratch.add_material("hair/hair.material.ron", HAIR, &hair_material(ramp));
            let CookError::Material { source, .. } = scratch_error(&scratch) else {
                panic!("a material error")
            };
            *source
        };
        let error = error_for(id(ALBEDO));
        assert!(
            matches!(&error, MaterialCookError::WrongClass { slot: "ramp", class: "color", .. }),
            "{error}"
        );
        assert!(error.to_string().contains("needs a ramp"), "{error}");
        assert!(matches!(error_for(id(mesh)), MaterialCookError::NotATexture { slot: "ramp", .. }));
        let unknown = id("a1b2c3d4-0000-4000-8000-0000000000ff");
        assert!(matches!(error_for(unknown), MaterialCookError::MissingTexture { id, .. } if id == unknown));

        // A ramp that doesn't have A7's 16 rows.
        scratch.add_material("hair/hair.material.ron", HAIR, &hair_material(id(RAMP)));
        let ramp = scratch.source().join("hair/ramp.png");
        ::image::RgbaImage::new(16, 8).save_with_format(&ramp, ::image::ImageFormat::Png).unwrap();
        let CookError::Material { source, .. } = scratch_error(&scratch) else { panic!("a material error") };
        assert!(matches!(*source, MaterialCookError::RampRows { height: 8 }), "{source}");
    }

    #[test]
    fn mesh_sidecars_bind_slots_to_material_documents() {
        let scratch = Scratch::new("cook_material_bindings");
        scratch.add_hair();
        let mannequin = scratch.add_mannequin("mannequin.glb");
        let mut settings = MeshSettings::default();
        let bind = |settings: &MeshSettings| {
            let sidecar = sidecar_path(&mannequin);
            let id = meta::read(&sidecar).map_or_else(|_| meta::new_id().unwrap(), |meta| meta.id);
            let meta = AssetMeta::new(id, ImportSettings::Gltf(settings.clone()));
            fs::write(sidecar, sapphire_serialize::to_ron(&meta).unwrap()).unwrap();
        };
        settings.materials.insert("Hair".into(), id(HAIR));
        bind(&settings);
        scratch.cook();
        let mesh = read_mesh(&scratch.out().join("mannequin.smesh"));
        for slot in &mesh.materials {
            match (&slot.material, slot.name.as_str()) {
                (SlotMaterial::Asset(bound), "Hair") => assert_eq!(*bound, id(HAIR)),
                (SlotMaterial::Embedded(_), name) => assert_ne!(name, "Hair"),
                (other, name) => panic!("slot {name}: {other:?}"),
            }
        }
        assert_eq!(mesh.materials.len(), 5);

        settings.materials.insert("Cape".into(), id(HAIR));
        bind(&settings);
        let error = scratch_error(&scratch);
        assert!(
            matches!(&error, CookError::MaterialSlot { source: MaterialSlotError::UnknownSlot { name, .. }, .. } if name == "Cape"),
            "{error:?}"
        );
        settings.materials.remove("Cape");
        settings.materials.insert("Skin".into(), id(ALBEDO));
        bind(&settings);
        let error = scratch_error(&scratch);
        assert!(matches!(&error, CookError::NotAMaterial { slot, .. } if slot == "Skin"), "{error:?}");
    }

    #[test]
    fn reports_bad_inputs_with_their_paths() {
        let scratch = Scratch::new("cook_errors");
        fs::create_dir_all(scratch.source()).unwrap();
        fs::write(scratch.source().join("model.gltf"), "{}").unwrap();
        scratch.add_mannequin("model.glb");
        let error = scratch_error(&scratch);
        assert!(matches!(error, CookError::OutputCollision { .. }), "{error:?}");

        fs::remove_file(scratch.source().join("model.glb")).unwrap();
        fs::remove_file(sidecar_path(&scratch.source().join("model.glb"))).unwrap();
        let error = scratch_error(&scratch);
        assert!(
            matches!(&error, CookError::Import { path, .. } if path.ends_with("model.gltf")),
            "{error:?}"
        );

        let error = cook_mesh(Path::new("model.obj"), &MeshSettings::default(), Cook::Desktop).unwrap_err();
        assert!(matches!(error, CookError::UnsupportedSource { .. }));
    }

    /// The FBX importer's fixtures (`tools/blender/fbx_fixtures.py`), by file name.
    fn fbx_fixture(name: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/fbx").join(name)
    }

    #[test]
    fn fbx_sources_cook_as_their_gltf_twins_do() {
        let scratch = Scratch::new("cook_fbx");
        let add = |name: &str| {
            let path = scratch.source().join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::copy(fbx_fixture(Path::new(name).file_name().unwrap().to_str().unwrap()), &path).unwrap();
            path
        };
        let pairs = ["static_multi", "skinned_morph"]
            .map(|name| (add(&format!("fbx/{name}.fbx")), add(&format!("gltf/{name}.glb"))));
        for cook in Cook::ALL {
            let report = scratch.cook_with(cook, false);
            for (fbx, gltf) in &pairs {
                assert!(matches!(meta::read(&sidecar_path(fbx)).unwrap().importer, ImportSettings::Fbx(_)));
                let (fbx_mesh, gltf_mesh) =
                    (read_mesh(&asset(&report, fbx).output), read_mesh(&asset(&report, gltf).output));
                // The same vertices and triangles, through the same bake, LODs and packing.
                assert_eq!(fbx_mesh.streams.len(), gltf_mesh.streams.len(), "{cook}: {}", fbx.display());
                let triangles = |mesh: &Mesh| -> Vec<u32> {
                    mesh.lods
                        .iter()
                        .map(|lod| lod.submeshes.iter().map(|s| s.index_count / 3).sum())
                        .collect()
                };
                assert_eq!(triangles(&fbx_mesh), triangles(&gltf_mesh), "{cook}: {}", fbx.display());
                let slots = |mesh: &Mesh| -> Vec<String> {
                    let mut names: Vec<String> =
                        mesh.materials.iter().map(|slot| slot.name.clone()).collect();
                    names.sort();
                    names
                };
                assert_eq!(slots(&fbx_mesh), slots(&gltf_mesh));
                let joints = |source: &Path| -> Vec<String> {
                    let id = meta::sub_asset_id(meta::read(&sidecar_path(source)).unwrap().id, SKELETON);
                    let cooked = report.assets.iter().find(|asset| asset.id == id);
                    cooked.map_or(Vec::new(), |asset| {
                        Skeleton::from_cooked(&read_aligned(&asset.output)).unwrap().names
                    })
                };
                assert_eq!(joints(fbx), joints(gltf));
                let targets = |mesh: &Mesh| -> Vec<String> {
                    let mut names: Vec<String> = mesh.morph_targets.iter().map(|t| t.name.clone()).collect();
                    names.sort();
                    names
                };
                assert_eq!(targets(&fbx_mesh), targets(&gltf_mesh));
            }
        }
    }

    #[test]
    fn sources_whose_sidecars_say_so_are_not_cooked() {
        let scratch = Scratch::new("cook_uncooked");
        let source = scratch.add_mannequin("props/mannequin.glb");
        let output = scratch.out().join("props/mannequin.smesh");
        scratch.cook();
        assert!(output.exists());
        let sidecar = sidecar_path(&source);
        let text = fs::read_to_string(&sidecar).unwrap();
        assert!(!text.contains("cook:"), "written only when false: {text}");

        let mut meta = meta::read(&sidecar).unwrap();
        meta.cook = false;
        fs::write(&sidecar, sapphire_serialize::to_ron(&meta).unwrap()).unwrap();
        assert!(fs::read_to_string(&sidecar).unwrap().contains("cook: false"));
        let report = scratch.cook();
        assert!(report.assets.is_empty());
        assert_eq!((report.uncooked, report.removed), (vec![source.clone()], vec![output.clone()]));
        assert!(!output.exists());
        // It keeps its ID, and a locked cook still needs its sidecar.
        assert_eq!(meta::read(&sidecar).unwrap().id, meta.id);
        fs::remove_file(&sidecar).unwrap();
        let options = CookOptions { cook: Cook::Desktop, cache: None, locked: true, editor: false };
        let error = cook_dir(&scratch.source(), &scratch.out(), &options).unwrap_err();
        assert!(matches!(error, CookError::Meta(MetaError::Missing { .. })), "{error:?}");

        // Nothing may reference it: a slot bound to an uncooked material fails as a missing one.
        scratch.add_hair();
        let hair = scratch.source().join("hair/hair.material.ron");
        let mut hair_meta = meta::read(&sidecar_path(&hair)).unwrap();
        hair_meta.cook = false;
        fs::write(sidecar_path(&hair), sapphire_serialize::to_ron(&hair_meta).unwrap()).unwrap();
        let mut settings = MeshSettings::default();
        settings.materials.insert("Hair".into(), id(HAIR));
        let bound = AssetMeta::new(meta.id, ImportSettings::Gltf(settings));
        fs::write(&sidecar, sapphire_serialize::to_ron(&bound).unwrap()).unwrap();
        let error = scratch_error(&scratch);
        assert!(matches!(&error, CookError::NotAMaterial { slot, .. } if slot == "Hair"), "{error:?}");
    }

    /// A collider document with one box, named `name`, reaching `half_extent` along x each way.
    fn collider_document(name: &str, half_extent: f32) -> String {
        format!(
            r#"(
                type: "sapphire::colliders::ColliderDocument",
                version: 1,
                data: (colliders: [
                    (name: "{name}", shape: Box(half_extents: ({half_extent}, 0.5, 5.0)), position: (0.0, -0.5, 0.0)),
                ]),
            )"#
        )
    }

    #[test]
    fn collider_documents_cook_and_pack() {
        let scratch = Scratch::new("cook_colliders");
        let source = scratch.source().join("zones/arena.colliders.ron");
        fs::create_dir_all(source.parent().unwrap()).unwrap();
        fs::write(&source, collider_document("ground", 5.0)).unwrap();

        let report = scratch.cook();
        assert_eq!(report.created_sidecars, [sidecar_path(&source)]);
        assert!(fs::read_to_string(sidecar_path(&source)).unwrap().contains("Colliders"));
        let output = scratch.out().join("zones/arena.scol");
        assert_eq!(asset(&report, &source).output, output);
        let cooked = read_aligned(&output);
        assert_eq!(ColliderSet::read(&cooked).unwrap().id_of("ground"), Some(0));
        assert_eq!(crate::pack::kind(&output), Some(AssetKind::Colliders));

        // Unchanged, it comes from the cache; changed, it cooks again under the same ID.
        assert_eq!(statuses(&scratch.cook()), [CookStatus::UpToDate]);
        let id = report.assets[0].id;
        fs::write(&source, collider_document("ground", 6.0)).unwrap();
        let report = scratch.cook();
        assert_eq!(statuses(&report), [CookStatus::Cooked]);
        assert_eq!(report.assets[0].id, id);
    }

    #[test]
    fn a_removed_collider_documents_output_is_pruned() {
        let scratch = Scratch::new("cook_colliders_pruned");
        let source = scratch.source().join("arena.colliders.ron");
        fs::create_dir_all(scratch.source()).unwrap();
        fs::write(&source, collider_document("ground", 5.0)).unwrap();
        scratch.cook();
        let output = scratch.out().join("arena.scol");
        assert!(output.exists());

        fs::remove_file(&source).unwrap();
        fs::remove_file(sidecar_path(&source)).unwrap();
        let report = scratch.cook();
        assert!(!output.exists());
        assert!(report.removed.contains(&output), "{:?}", report.removed);
    }

    /// The list the prune goes by once missed `.sgraph`, so a graph removed from the content stayed in
    /// the output and in the next pack.
    #[test]
    fn a_stale_output_of_every_kind_is_pruned() {
        let scratch = Scratch::new("cook_stale_of_every_kind");
        fs::create_dir_all(scratch.source()).unwrap();
        fs::create_dir_all(scratch.out()).unwrap();
        let stale = AssetKind::ALL.map(|kind| scratch.out().join(format!("gone.{}", kind.extension())));
        for path in &stale {
            fs::write(path, b"stale").unwrap();
        }
        let report = scratch.cook();
        for path in &stale {
            assert!(!path.exists(), "{}", path.display());
            assert!(report.removed.contains(path), "{:?}", report.removed);
        }
    }

    #[test]
    fn a_locked_cook_needs_a_collider_documents_sidecar() {
        let scratch = Scratch::new("cook_colliders_locked");
        let source = scratch.source().join("arena.colliders.ron");
        fs::create_dir_all(scratch.source()).unwrap();
        fs::write(&source, collider_document("ground", 5.0)).unwrap();
        let locked = CookOptions { cook: Cook::Desktop, cache: None, locked: true, editor: false };
        let error = cook_dir(&scratch.source(), &scratch.out(), &locked).unwrap_err();
        assert!(
            matches!(&error, CookError::Meta(MetaError::Missing { sources }) if *sources == [source.clone()])
        );
        assert!(!sidecar_path(&source).exists());

        // With its sidecar written, the locked cook runs.
        scratch.cook();
        assert!(cook_dir(&scratch.source(), &scratch.out(), &locked).is_ok());
    }

    /// A `.luau` cooks to what a pack's reader takes, and a change to it changes what's cooked; its
    /// neighbouring `.d.luau`, for an editor, isn't a source; and a script that breaks a rule stops the cook,
    /// naming it, as anything else broken does.
    #[test]
    fn a_luau_source_cooks_to_a_script_or_stops_the_cook() {
        let scratch = Scratch::new("cook_script");
        let source = scratch.source().join("boss/phases.luau");
        fs::create_dir_all(source.parent().unwrap()).unwrap();
        fs::write(&source, "return { on_phase = function(actor) sapphire.mark(actor) end }").unwrap();
        fs::write(source.with_file_name("sapphire.d.luau"), "declare sapphire: {}\n").unwrap();

        let report = scratch.cook();
        assert_eq!(report.created_sidecars, [sidecar_path(&source)], "only the script's");
        let [asset] = report.assets.as_slice() else { panic!("{:?}", report.assets) };
        assert_eq!(asset.output.extension().unwrap(), SCRIPT_EXTENSION);
        let cooked = read_aligned(&asset.output);
        assert!(!ScriptChunk::read(&cooked).unwrap().bytecode.is_empty());
        assert_eq!(AssetKind::Script.references(&cooked).unwrap(), []);
        let first = asset.output_hash;

        fs::write(&source, "return { on_phase = function(actor) sapphire.mark(actor + 1) end }").unwrap();
        assert_ne!(scratch.cook().assets[0].output_hash, first, "other meaning, other bytes");

        fs::write(&source, "return { on_phase = function(actor) sapphire.mark(actor ^ 2.5) end }").unwrap();
        let error = cook_dir(
            &scratch.source(),
            &scratch.out(),
            &CookOptions { cook: Cook::Desktop, cache: None, locked: false, editor: false },
        )
        .unwrap_err();
        assert!(matches!(&error, CookError::Script { path, .. } if *path == source), "{error:?}");
    }

    /// A power by a local that changes cooked at the script stage's version 1. The game refuses that chunk now,
    /// so a cache that still holds one doesn't answer for it: the cook says what's wrong.
    #[test]
    fn a_script_cached_before_its_power_was_refused_stops_the_cook() {
        let scratch = Scratch::new("cook_script_cached");
        let source = scratch.source().join("phases.luau");
        fs::create_dir_all(scratch.source()).unwrap();
        let text = "return { hook = function(x) local n = 2 local y = x ^ n n = 5 return y + n end }";
        fs::write(&source, text).unwrap();
        let settings = ImportSettings::Script(ScriptSettings {});
        let mut recipe = Recipe::for_settings(&settings);
        recipe.cooker.version = 1;
        let key = CacheKey::new(&KeyInputs {
            source: blake3::hash(text.as_bytes()),
            recipe: &recipe,
            settings: &settings,
            cook: Cook::Desktop,
            dependencies: &[],
        });
        let bytecode = compile_unchecked(text, SHIPPING_LEVEL).unwrap();
        let cooked = ScriptChunk { bytecode }.to_cooked().unwrap();
        Cache::new(scratch.dir.path().join("cache")).put(&key, &cooked).unwrap();

        let (result, _) = finish_after(&scratch, &source, settings, || {});
        let error = result.unwrap_err();
        assert!(matches!(&error, CookError::Script { path, .. } if *path == source), "{error:?}");
    }

    #[test]
    fn a_malformed_collider_document_names_its_file_and_its_entry() {
        let scratch = Scratch::new("cook_colliders_malformed");
        let source = scratch.source().join("arena.colliders.ron");
        fs::create_dir_all(scratch.source()).unwrap();
        fs::write(&source, collider_document("the_bad_wall", -1.0)).unwrap();
        let error = scratch_error(&scratch);
        assert!(matches!(&error, CookError::Colliders { path, .. } if *path == source), "{error:?}");
        let message = format!("{:#}", anyhow::Error::from(error));
        assert!(message.contains("arena.colliders.ron"), "{message}");
        assert!(message.contains("collider `the_bad_wall`: half extent -1"), "{message}");

        // Syntax too, with where it went wrong.
        fs::write(
            &source,
            "(type: \"sapphire::colliders::ColliderDocument\", version: 1, data: (colliders: [(",
        )
        .unwrap();
        let message = format!("{:#}", anyhow::Error::from(scratch_error(&scratch)));
        assert!(message.contains("arena.colliders.ron") && message.contains("1:"), "{message}");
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

    /// An ILM map document whose shadow bias is `image` (relative to the document), its other
    /// channels constant.
    fn ilm_document(image: &str) -> String {
        format!(
            r#"(type: "sapphire::pipeline::IlmMap", version: 1, data: (shadow_bias: Image(path: "{image}")))"#
        )
    }

    /// A 4 × 4 gray PNG at `path`.
    fn add_mask(path: &Path) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        ::image::GrayImage::from_pixel(4, 4, ::image::Luma([128])).save(path).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn cooks_stay_inside_their_content_root() {
        // Review AP-004: a link under the root is refused before anything is created or cooked.
        let scratch = Scratch::new("cook_root");
        let mannequin = scratch.add_mannequin("a.glb");
        let outside = scratch.dir.path().join("outside");
        add_mask(&outside.join("bias.png"));
        let link = scratch.source().join("linked");
        std::os::unix::fs::symlink("../outside", &link).unwrap();
        let error = scratch_error(&scratch);
        assert!(matches!(&error, CookError::Meta(MetaError::Symlink { path }) if *path == link), "{error:?}");
        assert_eq!(listing(&outside), ["bias.png"], "no sidecar outside the root");
        assert!(!sidecar_path(&mannequin).exists() && !scratch.out().exists());

        // A map may name an image outside the root by a `..` path: the cook reads it, as an input
        // of the map's asset, and creates nothing there.
        fs::remove_file(&link).unwrap();
        let map = scratch.source().join("maps/body.ilm.ron");
        fs::create_dir_all(map.parent().unwrap()).unwrap();
        fs::write(&map, ilm_document("../../outside/bias.png")).unwrap();
        let report = scratch.cook();
        assert_eq!(report.created_sidecars, [sidecar_path(&mannequin), sidecar_path(&map)]);
        assert_eq!(asset(&report, &map).output, scratch.out().join("maps/body.ilm.ktx2"));
        assert_eq!(listing(&outside), ["bias.png"]);
    }

    #[test]
    fn outputs_that_differ_only_in_case_are_refused() {
        // Review AP-002: `tex.png` and `TEX.tga` cook to `tex.ktx2` and `TEX.ktx2`, one file where
        // case doesn't count, so the second overwrote the first and the report's hash went stale.
        let scratch = Scratch::new("cook_case");
        let color = || TextureClass::Color(ColorSettings::default());
        let lower = scratch.add_texture("props/tex.png", ALBEDO, color(), 1);
        scratch.cook();
        let out = scratch.out().join("props");
        let cooked = fs::read(out.join("tex.ktx2")).unwrap();
        let upper = scratch.source().join("props/TEX.tga");
        ::image::RgbaImage::from_pixel(16, 16, ::image::Rgba([9, 8, 7, 255]))
            .save_with_format(&upper, ::image::ImageFormat::Tga)
            .unwrap();
        write_sidecar(&upper, RAMP, ImportSettings::Texture(TextureSettings::from(color())));
        let error = scratch_error(&scratch);
        let CookError::CaseCollision { first, second, outputs } = &error else { panic!("{error:?}") };
        assert_eq!((first, second), (&upper, &lower), "both sources are named, in tree order");
        assert_eq!(outputs, &[out.join("TEX.ktx2"), out.join("tex.ktx2")]);
        assert!(error.to_string().contains("differ only in case"), "{error}");
        assert_eq!(listing(&out), ["tex.ktx2"], "no output is written or removed");
        assert_eq!(fs::read(out.join("tex.ktx2")).unwrap(), cooked);

        // One source renamed only in case still cooks, its output renamed with it.
        fs::remove_file(&upper).unwrap();
        fs::remove_file(sidecar_path(&upper)).unwrap();
        let renamed = scratch.source().join("props/Tex.png");
        fs::rename(&lower, &renamed).unwrap();
        fs::rename(sidecar_path(&lower), sidecar_path(&renamed)).unwrap();
        let report = scratch.cook();
        assert_eq!(asset(&report, &renamed).output, out.join("Tex.ktx2"));
        assert_eq!(listing(&out), ["Tex.ktx2"]);
        assert_eq!(fs::read(out.join("Tex.ktx2")).unwrap(), cooked);
    }

    #[test]
    fn maps_that_dont_cook_are_not_checked() {
        // Review BR-001: a map whose sidecar says `cook: false` was parsed and its inputs checked
        // before the flag was read, so a draft or broken map failed the whole cook.
        let scratch = Scratch::new("cook_uncooked_maps");
        let map = scratch.source().join("maps/body.ilm.ron");
        fs::create_dir_all(map.parent().unwrap()).unwrap();
        let mut meta = AssetMeta::new(
            id(HAIR),
            ImportSettings::CharacterMap(MapKind::Ilm.default_settings(), MaxSize::NONE),
        );
        meta.cook = false;
        let write_meta = |meta: &AssetMeta| {
            fs::write(sidecar_path(&map), sapphire_serialize::to_ron(meta).unwrap()).unwrap();
        };
        write_meta(&meta);

        // A document that doesn't parse.
        fs::write(&map, "not a map").unwrap();
        let report = scratch.cook();
        assert!(report.assets.is_empty());
        assert_eq!(report.uncooked, std::slice::from_ref(&map));

        // One naming a missing image and an image with a sidecar of its own: the images it names
        // without sidecars stay out of the cook rather than become textures, and those with
        // sidecars cook as the assets they are.
        let bias = scratch.source().join("maps/bias.png");
        add_mask(&bias);
        let ids =
            scratch.add_texture("maps/ids.png", ALBEDO, TextureClass::Color(ColorSettings::default()), 1);
        let document = r#"(type: "sapphire::pipeline::IlmMap", version: 1, data: (
            specular_mask: Image(path: "missing.png"),
            shadow_bias: Image(path: "bias.png"),
            specular_threshold: Image(path: "ids.png"),
        ))"#;
        fs::write(&map, document).unwrap();
        let report = scratch.cook();
        assert_eq!(report.assets.iter().map(|asset| &asset.source).collect::<Vec<_>>(), [&ids]);
        assert_eq!(report.uncooked, std::slice::from_ref(&map));
        assert!(report.created_sidecars.is_empty() && !sidecar_path(&bias).exists());

        // Cooked again, the map is checked again.
        meta.cook = true;
        write_meta(&meta);
        let error = scratch_error(&scratch);
        assert!(matches!(&error, CookError::Map { path, .. } if *path == map), "{error:?}");

        // A locked cook still needs the map's sidecar.
        fs::write(&map, ilm_document("bias.png")).unwrap();
        assert!(asset(&scratch.cook(), &map).output.exists());
        fs::remove_file(sidecar_path(&map)).unwrap();
        let options = CookOptions { cook: Cook::Desktop, cache: None, locked: true, editor: false };
        let error = cook_dir(&scratch.source(), &scratch.out(), &options).unwrap_err();
        assert!(
            matches!(&error, CookError::Meta(MetaError::Missing { sources }) if *sources == [map.clone()]),
            "{error:?}"
        );
    }
    /// Moves the last change of every file under `dirs` an hour back, as for a tree saved long before its cook.
    fn saved_long_ago(dirs: &[&Path]) {
        for dir in dirs {
            for path in files_under(dir).keys() {
                let file = fs::File::options().write(true).open(dir.join(path)).unwrap();
                let modified = file.metadata().unwrap().modified().unwrap();
                file.set_modified(modified - std::time::Duration::from_secs(3600)).unwrap();
            }
        }
    }

    impl Scratch {
        /// Cooks the desktop tree into `out` and packs it into `packs`, as `cook --packs` does, with the store at
        /// `cache` held for the run, recooking hits as `verify` asks: the cook's report, and the store's hashing
        /// once the packer has had its turn.
        fn cook_and_pack(
            &self,
            out: &Path,
            packs: &Path,
            cache: Option<&Path>,
            verify: Option<VerifyHits>,
        ) -> Result<(CookReport, Hashing), CookError> {
            let store = cache.map(Cache::new);
            let options = CookOptions { cook: Cook::Desktop, cache, locked: false, editor: false };
            let report = cook_dir_checked(&self.source(), out, &options, 2, &|_| {}, verify)?;
            crate::pack::pack_cooked(&report, packs, cache).unwrap();
            let hashing = store.map_or_else(Hashing::default, |store| {
                store.save_stats().unwrap();
                store.stats().hashing()
            });
            Ok((report, hashing))
        }
    }

    /// M6 C11's promise: the stat cache and pruning change no byte a cook writes, and with the stat cache warm, a
    /// cook of nothing new, its packing included, hashes only the sources it reads and no output: each image, for
    /// its header as it's planned; the glTF, as it's planned and again for the files it names; the material's
    /// document, for its key.
    #[test]
    fn the_stat_cache_and_pruning_change_no_byte_and_a_warm_cook_hashes_only_what_it_reads() {
        let scratch = Scratch::new("cook_stat_cache");
        scratch.add_hair();
        scratch.add_mannequin("mannequin.glb");
        let root = scratch.dir.path();
        let (cache, out, packs) = (root.join("cache"), scratch.out(), root.join("packs"));
        let cook = |out: &Path, packs: &Path, cache| scratch.cook_and_pack(out, packs, cache, None).unwrap();
        let statuses =
            |report: &CookReport| report.assets.iter().map(|asset| asset.status).collect::<HashSet<_>>();

        let (cold, _) = cook(&out, &packs, Some(&cache));
        assert_eq!(statuses(&cold), HashSet::from([CookStatus::Cooked]));
        assert!(cache.join(STAT_FILE).exists());
        let (loose, packed) = (files_under(&out), files_under(&packs));
        // What a cook writes was written within the stat file's second, so the next cook hashes it again; one
        // saved long ago it knows by its stat.
        saved_long_ago(&[&scratch.source(), &out, &packs]);
        let (relearned, _) = cook(&out, &packs, Some(&cache));
        assert_eq!(statuses(&relearned), HashSet::from([CookStatus::UpToDate]));
        assert!(relearned.hashing.sources.files > 0, "{:?}", relearned.hashing);
        let (warm, hashing) = cook(&out, &packs, Some(&cache));
        assert_eq!(statuses(&warm), HashSet::from([CookStatus::UpToDate]));
        let size = |name: &str| fs::metadata(scratch.source().join(name)).unwrap().len();
        let images = ["hair/albedo.png", "hair/ramp.png", "hair/mask.png"].map(size).iter().sum::<u64>();
        // Each file read is hashed once, though the plan and then the key read the mannequin.
        let read = (5, images + size("mannequin.glb") + size("hair/hair.material.ron"), 0);
        let counts =
            |hashing: &Hashing| (hashing.sources.files, hashing.sources.bytes, hashing.outputs.files);
        assert_eq!(counts(&warm.hashing), read, "{:?}", warm.hashing);
        assert_eq!(counts(&hashing), read, "nor does packing hash more: {hashing:?}");
        assert!(hashing.sources.by_stat > 0 && hashing.outputs.by_stat > 0, "{hashing:?}");
        assert_eq!(files_under(&out), loose);
        assert_eq!(files_under(&packs), packed);

        // Without a store, so without a stat cache, the same bytes.
        let (bare_out, bare_packs) = (root.join("bare/out"), root.join("bare/packs"));
        cook(&bare_out, &bare_packs, None);
        assert_eq!(files_under(&bare_out), loose);
        assert_eq!(files_under(&bare_packs), packed);

        // From a store pruned to nothing, the same bytes: what was pruned cooks again.
        let pruned = Cache::new(&cache).prune(0).unwrap();
        assert!(pruned.entries > 0 && pruned.used == 0, "{pruned:?}");
        let (after, _) = cook(&out, &packs, Some(&cache));
        assert!(statuses(&after).contains(&CookStatus::Cooked));
        assert_eq!(files_under(&out), loose);
        assert_eq!(files_under(&packs), packed);
    }

    /// A save that keeps a file's size and time to the nanosecond, at a time not before the stat file's own, is
    /// seen: such an entry is racy, so the file is hashed again.
    #[test]
    fn a_save_within_the_stat_files_time_keeping_size_and_time_is_cooked() {
        const OTHER_ALBEDO: &str = "a1b2c3d4-0000-4000-8000-0000000000a1";
        let scratch = Scratch::new("cook_stat_racy");
        scratch.add_hair();
        let color = TextureClass::Color(ColorSettings::default());
        scratch.add_texture("hair/other.png", OTHER_ALBEDO, color, 9);
        let root = scratch.dir.path();
        let (cache, out, packs) = (root.join("cache"), scratch.out(), root.join("packs"));
        let mut other = hair_material(id(RAMP));
        other.base_color_map = Some(id(OTHER_ALBEDO));
        let first = sapphire_serialize::to_ron(&hair_material(id(RAMP))).unwrap();
        let second = sapphire_serialize::to_ron(&other).unwrap();
        assert_eq!(first.len(), second.len());
        let material = scratch.source().join("hair/hair.material.ron");
        let modified = fs::metadata(&material).unwrap().modified().unwrap();
        let later = modified + std::time::Duration::from_secs(120);
        let save = |text: &str| {
            fs::write(&material, text).unwrap();
            fs::File::options().write(true).open(&material).unwrap().set_modified(later).unwrap();
        };
        save(&first);
        let (report, _) = scratch.cook_and_pack(&out, &packs, Some(&cache), None).unwrap();
        let cooked =
            |report: &CookReport| report.assets.iter().find(|asset| asset.id == id(HAIR)).cloned().unwrap();
        let before = cooked(&report);
        save(&second);
        assert_eq!(fs::metadata(&material).unwrap().modified().unwrap(), later);
        let (report, _) = scratch.cook_and_pack(&out, &packs, Some(&cache), None).unwrap();
        let after = cooked(&report);
        assert_eq!(after.status, CookStatus::Cooked);
        assert_ne!(after.output_hash, before.output_hash);
    }

    /// `cook --verify-hits` finds a stage whose output changed without its version moving, whether the hit
    /// came from the store or was up to date.
    #[test]
    fn verifying_hits_finds_a_forgotten_version_bump() {
        const LONE: &str = "a1b2c3d4-0000-4000-8000-0000000000b1";
        let scratch = Scratch::new("cook_verify_hits");
        scratch.add_hair();
        let color = TextureClass::Color(ColorSettings::default());
        let lone = scratch.add_texture("lone.png", LONE, color, 7);
        let root = scratch.dir.path();
        let (cache, out, packs) = (root.join("cache"), scratch.out(), root.join("packs"));
        let cook = |verify| scratch.cook_and_pack(&out, &packs, Some(&cache), verify);
        let (cold, _) = cook(Some(VerifyHits { count: 100, seed: 1 })).unwrap();
        assert_eq!(cold.verified, 0, "a cold cook has no hits");
        let (all, _) = cook(Some(VerifyHits { count: 100, seed: 1 })).unwrap();
        assert_eq!(all.verified, all.assets.len());
        let (two, _) = cook(Some(VerifyHits { count: 2, seed: 1 })).unwrap();
        assert_eq!(two.verified, 2);

        // The store holds what an older cooker made of the lone texture, and the cooker's version didn't move:
        // here, another texture's bytes under its key.
        let asset = |report: &CookReport, wanted: &str| {
            report.assets.iter().find(|asset| asset.id == id(wanted)).cloned().unwrap()
        };
        let (lone_asset, albedo) = (asset(&all, LONE), asset(&all, ALBEDO));
        let stale = fs::read(&albedo.output).unwrap();
        Cache::new(&cache).put(&lone_asset.key, &stale).unwrap();
        let caught = |error: CookError| match error {
            CookError::StaleStage { path, output, importer, cooker } => {
                assert_eq!((path, output), (lone.clone(), lone_asset.output.clone()));
                assert_eq!((importer, cooker), (image::IMPORTER, texture::COOKER));
            }
            other => panic!("{other:?}"),
        };
        // From the store: its output is gone.
        fs::remove_file(&lone_asset.output).unwrap();
        caught(cook(Some(VerifyHits { count: 100, seed: 1 })).unwrap_err());
        // Up to date: its output is what the store holds.
        fs::write(&lone_asset.output, &stale).unwrap();
        caught(cook(Some(VerifyHits { count: 100, seed: 1 })).unwrap_err());
        // Without checking, the cook takes the hit.
        let (taken, _) = cook(None).unwrap();
        assert_eq!(asset(&taken, LONE).output_hash, blake3::hash(&stale));
    }

    #[test]
    fn a_seeded_sample_is_the_same_for_the_same_seed() {
        let items: Vec<usize> = (0..50).collect();
        let sample = seeded_sample(items.clone(), 5, 7);
        assert_eq!(sample.len(), 5);
        assert!(sample.is_sorted());
        assert_eq!(seeded_sample(items.clone(), 5, 7), sample);
        assert_ne!(seeded_sample(items.clone(), 5, 8), sample, "another seed, another sample");
        assert_eq!(seeded_sample(items.clone(), 80, 7), items, "more than there are is all of them");
        assert!(seeded_sample(items, 0, 7).is_empty());
    }
    /// A save between a key and its cook that keeps the file's size and modification time, which the stat cache
    /// can't see, fails the cook rather than storing the new bytes under the old key: the miss path hashes what
    /// it cooks (a fix after M6 C11's review).
    #[test]
    fn a_save_keeping_size_and_time_between_a_key_and_its_cook_fails_rather_than_poisons_the_cache() {
        let scratch = Scratch::new("cook_same_stat_changed");
        fs::create_dir_all(scratch.source()).unwrap();
        let shade = |value| ::image::RgbaImage::from_pixel(8, 8, ::image::Rgba([value, value, value, 255]));
        let texture = scratch.source().join("flat.png");
        // Two shades, the shorter padded after its end, which no reader reads: the same size.
        shade(200).save(&texture).unwrap();
        let mut other = fs::read(&texture).unwrap();
        shade(10).save(&texture).unwrap();
        let mut first = fs::read(&texture).unwrap();
        let size = first.len().max(other.len());
        first.resize(size, 0);
        other.resize(size, 0);
        assert_ne!(first, other);
        fs::write(&texture, &first).unwrap();
        // Saved long before the cook, so the stat cache records it.
        let modified = fs::metadata(&texture).unwrap().modified().unwrap();
        let long_ago = modified - std::time::Duration::from_secs(3600);
        let set = |time| fs::File::options().write(true).open(&texture).unwrap().set_modified(time).unwrap();
        set(long_ago);
        let settings =
            ImportSettings::Texture(TextureSettings::from(TextureClass::Color(ColorSettings::default())));
        let (result, cached) = finish_after(&scratch, &texture, settings, || {
            fs::write(&texture, &other).unwrap();
            set(long_ago);
        });
        let error = result.unwrap_err();
        assert!(matches!(&error, CookError::SourceChanged { path } if *path == texture), "{error:?}");
        assert_eq!(cached, None, "nothing is stored under the key the other version made");
    }
}

#[cfg(test)]
mod clip_tests;
#[cfg(test)]
mod look_rule_tests;

#[cfg(test)]
mod animation_tests;
#[cfg(test)]
mod held_tests;
#[cfg(test)]
mod move_tests;
#[cfg(test)]
mod prop_tests;
#[cfg(test)]
mod terrain_ground_tests;
#[cfg(test)]
mod terrain_nav_tests;
#[cfg(test)]
mod terrain_tests;
#[cfg(test)]
mod zone_tests;
